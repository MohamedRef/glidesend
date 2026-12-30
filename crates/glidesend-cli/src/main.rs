use clap::{Parser, Subcommand};
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::mpsc;

use glidesend_core::model::PROTOCOL_VERSION;
use glidesend_core::{
    leftovers, load_or_create_tls_identity, ChecksumMode, DeviceType, DiscoveryEvent, DiscoveryService,
    FileSource, Folder, GlideSendClient, GlideSendServer, NetworkChange, NetworkWatch, PeerDevice,
    ProtocolType, QueuedFile, RegisterDto, ServerConfig, ServerEvent, TransferTuningConfig,
    UploadProgressEvent, DEFAULT_MULTICAST_ADDR, DEFAULT_PORT, MAX_PARALLEL_UPLOADS, WAKE_SETTLE,
};

#[derive(Debug, Parser)]
#[command(name = "glidesend", version, about = "Zero-Copy Pure Rust LocalSend v2.1 Client")]
struct Cli {
    #[arg(long, default_value = "GlideSend Rust")]
    alias: String,

    #[arg(long, default_value_t = DEFAULT_PORT)]
    port: u16,

    #[arg(long, help = "Use plain HTTP instead of HTTPS")]
    no_https: bool,

    /// The model other devices show for this one (the operating system's name by default)
    #[arg(long)]
    device_model: Option<String>,

    /// What other devices show this one as: mobile, desktop, web, headless or server
    #[arg(long, default_value = "headless", value_parser = parse_device_type)]
    device_type: DeviceType,

    #[command(subcommand)]
    command: Commands,
}

#[derive(Debug, Subcommand)]
enum Commands {
    /// Listen for incoming files and auto-save to a folder
    Receive {
        #[arg(short, long)]
        output_dir: Option<PathBuf>,
        #[arg(long)]
        pin: Option<String>,
        /// Also take files from browsers: open /receive on this device's address
        #[arg(long)]
        receive_link: bool,
    },
    /// Send files or folders directly to a peer IP:port without temp-cache copying
    Send {
        #[arg(long)]
        peer_ip: IpAddr,
        #[arg(long, default_value_t = DEFAULT_PORT)]
        peer_port: u16,
        #[arg(long)]
        verify_checksum: bool,
        #[arg(long)]
        pin: Option<String>,
        /// Parallel connections: up to 12 to a GlideSend receiver, up to 6 to official LocalSend
        #[arg(long, default_value_t = MAX_PARALLEL_UPLOADS)]
        connections: usize,
        #[arg(required = true)]
        files: Vec<PathBuf>,
    },
    /// Discover LocalSend / GlideSend peers on the LAN
    Discover {
        #[arg(long, default_value_t = 5)]
        seconds: u64,
    },
}

fn cli_config_dir() -> PathBuf {
    dirs::config_dir().unwrap_or_else(std::env::temp_dir).join("glidesend")
}

fn collect_files_recursively(
    root_parent: &Path,
    current: &Path,
    out: &mut Vec<(PathBuf, String)>,
) -> std::io::Result<()> {
    if current.is_file() {
        let rel = current
            .strip_prefix(root_parent)
            .unwrap_or(current)
            .components()
            .map(|c| c.as_os_str().to_string_lossy().into_owned())
            .collect::<Vec<_>>()
            .join("/");
        out.push((current.to_path_buf(), rel));
    } else if current.is_dir() {
        for entry in std::fs::read_dir(current)? {
            let entry = entry?;
            // Links inside a folder are left out: one to a folder above it would repeat the
            // same files under ever longer names, one to "/" would send the whole disk.
            if entry.file_type()?.is_symlink() {
                continue;
            }
            collect_files_recursively(root_parent, &entry.path(), out)?;
        }
    }
    Ok(())
}

#[tokio::main]
async fn main() {
    if let Err(err) = run().await {
        // The top-level message of a network error ("error sending request") hides why; print
        // each cause under it ("connection reset by peer", "unexpected EOF", ...).
        let mut message = format!("Error: {err}");
        let mut cause = err.source();
        while let Some(inner) = cause {
            message.push_str(&format!("\n  caused by: {inner}"));
            cause = inner.source();
        }
        eprintln!("{message}");
        std::process::exit(1);
    }
}

