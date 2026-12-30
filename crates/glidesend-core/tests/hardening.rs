//! Tests for the v0.4 changes: pipelined I/O, weighted parallel uploads, PIN lockout,
//! free-space check and connection limits.

use std::collections::HashMap;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::path::PathBuf;
use std::sync::atomic::AtomicBool;
use std::sync::Arc;
use std::time::Duration;

use glidesend_core::model::PROTOCOL_VERSION;
use glidesend_core::{
    generate_tls_identity, DeviceType, FileDto, FileSource, GlideSendClient, GlideSendError, GlideSendServer,
    PeerDevice, PrepareUploadRequestDto, ProtocolType, QueuedFile, RegisterDto, ServerConfig, ServerEvent,
    TransferTuningConfig,
};

fn free_port() -> u16 {
    std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port()
}

fn reg(alias: &str, port: u16, protocol: ProtocolType, fp: &str) -> RegisterDto {
    RegisterDto {
        alias: alias.into(),
        version: PROTOCOL_VERSION.into(),
        device_model: None,
        device_type: Some(DeviceType::Desktop),
        fingerprint: fp.into(),
        port,
        protocol,
        download: false,
    }
}

fn tmpdir(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("ss_hard_{name}_{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&d).unwrap();
    d
}

async fn start(dir: PathBuf, pin: Option<&str>, protocol: ProtocolType) -> (GlideSendServer, u16, String) {
    let port = free_port();
    let tls = (protocol == ProtocolType::Https).then(|| generate_tls_identity("srv").unwrap());
    let fp = tls.as_ref().map(|t| t.fingerprint.clone()).unwrap_or_else(|| "srvfp".into());
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
    tokio::spawn(async move { while rx.recv().await.is_some() {} });
    let server = GlideSendServer::new(
        ServerConfig {
            bind_addr: SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), port),
            destination_dir: dir,
            documents: None,
            self_info: reg("srv", port, protocol, &fp),
            pin: pin.map(str::to_string),
            auto_accept: true,
            tuning: TransferTuningConfig::default(),
            tls_identity: tls,
            session_idle_timeout: Duration::from_secs(60),
        },
        tx,
    );
    let s = server.clone();
    tokio::spawn(async move {
        let _ = s.serve().await;
    });
    tokio::time::sleep(Duration::from_millis(250)).await;
    (server, port, fp)
}

fn http() -> reqwest::Client {
    reqwest::Client::builder().no_proxy().build().unwrap()
}

fn peer(port: u16, protocol: ProtocolType, fp: &str) -> PeerDevice {
    PeerDevice {
        alias: "srv".into(),
        version: PROTOCOL_VERSION.into(),
        device_model: None,
        device_type: None,
        fingerprint: fp.into(),
        ip: IpAddr::V4(Ipv4Addr::LOCALHOST),
        port,
        protocol,
        download: false,
    }
}

async fn prepare(port: u16, size: u64, pin: Option<&str>) -> reqwest::Response {
    let mut files = HashMap::new();
    files.insert(
        "f1".to_string(),
        FileDto {
            id: "f1".into(),
            file_name: "a.bin".into(),
            size,
            file_type: "application/octet-stream".into(),
            sha256: None,
            preview: None,
            modified: None,
            metadata: None,
        },
    );
    let q = pin.map(|p| format!("?pin={p}")).unwrap_or_default();
    http()
        .post(format!("http://127.0.0.1:{port}/api/localsend/v2/prepare-upload{q}"))
        .json(&PrepareUploadRequestDto { info: reg("sender", 1, ProtocolType::Http, "x"), files })
        .send()
        .await
        .unwrap()
}

/// Many small files and a few large ones, sent in parallel over HTTPS, all arrive intact.
#[tokio::test]
async fn mixed_parallel_transfer_is_intact() {
    let dest = tmpdir("mixed_dest");
    let src = tmpdir("mixed_src");
    let (_srv, port, fp) = start(dest.clone(), None, ProtocolType::Https).await;

    let mut queued = Vec::new();
    let mut expected = Vec::new();
    for i in 0..300u32 {
        let size =
            if i % 100 == 7 { 9 * 1024 * 1024 + i as usize } else { 1000 + (i as usize * 37) % 40_000 };
        let data: Vec<u8> =
            (0..size).map(|j| ((j as u32).wrapping_mul(31).wrapping_add(i) % 251) as u8).collect();
        let name = format!("f{i:03}.bin");
        std::fs::write(src.join(&name), &data).unwrap();
        queued.push(QueuedFile::new(FileSource::from_path(src.join(&name)).await.unwrap()));
        expected.push((name, data));
    }

    let me = generate_tls_identity("me").unwrap();
    let client = GlideSendClient::new(TransferTuningConfig::default(), Some(me.clone())).unwrap();
    client
        .send_files(
            &reg("me", 1, ProtocolType::Https, &me.fingerprint),
            &peer(port, ProtocolType::Https, &fp),
            queued,
            None,
            Arc::new(AtomicBool::new(false)),
            None,
        )
        .await
        .unwrap();

    for (name, data) in expected {
        assert_eq!(std::fs::read(dest.join(&name)).unwrap(), data, "{name} differs");
    }
    let leftovers: Vec<_> = std::fs::read_dir(&dest)
        .unwrap()
        .flatten()
        .filter(|e| e.file_name().to_string_lossy().ends_with(".part"))
        .collect();
    assert!(leftovers.is_empty());
}

/// Checksum mode (parallel hashing) still verifies and delivers every file.
#[tokio::test]
async fn checksum_mode_transfer_is_intact() {
    let dest = tmpdir("sum_dest");
    let src = tmpdir("sum_src");
    let (_srv, port, _) = start(dest.clone(), None, ProtocolType::Http).await;
    let mut queued = Vec::new();
    for i in 0..20u8 {
        let p = src.join(format!("s{i}.bin"));
        std::fs::write(&p, vec![i; 50_000 + i as usize]).unwrap();
        queued.push(QueuedFile::new(FileSource::from_path(p).await.unwrap()));
    }
    let tuning = TransferTuningConfig {
        checksum_mode: glidesend_core::model::ChecksumMode::VerifyIntegrity,
        ..TransferTuningConfig::default()
    };
    let client = GlideSendClient::with_http(tuning, None).unwrap();
    client
        .send_files(
            &reg("me", 1, ProtocolType::Http, "me"),
            &peer(port, ProtocolType::Http, "srvfp"),
            queued,
            None,
            Arc::new(AtomicBool::new(false)),
            None,
        )
        .await
        .unwrap();
    for i in 0..20u8 {
        assert_eq!(std::fs::read(dest.join(format!("s{i}.bin"))).unwrap(), vec![i; 50_000 + i as usize]);
    }
}

