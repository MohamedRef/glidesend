use clap::{Parser, Subcommand};
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::mpsc;

use glidesend_core::model::PROTOCOL_VERSION;
use glidesend_core::{
    load_or_create_tls_identity, ChecksumMode, DeviceType, DiscoveryEvent, DiscoveryService, FileSource,
    PeerDevice, ProtocolType, QueuedFile, RegisterDto, ServerConfig, ServerEvent, GlideSendClient,
    GlideSendServer, TransferTuningConfig, UploadProgressEvent, DEFAULT_MULTICAST_ADDR, DEFAULT_PORT,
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
            collect_files_recursively(root_parent, &entry.path(), out)?;
        }
    }
    Ok(())
}

#[tokio::main]
async fn main() {
    if let Err(err) = run().await {
        eprintln!("Error: {err}");
        std::process::exit(1);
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
        device_model: Some(std::env::consts::OS.to_string()),
        device_type: Some(DeviceType::Headless),
        fingerprint: identity.fingerprint.clone(),
        port: cli.port,
        protocol,
        download: false,
    };

    match cli.command {
        Commands::Receive { output_dir, pin } => {
            let dest = output_dir.or_else(dirs::download_dir).unwrap_or_else(|| PathBuf::from("./downloads"));
            let tuning = TransferTuningConfig::default();
            let client = GlideSendClient::new(tuning.clone(), Some(identity.clone()))?;
            let (srv_tx, mut srv_rx) = mpsc::unbounded_channel();
            let (disc_tx, mut disc_rx) = mpsc::unbounded_channel();

            let server = GlideSendServer::new(
                ServerConfig {
                    bind_addr: SocketAddr::new(IpAddr::V4(Ipv4Addr::UNSPECIFIED), cli.port),
                    destination_dir: dest.clone(),
                    self_info: self_info.clone(),
                    pin,
                    auto_accept: true,
                    tuning,
                    tls_identity: Some(identity),
                    session_idle_timeout: Duration::from_secs(60),
                },
                srv_tx,
            );

            if let Ok(disc) = DiscoveryService::bind(DEFAULT_MULTICAST_ADDR, cli.port, self_info) {
                let disc_client = client.clone();
                tokio::spawn(async move {
                    disc.run_loop(disc_tx, disc_client).await;
                });
            }

            println!("GlideSend listening on port {} -> saving to {}", cli.port, dest.display());
            tokio::spawn(async move {
                while let Some(DiscoveryEvent::PeerDiscovered(p)) = disc_rx.recv().await {
                    println!("[LAN] Peer online: {} ({})", p.alias, p.ip);
                }
            });
            tokio::spawn(async move {
                while let Some(ev) = srv_rx.recv().await {
                    match ev {
                        ServerEvent::FileCompleted { saved_path, .. } => {
                            println!("[SAVED] {}", saved_path.display());
                        }
                        ServerEvent::FileProgress { file_name, received_bytes, total_bytes, .. } => {
                            let pct = if total_bytes > 0 {
                                (received_bytes as f64 / total_bytes as f64) * 100.0
                            } else {
                                100.0
                            };
                            println!("[RECV] {file_name}: {pct:.1}%");
                        }
                        _ => {}
                    }
                }
            });

            server.serve().await?;
        }
        Commands::Send { peer_ip, peer_port, verify_checksum, pin, files } => {
            let mut tuning = TransferTuningConfig::default();
            if verify_checksum {
                tuning.checksum_mode = ChecksumMode::VerifyIntegrity;
            }
            let client = GlideSendClient::new(tuning, Some(identity))?;
            let mut queued = Vec::new();
            for input_path in files {
                if input_path.is_dir() {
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
            let total_bytes: u64 = queued.iter().map(|q| q.source.size()).sum();
            let (prog_tx, mut prog_rx) = mpsc::unbounded_channel();
            let printer = tokio::spawn(async move {
                let mut names = std::collections::HashMap::new();
                // The clock starts with the first byte, not while the receiver decides.
                let mut first_start: Option<std::time::Instant> = None;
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
                        _ => {}
                    }
                }
                first_start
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
            let transfer_start = printer.await.ok().flatten().unwrap_or(started);
            let secs = transfer_start.elapsed().as_secs_f64().max(0.001);
            println!(
                "[COMPLETE] {file_count} file(s), {:.1} MB in {secs:.2} s ({:.1} MB/s)",
                total_bytes as f64 / 1e6,
                total_bytes as f64 / 1e6 / secs
            );
        }
        Commands::Discover { seconds } => {
            let client = GlideSendClient::new(TransferTuningConfig::default(), Some(identity))?;
            let (disc_tx, mut disc_rx) = mpsc::unbounded_channel();
            let disc = DiscoveryService::bind(DEFAULT_MULTICAST_ADDR, cli.port, self_info)?;
            tokio::spawn(async move {
                disc.run_loop(disc_tx, client).await;
            });

            let deadline = tokio::time::sleep(Duration::from_secs(seconds));
            tokio::pin!(deadline);
            loop {
                tokio::select! {
                    _ = &mut deadline => break,
                    Some(DiscoveryEvent::PeerDiscovered(p)) = disc_rx.recv() => {
                        println!("{} -> {} ({:?})", p.alias, p.base_url(), p.device_model);
                    }
                }
            }
        }
    }

    Ok(())
}