fn parse_device_type(name: &str) -> Result<DeviceType, String> {
    match name.to_ascii_lowercase().as_str() {
        "mobile" => Ok(DeviceType::Mobile),
        "desktop" => Ok(DeviceType::Desktop),
        "web" => Ok(DeviceType::Web),
        "headless" => Ok(DeviceType::Headless),
        "server" => Ok(DeviceType::Server),
        _ => Err(format!("{name}: use mobile, desktop, web, headless or server")),
    }
}

async fn run() -> Result<(), Box<dyn std::error::Error>> {
    tracing_subscriber::fmt().with_env_filter("info").init();
    let cli = Cli::parse();

    let protocol = if cli.no_https { ProtocolType::Http } else { ProtocolType::Https };
    let identity = load_or_create_tls_identity(&cli_config_dir())?;

    let self_info = RegisterDto {
        alias: cli.alias.clone(),
        version: PROTOCOL_VERSION.to_string(),
        device_model: Some(cli.device_model.clone().unwrap_or_else(|| std::env::consts::OS.to_string())),
        device_type: Some(cli.device_type),
        fingerprint: identity.fingerprint.clone(),
        port: cli.port,
        protocol,
        download: false,
    };

    let make_client = if cli.no_https { GlideSendClient::with_http } else { GlideSendClient::new };
    match cli.command {
        Commands::Receive { output_dir, pin, receive_link } => {
            // Without a Downloads folder on record (Linux without xdg-user-dirs): the home one.
            let dest = output_dir
                .or_else(dirs::download_dir)
                .or_else(|| dirs::home_dir().map(|home| home.join("Downloads")))
                .unwrap_or_else(|| PathBuf::from("./downloads"));
            // What an earlier run left half received when it was stopped.
            leftovers::start(&cli_config_dir(), |dir, _| Folder::on_disk(dir));
            std::thread::spawn(leftovers::sweep);
            let tuning = TransferTuningConfig::default();
            let client = make_client(tuning.clone(), Some(identity.clone()))?;
            let (srv_tx, mut srv_rx) = mpsc::unbounded_channel();
            let (disc_tx, mut disc_rx) = mpsc::unbounded_channel();

            let server = GlideSendServer::new(
                ServerConfig {
                    bind_addr: SocketAddr::new(IpAddr::V4(Ipv4Addr::UNSPECIFIED), cli.port),
                    destination_dir: dest.clone(),
                    documents: None,
                    self_info: self_info.clone(),
                    pin,
                    auto_accept: true,
                    tuning,
                    tls_identity: Some(identity),
                    session_idle_timeout: Duration::from_secs(60),
                },
                srv_tx,
            );

            // Multicast always uses the standard port; the announcement carries `cli.port`.
            tokio::spawn(keep_discovering(self_info, client.clone(), disc_tx));

            println!("GlideSend listening on port {} -> saving to {}", cli.port, dest.display());
            if receive_link {
                server.set_receive_link(true);
                let scheme = if cli.no_https { "http" } else { "https" };
                println!("Browsers can send files at {scheme}://<this device's IP>:{}/receive", cli.port);
            }
            tokio::spawn(async move {
                while let Some(DiscoveryEvent::PeerDiscovered(p)) = disc_rx.recv().await {
                    println!("[LAN] Peer online: {} ({})", shown(&p.alias), p.ip);
                }
            });
            tokio::spawn(async move {
                while let Some(ev) = srv_rx.recv().await {
                    match ev {
                        ServerEvent::FileCompleted { saved_path, .. } => {
                            println!("[SAVED] {}", shown(&saved_path.display().to_string()));
                        }
                        ServerEvent::FileNotSaved { file_name, reason, .. } => {
                            println!("[NOT SAVED] {}: {reason:?}", shown(&file_name));
                        }
                        ServerEvent::MessageReceived { peer, file, .. } => {
                            println!(
                                "[MESSAGE] {}: {}",
                                shown(&peer.alias),
                                shown(&file.preview.unwrap_or_default())
                            );
                        }
                        ServerEvent::FileResumed { from_bytes, .. } => {
                            println!("[RESUME] {:.1} MB were here from before", from_bytes as f64 / 1e6);
                        }
                        ServerEvent::FileProgress { file_name, received_bytes, total_bytes, .. } => {
                            let pct = if total_bytes > 0 {
                                (received_bytes as f64 / total_bytes as f64) * 100.0
                            } else {
                                100.0
                            };
                            println!("[RECV] {}: {pct:.1}%", shown(&file_name));
                        }
                        _ => {}
                    }
                }
            });

            server.serve().await?;
        }
        Commands::Send { peer_ip, peer_port, verify_checksum, pin, connections, files } => {
            let mut tuning = TransferTuningConfig { parallel_files: connections, ..Default::default() };
            if verify_checksum {
                tuning.checksum_mode = ChecksumMode::VerifyIntegrity;
            }
            let client = make_client(tuning, Some(identity))?;
            let mut queued = Vec::new();
            for input_path in files {
                // Name the path in the error; a bare "No such file or directory" does not say which.
                let meta = std::fs::metadata(&input_path)
                    .map_err(|e| format!("cannot read {}: {e}", input_path.display()))?;
                if meta.is_dir() {
                    let parent = input_path.parent().unwrap_or_else(|| Path::new("."));
                    let mut entries = Vec::new();
                    collect_files_recursively(parent, &input_path, &mut entries)?;
                    for (full_path, rel_display) in entries {
                        let file_src = FileSource::from_path_with_name(full_path, rel_display).await?;
                        queued.push(QueuedFile::new(file_src));
                    }
                } else {
                    queued.push(QueuedFile::new(FileSource::from_path(input_path).await?));
                }
            }

            let target = PeerDevice {
                alias: "Target Peer".to_string(),
                version: PROTOCOL_VERSION.to_string(),
                device_model: None,
                device_type: None,
                fingerprint: String::new(),
                ip: peer_ip,
                port: peer_port,
                protocol,
                download: false,
            };

            let file_count = queued.len();
            let sizes: std::collections::HashMap<String, u64> =
                queued.iter().map(|q| (q.id.clone(), q.source.size())).collect();
            let (prog_tx, mut prog_rx) = mpsc::unbounded_channel();
            let printer = tokio::spawn(async move {
                let mut names = std::collections::HashMap::new();
                // The clock starts with the first byte, not while the receiver decides.
                let mut first_start: Option<std::time::Instant> = None;
                // The files the receiver took, when it says (it may leave some out).
                let mut taken: Option<Vec<String>> = None;
                // Bytes the receiver already had from a transfer that broke: not sent again.
                let mut kept: u64 = 0;
                while let Some(ev) = prog_rx.recv().await {
                    match ev {
                        UploadProgressEvent::FileStarted { file_id, file_name, total_bytes } => {
                            first_start.get_or_insert_with(std::time::Instant::now);
                            if total_bytes >= 8 * 1024 * 1024 {
                                println!("[SEND] {file_name} ({:.1} MB)", total_bytes as f64 / 1e6);
                            }
                            names.insert(file_id, (file_name, total_bytes));
                        }
                        UploadProgressEvent::FileFinished { file_id } => {
                            if let Some((name, size)) = names.remove(&file_id) {
                                if size >= 8 * 1024 * 1024 {
                                    println!("[DONE] {name}");
                                }
                            }
                        }
                        UploadProgressEvent::WaitingForReceiverApproval => {
                            println!("[WAIT] Waiting for the receiver to accept...");
                        }
                        UploadProgressEvent::ReceiverAccepted { file_ids, .. } => taken = Some(file_ids),
                        UploadProgressEvent::FileResumed { from_bytes, .. } => {
                            kept += from_bytes;
                            println!(
                                "[RESUME] the receiver kept {:.1} MB: sending the rest",
                                from_bytes as f64 / 1e6
                            );
                        }
                        _ => {}
                    }
                }
                (first_start, taken, kept)
            });

            let started = std::time::Instant::now();
            client
                .send_files(
                    &self_info,
                    &target,
                    queued,
                    pin.as_deref(),
                    Arc::new(AtomicBool::new(false)),
                    Some(prog_tx),
                )
                .await?;
            let (first_byte, taken, kept) = printer.await.unwrap_or((None, None, 0));
            let secs = first_byte.unwrap_or(started).elapsed().as_secs_f64().max(0.001);
            let taken = taken.unwrap_or_else(|| sizes.keys().cloned().collect());
            let sent_bytes: u64 = taken.iter().filter_map(|id| sizes.get(id)).sum();
            let files = if taken.len() < file_count {
                format!(
                    "{} of {file_count} file(s) (the receiver left out {})",
                    taken.len(),
                    file_count - taken.len()
                )
            } else {
                format!("{file_count} file(s)")
            };
            // The speed counts only the bytes that moved now.
            let moved = sent_bytes.saturating_sub(kept);
            let kept_note = if kept > 0 {
                format!(" ({:.1} MB kept from before)", kept as f64 / 1e6)
            } else {
                String::new()
            };
            println!(
                "[COMPLETE] {files}, {:.1} MB{kept_note}: {:.1} MB moved in {secs:.2} s ({:.1} MB/s)",
                sent_bytes as f64 / 1e6,
                moved as f64 / 1e6,
                moved as f64 / 1e6 / secs
            );
        }
        Commands::Discover { seconds } => {
            let client = make_client(TransferTuningConfig::default(), Some(identity))?;
            let (disc_tx, mut disc_rx) = mpsc::unbounded_channel();
            let disc = DiscoveryService::bind(DEFAULT_MULTICAST_ADDR, DEFAULT_PORT, self_info)?;
            tokio::spawn(async move {
                disc.run_loop(disc_tx, client).await;
            });

            let deadline = tokio::time::sleep(Duration::from_secs(seconds));
            tokio::pin!(deadline);
            loop {
                tokio::select! {
                    _ = &mut deadline => break,
                    Some(DiscoveryEvent::PeerDiscovered(p)) = disc_rx.recv() => {
                        println!("{} -> {} ({:?})", shown(&p.alias), p.base_url(), p.device_model);
                    }
                }
            }
        }
    }

    Ok(())
}

