//! Files that are here already, and a folder of its own for one device.

use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::sync::Arc;
use std::time::Duration;

use glidesend_core::model::PROTOCOL_VERSION;
use glidesend_core::{
    generate_tls_identity, DeviceType, FileSource, Folder, GlideSendClient, GlideSendError, GlideSendServer,
    IncomingSessionDecision, KnownCopy, PeerDevice, ProtocolType, QueuedFile, RegisterDto, ServerConfig,
    ServerEvent, TlsIdentity, TransferTuningConfig,
};

fn folder(label: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("gs_here_{label}_{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// The files under `dir`, as paths inside it, sorted.
fn listed(dir: &Path) -> Vec<String> {
    let mut found = Vec::new();
    let mut open = vec![dir.to_path_buf()];
    while let Some(at) = open.pop() {
        for entry in std::fs::read_dir(at).unwrap().flatten() {
            match entry.path() {
                path if path.is_dir() => open.push(path),
                path => found.push(path.strip_prefix(dir).unwrap().to_string_lossy().replace('\\', "/")),
            }
        }
    }
    found.sort();
    found
}

struct Receiver {
    server: GlideSendServer,
    told: tokio::sync::mpsc::UnboundedReceiver<ServerEvent>,
    peer: PeerDevice,
}

impl Receiver {
    /// Answers the next request.
    async fn answer(&mut self, decision: IncomingSessionDecision) {
        while let Some(event) = self.told.recv().await {
            if let ServerEvent::IncomingTransferRequest { decision_tx, .. } = event {
                return decision_tx.send(decision).unwrap();
            }
        }
    }

    async fn start(dir: &Path, auto_accept: bool) -> Self {
        let port = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
        let identity = generate_tls_identity("phone").unwrap();
        let peer = PeerDevice {
            alias: "phone".into(),
            version: PROTOCOL_VERSION.into(),
            device_model: None,
            device_type: None,
            fingerprint: identity.fingerprint.clone(),
            ip: IpAddr::V4(Ipv4Addr::LOCALHOST),
            port,
            protocol: ProtocolType::Https,
            download: false,
        };
        let (events, told) = tokio::sync::mpsc::unbounded_channel();
        let server = GlideSendServer::new(
            ServerConfig {
                bind_addr: SocketAddr::new(peer.ip, port),
                destination_dir: dir.to_path_buf(),
                documents: None,
                self_info: about("phone", &identity, port),
                pin: None,
                auto_accept,
                tuning: TransferTuningConfig::default(),
                tls_identity: Some(identity),
                session_idle_timeout: Duration::from_secs(60),
            },
            events,
        );
        let serving = server.clone();
        tokio::spawn(async move {
            let _ = serving.serve().await;
        });
        tokio::time::sleep(Duration::from_millis(250)).await;
        Self { server, told, peer }
    }

    /// The files that came since the last call, with whether each was here already.
    fn completed(&mut self) -> Vec<(PathBuf, bool)> {
        let mut files = Vec::new();
        while let Ok(event) = self.told.try_recv() {
            if let ServerEvent::FileCompleted { saved_path, already_here, .. } = event {
                files.push((saved_path, already_here));
            }
        }
        files.sort();
        files
    }
}

fn about(alias: &str, identity: &TlsIdentity, port: u16) -> RegisterDto {
    RegisterDto {
        alias: alias.into(),
        version: PROTOCOL_VERSION.into(),
        device_model: None,
        device_type: Some(DeviceType::Mobile),
        fingerprint: identity.fingerprint.clone(),
        port,
        protocol: ProtocolType::Https,
        download: false,
    }
}

async fn send(from: &TlsIdentity, to: &PeerDevice, files: &[(&str, &[u8])]) -> Result<(), GlideSendError> {
    let src = folder("src");
    let mut queued = Vec::new();
    for (i, (name, data)) in files.iter().enumerate() {
        let on_disk = src.join(format!("{i}.bin"));
        std::fs::write(&on_disk, data).unwrap();
        let source = FileSource::from_path_with_name(on_disk, name.to_string()).await.unwrap();
        queued.push(QueuedFile::new(source));
    }
    let client = GlideSendClient::new(TransferTuningConfig::default(), Some(from.clone())).unwrap();
    client.send_files(&about("mac", from, 1), to, queued, None, Arc::new(AtomicBool::new(false)), None).await
}

/// A folder sent again to a device that takes it without asking: only what is new or changed is
/// kept, next to the rest, and a file moved elsewhere since is recognised there.
#[tokio::test]
async fn a_folder_sent_twice_is_kept_once() {
    let (dir, gallery) = (folder("twice"), folder("gallery"));
    let mut phone = Receiver::start(&dir, true).await;
    phone.server.update_known_copies([]);
    let mac = generate_tls_identity("mac").unwrap();
    let film = vec![7u8; 9 * 1024 * 1024 + 5];
    let first: [(&str, &[u8]); 3] =
        [("Trip/a.jpg", b"first photo"), ("Trip/b.jpg", b"second one"), ("Trip/film.mp4", &film)];
    send(&mac, &phone.peer, &first).await.unwrap();
    assert!(phone.completed().iter().all(|(_, here)| !here));

    std::fs::rename(dir.join("Trip/film.mp4"), gallery.join("film.mp4")).unwrap();
    phone.server.update_known_copies([KnownCopy {
        name: "Trip/film.mp4".into(),
        size: film.len() as u64,
        path: gallery.join("film.mp4"),
        folder: Folder::on_disk(&gallery),
    }]);
    // b.jpg changed and kept its size.
    let again: [(&str, &[u8]); 4] = [
        ("Trip/a.jpg", b"first photo"),
        ("Trip/b.jpg", b"second 1ne"),
        ("Trip/film.mp4", &film),
        ("Trip/new.jpg", b"new"),
    ];
    send(&mac, &phone.peer, &again).await.unwrap();

    assert_eq!(listed(&dir), ["Trip/a.jpg", "Trip/b (1).jpg", "Trip/b.jpg", "Trip/new.jpg"]);
    assert_eq!(std::fs::read(dir.join("Trip/b (1).jpg")).unwrap(), b"second 1ne");
    let here: Vec<PathBuf> =
        phone.completed().into_iter().filter(|(_, here)| *here).map(|(path, _)| path).collect();
    assert_eq!(here.len(), 2, "{here:?}");
    assert!(here.contains(&dir.join("Trip/a.jpg")) && here.contains(&gallery.join("film.mp4")), "{here:?}");
}

/// What the user said yes to is kept, also when it is here: the request showed that.
#[tokio::test]
async fn an_accepted_file_is_kept_again() {
    let dir = folder("accepted");
    let mut phone = Receiver::start(&dir, false).await;
    phone.server.update_known_copies([]);
    let mac = generate_tls_identity("mac").unwrap();
    let peer = phone.peer.clone();
    let file: [(&str, &[u8]); 1] = [("a.txt", b"same")];
    for _ in 0..2 {
        let (sent, ()) =
            tokio::join!(send(&mac, &peer, &file), phone.answer(IncomingSessionDecision::AcceptAll));
        sent.unwrap();
    }
    assert_eq!(listed(&dir), ["a (1).txt", "a.txt"]);

    // Every file of a request is here: the sender hears that it has arrived, not "declined".
    let (sent, ()) =
        tokio::join!(send(&mac, &peer, &file), phone.answer(IncomingSessionDecision::AlreadyHere));
    sent.expect("counted as delivered");
    assert_eq!(listed(&dir).len(), 2);
}

/// One device's files go to its folder; another device's go to the usual one, and so do those
/// of a sender that only claims the first one's fingerprint.
#[tokio::test]
async fn a_device_has_a_folder_of_its_own() {
    let (usual, own) = (folder("usual"), folder("own"));
    let phone = Receiver::start(&usual, true).await;
    let (mac, other) = (generate_tls_identity("mac").unwrap(), generate_tls_identity("other").unwrap());
    phone.server.update_device_folders([(mac.fingerprint.clone(), Folder::on_disk(&own))]);

    send(&mac, &phone.peer, &[("mine.txt", b"1")]).await.unwrap();
    send(&other, &phone.peer, &[("theirs.txt", b"2")]).await.unwrap();
    let client = GlideSendClient::new(TransferTuningConfig::default(), Some(other)).unwrap();
    let claimed = folder("src").join("claimed.txt");
    std::fs::write(&claimed, b"3").unwrap();
    let source = FileSource::from_path_with_name(claimed, "claimed.txt".into()).await.unwrap();
    let queued = vec![QueuedFile::new(source)];
    let never = Arc::new(AtomicBool::new(false));
    client.send_files(&about("mac", &mac, 1), &phone.peer, queued, None, never, None).await.unwrap();

    assert_eq!(listed(&own), ["mine.txt"]);
    assert_eq!(listed(&usual), ["claimed.txt", "theirs.txt"]);

    phone.server.update_device_folders([]);
    send(&mac, &phone.peer, &[("later.txt", b"4")]).await.unwrap();
    assert_eq!(listed(&own), ["mine.txt"]);
}