/// After 5 wrong PINs the IP is locked out, even for the right PIN.
#[tokio::test]
async fn wrong_pins_lock_the_sender_out() {
    let (_srv, port, _) = start(tmpdir("pin"), Some("2468"), ProtocolType::Http).await;
    assert_eq!(prepare(port, 10, None).await.status(), 401, "missing PIN does not count");
    for _ in 0..5 {
        assert_eq!(prepare(port, 10, Some("0000")).await.status(), 401);
    }
    assert_eq!(prepare(port, 10, Some("2468")).await.status(), 429);
}

/// Files that cannot fit are refused before anything is sent (unix only: uses statvfs).
#[cfg(unix)]
#[tokio::test]
async fn files_larger_than_free_space_are_refused() {
    let (_srv, port, _) = start(tmpdir("space"), None, ProtocolType::Http).await;
    let r = prepare(port, 1u64 << 60, None).await; // 1 EiB
    assert_eq!(r.status(), 507);
    assert_eq!(prepare(port, 10, None).await.status(), 200, "server still accepts normal files");
}

/// The list of a folder with a great many files is taken; one past the limit is turned away with
/// an answer the sender can explain.
#[tokio::test]
async fn long_lists_of_files_are_taken_up_to_a_limit() {
    let (_srv, port, _) = start(tmpdir("list"), None, ProtocolType::Http).await;
    let ask = |count: usize| async move {
        let files = (0..count)
            .map(|n| {
                let id = format!("{n:0>36}");
                let file = FileDto {
                    id: id.clone(),
                    file_name: format!("{}/{n}.bin", "folder name ".repeat(10)),
                    size: 1,
                    file_type: "application/octet-stream".into(),
                    sha256: None,
                    preview: None,
                    modified: None,
                    metadata: None,
                };
                (id, file)
            })
            .collect();
        let body = PrepareUploadRequestDto { info: reg("sender", 1, ProtocolType::Http, "x"), files };
        http()
            .post(format!("http://127.0.0.1:{port}/api/localsend/v2/prepare-upload"))
            .json(&body)
            .send()
            .await
            .unwrap()
            .status()
    };
    assert_eq!(ask(50_000).await, 413, "about 14 MB");
    assert_eq!(ask(20_000).await, 200, "about 5.5 MB");
}

/// The whole of a list that is too long is taken before it is refused: a sender still writing when
/// the connection closes sees a lost connection, not the answer.
#[tokio::test]
async fn a_list_that_is_too_long_is_read_to_its_end_before_it_is_refused() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let (_srv, port, _) = start(tmpdir("list-end"), None, ProtocolType::Http).await;
    let mut conn = tokio::net::TcpStream::connect(("127.0.0.1", port)).await.unwrap();
    let size = 12 * 1024 * 1024;
    let head = format!(
        "POST /api/localsend/v2/prepare-upload HTTP/1.1\r\nhost: x\r\n\
         content-type: application/json\r\ncontent-length: {size}\r\n\r\n"
    );
    conn.write_all(head.as_bytes()).await.unwrap();
    conn.write_all(&vec![b' '; size - 1]).await.unwrap();
    let mut answer = [0u8; 12];
    let early = tokio::time::timeout(Duration::from_millis(500), conn.read(&mut answer)).await;
    assert!(early.is_err(), "refused before the list had ended");
    conn.write_all(b" ").await.unwrap();
    conn.read_exact(&mut answer).await.unwrap();
    assert_eq!(&answer, b"HTTP/1.1 413");
}

/// The sender turns 507 into `InsufficientStorage` without reading the file.
#[cfg(unix)]
#[tokio::test]
async fn client_reports_insufficient_storage() {
    let (_srv, port, _) = start(tmpdir("space2"), None, ProtocolType::Http).await;
    let sparse = tmpdir("sparse").join("huge.bin");
    let f = std::fs::File::create(&sparse).unwrap();
    if f.set_len(8u64 << 40).is_err() {
        return; // filesystem cannot hold an 8 TiB sparse file; nothing to test here
    }
    let qf = QueuedFile::new(FileSource::from_path(sparse).await.unwrap());
    let client = GlideSendClient::with_http(TransferTuningConfig::default(), None).unwrap();
    let res = client
        .send_files(
            &reg("me", 1, ProtocolType::Http, "me"),
            &peer(port, ProtocolType::Http, "srvfp"),
            vec![qf],
            None,
            Arc::new(AtomicBool::new(false)),
            None,
        )
        .await;
    // A GlideSend receiver says how much it can take.
    assert!(matches!(res, Err(GlideSendError::InsufficientStorage(Some(_)))), "got {res:?}");
}

/// A request too big for the free space is asked about even where everything is taken without
/// asking, with the room there; the receiver can then take the part that fits.
#[cfg(unix)]
#[tokio::test]
async fn a_request_that_does_not_fit_is_asked_and_can_be_cut_down() {
    use glidesend_core::{IncomingSessionDecision, ServerEvent};

    let dest = tmpdir("room_dest");
    let src = tmpdir("room_src");
    let huge = src.join("huge.bin");
    if std::fs::File::create(&huge).unwrap().set_len(8u64 << 40).is_err() {
        return; // the filesystem cannot hold an 8 TiB sparse file
    }
    std::fs::write(src.join("small.txt"), b"fits").unwrap();
    let port = free_port();
    let (events_tx, mut events) = tokio::sync::mpsc::unbounded_channel();
    let server = GlideSendServer::new(
        ServerConfig {
            bind_addr: SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), port),
            destination_dir: dest.clone(),
            documents: None,
            self_info: reg("srv", port, ProtocolType::Http, "srvfp"),
            pin: None,
            // Quick Save: a request that fits would not be asked about.
            auto_accept: true,
            tuning: TransferTuningConfig::default(),
            tls_identity: None,
            session_idle_timeout: Duration::from_secs(60),
        },
        events_tx,
    );
    let serving = server.clone();
    tokio::spawn(async move {
        let _ = serving.serve().await;
    });
    tokio::time::sleep(Duration::from_millis(250)).await;

    let (asked_tx, asked) = tokio::sync::oneshot::channel::<(Option<u64>, u64)>();
    tokio::spawn(async move {
        let mut asked_tx = Some(asked_tx);
        while let Some(event) = events.recv().await {
            if let ServerEvent::IncomingTransferRequest { files, decision_tx, room, .. } = event {
                let total: u64 = files.iter().map(|f| f.size).sum();
                let fitting =
                    files.iter().filter(|f| f.file_name == "small.txt").map(|f| f.id.clone()).collect();
                let _ = decision_tx.send(IncomingSessionDecision::AcceptSelected(fitting));
                if let Some(tx) = asked_tx.take() {
                    let _ = tx.send((room, total));
                }
            }
        }
    });

    let client = GlideSendClient::with_http(TransferTuningConfig::default(), None).unwrap();
    let files = vec![
        QueuedFile::new(FileSource::from_path(huge).await.unwrap()),
        QueuedFile::new(FileSource::from_path(src.join("small.txt")).await.unwrap()),
    ];
    tokio::time::timeout(
        Duration::from_secs(10),
        client.send_files(
            &reg("me", 1, ProtocolType::Http, "mefp"),
            &peer(port, ProtocolType::Http, "srvfp"),
            files,
            None,
            Arc::new(AtomicBool::new(false)),
            None,
        ),
    )
    .await
    .expect("the send did not finish")
    .unwrap();

    let (room, total) = asked.await.expect("the request was not asked about");
    let room = room.expect("the request came without the free space");
    assert!(room < total, "room {room} for {total}");
    assert_eq!(std::fs::read(dest.join("small.txt")).unwrap(), b"fits");
    assert!(!dest.join("huge.bin").exists(), "the file that does not fit was saved");
}

