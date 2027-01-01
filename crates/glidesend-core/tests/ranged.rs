//! Large files sent as byte ranges over parallel connections (`glidesendRanges`): the parts
//! reassemble into the exact file, progress adds up per file, and the receiver refuses ranges
//! that overlap, run past the end or do not match their body.

use std::collections::HashMap;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;

use futures_util::StreamExt;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

use glidesend_core::model::PROTOCOL_VERSION;
use glidesend_core::{
    generate_tls_identity, split_into_parts, DeviceType, FileDto, FileSource, GlideSendClient,
    GlideSendServer, PeerDevice, PrepareUploadRequestDto, ProtocolType, QueuedFile, RegisterDto,
    ServerConfig, TransferTuningConfig, UploadProgressEvent,
};

const MIB: usize = 1024 * 1024;

fn device(alias: &str, port: u16, protocol: ProtocolType, fingerprint: &str) -> RegisterDto {
    RegisterDto {
        alias: alias.into(),
        version: PROTOCOL_VERSION.into(),
        device_model: None,
        device_type: Some(DeviceType::Desktop),
        fingerprint: fingerprint.into(),
        port,
        protocol,
        download: false,
    }
}

fn scratch_dir(label: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("ss_ranged_{label}_{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// Bytes that differ at every position of a part, so a part written at the wrong offset shows.
fn pattern(len: usize, seed: u32) -> Vec<u8> {
    (0..len).map(|j| ((j as u32).wrapping_mul(2_654_435_761).wrapping_add(seed) >> 13) as u8).collect()
}

struct Receiver {
    _server: GlideSendServer,
    port: u16,
    fingerprint: String,
    /// `from_bytes` of every `FileResumed` the receiver reported.
    resumed: Arc<std::sync::Mutex<Vec<u64>>>,
    /// How the receiver reported its sessions starting and ending, in order.
    sessions: Arc<std::sync::Mutex<Vec<Seen>>>,
}

#[derive(Debug, Clone, PartialEq)]
enum Seen {
    /// The receiver asked its user about a request (the test accepts it).
    Asked {
        continues: Option<String>,
    },
    Started {
        id: String,
        continues: Option<String>,
    },
    Stopped(String),
    Cancelled(String),
}

async fn receiver(dir: &Path, protocol: ProtocolType) -> Receiver {
    receiver_that(dir, protocol, true).await
}

/// A receiver that accepts every request on its own (`quick_save`), or asks about each one,
/// which the test then accepts (and notes as `Seen::Asked`).
async fn receiver_that(dir: &Path, protocol: ProtocolType, quick_save: bool) -> Receiver {
    receiver_waiting(dir, protocol, quick_save, Duration::from_secs(60)).await
}

/// The same, ending a transfer that nothing comes for in `idle`.
async fn receiver_waiting(dir: &Path, protocol: ProtocolType, quick_save: bool, idle: Duration) -> Receiver {
    let port = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
    let tls = (protocol == ProtocolType::Https).then(|| generate_tls_identity("receiver").unwrap());
    let fingerprint = tls.as_ref().map(|t| t.fingerprint.clone()).unwrap_or_else(|| "plain".into());
    let (events, mut drain) = tokio::sync::mpsc::unbounded_channel();
    let resumed = Arc::new(std::sync::Mutex::new(Vec::new()));
    let sessions = Arc::new(std::sync::Mutex::new(Vec::new()));
    let (seen, log) = (resumed.clone(), sessions.clone());
    tokio::spawn(async move {
        use glidesend_core::ServerEvent as E;
        while let Some(event) = drain.recv().await {
            let entry = match event {
                E::FileResumed { from_bytes, .. } => {
                    seen.lock().unwrap().push(from_bytes);
                    continue;
                }
                E::IncomingTransferRequest { decision_tx, continues, .. } => {
                    let _ = decision_tx.send(glidesend_core::IncomingSessionDecision::AcceptAll);
                    Seen::Asked { continues }
                }
                E::SessionStarted { session_id, continues, .. } => {
                    Seen::Started { id: session_id, continues }
                }
                E::SessionStopped { session_id } => Seen::Stopped(session_id),
                E::SessionCancelled { session_id } => Seen::Cancelled(session_id),
                _ => continue,
            };
            log.lock().unwrap().push(entry);
        }
    });
    let server = GlideSendServer::new(
        ServerConfig {
            bind_addr: SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), port),
            destination_dir: dir.to_path_buf(),
            documents: None,
            self_info: device("receiver", port, protocol, &fingerprint),
            pin: None,
            auto_accept: quick_save,
            tuning: TransferTuningConfig::default(),
            tls_identity: tls,
            session_idle_timeout: idle,
        },
        events,
    );
    let serving = server.clone();
    tokio::spawn(async move {
        let _ = serving.serve().await;
    });
    tokio::time::sleep(Duration::from_millis(250)).await;
    Receiver { _server: server, port, fingerprint, resumed, sessions }
}

fn leftover_parts(dir: &Path) -> Vec<String> {
    std::fs::read_dir(dir)
        .unwrap()
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|n| n.ends_with(".part"))
        .collect()
}

#[test]
fn parts_cover_the_file_exactly() {
    for size in [16 * MIB as u64, 16 * MIB as u64 + 1, 100 * MIB as u64 + 7, 3 * 1024 * MIB as u64 + 5] {
        for connections in [1, 2, 6] {
            let parts = split_into_parts(size, connections);
            let mut next = 0;
            for &(offset, length) in &parts {
                assert_eq!(offset, next, "gap or overlap at {offset} (size {size})");
                assert!(length > 0);
                assert!(length <= 32 * MIB as u64 + 1, "part of {length} bytes is too big");
                next = offset + length;
            }
            assert_eq!(next, size);
        }
    }
    // Enough parts that a connection finishing early always has another one to take.
    assert!(split_into_parts(256 * MIB as u64, 6).len() >= 6);
}

/// Over HTTPS: two large files go as parts, small files go whole, all at once. Every byte lands
/// where it belongs, no temp file is left, and progress per file adds up to its size and is
/// reported finished exactly once.
#[tokio::test]
async fn large_files_arrive_intact_when_sent_in_parts() {
    let dest = scratch_dir("dest");
    let src = scratch_dir("src");
    let rx = receiver(&dest, ProtocolType::Https).await;

    let mut sizes = vec![(40 * MIB + 12_345, 1), (17 * MIB + 1, 2)];
    sizes.extend((0..20).map(|i| (5_000 + i * 997, 10 + i as u32)));
    let mut queued = Vec::new();
    let mut expected = Vec::new();
    for (size, seed) in sizes {
        let name = format!("file_{seed:02}.bin");
        let data = pattern(size, seed);
        std::fs::write(src.join(&name), &data).unwrap();
        queued.push(QueuedFile::new(FileSource::from_path(src.join(&name)).await.unwrap()));
        expected.push((name, data));
    }

    let me = generate_tls_identity("sender").unwrap();
    let client = GlideSendClient::new(TransferTuningConfig::default(), Some(me.clone())).unwrap();
    let (progress_tx, mut progress_rx) = tokio::sync::mpsc::unbounded_channel();
    let target = PeerDevice {
        alias: "receiver".into(),
        version: PROTOCOL_VERSION.into(),
        device_model: None,
        device_type: None,
        fingerprint: rx.fingerprint.clone(),
        ip: IpAddr::V4(Ipv4Addr::LOCALHOST),
        port: rx.port,
        protocol: ProtocolType::Https,
        download: false,
    };
    client
        .send_files(
            &device("sender", 1, ProtocolType::Https, &me.fingerprint),
            &target,
            queued,
            None,
            Arc::new(AtomicBool::new(false)),
            Some(progress_tx),
        )
        .await
        .unwrap();

    for (name, data) in &expected {
        let got = std::fs::read(dest.join(name)).unwrap();
        assert!(got == *data, "{name} differs from what was sent");
    }
    assert!(leftover_parts(&dest).is_empty(), "temp files left: {:?}", leftover_parts(&dest));

    let mut started: HashMap<String, u64> = HashMap::new();
    let mut highest: HashMap<String, u64> = HashMap::new();
    let mut finished: HashMap<String, u32> = HashMap::new();
    while let Ok(event) = progress_rx.try_recv() {
        match event {
            UploadProgressEvent::FileStarted { file_id, total_bytes, .. } => {
                assert!(started.insert(file_id, total_bytes).is_none(), "a file was started twice");
            }
            UploadProgressEvent::FileProgress { file_id, sent_bytes, total_bytes } => {
                assert!(sent_bytes <= total_bytes);
                let top = highest.entry(file_id).or_default();
                *top = (*top).max(sent_bytes);
            }
            UploadProgressEvent::FileFinished { file_id } => *finished.entry(file_id).or_default() += 1,
            _ => {}
        }
    }
    assert_eq!(started.len(), expected.len());
    for (file_id, size) in &started {
        assert_eq!(finished.get(file_id), Some(&1), "file {file_id} not finished exactly once");
        assert_eq!(highest.get(file_id), Some(size), "progress of {file_id} does not reach its size");
    }
}

