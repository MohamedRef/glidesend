//! Tests for the v0.4 changes: pipelined I/O, weighted parallel uploads, PIN lockout,
//! free-space check and connection limits.

use std::collections::HashMap;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::path::PathBuf;
use std::sync::atomic::AtomicBool;
use std::sync::Arc;
use std::time::Duration;

use glidesend_core::model::PROTOCOL_VERSION;
use glidesend_core::{
    generate_tls_identity, DeviceType, FileDto, FileSource, PeerDevice, PrepareUploadRequestDto,
    ProtocolType, QueuedFile, RegisterDto, ServerConfig, GlideSendClient, GlideSendError, GlideSendServer,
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
    let client = GlideSendClient::new(tuning, None).unwrap();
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
    let client = GlideSendClient::new(TransferTuningConfig::default(), None).unwrap();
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
    assert!(matches!(res, Err(GlideSendError::InsufficientStorage)), "got {res:?}");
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

/// `probe` finds both HTTPS and plain-HTTP devices and reports their fingerprint.
#[tokio::test]
async fn probe_finds_https_and_http_devices() {
    let (_a, https_port, https_fp) = start(tmpdir("probe_s"), None, ProtocolType::Https).await;
    let (_b, http_port, _) = start(tmpdir("probe_h"), None, ProtocolType::Http).await;
    let me = generate_tls_identity("me").unwrap();
    let client = GlideSendClient::new(TransferTuningConfig::default(), Some(me)).unwrap();
    let local = IpAddr::V4(Ipv4Addr::LOCALHOST);

    let s = client.probe(local, https_port, Duration::from_secs(2)).await.expect("https device");
    assert_eq!(s.protocol, ProtocolType::Https);
    assert_eq!(s.fingerprint, https_fp);
    assert_eq!(s.port, https_port);

    let h = client.probe(local, http_port, Duration::from_secs(2)).await.expect("http device");
    assert_eq!(h.protocol, ProtocolType::Http);

    assert!(client.probe(local, free_port(), Duration::from_millis(500)).await.is_none());
}