/// Connections beyond the per-IP limit are closed right away; the server keeps working.
#[tokio::test]
async fn per_ip_connection_limit_is_enforced() {
    let (_srv, port, _) = start(tmpdir("conns"), None, ProtocolType::Http).await;
    let mut held = Vec::new();
    for _ in 0..16 {
        held.push(tokio::net::TcpStream::connect(("127.0.0.1", port)).await.unwrap());
    }
    tokio::time::sleep(Duration::from_millis(200)).await;
    let blocked = http()
        .get(format!("http://127.0.0.1:{port}/api/localsend/v2/info"))
        .timeout(Duration::from_secs(3))
        .send()
        .await;
    assert!(blocked.is_err(), "17th connection should be refused");
    drop(held);
    tokio::time::sleep(Duration::from_millis(300)).await;
    let ok = http().get(format!("http://127.0.0.1:{port}/api/localsend/v2/info")).send().await;
    assert!(ok.unwrap().status().is_success());
}

/// Keep query encoding intact alongside the resume flag, session ID, file ID and token.
#[tokio::test]
async fn encrypted_transfer_preserves_pin_and_upload_queries() {
    let dest = tmpdir("encrypted_query");
    let pin = "1+2 &3=%4";
    let (_server, port, _) = start(dest.clone(), Some(pin), ProtocolType::Https).await;
    let identity = generate_tls_identity("sender").unwrap();
    let sender = reg("sender", 1, ProtocolType::Https, &identity.fingerprint);
    let client = GlideSendClient::new(TransferTuningConfig::default(), Some(identity)).unwrap();
    let peer = client.probe(Ipv4Addr::LOCALHOST.into(), port, Duration::from_secs(2)).await.unwrap();
    let file = tmpdir("query_src").join("sample.txt");
    std::fs::write(&file, b"encrypted query round trip").unwrap();
    let files = vec![QueuedFile::new(FileSource::from_path(file).await.unwrap())];
    client
        .send_files(&sender, &peer, files, Some(pin), Arc::new(AtomicBool::new(false)), None)
        .await
        .unwrap();
    assert_eq!(std::fs::read(dest.join("sample.txt")).unwrap(), b"encrypted query round trip");
}

/// HTTPS discovery still works. Only explicitly opted-in clients find HTTP devices.
#[tokio::test]
async fn probe_finds_https_and_http_devices() {
    let (_a, https_port, https_fp) = start(tmpdir("probe_s"), None, ProtocolType::Https).await;
    let (_b, http_port, _) = start(tmpdir("probe_h"), None, ProtocolType::Http).await;
    let me = generate_tls_identity("me").unwrap();
    let info = reg("me", 1, ProtocolType::Https, &me.fingerprint);
    let client = GlideSendClient::new(TransferTuningConfig::default(), Some(me.clone())).unwrap();
    let local = IpAddr::V4(Ipv4Addr::LOCALHOST);

    let s = client.probe(local, https_port, Duration::from_secs(2)).await.expect("https device");
    assert_eq!(s.protocol, ProtocolType::Https);
    assert_eq!(s.fingerprint, https_fp);
    assert_eq!(s.port, https_port);

    let timeout = Duration::from_secs(2);
    assert!(client.register_with(&s, &info, timeout).await);
    assert!(client.probe(local, http_port, timeout).await.is_none());
    assert!(GlideSendClient::new(TransferTuningConfig::default(), None).is_err());

    let legacy = GlideSendClient::with_http(TransferTuningConfig::default(), Some(me)).unwrap();
    let h = legacy.probe(local, http_port, timeout).await.expect("http device");
    // A cached address must not bypass the discovery policy for register, upload or cancel.
    assert!(client.http_for(&h).is_err());
    assert!(!client.register_with(&h, &info, timeout).await);
    assert!(legacy.register_with(&h, &info, timeout).await);
    assert_eq!(h.protocol, ProtocolType::Http);

    assert!(client.probe(local, free_port(), Duration::from_millis(500)).await.is_none());
}

/// A sender whose transfer broke (and whose `/cancel` got lost) can start over: once its own
/// session has been quiet for 2 s, a new prepare-upload replaces it instead of getting 409 until
/// the idle timeout. A session with an upload running is never replaced.
#[tokio::test]
async fn sender_can_replace_its_own_stale_session() {
    let dest = tmpdir("stale");
    let (_srv, port, _) = start(dest.clone(), None, ProtocolType::Http).await;
    let upload_url = |session: &serde_json::Value| {
        format!(
            "http://127.0.0.1:{port}/api/localsend/v2/upload?sessionId={}&fileId=f1&token={}",
            session["sessionId"].as_str().unwrap(),
            session["files"]["f1"].as_str().unwrap()
        )
    };

    let first: serde_json::Value = prepare(port, 1000, None).await.json().await.unwrap();
    assert_eq!(prepare(port, 1000, None).await.status(), 409, "a session that just started is busy");

    tokio::time::sleep(Duration::from_millis(2200)).await;
    let second = prepare(port, 1000, None).await;
    assert_eq!(second.status(), 200, "the sender's own quiet session is replaced");
    let second: serde_json::Value = second.json().await.unwrap();
    assert_ne!(first["sessionId"], second["sessionId"]);
    let old = http().post(upload_url(&first)).body(vec![1u8; 1000]).send().await.unwrap();
    assert_eq!(old.status(), 403, "the replaced session's token is dead");

    // A slow upload: 10 bytes now, the rest after the stale window has passed.
    let (body_tx, mut body_rx) = tokio::sync::mpsc::channel::<Result<Vec<u8>, std::io::Error>>(4);
    let body = futures_util::stream::poll_fn(move |cx| body_rx.poll_recv(cx));
    let running = tokio::spawn(
        http()
            .post(upload_url(&second))
            .header(reqwest::header::CONTENT_LENGTH, 1000)
            .body(reqwest::Body::wrap_stream(body))
            .send(),
    );
    body_tx.send(Ok(vec![7u8; 10])).await.unwrap();
    tokio::time::sleep(Duration::from_millis(2200)).await;
    assert_eq!(prepare(port, 1000, None).await.status(), 409, "a running upload keeps its session");

    body_tx.send(Ok(vec![7u8; 990])).await.unwrap();
    drop(body_tx);
    assert_eq!(running.await.unwrap().unwrap().status(), 200);
    assert_eq!(std::fs::read(dest.join("a.bin")).unwrap(), vec![7u8; 1000]);
    assert_eq!(prepare(port, 1000, None).await.status(), 200, "the finished session is gone");
}