/// A plain TCP relay in front of a receiver. The first connection that carries a part upload is
/// cut once `cut_after` bytes of it have gone through, the way a Wi-Fi drop or a phone pausing
/// the app ends it. Returns the relay's port and how many connections it cut.
async fn relay_that_cuts_one_part(receiver_port: u16, cut_after: usize) -> (u16, Arc<AtomicUsize>) {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let cuts = Arc::new(AtomicUsize::new(0));
    let counter = cuts.clone();
    tokio::spawn(async move {
        while let Ok((inbound, _)) = listener.accept().await {
            let counter = counter.clone();
            tokio::spawn(async move {
                let Ok(outbound) = tokio::net::TcpStream::connect(("127.0.0.1", receiver_port)).await else {
                    return;
                };
                let (mut from_sender, mut to_sender) = inbound.into_split();
                let (mut from_receiver, mut to_receiver) = outbound.into_split();
                let answers = tokio::spawn(async move {
                    let _ = tokio::io::copy(&mut from_receiver, &mut to_sender).await;
                });
                let mut buf = vec![0u8; 64 * 1024];
                // The end of the previous read, so a marker split across two reads is found.
                let mut tail: Vec<u8> = Vec::new();
                let mut part_bytes: Option<usize> = None;
                loop {
                    let n = match from_sender.read(&mut buf).await {
                        Ok(0) | Err(_) => break,
                        Ok(n) => n,
                    };
                    if part_bytes.is_none() && counter.load(Ordering::SeqCst) == 0 {
                        tail.extend_from_slice(&buf[..n]);
                        if tail.windows(8).any(|w| w == b"&offset=") {
                            part_bytes = Some(0);
                        }
                        tail.drain(..tail.len().saturating_sub(8));
                    }
                    if let Some(seen) = part_bytes.as_mut() {
                        *seen += n;
                        if *seen >= cut_after
                            && counter.compare_exchange(0, 1, Ordering::SeqCst, Ordering::SeqCst).is_ok()
                        {
                            // Dropping both halves closes the connection on both sides.
                            answers.abort();
                            return;
                        }
                    }
                    if to_receiver.write_all(&buf[..n]).await.is_err() {
                        break;
                    }
                }
                let _ = to_receiver.shutdown().await;
            });
        }
    });
    (port, cuts)
}

/// A part whose connection drops halfway is sent again: the transfer still completes, the
/// file is intact, and progress reaches the file's size without counting the lost bytes twice.
#[tokio::test]
async fn a_part_cut_off_midway_is_sent_again() {
    let dest = scratch_dir("cut_dest");
    let src = scratch_dir("cut_src");
    let rx = receiver(&dest, ProtocolType::Http).await;
    let (relay_port, cuts) = relay_that_cuts_one_part(rx.port, 3 * MIB).await;

    let size = 40 * MIB + 333;
    let data = pattern(size, 5);
    std::fs::write(src.join("cut.bin"), &data).unwrap();
    let queued = vec![QueuedFile::new(FileSource::from_path(src.join("cut.bin")).await.unwrap())];

    let client = GlideSendClient::with_http(TransferTuningConfig::default(), None).unwrap();
    let (progress_tx, mut progress_rx) = tokio::sync::mpsc::unbounded_channel();
    let target = PeerDevice {
        alias: "receiver".into(),
        version: PROTOCOL_VERSION.into(),
        device_model: None,
        device_type: None,
        fingerprint: rx.fingerprint.clone(),
        ip: IpAddr::V4(Ipv4Addr::LOCALHOST),
        port: relay_port,
        protocol: ProtocolType::Http,
        download: false,
    };
    let sent = tokio::time::timeout(
        Duration::from_secs(60),
        client.send_files(
            &device("sender", 1, ProtocolType::Http, "sender"),
            &target,
            queued,
            None,
            Arc::new(AtomicBool::new(false)),
            Some(progress_tx),
        ),
    )
    .await
    .expect("the transfer hung after the cut");
    sent.expect("the transfer failed after one part's connection was cut");

    assert_eq!(cuts.load(Ordering::SeqCst), 1, "the relay never cut a part");
    assert!(std::fs::read(dest.join("cut.bin")).unwrap() == data, "the received file differs");
    assert!(leftover_parts(&dest).is_empty(), "temp files left: {:?}", leftover_parts(&dest));

    let mut highest = 0;
    let mut reports_of_full_size = 0;
    let mut finished = 0;
    while let Ok(event) = progress_rx.try_recv() {
        match event {
            UploadProgressEvent::FileProgress { sent_bytes, total_bytes, .. } => {
                assert!(sent_bytes <= total_bytes);
                highest = highest.max(sent_bytes);
                reports_of_full_size += usize::from(sent_bytes == total_bytes);
            }
            UploadProgressEvent::FileFinished { .. } => finished += 1,
            _ => {}
        }
    }
    assert_eq!(finished, 1);
    assert_eq!(highest, size as u64);
    // Reports are capped at the size. Had the cut attempt's bytes stayed counted, the count
    // would pass the size before the last bytes went out and several reports would show it.
    assert_eq!(reports_of_full_size, 1, "progress counted the cut part's bytes twice");
}