/// How often `receive` looks at this device's own addresses.
const ADDRESSES_EVERY: Duration = Duration::from_secs(3);

/// Runs discovery for as long as the program does. Multicast is joined network by network as it
/// starts, so it starts again when they change, and as soon as there is one when there was none
/// (a service started at boot).
async fn keep_discovering(
    me: RegisterDto,
    client: GlideSendClient,
    found: mpsc::UnboundedSender<DiscoveryEvent>,
) {
    let mut watch = NetworkWatch::new();
    let mut running: Option<tokio::task::JoinHandle<()>> = None;
    let (mut start, mut scan, mut said_off) = (true, true, false);
    loop {
        if start {
            if let Some(task) = running.take() {
                task.abort();
                // Its socket is closed before the next one opens.
                let _ = task.await;
            }
            match DiscoveryService::bind(DEFAULT_MULTICAST_ADDR, DEFAULT_PORT, me.clone()) {
                Ok(disc) => {
                    let disc = if scan { disc } else { disc.without_scan() };
                    scan = false;
                    running = Some(tokio::spawn(disc.run_loop(found.clone(), client.clone())));
                    if std::mem::take(&mut said_off) {
                        eprintln!("[LAN] Discovery is on.");
                    }
                }
                Err(err) => {
                    if !std::mem::replace(&mut said_off, true) {
                        eprintln!(
                            "[LAN] Discovery is off for now ({err}); other devices can still send to this IP and port."
                        );
                    }
                }
            }
        }
        tokio::time::sleep(ADDRESSES_EVERY).await;
        let woke = watch.woke(ADDRESSES_EVERY);
        if woke {
            tokio::time::sleep(WAKE_SETTLE).await;
        }
        let change = watch.note(NetworkWatch::networks(), woke, std::time::Instant::now());
        scan |= change == Some(NetworkChange::Joined);
        start = change.is_some() || running.is_none();
    }
}

/// What another device sent (its name, a file name, a message), made safe to print: a control
/// character (an escape sequence that sets the terminal's clipboard or moves the cursor, a line
/// break that fakes a "[SAVED]" line) or a bidirectional override shows as its escape instead
/// of acting on the terminal.
fn shown(text: &str) -> String {
    text.chars()
        .map(|c| {
            let bidi = matches!(c, '\u{061C}' | '\u{200E}' | '\u{200F}' | '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}');
            if c.is_control() || bidi {
                c.escape_default().to_string()
            } else {
                c.to_string()
            }
        })
        .collect()
}

#[cfg(test)]
mod shown_tests {
    #[test]
    fn what_a_device_sends_cannot_drive_the_terminal() {
        assert_eq!(super::shown("Mac\u{1b}]52;c;cHduZWQ=\u{7}"), "Mac\\u{1b}]52;c;cHduZWQ=\\u{7}");
        assert_eq!(super::shown("a\n[SAVED] x"), "a\\n[SAVED] x");
        assert_eq!(super::shown("Invoice\u{202E}fdp.exe"), "Invoice\\u{202e}fdp.exe");
        assert_eq!(super::shown("صورة 1.jpg"), "صورة 1.jpg");
    }
}