/// A transfer request that waits for the user is withdrawn once its sender is gone (it gave
/// up, or Android destroyed the connection when the receiving app left the screen): the app
/// gets `SessionCancelled` for it and stops showing a request nobody can fulfil.
#[tokio::test]
async fn prompt_is_withdrawn_when_its_sender_disconnects() {
    use glidesend_core::ServerEvent;
    use tokio::io::AsyncWriteExt;

    let port = free_port();
    let (events_tx, mut events) = tokio::sync::mpsc::unbounded_channel();
    let server = GlideSendServer::new(
        ServerConfig {
            bind_addr: SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), port),
            destination_dir: tmpdir("withdrawn"),
            documents: None,
            self_info: reg("srv", port, ProtocolType::Http, "srvfp"),
            pin: None,
            auto_accept: false,
            tuning: TransferTuningConfig::default(),
            tls_identity: None,
            session_idle_timeout: Duration::from_secs(60),
        },
        events_tx,
    );
    let serving = server.clone();
    tokio::spawn(async move {
        let _ = serving.serve().await;
    });
    tokio::time::sleep(Duration::from_millis(250)).await;

    let mut files = HashMap::new();
    files.insert(
        "f1".to_string(),
        FileDto {
            id: "f1".into(),
            file_name: "a.bin".into(),
            size: 10,
            file_type: "application/octet-stream".into(),
            sha256: None,
            preview: None,
            modified: None,
            metadata: None,
        },
    );
    let body =
        serde_json::to_vec(&PrepareUploadRequestDto { info: reg("snd", 1, ProtocolType::Http, "s"), files })
            .unwrap();
    let mut request = format!(
        "POST /api/localsend/v2/prepare-upload HTTP/1.1\r\nHost: 127.0.0.1\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n",
        body.len()
    )
    .into_bytes();
    request.extend_from_slice(&body);
    let mut sender = tokio::net::TcpStream::connect(("127.0.0.1", port)).await.unwrap();
    sender.write_all(&request).await.unwrap();

    // The app is asked. It keeps the answer channel open and does not answer.
    let (prompted, _unanswered) = loop {
        let event = tokio::time::timeout(Duration::from_secs(5), events.recv()).await;
        match event.expect("no transfer request reached the app").unwrap() {
            ServerEvent::IncomingTransferRequest { session_id, decision_tx, .. } => {
                break (session_id, decision_tx)
            }
            _ => continue,
        }
    };
    // While the sender waits, the request stands.
    assert!(
        tokio::time::timeout(Duration::from_millis(500), events.recv()).await.is_err(),
        "something happened to a request whose sender is still waiting"
    );

    drop(sender);
    let withdrawn = loop {
        let event = tokio::time::timeout(Duration::from_secs(5), events.recv()).await;
        match event.expect("the request was not withdrawn after its sender left").unwrap() {
            ServerEvent::SessionCancelled { session_id } => break session_id,
            _ => continue,
        }
    };
    assert_eq!(withdrawn, prompted);
}

/// Two devices may send at the same time, each with its own session, while one device still
/// waits for its own transfer to end before starting the next. The server listens on all
/// addresses, so 127.0.0.1 and ::1 reach it as two different devices.
#[tokio::test]
async fn two_devices_send_at_the_same_time() {
    use glidesend_core::ServerEvent;

    let dest = tmpdir("two_devices");
    let port = free_port();
    let (events_tx, mut events) = tokio::sync::mpsc::unbounded_channel();
    let server = GlideSendServer::new(
        ServerConfig {
            bind_addr: SocketAddr::new(IpAddr::V6(Ipv6Addr::UNSPECIFIED), port),
            destination_dir: dest.clone(),
            documents: None,
            self_info: reg("srv", port, ProtocolType::Http, "srvfp"),
            pin: None,
            auto_accept: true,
            tuning: TransferTuningConfig::default(),
            tls_identity: None,
            session_idle_timeout: Duration::from_secs(60),
        },
        events_tx,
    );
    let serving = server.clone();
    tokio::spawn(async move {
        let _ = serving.serve().await;
    });
    tokio::time::sleep(Duration::from_millis(250)).await;

    let base = |host: &str| format!("http://{host}:{port}/api/localsend/v2");
    let prepare_from = |host: &'static str, alias: &'static str, name: &'static str| {
        let url = format!("{}/prepare-upload", base(host));
        async move {
            let mut files = HashMap::new();
            files.insert(
                "f1".to_string(),
                FileDto {
                    id: "f1".into(),
                    file_name: name.into(),
                    size: 1000,
                    file_type: "application/octet-stream".into(),
                    sha256: None,
                    preview: None,
                    modified: None,
                    metadata: None,
                },
            );
            let info = reg(alias, 1, ProtocolType::Http, alias);
            http().post(url).json(&PrepareUploadRequestDto { info, files }).send().await.unwrap()
        }
    };

    let first = prepare_from("127.0.0.1", "phone", "from_phone.bin").await;
    assert_eq!(first.status(), 200);
    let first: serde_json::Value = first.json().await.unwrap();
    let second = prepare_from("[::1]", "laptop", "from_laptop.bin").await;
    assert_eq!(second.status(), 200, "a second device is not blocked by the first one's transfer");
    let second: serde_json::Value = second.json().await.unwrap();
    assert_ne!(first["sessionId"], second["sessionId"]);
    assert_eq!(
        prepare_from("127.0.0.1", "phone", "again.bin").await.status(),
        409,
        "a device's next transfer waits for its own running one"
    );

    // A device cannot cancel another device's transfer.
    let foreign_cancel = http()
        .post(format!("{}/cancel?sessionId={}", base("[::1]"), first["sessionId"].as_str().unwrap()))
        .send()
        .await
        .unwrap();
    assert_eq!(foreign_cancel.status(), 403);

    let upload = |host: &str, session: &serde_json::Value, byte: u8| {
        let url = format!(
            "{}/upload?sessionId={}&fileId=f1&token={}",
            base(host),
            session["sessionId"].as_str().unwrap(),
            session["files"]["f1"].as_str().unwrap()
        );
        http().post(url).body(vec![byte; 1000]).send()
    };
    let (a, b) = tokio::join!(upload("127.0.0.1", &first, 1), upload("[::1]", &second, 2));
    assert_eq!(a.unwrap().status(), 200);
    assert_eq!(b.unwrap().status(), 200);
    assert_eq!(std::fs::read(dest.join("from_phone.bin")).unwrap(), vec![1u8; 1000]);
    assert_eq!(std::fs::read(dest.join("from_laptop.bin")).unwrap(), vec![2u8; 1000]);

    // The app learnt who sends what for both transfers, Quick Save included.
    let mut started = Vec::new();
    while let Ok(event) = events.try_recv() {
        if let ServerEvent::SessionStarted { session_id, peer, files, .. } = event {
            started.push((session_id, peer.alias, files.len()));
        }
    }
    started.sort();
    let mut expected = vec![
        (first["sessionId"].as_str().unwrap().to_string(), "phone".to_string(), 1),
        (second["sessionId"].as_str().unwrap().to_string(), "laptop".to_string(), 1),
    ];
    expected.sort();
    assert_eq!(started, expected);
}

