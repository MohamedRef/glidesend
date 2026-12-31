//! A save folder reached only through a document provider, the way a folder picked with
//! Android's folder picker is. The provider here keeps its documents in a backing directory and
//! answers for a folder path that does not exist on disk, so anything the receiver wrote by path
//! instead of through the provider would fail or show up there.

use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime};

use glidesend_core::model::PROTOCOL_VERSION;
use glidesend_core::{
    DeviceType, DocumentFolder, FileSource, Folder, GlideSendClient, GlideSendError, GlideSendServer,
    NotSavedReason, PeerDevice, ProtocolType, QueuedFile, RegisterDto, ServerConfig, ServerEvent,
    TransferTuningConfig,
};

const MIB: usize = 1024 * 1024;

/// The folder path the receiver is given. Nothing is ever created there.
const TREE: &str = "/glidesend-test-tree/Movies/From phone";

#[derive(Debug)]
struct Provider {
    /// Where the documents really are.
    store: PathBuf,
    free: Option<u64>,
    /// Every call, as "verb relative-path".
    calls: Mutex<Vec<String>>,
    /// Refuses to name files, as a provider may (a name the drive cannot hold, say).
    refuse_rename: AtomicBool,
    /// Takes two seconds to make a file, as a drive that wakes up may.
    slow_create: AtomicBool,
    /// Every new file fails with this kind of error.
    refuse_create: Mutex<Option<std::io::ErrorKind>>,
    /// Hands out files that take no bytes.
    refuse_bytes: AtomicBool,
}

impl Provider {
    fn new(label: &str, free: Option<u64>) -> Arc<Self> {
        let store = std::env::temp_dir().join(format!("ss_docs_{label}_{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&store).unwrap();
        Arc::new(Self {
            store,
            free,
            calls: Mutex::new(Vec::new()),
            refuse_rename: AtomicBool::new(false),
            slow_create: AtomicBool::new(false),
            refuse_create: Mutex::new(None),
            refuse_bytes: AtomicBool::new(false),
        })
    }

    /// The document behind `path`, which must lie inside the tree.
    fn backing(&self, path: &Path) -> std::io::Result<PathBuf> {
        let rel = path.strip_prefix(TREE).map_err(|_| {
            std::io::Error::new(std::io::ErrorKind::PermissionDenied, format!("{path:?} is outside the tree"))
        })?;
        Ok(self.store.join(rel))
    }

    fn note(&self, verb: &str, path: &Path) {
        let rel = path.strip_prefix(TREE).unwrap_or(path).to_string_lossy();
        #[cfg(windows)]
        let rel = rel.replace('\\', "/");
        self.calls.lock().unwrap().push(format!("{verb} {rel}"));
    }

    fn calls(&self, verb: &str) -> Vec<String> {
        let prefix = format!("{verb} ");
        self.calls
            .lock()
            .unwrap()
            .iter()
            .filter_map(|c| c.strip_prefix(&prefix).map(str::to_string))
            .collect()
    }
}

impl DocumentFolder for Provider {
    fn create(&self, path: &Path) -> std::io::Result<std::fs::File> {
        self.note("create", path);
        if self.slow_create.load(Ordering::Relaxed) {
            std::thread::sleep(Duration::from_secs(2));
        }
        if let Some(kind) = *self.refuse_create.lock().unwrap() {
            return Err(kind.into());
        }
        let real = self.backing(path)?;
        std::fs::create_dir_all(real.parent().unwrap())?;
        let file = std::fs::OpenOptions::new().read(true).write(true).create_new(true).open(&real)?;
        if self.refuse_bytes.load(Ordering::Relaxed) {
            return std::fs::File::open(real);
        }
        Ok(file)
    }

    fn rename(&self, from: &Path, to: &Path) -> std::io::Result<PathBuf> {
        self.note("rename", to);
        if self.refuse_rename.load(Ordering::Relaxed) || to.ends_with("refused.jpg") {
            return Err(std::io::Error::other("the provider refused the name"));
        }
        let (real_from, real_to) = (self.backing(from)?, self.backing(to)?);
        std::fs::create_dir_all(real_to.parent().unwrap())?;
        let leaf = real_to.file_name().unwrap().to_string_lossy().into_owned();
        let (stem, ext) = match leaf.rfind('.') {
            Some(dot) if dot > 0 => (leaf[..dot].to_string(), leaf[dot..].to_string()),
            _ => (leaf.clone(), String::new()),
        };
        let mut chosen = real_to.clone();
        let mut n = 0;
        while chosen.exists() {
            n += 1;
            chosen = real_to.with_file_name(format!("{stem} ({n}){ext}"));
        }
        std::fs::rename(real_from, &chosen)?;
        Ok(Path::new(TREE).join(chosen.strip_prefix(&self.store).unwrap()))
    }

    fn remove(&self, path: &Path) -> std::io::Result<()> {
        self.note("remove", path);
        std::fs::remove_file(self.backing(path)?)
    }

    fn set_modified(&self, path: &Path, changed: SystemTime) -> std::io::Result<()> {
        std::fs::OpenOptions::new().write(true).open(self.backing(path)?)?.set_modified(changed)
    }

    fn files(&self) -> std::io::Result<Vec<(PathBuf, SystemTime)>> {
        self.note("list", Path::new(TREE));
        let mut found = Vec::new();
        for entry in std::fs::read_dir(&self.store)?.flatten() {
            let meta = entry.metadata()?;
            if meta.is_file() {
                found.push((Path::new(TREE).join(entry.file_name()), meta.modified()?));
            }
        }
        Ok(found)
    }

    fn free_space(&self) -> Option<u64> {
        self.free
    }
}

fn device(alias: &str, port: u16) -> RegisterDto {
    RegisterDto {
        alias: alias.into(),
        version: PROTOCOL_VERSION.into(),
        device_model: None,
        device_type: Some(DeviceType::Mobile),
        fingerprint: alias.into(),
        port,
        protocol: ProtocolType::Http,
        download: false,
    }
}

async fn receive_into(folder: Folder) -> (GlideSendServer, u16) {
    let (server, port, mut drain) = receive_telling(folder).await;
    tokio::spawn(async move { while drain.recv().await.is_some() {} });
    (server, port)
}

/// As `receive_into`, with what the receiver tells its app.
async fn receive_telling(
    folder: Folder,
) -> (GlideSendServer, u16, tokio::sync::mpsc::UnboundedReceiver<ServerEvent>) {
    let port = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
    let (events, told) = tokio::sync::mpsc::unbounded_channel();
    let server = GlideSendServer::new(
        ServerConfig {
            bind_addr: SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), port),
            destination_dir: folder.dir,
            documents: folder.documents,
            self_info: device("phone", port),
            pin: None,
            auto_accept: true,
            tuning: TransferTuningConfig::default(),
            tls_identity: None,
            session_idle_timeout: Duration::from_secs(60),
        },
        events,
    );
    let serving = server.clone();
    tokio::spawn(async move {
        let _ = serving.serve().await;
    });
    tokio::time::sleep(Duration::from_millis(250)).await;
    (server, port, told)
}

