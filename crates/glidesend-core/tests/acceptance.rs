//! Acceptance tests for the GlideSend fix plan.
//! Every test here FAILS on the original code and must PASS after the fixes.
//! Place at: crates/glidesend-core/tests/acceptance.rs
//! Run with: cargo test -p glidesend-core --test acceptance -- --test-threads=1

use std::collections::HashMap;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::sync::Arc;
use std::time::Duration;

use glidesend_core::model::PROTOCOL_VERSION;
use glidesend_core::{
    generate_tls_identity, load_or_create_tls_identity, DeviceType, FileDto, FileSource, GlideSendClient,
    GlideSendServer, PeerDevice, PrepareUploadRequestDto, ProtocolType, QueuedFile, RegisterDto,
    ServerConfig, TransferTuningConfig,
};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

// ---------------------------------------------------------------- helpers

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

struct TestServer {
    server: GlideSendServer,
    port: u16,
    fingerprint: String,
}

async fn start_server(
    dir: PathBuf,
    pin: Option<&str>,
    protocol: ProtocolType,
    idle_timeout: Duration,
) -> TestServer {
    let port = free_port();
    let tls =
        if protocol == ProtocolType::Https { Some(generate_tls_identity("srv").unwrap()) } else { None };
    let fingerprint = tls.as_ref().map(|t| t.fingerprint.clone()).unwrap_or_else(|| "srvfp".into());
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
    tokio::spawn(async move { while rx.recv().await.is_some() {} });
    let server = GlideSendServer::new(
        ServerConfig {
            bind_addr: SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), port),
            destination_dir: dir,
            documents: None,
            self_info: reg("srv", port, protocol, &fingerprint),
            pin: pin.map(str::to_string),
            auto_accept: true,
            tuning: TransferTuningConfig::default(),
            tls_identity: tls,
            session_idle_timeout: idle_timeout,
        },
        tx,
    );
    let s = server.clone();
    tokio::spawn(async move {
        let _ = s.serve().await;
    });
    tokio::time::sleep(Duration::from_millis(250)).await;
    TestServer { server, port, fingerprint }
}

/// Plain test client (no client cert). Fine for HTTP-mode servers.
fn http() -> reqwest::Client {
    reqwest::Client::builder().no_proxy().danger_accept_invalid_certs(true).build().unwrap()
}