/// "Quick Save for favorites": with asking turned on, a favorite that proves who it is (its
/// TLS client certificate has the favorite's fingerprint) is accepted at once, while a device
/// that only claims that fingerprint, without the certificate, is still asked. The app is told
/// which of the two proved who it is, so it does not show the claimant as the favorite.
#[tokio::test]
async fn favorites_skip_the_question_only_with_their_certificate() {
    use glidesend_core::ServerEvent;

    let port = free_port();
    let server_id = generate_tls_identity("srv").unwrap();
    let favorite = generate_tls_identity("fav").unwrap();
    let dest = tmpdir("favorites");
    let src = tmpdir("favorites_src");
    let (events_tx, mut events) = tokio::sync::mpsc::unbounded_channel();
    let server = GlideSendServer::new(
        ServerConfig {
            bind_addr: SocketAddr::new(IpAddr::V6(Ipv6Addr::UNSPECIFIED), port),
            destination_dir: dest.clone(),
            documents: None,
            self_info: reg("srv", port, ProtocolType::Https, &server_id.fingerprint),
            pin: None,
            auto_accept: false,
            tuning: TransferTuningConfig::default(),
            tls_identity: Some(server_id.clone()),
            session_idle_timeout: Duration::from_secs(60),
        },
        events_tx,
    );
    // Saved in lowercase; certificates give uppercase.
    server.update_quick_save_from([format!("  {} ", favorite.fingerprint.to_lowercase())]).await;
    let serving = server.clone();
    tokio::spawn(async move {
        let _ = serving.serve().await;
    });
    tokio::time::sleep(Duration::from_millis(250)).await;

    // The favorite sends with its certificate: no question, the file arrives.
    std::fs::write(src.join("fav.txt"), b"from a favorite").unwrap();
    let file = QueuedFile::new(FileSource::from_path(src.join("fav.txt")).await.unwrap());
    let client = GlideSendClient::new(TransferTuningConfig::default(), Some(favorite.clone())).unwrap();
    tokio::time::timeout(
        Duration::from_secs(10),
        client.send_files(
            &reg("fav", 1, ProtocolType::Https, &favorite.fingerprint),
            &peer(port, ProtocolType::Https, &server_id.fingerprint),
            vec![file],
            None,
            Arc::new(AtomicBool::new(false)),
            None,
        ),
    )
    .await
    .expect("the favorite was kept waiting")
    .unwrap();
    assert_eq!(std::fs::read(dest.join("fav.txt")).unwrap(), b"from a favorite");
    let mut started_proven = None;
    while let Ok(event) = events.try_recv() {
        assert!(
            !matches!(event, ServerEvent::IncomingTransferRequest { .. }),
            "the app was asked about a favorite"
        );
        if let ServerEvent::SessionStarted { proven, .. } = event {
            started_proven = Some(proven);
        }
    }
    assert_eq!(started_proven, Some(true), "the favorite's certificate was not reported as proof");

    // Another device claims the favorite's fingerprint but has no certificate for it.
    let mut files = HashMap::new();
    files.insert(
        "f1".to_string(),
        FileDto {
            id: "f1".into(),
            file_name: "a.bin".into(),
            size: 10,
            file_type: "application/octet-stream".into(),
            sha256: None,
            preview: None,
            modified: None,
            metadata: None,
        },
    );
    let claim =
        PrepareUploadRequestDto { info: reg("fake", 1, ProtocolType::Https, &favorite.fingerprint), files };
    let url = format!("https://[::1]:{port}/api/localsend/v2/prepare-upload");
    let spoofer = reqwest::Client::builder().no_proxy().danger_accept_invalid_certs(true).build().unwrap();
    let pending = tokio::spawn(async move { spoofer.post(&url).json(&claim).send().await });
    let asked = loop {
        let event = tokio::time::timeout(Duration::from_secs(5), events.recv()).await;
        match event.expect("a device claiming a favorite's fingerprint got in without a question").unwrap() {
            ServerEvent::IncomingTransferRequest { peer, proven, decision_tx, .. } => {
                break (peer, proven, decision_tx)
            }
            _ => continue,
        }
    };
    assert_eq!(asked.0.alias, "fake");
    assert!(!asked.1, "a fingerprint claimed without its certificate was reported as proven");
    drop(asked);
    pending.abort();
}

/// The receiver takes one of two files: only that file arrives, and the sender is told which
/// files were taken so it does not show the other as sent.
#[tokio::test]
async fn receiver_can_take_some_of_the_files() {
    use glidesend_core::{IncomingSessionDecision, ServerEvent, UploadProgressEvent};

    let dest = tmpdir("some_dest");
    let src = tmpdir("some_src");
    let port = free_port();
    let (events_tx, mut events) = tokio::sync::mpsc::unbounded_channel();
    let server = GlideSendServer::new(
        ServerConfig {
            bind_addr: SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), port),
            destination_dir: dest.clone(),
            documents: None,
            self_info: reg("srv", port, ProtocolType::Http, "srvfp"),
            pin: None,
            auto_accept: false,
            tuning: TransferTuningConfig::default(),
            tls_identity: None,
            session_idle_timeout: Duration::from_secs(60),
        },
        events_tx,
    );
    let serving = server.clone();
    tokio::spawn(async move {
        let _ = serving.serve().await;
    });
    tokio::time::sleep(Duration::from_millis(250)).await;

    std::fs::write(src.join("keep.txt"), b"wanted").unwrap();
    std::fs::write(src.join("skip.txt"), b"not wanted").unwrap();
    let keep = QueuedFile::new(FileSource::from_path(src.join("keep.txt")).await.unwrap());
    let skip = QueuedFile::new(FileSource::from_path(src.join("skip.txt")).await.unwrap());
    let keep_id = keep.id.clone();

    // The app answers the request with the first file only.
    tokio::spawn(async move {
        while let Some(event) = events.recv().await {
            if let ServerEvent::IncomingTransferRequest { files, decision_tx, .. } = event {
                let wanted =
                    files.iter().filter(|f| f.file_name == "keep.txt").map(|f| f.id.clone()).collect();
                let _ = decision_tx.send(IncomingSessionDecision::AcceptSelected(wanted));
            }
        }
    });

    let (progress_tx, mut progress) = tokio::sync::mpsc::unbounded_channel();
    let client = GlideSendClient::with_http(TransferTuningConfig::default(), None).unwrap();
    tokio::time::timeout(
        Duration::from_secs(10),
        client.send_files(
            &reg("me", 1, ProtocolType::Http, "mefp"),
            &peer(port, ProtocolType::Http, "srvfp"),
            vec![keep, skip],
            None,
            Arc::new(AtomicBool::new(false)),
            Some(progress_tx),
        ),
    )
    .await
    .expect("the send did not finish")
    .unwrap();

    assert_eq!(std::fs::read(dest.join("keep.txt")).unwrap(), b"wanted");
    assert!(!dest.join("skip.txt").exists(), "a file the receiver left out was saved");
    let mut told = None;
    while let Ok(event) = progress.try_recv() {
        if let UploadProgressEvent::ReceiverAccepted { file_ids, .. } = event {
            told = Some(file_ids);
        }
    }
    assert_eq!(told, Some(vec![keep_id]), "the sender was not told which files were taken");
}