/// A plain TCP relay that counts the connections carrying an upload request. Each new
/// connection waits 300 ms before its first bytes go through, so every connection the sender
/// opens at once is open at the same time, and a connection that finishes early cannot be
/// reused for a part that would otherwise have opened its own.
async fn relay_counting_upload_connections(receiver_port: u16) -> (u16, Arc<AtomicUsize>) {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let uploads = Arc::new(AtomicUsize::new(0));
    let counter = uploads.clone();
    tokio::spawn(async move {
        while let Ok((inbound, _)) = listener.accept().await {
            let counter = counter.clone();
            tokio::spawn(async move {
                let Ok(outbound) = tokio::net::TcpStream::connect(("127.0.0.1", receiver_port)).await else {
                    return;
                };
                let (mut from_sender, mut to_sender) = inbound.into_split();
                let (mut from_receiver, mut to_receiver) = outbound.into_split();
                tokio::spawn(async move {
                    let _ = tokio::io::copy(&mut from_receiver, &mut to_sender).await;
                });
                tokio::time::sleep(Duration::from_millis(300)).await;
                let marker: &[u8] = b"/v2/upload?";
                let mut buf = vec![0u8; 64 * 1024];
                let mut tail: Vec<u8> = Vec::new();
                let mut counted = false;
                loop {
                    let n = match from_sender.read(&mut buf).await {
                        Ok(0) | Err(_) => break,
                        Ok(n) => n,
                    };
                    if !counted {
                        tail.extend_from_slice(&buf[..n]);
                        if tail.windows(marker.len()).any(|w| w == marker) {
                            counted = true;
                            counter.fetch_add(1, Ordering::SeqCst);
                        }
                        tail.drain(..tail.len().saturating_sub(marker.len()));
                    }
                    if to_receiver.write_all(&buf[..n]).await.is_err() {
                        break;
                    }
                }
                let _ = to_receiver.shutdown().await;
            });
        }
    });
    (port, uploads)
}

/// A large file to a GlideSend receiver goes over as many connections as the setting asks:
/// 6 by default, more when asked, and never more than 12.
#[tokio::test]
async fn parts_use_as_many_connections_as_asked() {
    let dest = scratch_dir("conn_dest");
    let src = scratch_dir("conn_src");
    let rx = receiver(&dest, ProtocolType::Http).await;
    // 100 MiB makes 12 parts of the smallest size, enough to keep 12 connections busy.
    let size = 100 * MIB;
    let data = pattern(size, 9);
    std::fs::write(src.join("many.bin"), &data).unwrap();

    for (asked, expected) in [(None, 6), (Some(8), 8), (Some(20), 12)] {
        let (relay_port, upload_connections) = relay_counting_upload_connections(rx.port).await;
        let mut tuning = TransferTuningConfig::default();
        if let Some(n) = asked {
            tuning.parallel_files = n;
        }
        let client = GlideSendClient::with_http(tuning, None).unwrap();
        let target = PeerDevice {
            alias: "receiver".into(),
            version: PROTOCOL_VERSION.into(),
            device_model: None,
            device_type: None,
            fingerprint: rx.fingerprint.clone(),
            ip: IpAddr::V4(Ipv4Addr::LOCALHOST),
            port: relay_port,
            protocol: ProtocolType::Http,
            download: false,
        };
        let queued = vec![QueuedFile::new(FileSource::from_path(src.join("many.bin")).await.unwrap())];
        tokio::time::timeout(
            Duration::from_secs(60),
            client.send_files(
                &device("sender", 1, ProtocolType::Http, "sender"),
                &target,
                queued,
                None,
                Arc::new(AtomicBool::new(false)),
                None,
            ),
        )
        .await
        .expect("the transfer hung")
        .expect("the transfer failed");

        assert_eq!(upload_connections.load(Ordering::SeqCst), expected, "connections for {asked:?}");
        assert!(std::fs::read(dest.join("many.bin")).unwrap() == data, "the received file differs");
        std::fs::remove_file(dest.join("many.bin")).unwrap();
    }
}