/// Sends `(name as sent, bytes)` pairs to the receiver on `port` in one transfer.
async fn send(port: u16, files: &[(&str, Vec<u8>)]) -> Result<(), GlideSendError> {
    let src = std::env::temp_dir().join(format!("ss_docs_src_{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&src).unwrap();
    let mut queued = Vec::new();
    for (i, (name, data)) in files.iter().enumerate() {
        let on_disk = src.join(format!("{i}.bin"));
        std::fs::write(&on_disk, data).unwrap();
        queued
            .push(QueuedFile::new(FileSource::from_path_with_name(on_disk, name.to_string()).await.unwrap()));
    }
    let target = PeerDevice {
        alias: "phone".into(),
        version: PROTOCOL_VERSION.into(),
        device_model: None,
        device_type: None,
        fingerprint: "phone".into(),
        ip: IpAddr::V4(Ipv4Addr::LOCALHOST),
        port,
        protocol: ProtocolType::Http,
        download: false,
    };
    let client = GlideSendClient::with_http(TransferTuningConfig::default(), None).unwrap();
    client.send_files(&device("mac", 1), &target, queued, None, Arc::new(AtomicBool::new(false)), None).await
}

/// What is logged on this thread, where a test's own runtime runs everything.
#[derive(Clone, Default)]
struct Log(Arc<Mutex<Vec<u8>>>);

impl Log {
    /// What was logged since the last call.
    fn take(&self) -> String {
        String::from_utf8_lossy(&std::mem::take(&mut *self.0.lock().unwrap())).into_owned()
    }
}

impl std::io::Write for Log {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

impl tracing_subscriber::fmt::MakeWriter<'_> for Log {
    type Writer = Self;

    fn make_writer(&self) -> Self {
        self.clone()
    }
}

fn bytes(len: usize, seed: u8) -> Vec<u8> {
    (0..len)
        .map(|i| (i as u32).wrapping_mul(2_654_435_761).wrapping_add(seed as u32).to_le_bytes()[2])
        .collect()
}

/// Whole files, a file inside a folder, a name sent twice and a file large enough to go as
/// parts all land in the provider's folder, under the names the sender gave, with nothing left
/// behind, and nothing is written at the folder's path itself.
#[tokio::test]
async fn files_go_through_the_provider_and_nowhere_else() {
    let provider = Provider::new("all", Some(1 << 40));
    let folder = Folder { dir: TREE.into(), documents: Some(provider.clone()) };
    let (_server, port) = receive_into(folder).await;

    let notes = b"bring the charger".to_vec();
    let photo = bytes(300_000, 1);
    let film = bytes(40 * MIB + 77, 2);
    send(
        port,
        &[("notes.txt", notes.clone()), ("Trip/day 1/photo.jpg", photo.clone()), ("film.mp4", film.clone())],
    )
    .await
    .expect("first transfer");
    send(port, &[("notes.txt", b"second copy".to_vec())]).await.expect("second transfer");

    let store = &provider.store;
    assert_eq!(std::fs::read(store.join("notes.txt")).unwrap(), notes);
    assert_eq!(std::fs::read(store.join("notes (1).txt")).unwrap(), b"second copy");
    assert!(std::fs::read(store.join("Trip/day 1/photo.jpg")).unwrap() == photo, "photo differs");
    assert!(std::fs::read(store.join("film.mp4")).unwrap() == film, "film differs");

    let left: Vec<_> = std::fs::read_dir(store)
        .unwrap()
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|n| n.ends_with(".part"))
        .collect();
    assert!(left.is_empty(), "temp files left: {left:?}");
    assert!(!Path::new(TREE).exists(), "something was written at the folder's path");

    // Every file was made as a temp file and then given its name, through the provider.
    let created = provider.calls("create");
    assert_eq!(created.len(), 4, "{created:?}");
    assert!(created.iter().all(|p| p.starts_with('.') && p.ends_with(".glidesend.part")), "{created:?}");
    let mut named = provider.calls("rename");
    named.sort();
    assert_eq!(named, ["Trip/day 1/photo.jpg", "film.mp4", "notes.txt", "notes.txt"]);
}

/// The provider's free space is the one that counts: a request bigger than it is refused, and
/// the sender learns how much room there is.
#[tokio::test]
async fn the_providers_free_space_decides_what_fits() {
    let provider = Provider::new("small", Some(100 * MIB as u64));
    let (_server, port) = receive_into(Folder { dir: TREE.into(), documents: Some(provider.clone()) }).await;

    let res = send(port, &[("big.bin", bytes(120 * MIB, 3))]).await;
    // The receiver keeps a little back, so the room it reports is under the free space.
    match res {
        Err(GlideSendError::InsufficientStorage(Some(room))) => assert!(room < 100 * MIB as u64, "{room}"),
        other => panic!("expected a refusal for lack of space, got {other:?}"),
    }
    assert!(provider.calls("create").is_empty(), "a file was started that could not fit");

    send(port, &[("small.bin", bytes(MIB, 4))]).await.expect("a file that fits");
    assert_eq!(std::fs::metadata(provider.store.join("small.bin")).unwrap().len(), MIB as u64);
}

/// A new save folder applies from the next transfer on; the provider gets no more calls.
#[tokio::test]
async fn a_new_folder_takes_the_next_transfer() {
    let provider = Provider::new("switch", Some(1 << 40));
    let (server, port) = receive_into(Folder { dir: TREE.into(), documents: Some(provider.clone()) }).await;
    send(port, &[("first.txt", b"one".to_vec())]).await.unwrap();

    let disk = std::env::temp_dir().join(format!("ss_docs_disk_{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&disk).unwrap();
    server.update_folder(Folder::on_disk(&disk)).await;
    let calls_before = provider.calls.lock().unwrap().len();
    send(port, &[("second.txt", b"two".to_vec())]).await.unwrap();

    assert_eq!(std::fs::read(provider.store.join("first.txt")).unwrap(), b"one");
    assert_eq!(std::fs::read(disk.join("second.txt")).unwrap(), b"two");
    assert!(!provider.store.join("second.txt").exists());
    assert_eq!(provider.calls.lock().unwrap().len(), calls_before, "the old folder was still used");
}

/// A request taken into a folder picked for it alone: its files go there, and the next request
/// goes to the usual folder again.
#[tokio::test]
async fn one_request_can_go_to_a_folder_of_its_own() {
    use glidesend_core::{IncomingSessionDecision, ServerEvent};

    let usual = std::env::temp_dir().join(format!("ss_docs_usual_{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&usual).unwrap();
    let provider = Provider::new("once", Some(1 << 40));
    let port = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
    let (events, mut asked) = tokio::sync::mpsc::unbounded_channel();
    let server = GlideSendServer::new(
        ServerConfig {
            bind_addr: SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), port),
            destination_dir: usual.clone(),
            documents: None,
            self_info: device("phone", port),
            pin: None,
            auto_accept: false,
            tuning: TransferTuningConfig::default(),
            tls_identity: None,
            session_idle_timeout: Duration::from_secs(60),
        },
        events,
    );
    // The first request is taken into the provider's folder, the second as usual.
    let answering = server.clone();
    let elsewhere = Folder { dir: TREE.into(), documents: Some(provider.clone()) };
    tokio::spawn(async move {
        let mut first = true;
        while let Some(event) = asked.recv().await {
            if let ServerEvent::IncomingTransferRequest { session_id, decision_tx, .. } = event {
                if std::mem::take(&mut first) {
                    answering.use_folder_for(&session_id, elsewhere.clone());
                }
                let _ = decision_tx.send(IncomingSessionDecision::AcceptAll);
            }
        }
    });
    let serving = server.clone();
    tokio::spawn(async move {
        let _ = serving.serve().await;
    });
    tokio::time::sleep(Duration::from_millis(250)).await;

    send(port, &[("Holiday/clip.mp4", bytes(3 * MIB, 5))]).await.expect("first request");
    send(port, &[("receipt.pdf", b"paid".to_vec())]).await.expect("second request");

    assert_eq!(std::fs::metadata(provider.store.join("Holiday/clip.mp4")).unwrap().len(), 3 * MIB as u64);
    assert!(!usual.join("Holiday").exists(), "the first request also went to the usual folder");
    assert_eq!(std::fs::read(usual.join("receipt.pdf")).unwrap(), b"paid");
    assert!(
        !provider.store.join("receipt.pdf").exists(),
        "the second request went to the first one's folder"
    );
}

/// A file that arrives whole but cannot be given its name fails the send, whether it came in
/// one request or in parts: the sender is told, and a retried part does not start the file
/// over and come back as if it were saved.
#[tokio::test]
async fn a_file_that_cannot_be_named_fails_the_send() {
    let provider = Provider::new("refuse", Some(1 << 40));
    provider.refuse_rename.store(true, Ordering::Relaxed);
    let folder = Folder { dir: TREE.into(), documents: Some(provider.clone()) };
    let (_server, port) = receive_into(folder).await;

    for (name, len) in [("whole.bin", 1000), ("parts.bin", 40 * MIB + 3)] {
        let err = send(port, &[(name, bytes(len, 3))]).await.expect_err(name);
        assert!(err.to_string().contains("could not be saved"), "{name}: {err}");
    }
    tokio::time::sleep(Duration::from_millis(300)).await;
    let left: Vec<_> = std::fs::read_dir(&provider.store).unwrap().flatten().map(|e| e.file_name()).collect();
    assert!(left.is_empty(), "left behind: {left:?}");
}

/// One file that cannot be given its name does not stop the others, also when it is the first to
/// end. Its name is reported, and the receiver hears the end at once: it takes the next send.
#[tokio::test]
async fn a_file_that_cannot_be_named_does_not_stop_the_others() {
    let provider = Provider::new("refuse_one", Some(1 << 40));
    let (_server, port) = receive_into(Folder { dir: TREE.into(), documents: Some(provider.clone()) }).await;
    for len in [1000, 17 * MIB] {
        let names: Vec<String> = (0..20).map(|i| format!("{len}-{i}.jpg")).collect();
        let mut files = vec![("refused.jpg", bytes(len, 3))];
        files.extend(names.iter().map(|name| (name.as_str(), bytes(100_000, 4))));
        let err = send(port, &files).await.expect_err("one was refused");
        assert_eq!(err.to_string(), "refused.jpg could not be saved on the other device");
        for name in &names {
            assert!(provider.store.join(name).exists(), "{name}");
        }
    }
    send(port, &[("next.jpg", bytes(10, 1))]).await.expect("the next send");
}

/// A folder that cannot be written to is final: the sender hears that the file could not be
/// saved instead of trying again, and the receiving app hears why, once, and then that the
/// transfer is over.
#[tokio::test]
async fn a_file_that_cannot_be_written_is_final_and_says_why() {
    use std::io::ErrorKind as Kind;
    // The sender logs each time it tries again. How long a send takes says nothing: on a busy
    // machine one try can take seconds.
    let log = Log::default();
    let _logging = tracing::subscriber::set_default(
        tracing_subscriber::fmt().with_ansi(false).with_writer(log.clone()).finish(),
    );
    let provider = Provider::new("refused", Some(1 << 40));
    let folder = Folder { dir: TREE.into(), documents: Some(provider.clone()) };
    let (_server, port, mut told) = receive_telling(folder).await;
    for (kind, reason) in [
        (Some(Kind::ReadOnlyFilesystem), NotSavedReason::NotAllowed),
        (Some(Kind::NotFound), NotSavedReason::DriveGone),
        (Some(Kind::FileTooLarge), NotSavedReason::TooBig),
        // Writing to a file opened for reading: Windows calls that not allowed.
        (None, if cfg!(windows) { NotSavedReason::NotAllowed } else { NotSavedReason::Other }),
    ] {
        *provider.refuse_create.lock().unwrap() = kind;
        provider.refuse_bytes.store(kind.is_none(), Ordering::Relaxed);
        for (name, len) in [("whole.bin", 1000), ("parts.bin", 40 * MIB + 3)] {
            let sent = send(port, &[(name, bytes(len, 5))]).await;
            assert!(
                matches!(&sent, Err(GlideSendError::FilesFailed { not_saved, .. }) if not_saved == &[name]),
                "{name}: {sent:?}"
            );
            let log = log.take();
            assert!(!log.contains("retrying in") && !log.contains("sending it again"), "tried again:\n{log}");
            tokio::time::sleep(Duration::from_millis(100)).await;
            let mut why = Vec::new();
            let mut over = false;
            while let Ok(event) = told.try_recv() {
                match event {
                    ServerEvent::FileNotSaved { file_name, reason, .. } => {
                        assert!(!over);
                        why.push((file_name, reason));
                    }
                    ServerEvent::SessionCancelled { .. } => over = true,
                    _ => {}
                }
            }
            assert_eq!(why, [(name.to_string(), reason)]);
            assert!(over, "{name}: the transfer never ended");
        }
    }
    let left: Vec<_> = std::fs::read_dir(&provider.store).unwrap().flatten().map(|e| e.file_name()).collect();
    assert!(left.is_empty(), "left behind: {left:?}");
}

/// While a slow drive makes the file of one transfer, the other transfers go on, and the parts
/// that wait for it share the one file.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_slow_drive_holds_up_only_its_own_transfer() {
    let provider = Provider::new("slow", Some(1 << 40));
    provider.slow_create.store(true, Ordering::Relaxed);
    let folder = Folder { dir: TREE.into(), documents: Some(provider.clone()) };
    let (server, port) = receive_into(folder).await;

    let film = [("film.mp4", bytes(40 * MIB + 5, 6))];
    let meanwhile = async {
        while provider.calls("create").is_empty() {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        // Needs the sessions, as every upload of another transfer does.
        let asked = std::time::Instant::now();
        server.cancel_session("another").await;
        assert!(asked.elapsed() < Duration::from_secs(1), "waited {:?} for the drive", asked.elapsed());
    };
    let (sent, ()) = tokio::join!(send(port, &film), meanwhile);
    sent.expect("the transfer on the slow drive");
    assert_eq!(provider.calls("create").len(), 1);
    assert!(std::fs::read(provider.store.join("film.mp4")).unwrap() == film[0].1, "film differs");
}

/// A received file is dated like the sender's, whole or in parts, on disk or through a document
/// provider; a date from LocalSend counts too, and one that cannot be true does not.
#[tokio::test]
async fn received_files_keep_their_date() {
    let ms = 1_600_000_000_123;
    let date = SystemTime::UNIX_EPOCH + Duration::from_millis(ms);
    let src = std::env::temp_dir().join(format!("ss_dates_src_{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&src).unwrap();
    let mut queued = Vec::new();
    for (name, size) in [("note.txt", 100), ("movie.bin", 40 * MIB)] {
        let path = src.join(name);
        std::fs::write(&path, bytes(size, 3)).unwrap();
        std::fs::OpenOptions::new().write(true).open(&path).unwrap().set_modified(date).unwrap();
        queued.push(QueuedFile::new(FileSource::from_path(path).await.unwrap()));
    }

    let provider = Provider::new("dates", None);
    let on_disk = src.join("received");
    let folders = [
        (Folder::on_disk(&on_disk), on_disk.clone()),
        (Folder { dir: TREE.into(), documents: Some(provider.clone()) }, provider.store.clone()),
    ];
    for (folder, real) in folders {
        let (_server, port) = receive_into(folder).await;
        let target = PeerDevice::from_register(device("phone", port), IpAddr::V4(Ipv4Addr::LOCALHOST));
        let client = GlideSendClient::with_http(TransferTuningConfig::default(), None).unwrap();
        let again: Vec<QueuedFile> = queued.iter().map(QueuedFile::again).collect();
        let cancel = Arc::new(AtomicBool::new(false));
        client.send_files(&device("mac", 1), &target, again, None, cancel, None).await.unwrap();
        for name in ["note.txt", "movie.bin"] {
            assert_eq!(std::fs::metadata(real.join(name)).unwrap().modified().unwrap(), date, "{name}");
        }
    }

    let from = |json: &str| {
        let text = format!(
            r#"{{"id":"a","fileName":"a.bin","size":1,"fileType":"application/octet-stream"{json}}}"#
        );
        serde_json::from_str::<glidesend_core::FileDto>(&text).unwrap().last_changed()
    };
    assert_eq!(
        from(r#","metadata":{"modified":"2020-09-13T12:26:40.123Z","accessed":"2020-09-13T12:26:40Z"}"#),
        Some(date)
    );
    assert_eq!(from(r#","metadata":{"modified":"soon"}"#), None);
    assert_eq!(from(r#","metadata":null"#), None);
    assert_eq!(from(r#","glidesendModified":5"#), None);
    let sent = serde_json::to_string(&queued[0].to_dto()).unwrap();
    assert!(sent.contains(r#""metadata":{"modified":"2020-09-13T12:26:40.123Z"}"#), "{sent}");
    let _ = std::fs::remove_dir_all(&src);
    let _ = std::fs::remove_dir_all(&provider.store);
}

/// A drive that is full once files arrive: `/dev/full` takes no byte.
#[cfg(target_os = "linux")]
#[derive(Debug)]
struct FullDrive;

#[cfg(target_os = "linux")]
impl DocumentFolder for FullDrive {
    fn create(&self, _path: &Path) -> std::io::Result<std::fs::File> {
        std::fs::OpenOptions::new().write(true).open("/dev/full")
    }
    fn rename(&self, _from: &Path, _to: &Path) -> std::io::Result<PathBuf> {
        panic!("a file that was not written got a name")
    }
    fn remove(&self, _path: &Path) -> std::io::Result<()> {
        Ok(())
    }
    fn files(&self) -> std::io::Result<Vec<(PathBuf, SystemTime)>> {
        Ok(Vec::new())
    }
    fn free_space(&self) -> Option<u64> {
        Some(1 << 30)
    }
}

/// The drive fills up while files arrive (something else took the space). The sender hears
/// that there is no room, not of a server error or a lost connection it would try again after.
#[cfg(target_os = "linux")]
#[tokio::test]
async fn a_drive_that_fills_up_is_named_as_such() {
    let folder = Folder { dir: TREE.into(), documents: Some(Arc::new(FullDrive)) };
    let (_server, port) = receive_into(folder).await;
    for size in [1000, 12 * MIB] {
        let outcome = send(port, &[("photo.jpg", bytes(size, 4))]).await;
        assert!(matches!(outcome, Err(GlideSendError::InsufficientStorage(Some(_)))), "{size}: {outcome:?}");
    }
}