/// "Receive via link": the browser page is there only while it is turned on, and an upload
/// made the way the page makes it (a "web" device) is asked about like any other.
#[tokio::test]
async fn receive_link_page_follows_its_switch_and_its_uploads_are_asked_about() {
    use glidesend_core::ServerEvent;

    let port = free_port();
    let (events_tx, mut events) = tokio::sync::mpsc::unbounded_channel();
    let server = GlideSendServer::new(
        ServerConfig {
            bind_addr: SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), port),
            destination_dir: tmpdir("receive_link"),
            documents: None,
            self_info: reg("srv", port, ProtocolType::Http, "srvfp"),
            pin: None,
            auto_accept: false,
            tuning: TransferTuningConfig::default(),
            tls_identity: None,
            session_idle_timeout: Duration::from_secs(60),
        },
        events_tx,
    );
    let serving = server.clone();
    tokio::spawn(async move {
        let _ = serving.serve().await;
    });
    tokio::time::sleep(Duration::from_millis(250)).await;
    let page = format!("http://127.0.0.1:{port}/receive");

    assert_eq!(http().get(&page).send().await.unwrap().status(), 404);
    server.set_receive_link(true);
    let on = http().get(&page).send().await.unwrap();
    assert_eq!(on.status(), 200);
    assert!(on.text().await.unwrap().contains("/api/localsend/v2/prepare-upload"));
    server.set_receive_link(false);
    assert_eq!(http().get(&page).send().await.unwrap().status(), 404);

    // The page's request body, as its script builds it.
    let body = serde_json::json!({
        "info": { "alias": "Browser", "version": "2.1", "deviceModel": null, "deviceType": "web",
                  "fingerprint": "0123456789abcdef0123456789abcdef", "port": 0, "protocol": "https",
                  "download": false },
        "files": { "f0": { "id": "f0", "fileName": "photo.jpg", "size": 3, "fileType": "image/jpeg" } }
    });
    let url = format!("http://127.0.0.1:{port}/api/localsend/v2/prepare-upload");
    let asking = tokio::spawn(async move { http().post(&url).json(&body).send().await });
    let asked = loop {
        let event = tokio::time::timeout(Duration::from_secs(5), events.recv()).await;
        match event.expect("the browser upload was not asked about").unwrap() {
            ServerEvent::IncomingTransferRequest { peer, files, .. } => break (peer, files),
            _ => continue,
        }
    };
    assert_eq!(asked.0.device_type, Some(DeviceType::Web));
    assert_eq!(asked.1.len(), 1);
    asking.abort();
}

/// A device found by a subnet scan learns who found it (`POST /register`, as in LocalSend's HTTP
/// discovery), so a phone on a Fast Mode network lists the Mac that joined it. The request pins
/// the certificate the scan saw: a device presenting another one is told nothing.
#[tokio::test]
async fn a_scanned_device_learns_who_scanned_it() {
    let port = free_port();
    let phone_tls = generate_tls_identity("phone").unwrap();
    let phone_fp = phone_tls.fingerprint.clone();
    let (tx, mut events) = tokio::sync::mpsc::unbounded_channel();
    let server = GlideSendServer::new(
        ServerConfig {
            bind_addr: SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), port),
            destination_dir: tmpdir("register"),
            documents: None,
            self_info: reg("phone", port, ProtocolType::Https, &phone_fp),
            pin: None,
            auto_accept: false,
            tuning: TransferTuningConfig::default(),
            tls_identity: Some(phone_tls),
            session_idle_timeout: Duration::from_secs(60),
        },
        tx,
    );
    let s = server.clone();
    tokio::spawn(async move {
        let _ = s.serve().await;
    });
    tokio::time::sleep(Duration::from_millis(250)).await;

    let mac = generate_tls_identity("mac").unwrap();
    let mac_info = reg("mac", 53317, ProtocolType::Https, &mac.fingerprint);
    let client = GlideSendClient::new(TransferTuningConfig::default(), Some(mac.clone())).unwrap();
    let phone = client
        .probe(IpAddr::V4(Ipv4Addr::LOCALHOST), port, Duration::from_secs(2))
        .await
        .expect("the scan finds the phone");
    assert_eq!(phone.fingerprint, phone_fp);

    assert!(client.register_with(&phone, &mac_info, Duration::from_secs(2)).await);
    let event = tokio::time::timeout(Duration::from_secs(2), events.recv()).await.unwrap().unwrap();
    let ServerEvent::PeerRegistered(seen) = event else {
        panic!("the phone did not list the Mac");
    };
    assert_eq!(seen.alias, "mac");
    assert_eq!(seen.fingerprint, mac.fingerprint);
    assert_eq!(seen.ip, IpAddr::V4(Ipv4Addr::LOCALHOST));

    let impostor = PeerDevice { fingerprint: "AB".repeat(32), ..phone };
    assert!(!client.register_with(&impostor, &mac_info, Duration::from_secs(2)).await);
    assert!(tokio::time::timeout(Duration::from_millis(500), events.recv()).await.is_err());
}