fn tmpdir(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("ss_acc_{name}_{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&d).unwrap();
    d
}

/// All files under `dir` (recursive), including hidden `.part` files.
fn all_files(dir: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    if let Ok(rd) = std::fs::read_dir(dir) {
        for e in rd.flatten() {
            let p = e.path();
            if p.is_dir() {
                out.extend(all_files(&p));
            } else {
                out.push(p);
            }
        }
    }
    out
}

async fn prepare(port: u16, file_id: &str, file_name: &str, size: u64) -> reqwest::Response {
    let mut files = HashMap::new();
    files.insert(
        file_id.to_string(),
        FileDto {
            id: file_id.into(),
            file_name: file_name.into(),
            size,
            file_type: "application/octet-stream".into(),
            sha256: None,
            preview: None,
            modified: None,
            metadata: None,
        },
    );
    http()
        .post(format!("http://127.0.0.1:{port}/api/localsend/v2/prepare-upload"))
        .json(&PrepareUploadRequestDto { info: reg("sender", 1, ProtocolType::Http, "x"), files })
        .send()
        .await
        .unwrap()
}

/// prepare-upload + upload of one file; returns the upload result.
async fn upload_one(
    port: u16,
    file_name: &str,
    declared_size: u64,
    body: Vec<u8>,
) -> Result<reqwest::Response, reqwest::Error> {
    let v: serde_json::Value = prepare(port, "f1", file_name, declared_size).await.json().await.unwrap();
    let sid = v["sessionId"].as_str().unwrap().to_string();
    let tok = v["files"]["f1"].as_str().unwrap().to_string();
    http()
        .post(format!(
            "http://127.0.0.1:{port}/api/localsend/v2/upload?sessionId={sid}&fileId=f1&token={tok}"
        ))
        .body(body)
        .send()
        .await
}

/// Every string in `html` that could be a web-share session id.
fn session_id_candidates(html: &str) -> Vec<String> {
    let mut out = Vec::new();
    for (i, _) in html.match_indices("sessionId=") {
        let rest = &html[i + "sessionId=".len()..];
        let tok: String = rest.chars().take_while(|c| c.is_ascii_alphanumeric() || *c == '-').collect();
        if !tok.is_empty() {
            out.push(tok);
        }
    }
    let b = html.as_bytes();
    for i in 0..b.len().saturating_sub(35) {
        if let Ok(s) = std::str::from_utf8(&b[i..i + 36]) {
            if uuid::Uuid::parse_str(s).is_ok() {
                out.push(s.to_string());
            }
        }
    }
    out
}

// ---------------------------------------------------------------- tests

/// FIX 4a: the Web Share PIN must protect every way of getting the file.
#[tokio::test]
async fn web_share_pin_cannot_be_bypassed() {
    let t = start_server(tmpdir("pin"), Some("4321"), ProtocolType::Http, Duration::from_secs(60)).await;
    let qf = QueuedFile::new(FileSource::from_text_message("SECRET"));
    let file_id = qf.id.clone();
    t.server.set_web_share_files(vec![qf]).await;
    let base = format!("http://127.0.0.1:{}", t.port);

    let r = http().post(format!("{base}/api/localsend/v2/prepare-download")).send().await.unwrap();
    assert_eq!(r.status(), 401, "prepare-download without PIN must be 401");

    let html = http().get(format!("{base}/")).send().await.unwrap().text().await.unwrap();
    for sid in session_id_candidates(&html) {
        let r = http()
            .get(format!("{base}/api/localsend/v2/download?sessionId={sid}&fileId={file_id}"))
            .send()
            .await
            .unwrap();
        let ok = r.status().is_success();
        let body = r.text().await.unwrap_or_default();
        assert!(!(ok && body == "SECRET"), "portal page leaked a usable session id: {sid}");
    }

    // Correct PIN still works.
    let v: serde_json::Value = http()
        .post(format!("{base}/api/localsend/v2/prepare-download?pin=4321"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let sid = v["sessionId"].as_str().expect("sessionId with correct PIN");
    let body = http()
        .get(format!("{base}/api/localsend/v2/download?sessionId={sid}&fileId={file_id}"))
        .send()
        .await
        .unwrap()
        .text()
        .await
        .unwrap();
    assert_eq!(body, "SECRET");
}

/// FIX 3a: a sender that disappears mid-upload must not block the receiver forever.
#[tokio::test]
async fn aborted_upload_session_expires() {
    let dir = tmpdir("stuck");
    let t = start_server(dir.clone(), None, ProtocolType::Http, Duration::from_secs(2)).await;
    let v: serde_json::Value = prepare(t.port, "f1", "video.mp4", 1_000_000).await.json().await.unwrap();
    let sid = v["sessionId"].as_str().unwrap().to_string();
    let tok = v["files"]["f1"].as_str().unwrap().to_string();

    // Wi-Fi drops: headers + 1000 bytes, then the socket closes.
    let mut sock = tokio::net::TcpStream::connect(("127.0.0.1", t.port)).await.unwrap();
    let req = format!(
        "POST /api/localsend/v2/upload?sessionId={sid}&fileId=f1&token={tok} HTTP/1.1\r\n\
         Host: x\r\nContent-Length: 1000000\r\n\r\n"
    );
    sock.write_all(req.as_bytes()).await.unwrap();
    sock.write_all(&[0u8; 1000]).await.unwrap();
    drop(sock);

    tokio::time::sleep(Duration::from_secs(5)).await;
    let second = prepare(t.port, "f2", "other.bin", 10).await;
    assert_eq!(second.status(), 200, "session should have expired after the idle timeout");
    assert!(
        all_files(&dir).iter().all(|p| !p.to_string_lossy().ends_with(".part")),
        "temp .part files must be cleaned up"
    );
}

/// FIX 3b: the receiver can cancel the active session itself.
#[tokio::test]
async fn receiver_can_cancel_active_session() {
    let t = start_server(tmpdir("rcancel"), None, ProtocolType::Http, Duration::from_secs(60)).await;
    assert_eq!(prepare(t.port, "f1", "a.bin", 100).await.status(), 200);
    assert_eq!(prepare(t.port, "f2", "b.bin", 100).await.status(), 409);
    t.server.cancel_active_session().await;
    assert_eq!(prepare(t.port, "f3", "c.bin", 100).await.status(), 200);
}

/// FIX 5a: fewer bytes than declared must not be saved as a finished file.
#[tokio::test]
async fn truncated_upload_is_rejected() {
    let dir = tmpdir("short");
    let t = start_server(dir.clone(), None, ProtocolType::Http, Duration::from_secs(60)).await;
    let r = upload_one(t.port, "video.mp4", 1000, vec![7u8; 10]).await.unwrap();
    assert!(!r.status().is_success(), "got {}", r.status());
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert!(all_files(&dir).is_empty(), "nothing may be saved: {:?}", all_files(&dir));
}

/// FIX 5b: more bytes than declared must be refused (disk-fill protection).
#[tokio::test]
async fn oversized_upload_is_rejected() {
    let dir = tmpdir("long");
    let t = start_server(dir.clone(), None, ProtocolType::Http, Duration::from_secs(60)).await;
    let res = upload_one(t.port, "small.txt", 10, vec![7u8; 1_000_000]).await;
    if let Ok(r) = res {
        assert!(!r.status().is_success(), "got {}", r.status());
    }
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert!(all_files(&dir).is_empty(), "nothing may be saved: {:?}", all_files(&dir));
}

/// FIX 6: readers opened from one AndroidFd must not share a file offset.
#[cfg(unix)]
#[tokio::test]
async fn android_fd_readers_are_independent() {
    let path = std::env::temp_dir().join(format!("ss_fd_{}", uuid::Uuid::new_v4()));
    let data: Vec<u8> = (0..4096u32).map(|i| (i % 251) as u8).collect();
    std::fs::write(&path, &data).unwrap();
    let fd = std::os::fd::OwnedFd::from(std::fs::File::open(&path).unwrap());
    let src = FileSource::AndroidFd {
        fd: Arc::new(fd),
        display_name: "a.bin".into(),
        size: data.len() as u64,
        mime_type: "application/octet-stream".into(),
    };

    let mut a = src.open_reader().await.unwrap();
    let mut first = vec![0u8; 100];
    a.read_exact(&mut first).await.unwrap();
    let mut b = src.open_reader().await.unwrap();
    let mut tmp = vec![0u8; 300];
    b.read_exact(&mut tmp).await.unwrap();
    let mut next = vec![0u8; 100];
    a.read_exact(&mut next).await.unwrap();

    assert_eq!(first, data[0..100]);
    assert_eq!(tmp, data[0..300]);
    assert_eq!(next, data[100..200], "reader A was moved by reader B");
}

/// FIX 2b: the client must verify the peer certificate fingerprint (case-insensitive).
#[tokio::test]
async fn client_pins_peer_certificate_fingerprint() {
    let dir = tmpdir("pinning");
    let t = start_server(dir.clone(), None, ProtocolType::Https, Duration::from_secs(60)).await;
    let me = generate_tls_identity("me").unwrap();
    let client = GlideSendClient::new(TransferTuningConfig::default(), Some(me.clone())).unwrap();
    let src_path = std::env::temp_dir().join(format!("ss_src_{}.bin", uuid::Uuid::new_v4()));
    let payload: Vec<u8> = (0..2_000_000u32).map(|i| (i % 253) as u8).collect();
    std::fs::write(&src_path, &payload).unwrap();
    let my_info = reg("me", 1, ProtocolType::Https, &me.fingerprint);

    let peer = |fp: String| PeerDevice {
        alias: "srv".into(),
        version: PROTOCOL_VERSION.into(),
        device_model: None,
        device_type: None,
        fingerprint: fp,
        ip: IpAddr::V4(Ipv4Addr::LOCALHOST),
        port: t.port,
        protocol: ProtocolType::Https,
        download: false,
    };

    let wrong = client
        .send_files(
            &my_info,
            &peer("00".repeat(32)),
            vec![QueuedFile::new(FileSource::from_path(src_path.clone()).await.unwrap())],
            None,
            Arc::new(AtomicBool::new(false)),
            None,
        )
        .await;
    assert!(wrong.is_err(), "sending to a peer with the wrong fingerprint must fail");
    assert!(all_files(&dir).is_empty(), "nothing may reach an unverified peer");

    let qf = QueuedFile::new(FileSource::from_path(src_path.clone()).await.unwrap());
    let name = qf.source.display_name().to_string();
    client
        .send_files(
            &my_info,
            &peer(t.fingerprint.to_ascii_lowercase()),
            vec![qf],
            None,
            Arc::new(AtomicBool::new(false)),
            None,
        )
        .await
        .expect("correct fingerprint (any case) must work");
    assert_eq!(std::fs::read(dir.join(name)).unwrap(), payload);
}

/// FIX 2c: HTTPS server speaks HTTP/1.1 only, like upstream LocalSend.
#[tokio::test]
async fn https_server_negotiates_http1_only() {
    let t = start_server(tmpdir("alpn"), None, ProtocolType::Https, Duration::from_secs(60)).await;
    let r = http().get(format!("https://127.0.0.1:{}/api/localsend/v2/info", t.port)).send().await.unwrap();
    assert_eq!(r.version(), reqwest::Version::HTTP_11);
}

/// FIX 7a: the TLS identity is persisted, so the fingerprint is stable across launches.
#[tokio::test]
async fn tls_identity_is_persisted() {
    let dir = tmpdir("identity");
    let a = load_or_create_tls_identity(&dir).unwrap();
    let b = load_or_create_tls_identity(&dir).unwrap();
    assert_eq!(a.fingerprint, b.fingerprint);
    assert_eq!(a.cert_der, b.cert_der);
    assert_eq!(a.fingerprint.len(), 64);
    assert!(a.fingerprint.chars().all(|c| c.is_ascii_digit() || ('A'..='F').contains(&c)));
}

/// FIX 7b: folder structure from upstream ("root/sub/file") is kept, safely.
#[tokio::test]
async fn folder_paths_are_kept_inside_destination() {
    let base = tmpdir("folders");
    let dest = base.join("dest");
    let t = start_server(dest.clone(), None, ProtocolType::Http, Duration::from_secs(60)).await;

    let r = upload_one(t.port, "album/trip/a.jpg", 3, b"abc".to_vec()).await.unwrap();
    assert!(r.status().is_success());
    assert_eq!(std::fs::read(dest.join("album/trip/a.jpg")).unwrap(), b"abc");

    let r = upload_one(t.port, "../../escape.txt", 3, b"xyz".to_vec()).await.unwrap();
    assert!(r.status().is_success());
    for f in all_files(&base) {
        assert!(f.starts_with(&dest), "file written outside destination: {f:?}");
    }
}