/// Talks to the upload endpoint directly to check what the receiver accepts.
#[tokio::test]
async fn receiver_checks_every_range() {
    let dest = scratch_dir("rules");
    let rx = receiver(&dest, ProtocolType::Http).await;
    let http = reqwest::Client::builder().no_proxy().build().unwrap();
    let size = 20 * MIB;
    let data = pattern(size, 77);

    let mut files = HashMap::new();
    files.insert(
        "big".to_string(),
        FileDto {
            id: "big".into(),
            file_name: "ranged.bin".into(),
            size: size as u64,
            file_type: "application/octet-stream".into(),
            sha256: None,
            preview: None,
            modified: None,
            metadata: None,
        },
    );
    let prepared: serde_json::Value = http
        .post(format!("http://127.0.0.1:{}/api/localsend/v2/prepare-upload", rx.port))
        .json(&PrepareUploadRequestDto { info: device("sender", 1, ProtocolType::Http, "s"), files })
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(prepared["glidesendRanges"], serde_json::Value::Bool(true));
    let session = prepared["sessionId"].as_str().unwrap().to_string();
    let token = prepared["files"]["big"].as_str().unwrap().to_string();

    let upload_url = |range: Option<(usize, usize)>| {
        let mut url = format!(
            "http://127.0.0.1:{}/api/localsend/v2/upload?sessionId={session}&fileId=big&token={token}",
            rx.port
        );
        if let Some((offset, length)) = range {
            url.push_str(&format!("&offset={offset}&length={length}"));
        }
        url
    };
    // An upload the receiver should take: the whole body is written.
    let send = |range: Option<(usize, usize)>, body: Vec<u8>| {
        let request = http.post(upload_url(range)).body(body);
        async move { request.send().await.unwrap().status().as_u16() }
    };
    // An upload the receiver should refuse: it answers without reading the body and closes the
    // connection, so writing all of it would race with the close ("connection reset"). The body
    // is announced in full, but only its first 64 KiB are written before the answer.
    let refused = |range: Option<(usize, usize)>, announced: usize| {
        let first = vec![0u8; announced.min(64 * 1024)];
        let body = futures_util::stream::once(async move { Ok::<_, std::io::Error>(first) })
            .chain(futures_util::stream::pending());
        let request = http
            .post(upload_url(range))
            .header(reqwest::header::CONTENT_LENGTH, announced)
            .body(reqwest::Body::wrap_stream(body));
        async move {
            let answer = tokio::time::timeout(Duration::from_secs(10), request.send()).await;
            answer.expect("the receiver waited for a body it should refuse").unwrap().status().as_u16()
        }
    };
    let slice = |from: usize, to: usize| data[from..to].to_vec();

    // The second half arrives first, then everything that must be refused.
    assert_eq!(send(Some((10 * MIB, 10 * MIB)), slice(10 * MIB, size)).await, 200);
    assert_eq!(refused(Some((5 * MIB, 6 * MIB)), 6 * MIB).await, 409, "overlap");
    // Sent again after its answer was lost: it is all here, which the sender is told at once.
    assert_eq!(refused(Some((10 * MIB, 10 * MIB)), 10 * MIB).await, 200, "sent twice");
    assert_eq!(refused(Some((12 * MIB, MIB)), MIB).await, 200, "a piece of a range that is here");
    // The same for a sender that writes its whole piece before it looks for the answer: closing
    // on the unread bytes would reset the connection, and the answer would be lost with it.
    for (range, status) in [((12 * MIB, 2 * MIB), "200"), ((9 * MIB, 2 * MIB), "409")] {
        let url = upload_url(Some(range));
        let path = &url[url.find("/api").unwrap()..];
        let mut tcp = tokio::net::TcpStream::connect(("127.0.0.1", rx.port)).await.unwrap();
        let head = format!("POST {path} HTTP/1.1\r\nhost: receiver\r\ncontent-length: {}\r\n\r\n", range.1);
        tcp.write_all(head.as_bytes()).await.unwrap();
        for piece in vec![0u8; range.1].chunks(64 * 1024) {
            tcp.write_all(piece).await.expect("the receiver hung up on the piece");
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        let mut answer = [0u8; 12];
        tcp.read_exact(&mut answer).await.expect("the answer was lost");
        assert_eq!(std::str::from_utf8(&answer).unwrap(), format!("HTTP/1.1 {status}"));
    }
    assert_eq!(refused(Some((15 * MIB, 6 * MIB)), 6 * MIB).await, 400, "past the end");
    assert_eq!(send(Some((0, 0)), Vec::new()).await, 400, "empty range");
    assert_eq!(refused(Some((0, 4 * MIB)), 3 * MIB).await, 400, "body shorter than range");
    assert_eq!(send(Some((u64::MAX as usize - 1, 4)), vec![0; 4]).await, 400, "offset overflow");
    assert_eq!(refused(None, size).await, 409, "whole file while parts are arriving");
    assert!(!dest.join("ranged.bin").exists(), "file finalized before all ranges arrived");

    // The refused ranges left nothing behind: the first half completes the file.
    assert_eq!(send(Some((0, 10 * MIB)), slice(0, 10 * MIB)).await, 200);
    assert!(std::fs::read(dest.join("ranged.bin")).unwrap() == data, "reassembled file differs");
    assert!(leftover_parts(&dest).is_empty());
    // Sent again once the file is complete (its answer was lost): taken as done, and nothing
    // is written.
    assert_eq!(send(Some((0, MIB)), vec![9u8; MIB]).await, 200);
    assert!(std::fs::read(dest.join("ranged.bin")).unwrap() == data, "a repeat changed the file");
}

/// A relay that stands for the network between a sender and a receiver. It counts the bytes
/// the sender pushes through it. With `pull_plug_after`, once that many have gone through it
/// closes every connection and lets no new one in, the way a Wi-Fi Direct link that ends does.
struct Link {
    port: u16,
    sent: Arc<AtomicUsize>,
}

async fn link_to(receiver_port: u16, pull_plug_after: Option<usize>) -> Link {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let sent = Arc::new(AtomicUsize::new(0));
    let (plug, plug_pulled) = tokio::sync::watch::channel(false);
    let plug = Arc::new(plug);
    let counter = sent.clone();
    tokio::spawn(async move {
        let mut pulled = plug_pulled.clone();
        loop {
            let inbound = tokio::select! {
                accepted = listener.accept() => match accepted {
                    Ok((inbound, _)) => inbound,
                    Err(_) => return,
                },
                // The listener goes with this task: new connections are refused.
                _ = pulled.wait_for(|p| *p) => return,
            };
            let (counter, plug, mut pulled) = (counter.clone(), plug.clone(), plug_pulled.clone());
            tokio::spawn(async move {
                let Ok(outbound) = tokio::net::TcpStream::connect(("127.0.0.1", receiver_port)).await else {
                    return;
                };
                let (mut from_sender, mut to_sender) = inbound.into_split();
                let (mut from_receiver, mut to_receiver) = outbound.into_split();
                let answers = tokio::spawn(async move {
                    let _ = tokio::io::copy(&mut from_receiver, &mut to_sender).await;
                });
                let mut buf = vec![0u8; 64 * 1024];
                loop {
                    let n = tokio::select! {
                        read = from_sender.read(&mut buf) => match read {
                            Ok(0) | Err(_) => break,
                            Ok(n) => n,
                        },
                        _ = pulled.wait_for(|p| *p) => {
                            // Dropping both halves closes the connection on both sides.
                            answers.abort();
                            return;
                        }
                    };
                    let total = counter.fetch_add(n, Ordering::SeqCst) + n;
                    if to_receiver.write_all(&buf[..n]).await.is_err() {
                        break;
                    }
                    if pull_plug_after.is_some_and(|limit| total >= limit) {
                        plug.send_replace(true);
                    }
                }
                let _ = to_receiver.shutdown().await;
            });
        }
    });
    Link { port, sent }
}

fn over_https(rx: &Receiver, port: u16) -> PeerDevice {
    PeerDevice {
        alias: "receiver".into(),
        version: PROTOCOL_VERSION.into(),
        device_model: None,
        device_type: None,
        fingerprint: rx.fingerprint.clone(),
        ip: IpAddr::V4(Ipv4Addr::LOCALHOST),
        port,
        protocol: ProtocolType::Https,
        download: false,
    }
}

/// Sends `path` to `to`, collecting progress. Returns the outcome and where the file went on
/// from when the receiver had kept some of it.
async fn send_one(
    client: &GlideSendClient,
    me: &glidesend_core::TlsIdentity,
    to: &PeerDevice,
    path: &Path,
    cancel: Arc<AtomicBool>,
) -> (Result<(), glidesend_core::error::GlideSendError>, Option<u64>) {
    let queued = vec![QueuedFile::new(FileSource::from_path(path.to_path_buf()).await.unwrap())];
    let (progress_tx, mut progress_rx) = tokio::sync::mpsc::unbounded_channel();
    let outcome = tokio::time::timeout(
        Duration::from_secs(90),
        client.send_files(
            &device("sender", 1, ProtocolType::Https, &me.fingerprint),
            to,
            queued,
            None,
            cancel,
            Some(progress_tx),
        ),
    )
    .await
    .expect("the transfer hung");
    let mut resumed = None;
    while let Ok(event) = progress_rx.try_recv() {
        if let UploadProgressEvent::FileResumed { from_bytes, .. } = event {
            assert!(resumed.replace(from_bytes).is_none(), "resumed twice");
        }
    }
    (outcome, resumed)
}

/// The link ends in the middle of a 64 MiB file, with every part half sent. Sent again over a
/// new link, the file goes on from what reached the receiver's disk: only the rest crosses the
/// network, the file is intact, and no temp file is left.
#[tokio::test]
async fn a_broken_transfer_goes_on_from_where_it_stopped() {
    let dest = scratch_dir("resume_dest");
    let src = scratch_dir("resume_src");
    let rx = receiver(&dest, ProtocolType::Https).await;
    let size = 64 * MIB + 4_321;
    let data = pattern(size, 21);
    let path = src.join("movie.bin");
    std::fs::write(&path, &data).unwrap();
    let me = generate_tls_identity("sender").unwrap();
    let client = GlideSendClient::new(TransferTuningConfig::default(), Some(me.clone())).unwrap();

    let broken = link_to(rx.port, Some(40 * MIB)).await;
    let (outcome, resumed) =
        send_one(&client, &me, &over_https(&rx, broken.port), &path, Arc::new(AtomicBool::new(false))).await;
    assert!(outcome.is_err(), "the send went through a link that ended");
    assert!(resumed.is_none());
    assert!(!dest.join("movie.bin").exists());

    let working = link_to(rx.port, None).await;
    let (outcome, resumed) =
        send_one(&client, &me, &over_https(&rx, working.port), &path, Arc::new(AtomicBool::new(false))).await;
    outcome.expect("the second send failed");
    let from = resumed.expect("the receiver kept nothing of the broken transfer") as usize;
    let first = broken.sent.load(Ordering::SeqCst);
    let second = working.sent.load(Ordering::SeqCst);
    eprintln!(
        "first link carried {:.1} MiB before it ended; the receiver had kept {:.1} MiB; \
         the second send moved {:.1} MiB of the {:.1} MiB file",
        first as f64 / MIB as f64,
        from as f64 / MIB as f64,
        second as f64 / MIB as f64,
        size as f64 / MIB as f64
    );
    assert!(std::fs::read(dest.join("movie.bin")).unwrap() == data, "the continued file differs");
    assert!(leftover_parts(&dest).is_empty(), "temp files left: {:?}", leftover_parts(&dest));
    // The receiving app is told the same, so its speed leaves those bytes out.
    assert_eq!(*rx.resumed.lock().unwrap(), vec![from as u64]);
    // It hears that the first transfer stopped (not that it was cancelled), and that the second
    // goes on from it, so it shows both as one message.
    let sessions = rx.sessions.lock().unwrap().clone();
    let Some(Seen::Started { id: first_id, continues: None }) = sessions.first().cloned() else {
        panic!("sessions: {sessions:?}");
    };
    assert_eq!(sessions.len(), 3, "sessions: {sessions:?}");
    assert_eq!(sessions[1], Seen::Stopped(first_id.clone()));
    assert!(
        matches!(&sessions[2], Seen::Started { continues: Some(c), .. } if *c == first_id),
        "sessions: {sessions:?}"
    );
    // Kept: most of what crossed the first link (some was still in socket buffers), not more.
    assert!(from <= first && from >= first / 2, "kept {from} of the {first} bytes sent");
    // Sent again: only the rest, plus the requests' headers and TLS framing.
    assert!(second >= size - from && second < size - from + MIB, "the second send moved {second} bytes");
}

/// After a sender cancels in the middle of a file, the part that arrived stays for that sender
/// only. A LocalSend-style request (no client certificate, no `glidesendResume`) for a file of
/// the same name and size sees no new field and sends it whole; another GlideSend device that
/// asks to continue starts from zero; the first sender then goes on from where it stopped.
#[tokio::test]
async fn only_the_sender_that_stopped_can_go_on_and_localsend_sees_nothing_new() {
    let dest = scratch_dir("owner_dest");
    let src = scratch_dir("owner_src");
    let rx = receiver(&dest, ProtocolType::Https).await;
    let size = 48 * MIB + 99;
    let data = pattern(size, 33);
    let path = src.join("album.zip");
    std::fs::write(&path, &data).unwrap();

    // The first sender cancels once 20 MiB went out.
    let me = generate_tls_identity("first").unwrap();
    let client = GlideSendClient::new(TransferTuningConfig::default(), Some(me.clone())).unwrap();
    let link = link_to(rx.port, None).await;
    let cancel = Arc::new(AtomicBool::new(false));
    let (watched, flag) = (link.sent.clone(), cancel.clone());
    tokio::spawn(async move {
        while watched.load(Ordering::SeqCst) < 20 * MIB {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        flag.store(true, Ordering::SeqCst);
    });
    let (outcome, _) = send_one(&client, &me, &over_https(&rx, link.port), &path, cancel).await;
    assert!(outcome.is_err(), "the cancelled send went through");
    let crossed = link.sent.load(Ordering::SeqCst);

    // LocalSend: no certificate, no parameter. The answer is as before and the whole file is taken.
    let http = reqwest::Client::builder().no_proxy().danger_accept_invalid_certs(true).build().unwrap();
    let mut files = HashMap::new();
    files.insert(
        "f".to_string(),
        FileDto {
            id: "f".into(),
            file_name: "album.zip".into(),
            size: size as u64,
            file_type: "application/zip".into(),
            sha256: None,
            preview: None,
            modified: None,
            metadata: None,
        },
    );
    let base = format!("https://127.0.0.1:{}/api/localsend/v2", rx.port);
    let answer: serde_json::Value = http
        .post(format!("{base}/prepare-upload"))
        .json(&PrepareUploadRequestDto { info: device("localsend", 1, ProtocolType::Https, "ls"), files })
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert!(answer.get("glidesendResume").is_none(), "LocalSend got the extension: {answer}");
    let (session, token) = (answer["sessionId"].as_str().unwrap(), answer["files"]["f"].as_str().unwrap());
    let status = http
        .post(format!("{base}/upload?sessionId={session}&fileId=f&token={token}"))
        .body(data.clone())
        .send()
        .await
        .unwrap()
        .status();
    assert_eq!(status.as_u16(), 200);
    assert!(std::fs::read(dest.join("album.zip")).unwrap() == data);

    // Another GlideSend device with the same file starts from zero.
    let other = generate_tls_identity("other").unwrap();
    let other_client = GlideSendClient::new(TransferTuningConfig::default(), Some(other.clone())).unwrap();
    let (outcome, resumed) =
        send_one(&other_client, &other, &over_https(&rx, rx.port), &path, Arc::new(AtomicBool::new(false)))
            .await;
    outcome.expect("the other device's send failed");
    assert_eq!(resumed, None, "another device continued the first one's file");
    assert!(std::fs::read(dest.join("album (1).zip")).unwrap() == data);

    // The first sender goes on from where it stopped.
    let (outcome, resumed) =
        send_one(&client, &me, &over_https(&rx, rx.port), &path, Arc::new(AtomicBool::new(false))).await;
    outcome.expect("the first device's second send failed");
    let from = resumed.expect("the first device's part was not kept") as usize;
    assert!(from > 0 && from <= crossed, "went on from {from} after {crossed} bytes crossed");
    eprintln!(
        "cancelled after {:.1} MiB crossed; went on from {:.1} MiB",
        crossed as f64 / MIB as f64,
        from as f64 / MIB as f64
    );
    assert!(std::fs::read(dest.join("album (2).zip")).unwrap() == data);
    assert!(leftover_parts(&dest).is_empty(), "temp files left: {:?}", leftover_parts(&dest));
    // Only the first device's last send continues a session: its cancelled one.
    let sessions = rx.sessions.lock().unwrap().clone();
    let continuing: Vec<&Seen> =
        sessions.iter().filter(|s| matches!(s, Seen::Started { continues: Some(_), .. })).collect();
    let Some(Seen::Started { id: first_id, .. }) = sessions.first() else {
        panic!("sessions: {sessions:?}");
    };
    assert!(sessions.contains(&Seen::Stopped(first_id.clone())), "sessions: {sessions:?}");
    assert_eq!(continuing.len(), 1, "sessions: {sessions:?}");
    assert!(matches!(continuing[0], Seen::Started { continues: Some(c), .. } if c == first_id));
    assert_eq!(sessions.last(), Some(continuing[0]), "sessions: {sessions:?}");
}

/// A receiver that asks before every transfer: its user accepts a file, the link ends half way,
/// and the sender sends it again. That second request goes on with what was accepted, so it
/// starts without asking, in the same transfer; the file arrives whole.
#[tokio::test]
async fn going_on_with_an_accepted_transfer_asks_nothing_again() {
    let dest = scratch_dir("asked_dest");
    let src = scratch_dir("asked_src");
    let rx = receiver_that(&dest, ProtocolType::Https, false).await;
    let size = 40 * MIB + 7;
    let data = pattern(size, 45);
    let path = src.join("talk.mp4");
    std::fs::write(&path, &data).unwrap();
    let me = generate_tls_identity("sender").unwrap();
    let client = GlideSendClient::new(TransferTuningConfig::default(), Some(me.clone())).unwrap();

    let broken = link_to(rx.port, Some(15 * MIB)).await;
    let (outcome, _) =
        send_one(&client, &me, &over_https(&rx, broken.port), &path, Arc::new(AtomicBool::new(false))).await;
    assert!(outcome.is_err(), "the send went through a link that ended");
    let working = link_to(rx.port, None).await;
    let (outcome, resumed) =
        send_one(&client, &me, &over_https(&rx, working.port), &path, Arc::new(AtomicBool::new(false))).await;
    outcome.expect("the second send failed");
    assert!(resumed.is_some(), "the receiver kept nothing");
    assert!(std::fs::read(dest.join("talk.mp4")).unwrap() == data, "the continued file differs");

    let sessions = rx.sessions.lock().unwrap().clone();
    let (Some(Seen::Started { id: first_id, .. }), Some(Seen::Started { id: second_id, .. })) =
        (sessions.get(1).cloned(), sessions.last().cloned())
    else {
        panic!("sessions: {sessions:?}");
    };
    assert_eq!(
        sessions,
        vec![
            Seen::Asked { continues: None },
            Seen::Started { id: first_id.clone(), continues: None },
            Seen::Stopped(first_id.clone()),
            Seen::Started { id: second_id, continues: Some(first_id) },
        ],
        "the second request was asked about"
    );
}

/// A file that changed after its transfer broke (same name and size, new content) is sent
/// whole: the receiver does not go on from the old file's bytes.
#[tokio::test]
async fn a_changed_file_starts_over() {
    let dest = scratch_dir("changed_dest");
    let src = scratch_dir("changed_src");
    let rx = receiver(&dest, ProtocolType::Https).await;
    let size = 64 * MIB + 99;
    let path = src.join("disk.img");
    std::fs::write(&path, pattern(size, 31)).unwrap();
    let me = generate_tls_identity("sender").unwrap();
    let client = GlideSendClient::new(TransferTuningConfig::default(), Some(me.clone())).unwrap();

    let broken = link_to(rx.port, Some(40 * MIB)).await;
    let (outcome, _) =
        send_one(&client, &me, &over_https(&rx, broken.port), &path, Arc::new(AtomicBool::new(false))).await;
    assert!(outcome.is_err(), "the send went through a link that ended");

    let changed = pattern(size, 32);
    std::fs::write(&path, &changed).unwrap();
    let later = std::time::SystemTime::now() + Duration::from_secs(60);
    std::fs::File::options().write(true).open(&path).unwrap().set_modified(later).unwrap();
    let working = link_to(rx.port, None).await;
    let (outcome, resumed) =
        send_one(&client, &me, &over_https(&rx, working.port), &path, Arc::new(AtomicBool::new(false))).await;
    outcome.expect("the second send failed");
    assert_eq!(resumed, None, "went on from the old file's bytes");
    assert!(
        std::fs::read(dest.join("disk.img")).unwrap() == changed,
        "the saved file is not the changed one"
    );
    assert!(working.sent.load(Ordering::SeqCst) >= size, "not all of the changed file crossed");
}

/// Sends `paths` together to `to`.
async fn send_batch(
    client: &GlideSendClient,
    me: &glidesend_core::TlsIdentity,
    to: &PeerDevice,
    paths: &[PathBuf],
) -> Result<(), glidesend_core::error::GlideSendError> {
    let mut queued = Vec::new();
    for path in paths {
        queued.push(QueuedFile::new(FileSource::from_path(path.clone()).await.unwrap()));
    }
    let info = device("sender", 1, ProtocolType::Https, &me.fingerprint);
    let send = client.send_files(&info, to, queued, None, Arc::new(AtomicBool::new(false)), None);
    tokio::time::timeout(Duration::from_secs(90), send).await.expect("the transfer hung")
}

fn photos(dir: &Path, count: usize, size: usize) -> Vec<PathBuf> {
    (0..count)
        .map(|i| {
            let path = dir.join(format!("photo{i:03}.jpg"));
            std::fs::write(&path, pattern(size, i as u32)).unwrap();
            path
        })
        .collect()
}

/// The receiver asks before each transfer. A batch of photos, each too small to go in parts,
/// is accepted and its link ends. The photos left then go on without a second question, in the
/// same transfer; after that the same photos are asked about again.
#[tokio::test]
async fn a_broken_batch_of_small_files_goes_on_without_asking_once() {
    let (dest, src) = (scratch_dir("batch_dest"), scratch_dir("batch_src"));
    let rx = receiver_that(&dest, ProtocolType::Https, false).await;
    let paths = photos(&src, 30, 2 * MIB);
    let me = generate_tls_identity("sender").unwrap();
    let client = GlideSendClient::new(TransferTuningConfig::default(), Some(me.clone())).unwrap();

    let broken = link_to(rx.port, Some(25 * MIB)).await;
    let outcome = send_batch(&client, &me, &over_https(&rx, broken.port), &paths).await;
    assert!(outcome.is_err(), "the send went through a link that ended");
    tokio::time::sleep(Duration::from_millis(2200)).await;
    let left: Vec<PathBuf> =
        paths.iter().filter(|p| !dest.join(p.file_name().unwrap()).exists()).cloned().collect();
    assert!(!left.is_empty() && left.len() < paths.len(), "{} of {} left", left.len(), paths.len());
    let direct = over_https(&rx, rx.port);
    send_batch(&client, &me, &direct, &left).await.expect("the second send failed");
    for path in &paths {
        let name = path.file_name().unwrap();
        assert!(std::fs::read(dest.join(name)).unwrap() == std::fs::read(path).unwrap(), "{name:?} differs");
    }
    send_batch(&client, &me, &direct, &left).await.expect("the third send failed");

    let sessions = rx.sessions.lock().unwrap().clone();
    let asked = sessions.iter().filter(|s| matches!(s, Seen::Asked { .. })).count();
    assert_eq!(asked, 2, "sessions: {sessions:?}");
    let Some(Seen::Started { id: first, .. }) = sessions.get(1) else {
        panic!("sessions: {sessions:?}");
    };
    assert_eq!(sessions[2], Seen::Stopped(first.clone()));
    assert!(
        matches!(&sessions[3], Seen::Started { continues: Some(c), .. } if c == first),
        "sessions: {sessions:?}"
    );
}

/// Someone cancels on the receiving side while small files are arriving. The sender hears that
/// it was cancelled, never that the connection broke, which it would go on from by itself.
#[tokio::test]
async fn a_cancel_on_the_receiving_side_is_never_taken_for_a_lost_connection() {
    let (dest, src) = (scratch_dir("cancel_dest"), scratch_dir("cancel_src"));
    let rx = receiver(&dest, ProtocolType::Https).await;
    let paths = photos(&src, 24, 12 * MIB);
    let me = generate_tls_identity("sender").unwrap();
    let client = GlideSendClient::new(TransferTuningConfig::default(), Some(me.clone())).unwrap();
    let to = over_https(&rx, rx.port);
    let mut cut = 0;
    for round in 0..10u64 {
        let server = rx._server.clone();
        let started = rx.sessions.lock().unwrap().len();
        let sessions = rx.sessions.clone();
        let canceller = tokio::spawn(async move {
            while sessions.lock().unwrap().len() == started {
                tokio::time::sleep(Duration::from_millis(1)).await;
            }
            tokio::time::sleep(Duration::from_millis(20 + 15 * round)).await;
            server.cancel_active_session().await;
        });
        let outcome = send_batch(&client, &me, &to, &paths).await;
        canceller.await.unwrap();
        match outcome {
            Ok(()) => {}
            Err(glidesend_core::error::GlideSendError::Rejected) => cut += 1,
            Err(err) => panic!("round {round}: {err:?}"),
        }
    }
    assert!(cut > 0, "no round was cancelled midway");
    let _ = (std::fs::remove_dir_all(&dest), std::fs::remove_dir_all(&src));
}

/// The network freezes without closing anything for longer than the receiver waits. The sender
/// hears that the transfer broke off, not that it was declined, and it can go on from there.
#[tokio::test]
async fn a_transfer_the_receiver_gave_up_waiting_for_broke_off() {
    let (dest, src) = (scratch_dir("frozen_dest"), scratch_dir("frozen_src"));
    let rx = receiver_waiting(&dest, ProtocolType::Https, true, Duration::from_secs(2)).await;
    let me = generate_tls_identity("sender").unwrap();
    let client = GlideSendClient::new(TransferTuningConfig::default(), Some(me.clone())).unwrap();
    let movie = src.join("movie.bin");
    std::fs::write(&movie, pattern(200 * MIB, 5)).unwrap();

    for paths in [vec![movie], photos(&src, 60, 3 * MIB)] {
        let port = freezing_link(rx.port, 30 * MIB, Duration::from_secs(5)).await;
        let outcome = send_batch(&client, &me, &over_https(&rx, port), &paths).await;
        assert!(
            matches!(outcome, Err(glidesend_core::error::GlideSendError::BrokeOff)),
            "outcome: {outcome:?}"
        );
        // The sender may hear it a moment before the receiver's own list has it.
        let stopped = || matches!(rx.sessions.lock().unwrap().last(), Some(Seen::Stopped(_)));
        for _ in 0..50 {
            if stopped() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        assert!(stopped(), "sessions: {:?}", rx.sessions.lock().unwrap());
    }
    let _ = (std::fs::remove_dir_all(&dest), std::fs::remove_dir_all(&src));
}

/// A relay that passes everything on, except that once `after` bytes went through it passes on
/// nothing for `pause`, with every connection left open.
async fn freezing_link(receiver_port: u16, after: usize, pause: Duration) -> u16 {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let sent = Arc::new(AtomicUsize::new(0));
    let frozen_until = Arc::new(std::sync::OnceLock::<tokio::time::Instant>::new());
    tokio::spawn(async move {
        while let Ok((inbound, _)) = listener.accept().await {
            let (sent, frozen_until) = (sent.clone(), frozen_until.clone());
            tokio::spawn(async move {
                let Ok(outbound) = tokio::net::TcpStream::connect(("127.0.0.1", receiver_port)).await else {
                    return;
                };
                let (mut from_sender, mut to_sender) = inbound.into_split();
                let (mut from_receiver, mut to_receiver) = outbound.into_split();
                tokio::spawn(async move {
                    let _ = tokio::io::copy(&mut from_receiver, &mut to_sender).await;
                });
                let mut buf = vec![0u8; 64 * 1024];
                while let Ok(n @ 1..) = from_sender.read(&mut buf).await {
                    if sent.fetch_add(n, Ordering::SeqCst) + n >= after {
                        tokio::time::sleep_until(
                            *frozen_until.get_or_init(|| tokio::time::Instant::now() + pause),
                        )
                        .await;
                    }
                    if to_receiver.write_all(&buf[..n]).await.is_err() {
                        break;
                    }
                }
            });
        }
    });
    port
}

/// A relay for a link that keeps breaking: each time another `every` bytes went through, every
/// connection open then is closed towards the sender. With `unnoticed`, the receiver's side of
/// them stays open and quiet, as when Wi-Fi goes away. Returns its port and how often it broke.
async fn breaking_link(receiver_port: u16, every: usize, unnoticed: bool) -> (u16, Arc<AtomicUsize>) {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let sent = Arc::new(AtomicUsize::new(0));
    let (breaks, broke) = tokio::sync::watch::channel(0usize);
    let (breaks, count) = (Arc::new(breaks), Arc::new(AtomicUsize::new(0)));
    let counter = count.clone();
    tokio::spawn(async move {
        while let Ok((inbound, _)) = listener.accept().await {
            let (sent, breaks, counter) = (sent.clone(), breaks.clone(), counter.clone());
            let mut broke = broke.clone();
            broke.mark_unchanged();
            tokio::spawn(async move {
                let Ok(outbound) = tokio::net::TcpStream::connect(("127.0.0.1", receiver_port)).await else {
                    return;
                };
                let (mut from_sender, mut to_sender) = inbound.into_split();
                let (mut from_receiver, mut to_receiver) = outbound.into_split();
                let pass_on = async {
                    let mut buf = vec![0u8; 64 * 1024];
                    while let Ok(n @ 1..) = from_sender.read(&mut buf).await {
                        if to_receiver.write_all(&buf[..n]).await.is_err() {
                            break;
                        }
                        let before = sent.fetch_add(n, Ordering::SeqCst);
                        if before / every != (before + n) / every {
                            counter.fetch_add(1, Ordering::SeqCst);
                            breaks.send_modify(|b| *b += 1);
                        }
                    }
                };
                let answers = async {
                    let _ = tokio::io::copy(&mut from_receiver, &mut to_sender).await;
                };
                let was_broken = tokio::select! {
                    _ = broke.changed() => true,
                    () = async { tokio::join!(pass_on, answers); } => false,
                };
                if was_broken && unnoticed {
                    drop((from_sender, to_sender));
                    tokio::time::sleep(Duration::from_secs(120)).await;
                }
                drop((from_receiver, to_receiver));
            });
        }
    });
    (port, count)
}

/// Photos and a movie over a link that breaks again and again, more often than the attempts one
/// part has. One send gets everything there: what arrived counts, and an upload the receiver
/// still waits for makes way for the one that takes its place.
#[tokio::test]
async fn a_link_that_keeps_breaking_only_slows_a_send_down() {
    let me = generate_tls_identity("sender").unwrap();
    let client = GlideSendClient::new(TransferTuningConfig::default(), Some(me.clone())).unwrap();
    for unnoticed in [false, true] {
        let (dest, src) = (scratch_dir("breaks_dest"), scratch_dir("breaks_src"));
        let rx = receiver(&dest, ProtocolType::Https).await;
        let mut paths = photos(&src, 12, 3 * MIB + 5);
        paths.push(src.join("movie.bin"));
        std::fs::write(&paths[12], pattern(48 * MIB + 9, 3)).unwrap();

        let (port, breaks) = breaking_link(rx.port, 14 * MIB, unnoticed).await;
        let outcome = send_batch(&client, &me, &over_https(&rx, port), &paths).await;
        outcome.unwrap_or_else(|err| panic!("unnoticed: {unnoticed}: {err:?}"));
        assert!(breaks.load(Ordering::SeqCst) >= 5, "the link broke {breaks:?} times");
        for path in &paths {
            let name = path.file_name().unwrap();
            assert!(
                std::fs::read(dest.join(name)).unwrap() == std::fs::read(path).unwrap(),
                "{name:?} differs"
            );
        }
        assert_eq!(std::fs::read_dir(&dest).unwrap().count(), paths.len(), "something else was left");
        let sessions = rx.sessions.lock().unwrap().clone();
        assert!(matches!(sessions[..], [Seen::Started { .. }]), "sessions: {sessions:?}");
        let _ = (std::fs::remove_dir_all(&dest), std::fs::remove_dir_all(&src));
    }
}

/// Sends `queued` and returns the outcome, the files reported as arrived and the sizes reported
/// as changed.
async fn send_queued(
    client: &GlideSendClient,
    me: &glidesend_core::TlsIdentity,
    to: &PeerDevice,
    queued: Vec<QueuedFile>,
) -> (Result<(), glidesend_core::error::GlideSendError>, Vec<String>, Vec<u64>) {
    let info = device("sender", 1, ProtocolType::Https, &me.fingerprint);
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
    let names: HashMap<String, String> =
        queued.iter().map(|q| (q.id.clone(), q.source.display_name().to_string())).collect();
    let send = client.send_files(&info, to, queued, None, Arc::new(AtomicBool::new(false)), Some(tx));
    let outcome = tokio::time::timeout(Duration::from_secs(90), send).await.expect("the transfer hung");
    let (mut arrived, mut sizes) = (Vec::new(), Vec::new());
    while let Ok(event) = rx.try_recv() {
        match event {
            UploadProgressEvent::FileFinished { file_id } => arrived.push(names[&file_id].clone()),
            UploadProgressEvent::SizesChanged(list) => sizes.extend(list.into_iter().map(|(_, size)| size)),
            _ => {}
        }
    }
    arrived.sort();
    (outcome, arrived, sizes)
}

async fn queue(paths: &[PathBuf]) -> Vec<QueuedFile> {
    let mut queued = Vec::new();
    for path in paths {
        queued.push(QueuedFile::new(FileSource::from_path(path.clone()).await.unwrap()));
    }
    queued
}

/// The names in a `FilesFailed`: not read here, not saved there.
fn failed(outcome: Result<(), glidesend_core::error::GlideSendError>) -> (Vec<String>, Vec<String>) {
    match outcome {
        Err(glidesend_core::error::GlideSendError::FilesFailed { unread, not_saved }) => (unread, not_saved),
        other => panic!("outcome: {other:?}"),
    }
}

/// A document saved again between picking and sending arrived cut to its old length, as Done.
#[tokio::test]
async fn a_file_saved_again_after_it_was_picked_arrives_whole() {
    let (dest, src) = (scratch_dir("grown_dest"), scratch_dir("grown_src"));
    let rx = receiver(&dest, ProtocolType::Https).await;
    let me = generate_tls_identity("sender").unwrap();
    for (mode, size) in [
        (glidesend_core::ChecksumMode::Disabled, 5000),
        (glidesend_core::ChecksumMode::VerifyIntegrity, 5000),
        (glidesend_core::ChecksumMode::Disabled, 300),
        (glidesend_core::ChecksumMode::Disabled, 20 * MIB),
    ] {
        let tuning = TransferTuningConfig { checksum_mode: mode, ..TransferTuningConfig::default() };
        let client = GlideSendClient::new(tuning, Some(me.clone())).unwrap();
        let path = src.join(format!("report-{mode:?}-{size}.docx"));
        std::fs::write(&path, pattern(1000, 1)).unwrap();
        let queued = queue(std::slice::from_ref(&path)).await;
        let saved_again = pattern(size, 2);
        std::fs::write(&path, &saved_again).unwrap();
        let (outcome, arrived, sizes) = send_queued(&client, &me, &over_https(&rx, rx.port), queued).await;
        outcome.unwrap();
        assert_eq!((arrived.len(), sizes), (1, vec![size as u64]));
        assert!(std::fs::read(dest.join(path.file_name().unwrap())).unwrap() == saved_again, "{size}");
    }
}

/// An Android descriptor whose file grew sends all of it; a pipe, which has no size to ask for,
/// is still refused by itself and the other file goes.
#[cfg(unix)]
#[tokio::test]
async fn descriptors_are_looked_at_again_and_a_pipe_fails_alone() {
    let (dest, src) = (scratch_dir("fd_dest"), scratch_dir("fd_src"));
    let rx = receiver(&dest, ProtocolType::Https).await;
    let me = generate_tls_identity("sender").unwrap();
    let client = GlideSendClient::new(TransferTuningConfig::default(), Some(me.clone())).unwrap();
    let path = src.join("clip.mp4");
    std::fs::write(&path, pattern(9000, 1)).unwrap();
    let from_fd = |fd: std::os::fd::OwnedFd, name: &str, size| {
        QueuedFile::new(FileSource::AndroidFd {
            fd: Arc::new(fd),
            display_name: name.into(),
            size,
            mime_type: "video/mp4".into(),
        })
    };
    let (read_end, _write_end) = std::io::pipe().unwrap();
    let queued = vec![
        // The provider gave no size.
        from_fd(std::fs::File::open(&path).unwrap().into(), "clip.mp4", 0),
        from_fd(read_end.into(), "live.mp4", 10),
    ];
    let (outcome, arrived, _) = send_queued(&client, &me, &over_https(&rx, rx.port), queued).await;
    assert_eq!(failed(outcome), (vec!["live.mp4".to_string()], vec![]));
    assert_eq!(arrived, ["clip.mp4"]);
    assert!(std::fs::read(dest.join("clip.mp4")).unwrap() == pattern(9000, 1));
}

/// One of the photos was deleted before the send: the others arrive in a transfer that is
/// complete for the receiver, and only its name is reported. Sent again on its own it fails here,
/// without asking the receiver about nothing.
#[tokio::test]
async fn a_file_that_is_gone_does_not_stop_the_others() {
    let (dest, src) = (scratch_dir("gone_dest"), scratch_dir("gone_src"));
    let rx = receiver(&dest, ProtocolType::Https).await;
    let me = generate_tls_identity("sender").unwrap();
    let to = over_https(&rx, rx.port);
    for mode in [glidesend_core::ChecksumMode::Disabled, glidesend_core::ChecksumMode::VerifyIntegrity] {
        rx.sessions.lock().unwrap().clear();
        let tuning = TransferTuningConfig { checksum_mode: mode, ..TransferTuningConfig::default() };
        let client = GlideSendClient::new(tuning, Some(me.clone())).unwrap();
        let paths = photos(&src, 40, MIB);
        let queued = queue(&paths).await;
        std::fs::remove_file(&paths[5]).unwrap();
        let gone = queued[5].clone();
        let (outcome, arrived, _) = send_queued(&client, &me, &to, queued).await;
        assert_eq!(failed(outcome), (vec!["photo005.jpg".to_string()], vec![]));
        assert_eq!(arrived.len(), 39);
        let (outcome, ..) = send_queued(&client, &me, &to, vec![gone]).await;
        assert_eq!(failed(outcome).0, ["photo005.jpg"]);
        let sessions = rx.sessions.lock().unwrap().clone();
        assert!(matches!(sessions[..], [Seen::Started { .. }]), "sessions: {sessions:?}");
    }
}

/// A file cut short, or saved again with the same length, while its bytes go out: it fails
/// alone, nothing of it is saved, and the receiver hears that the transfer stopped instead of
/// waiting for it. A big file goes in parts, a small one whole.
#[tokio::test]
async fn a_file_that_changes_on_the_way_fails_alone() {
    let me = generate_tls_identity("sender").unwrap();
    for (size, connections, cut) in [(200 * MIB, 6, true), (200 * MIB, 6, false), (15 * MIB, 1, true)] {
        let (dest, src) = (scratch_dir("changed_dest"), scratch_dir("changed_src"));
        let rx = receiver(&dest, ProtocolType::Https).await;
        let tuning = TransferTuningConfig { parallel_files: connections, ..TransferTuningConfig::default() };
        let client = GlideSendClient::new(tuning, Some(me.clone())).unwrap();
        let movie = src.join("movie.bin");
        std::fs::File::create(&movie).unwrap().set_len(size as u64).unwrap();
        let mut paths = vec![movie.clone()];
        paths.extend(photos(&src, 10, MIB));
        let port = freezing_link(rx.port, 3 * MIB, Duration::from_millis(1500)).await;
        let changer = tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(1000)).await;
            let file = std::fs::File::options().write(true).open(&movie).unwrap();
            if cut {
                file.set_len(4 * MIB as u64).unwrap();
            } else {
                file.set_modified(std::time::SystemTime::now()).unwrap();
            }
        });
        let started = std::time::Instant::now();
        let queued = queue(&paths).await;
        let (outcome, arrived, _) = send_queued(&client, &me, &over_https(&rx, port), queued).await;
        changer.await.unwrap();
        assert_eq!(failed(outcome), (vec!["movie.bin".to_string()], vec![]), "{size} {cut}");
        assert_eq!(arrived.len(), 10, "{size} {cut}");
        assert!(started.elapsed() < Duration::from_secs(30), "took {:?}", started.elapsed());
        assert!(!dest.join("movie.bin").exists());
        tokio::time::sleep(Duration::from_millis(300)).await;
        assert!(matches!(rx.sessions.lock().unwrap().last(), Some(Seen::Stopped(_))));
        let _ = (std::fs::remove_dir_all(&dest), std::fs::remove_dir_all(&src));
    }
}