/// A message (one text file with its text in `preview`) is answered with 204 and nothing is
/// uploaded or saved, whether Quick Save takes it or the user accepts it, as LocalSend does.
/// Text files without a preview, or several of them, are files as before.
#[tokio::test]
async fn a_message_comes_with_its_request_and_nothing_is_saved() {
    use glidesend_core::IncomingSessionDecision;

    async fn receiver(
        auto_accept: bool,
    ) -> (u16, PathBuf, tokio::sync::mpsc::UnboundedReceiver<ServerEvent>) {
        let dest = tmpdir("message");
        let port = free_port();
        let (events_tx, events) = tokio::sync::mpsc::unbounded_channel();
        let server = GlideSendServer::new(
            ServerConfig {
                bind_addr: SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), port),
                destination_dir: dest.clone(),
                documents: None,
                self_info: reg("srv", port, ProtocolType::Http, "srvfp"),
                pin: None,
                auto_accept,
                tuning: TransferTuningConfig::default(),
                tls_identity: None,
                session_idle_timeout: Duration::from_secs(60),
            },
            events_tx,
        );
        tokio::spawn(async move {
            let _ = server.serve().await;
        });
        tokio::time::sleep(Duration::from_millis(250)).await;
        (port, dest, events)
    }
    fn text(id: &str, body: &str, preview: bool) -> (String, FileDto) {
        let file = FileDto {
            id: id.into(),
            file_name: format!("{id}.txt"),
            size: body.len() as u64,
            file_type: "text/plain".into(),
            sha256: None,
            preview: preview.then(|| body.to_string()),
            modified: None,
            metadata: None,
        };
        (id.to_string(), file)
    }
    async fn ask(port: u16, files: Vec<(String, FileDto)>) -> reqwest::StatusCode {
        http()
            .post(format!("http://127.0.0.1:{port}/api/localsend/v2/prepare-upload"))
            .json(&PrepareUploadRequestDto {
                info: reg("sender", 1, ProtocolType::Http, "senderfp"),
                files: files.into_iter().collect(),
            })
            .send()
            .await
            .unwrap()
            .status()
    }

    // Quick Save: the message is reported and nothing is uploaded.
    let (port, dest, mut events) = receiver(true).await;
    assert_eq!(ask(port, vec![text("m", "hello https://example.com", true)]).await, 204);
    match events.recv().await {
        Some(ServerEvent::MessageReceived { peer, file, .. }) => {
            assert_eq!(peer.alias, "sender");
            assert_eq!(file.preview.as_deref(), Some("hello https://example.com"));
        }
        other => panic!("expected the message, got {other:?}"),
    }
    // A text file without its text in the request, or two texts, are files (each on its own
    // receiver: a sender has one session at a time).
    assert_eq!(ask(port, vec![text("t", "a file", false)]).await, 200);
    let (port2, _, mut events2) = receiver(true).await;
    assert_eq!(ask(port2, vec![text("a", "one", true), text("b", "two", true)]).await, 200);
    for rx in [&mut events, &mut events2] {
        while let Ok(event) = rx.try_recv() {
            assert!(!matches!(event, ServerEvent::MessageReceived { .. }), "files reported as a message");
        }
    }

    // Asked: accepting the message uploads nothing either.
    let (port, dest_asked, mut events) = receiver(false).await;
    tokio::spawn(async move {
        while let Some(event) = events.recv().await {
            if let ServerEvent::IncomingTransferRequest { decision_tx, .. } = event {
                let _ = decision_tx.send(IncomingSessionDecision::AcceptAll);
            }
        }
    });
    assert_eq!(ask(port, vec![text("m", "asked first", true)]).await, 204);
    for dir in [dest, dest_asked] {
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 0, "a message left a file in {dir:?}");
    }
}

/// The app's Receive switch stops serving (aborting `serve`) and starts it again. Each stop must
/// close the port and leave nothing running behind it, and each start must answer again on the
/// same port.
#[tokio::test(flavor = "current_thread")]
async fn serving_stops_and_starts_again_without_leftovers() {
    let dir = tmpdir("restart");
    let port = free_port();
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
    tokio::spawn(async move { while rx.recv().await.is_some() {} });
    let server = GlideSendServer::new(
        ServerConfig {
            bind_addr: SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), port),
            destination_dir: dir,
            documents: None,
            self_info: reg("srv", port, ProtocolType::Http, "srvfp"),
            pin: None,
            auto_accept: true,
            tuning: TransferTuningConfig::default(),
            tls_identity: None,
            session_idle_timeout: Duration::from_secs(60),
        },
        tx,
    );
    let info = format!("http://127.0.0.1:{port}/api/localsend/v2/info");
    let metrics = tokio::runtime::Handle::current().metrics();
    tokio::time::sleep(Duration::from_millis(50)).await;
    let baseline = metrics.num_alive_tasks();
    for round in 0..5 {
        let s = server.clone();
        let serving = tokio::spawn(async move {
            let _ = s.serve().await;
        });
        tokio::time::sleep(Duration::from_millis(150)).await;
        let answer = http().get(&info).timeout(Duration::from_secs(2)).send().await;
        assert!(answer.is_ok_and(|r| r.status().is_success()), "round {round}: serving");

        serving.abort();
        let _ = serving.await;
        tokio::time::sleep(Duration::from_millis(600)).await;
        let refused = http().get(&info).timeout(Duration::from_secs(2)).send().await;
        assert!(refused.is_err(), "round {round}: the port is closed once stopped");
        assert_eq!(metrics.num_alive_tasks(), baseline, "round {round}: nothing left running");
    }
}

/// A host that answers a scan with another device's fingerprint is not listed: the certificate
/// it holds is not that device's, so it cannot take the device's place (or address).
#[tokio::test]
async fn a_scan_does_not_take_a_borrowed_fingerprint() {
    let port = free_port();
    let phone = generate_tls_identity("phone").unwrap();
    let (tx, _events) = tokio::sync::mpsc::unbounded_channel();
    let impostor = GlideSendServer::new(
        ServerConfig {
            bind_addr: SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), port),
            destination_dir: tmpdir("borrowed"),
            documents: None,
            self_info: reg("phone", port, ProtocolType::Https, &phone.fingerprint),
            pin: None,
            auto_accept: false,
            tuning: TransferTuningConfig::default(),
            tls_identity: Some(generate_tls_identity("impostor").unwrap()),
            session_idle_timeout: Duration::from_secs(60),
        },
        tx,
    );
    let s = impostor.clone();
    tokio::spawn(async move {
        let _ = s.serve().await;
    });
    tokio::time::sleep(Duration::from_millis(250)).await;

    let mac = generate_tls_identity("mac").unwrap();
    let client = GlideSendClient::new(TransferTuningConfig::default(), Some(mac)).unwrap();
    assert!(client.probe(IpAddr::V4(Ipv4Addr::LOCALHOST), port, Duration::from_secs(2)).await.is_none());
}

/// One device cannot pile up prompts: while its request waits for the user, a second one from
/// the same address is turned away (409), and the address is free again once the first is
/// answered. A message too long for a request is refused (413).
#[tokio::test]
async fn one_address_has_one_request_waiting_and_messages_are_capped() {
    use glidesend_core::server::MAX_PREVIEW_BYTES;

    let port = free_port();
    let (events_tx, mut events) = tokio::sync::mpsc::unbounded_channel();
    let server = GlideSendServer::new(
        ServerConfig {
            bind_addr: SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), port),
            destination_dir: tmpdir("one-prompt"),
            documents: None,
            self_info: reg("srv", port, ProtocolType::Http, "srvfp"),
            pin: None,
            auto_accept: false,
            tuning: TransferTuningConfig::default(),
            tls_identity: None,
            session_idle_timeout: Duration::from_secs(60),
        },
        events_tx,
    );
    let serving = server.clone();
    tokio::spawn(async move {
        let _ = serving.serve().await;
    });
    tokio::time::sleep(Duration::from_millis(250)).await;

    let first = tokio::spawn(prepare(port, 10, None));
    let answer = loop {
        match events.recv().await.unwrap() {
            ServerEvent::IncomingTransferRequest { decision_tx, .. } => break decision_tx,
            _ => continue,
        }
    };
    assert_eq!(prepare(port, 10, None).await.status(), 409, "a second prompt while one waits");
    let _ = answer.send(glidesend_core::IncomingSessionDecision::Reject);
    assert_eq!(first.await.unwrap().status(), 403);

    // Answered: the address may ask again.
    let again = tokio::spawn(prepare(port, 10, None));
    let answer = loop {
        match events.recv().await.unwrap() {
            ServerEvent::IncomingTransferRequest { decision_tx, .. } => break decision_tx,
            _ => continue,
        }
    };
    let _ = answer.send(glidesend_core::IncomingSessionDecision::Reject);
    assert_eq!(again.await.unwrap().status(), 403);

    let mut files = HashMap::new();
    files.insert(
        "m".to_string(),
        FileDto {
            id: "m".into(),
            file_name: "message.txt".into(),
            size: (MAX_PREVIEW_BYTES + 1) as u64,
            file_type: "text/plain".into(),
            sha256: None,
            preview: Some("x".repeat(MAX_PREVIEW_BYTES + 1)),
            modified: None,
            metadata: None,
        },
    );
    let long = http()
        .post(format!("http://127.0.0.1:{port}/api/localsend/v2/prepare-upload"))
        .json(&PrepareUploadRequestDto { info: reg("sender", 1, ProtocolType::Http, "x"), files })
        .send()
        .await
        .unwrap();
    assert_eq!(long.status(), 413);
}

/// A device whose connection died while its request waited (its app was killed) asks again: the
/// old question goes and the new one is asked, instead of "busy" until the old one ran out. A
/// device that cannot prove who it is still waits its turn.
#[tokio::test]
async fn a_proven_device_asking_again_replaces_its_own_question() {
    let port = free_port();
    let (events_tx, mut events) = tokio::sync::mpsc::unbounded_channel();
    let tls = generate_tls_identity("receiver").unwrap();
    let target = peer(port, ProtocolType::Https, &tls.fingerprint);
    let server = GlideSendServer::new(
        ServerConfig {
            bind_addr: SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), port),
            destination_dir: tmpdir("ask-again"),
            documents: None,
            self_info: reg("srv", port, ProtocolType::Https, &tls.fingerprint),
            pin: None,
            auto_accept: false,
            tuning: TransferTuningConfig::default(),
            tls_identity: Some(tls),
            session_idle_timeout: Duration::from_secs(60),
        },
        events_tx,
    );
    let serving = server.clone();
    tokio::spawn(async move {
        let _ = serving.serve().await;
    });
    tokio::time::sleep(Duration::from_millis(250)).await;

    let file = tmpdir("ask-again-src").join("a.txt");
    std::fs::write(&file, b"hello").unwrap();
    let send = async |name: &'static str, id: &glidesend_core::TlsIdentity| {
        let client = GlideSendClient::new(TransferTuningConfig::default(), Some(id.clone())).unwrap();
        let info = reg(name, 1, ProtocolType::Https, &id.fingerprint);
        let queued = vec![QueuedFile::new(FileSource::from_path(file.clone()).await.unwrap())];
        client.send_files(&info, &target, queued, None, Arc::new(AtomicBool::new(false)), None).await
    };
    let (phone, other) = (generate_tls_identity("phone").unwrap(), generate_tls_identity("other").unwrap());
    let (asked_first, first_asked) = tokio::sync::oneshot::channel();
    let user = async {
        let mut asked = Vec::new();
        let mut asked_first = Some(asked_first);
        let mut answer = None;
        while asked.len() < 2 || answer.is_some() {
            match events.recv().await.unwrap() {
                ServerEvent::IncomingTransferRequest { session_id, decision_tx, .. } => {
                    asked.push(session_id);
                    answer = Some(decision_tx);
                    if let Some(tell) = asked_first.take() {
                        // Left unanswered.
                        std::mem::forget(answer.take());
                        let _ = tell.send(());
                    }
                }
                ServerEvent::SessionCancelled { session_id } => assert_eq!(session_id, asked[0]),
                _ => continue,
            }
            if asked.len() == 2 {
                if let Some(answer) = answer.take() {
                    let _ = answer.send(glidesend_core::IncomingSessionDecision::AcceptAll);
                }
            }
        }
    };
    let others = async {
        first_asked.await.unwrap();
        let busy = send("other", &other).await;
        assert!(matches!(busy, Err(GlideSendError::SessionBusy)), "{busy:?}");
        send("phone", &phone).await
    };
    let all = async { tokio::join!(send("phone", &phone), others, user) };
    let (first, again, ()) = tokio::time::timeout(Duration::from_secs(10), all).await.expect("still busy");
    assert!(first.is_err(), "the withdrawn request went through");
    again.expect("the second request");
}

/// The answer to a file's last bytes can be lost on the way; its sender then sends the file
/// again. That upload is answered OK, not refused as if the transfer had been declined, and the
/// file is not saved twice. A wrong token is still refused.
#[tokio::test]
async fn a_file_sent_again_after_a_lost_answer_is_taken_as_done() {
    let dest = tmpdir("sent-again");
    let (_srv, port, _) = start(dest.clone(), None, ProtocolType::Http).await;
    let session: serde_json::Value = prepare(port, 10, None).await.json().await.unwrap();
    let url = |token: &str| {
        format!(
            "http://127.0.0.1:{port}/api/localsend/v2/upload?sessionId={}&fileId=f1&token={token}",
            session["sessionId"].as_str().unwrap()
        )
    };
    let token = session["files"]["f1"].as_str().unwrap();
    let first = http().post(url(token)).body(vec![7u8; 10]).send().await.unwrap();
    assert_eq!(first.status(), 200);
    let again = http().post(url(token)).body(vec![7u8; 10]).send().await.unwrap();
    assert_eq!(again.status(), 200, "the same file again, after its session ended");
    let wrong = http().post(url(&"0".repeat(token.len()))).body(vec![7u8; 10]).send().await.unwrap();
    assert_eq!(wrong.status(), 403);
    let saved: Vec<_> = std::fs::read_dir(&dest).unwrap().flatten().collect();
    assert_eq!(saved.len(), 1, "{saved:?}");
}
