//! A send never waits forever: not for an answer that does not come, and not for a receiver
//! that stopped taking bytes. On Android a waiting send keeps the transfer service (and its
//! notification) running, so these limits are what lets the phone rest.
use glidesend_core::model::PROTOCOL_VERSION;
use glidesend_core::server::{ANSWER_WAIT, NO_ANSWER_HEADER};
use glidesend_core::{
    DeviceType, FileSource, GlideSendClient, GlideSendError, PeerDevice, ProtocolType, QueuedFile,
    RegisterDto, TransferTuningConfig,
};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

/// What the stand-in receiver does with a request.
#[derive(Clone, Copy, PartialEq)]
enum Behaviour {
    /// Never answers prepare-upload (its user is away, or it left the network).
    NeverAnswers,
    /// Says nobody answered in time, as GlideSend does after ANSWER_WAIT.
    SaysNoAnswer,
    /// Declines, as when its user taps Decline.
    Declines,
    /// Accepts, then never reads or answers an upload (it vanished mid-transfer).
    AcceptsThenGoesQuiet,
}

struct StandIn {
    port: u16,
    /// Set when the sender closed a connection that was still waiting for an answer.
    hung_up: Arc<AtomicBool>,
}

async fn stand_in(behaviour: Behaviour) -> StandIn {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let hung_up = Arc::new(AtomicBool::new(false));
    let flag = hung_up.clone();
    tokio::spawn(async move {
        loop {
            let Ok((conn, _)) = listener.accept().await else {
                return;
            };
            tokio::spawn(serve(conn, behaviour, flag.clone()));
        }
    });
    StandIn { port, hung_up }
}

/// Reads one request: its head, and its body when `with_body`.
async fn read_request(conn: &mut TcpStream, with_body: bool) -> Option<(String, Vec<u8>)> {
    let mut data = Vec::new();
    let mut buf = [0u8; 4096];
    let head_end = loop {
        if let Some(at) = data.windows(4).position(|w| w == b"\r\n\r\n") {
            break at + 4;
        }
        let n = conn.read(&mut buf).await.ok()?;
        if n == 0 {
            return None;
        }
        data.extend_from_slice(&buf[..n]);
    };
    let head = String::from_utf8_lossy(&data[..head_end]).to_string();
    let mut body = data[head_end..].to_vec();
    if with_body {
        let length: usize = head
            .lines()
            .find_map(|l| {
                l.to_ascii_lowercase().strip_prefix("content-length:").map(|v| v.trim().to_string())
            })
            .and_then(|v| v.parse().ok())
            .unwrap_or(0);
        while body.len() < length {
            let n = conn.read(&mut buf).await.ok()?;
            if n == 0 {
                return None;
            }
            body.extend_from_slice(&buf[..n]);
        }
    }
    Some((head, body))
}

async fn reply(conn: &mut TcpStream, status: &str, extra: &str, body: &str) {
    let text = format!(
        "HTTP/1.1 {status}\r\n{extra}content-type: application/json\r\ncontent-length: {}\r\n\r\n{body}",
        body.len()
    );
    let _ = conn.write_all(text.as_bytes()).await;
}

async fn serve(mut conn: TcpStream, behaviour: Behaviour, hung_up: Arc<AtomicBool>) {
    loop {
        let uploading = behaviour == Behaviour::AcceptsThenGoesQuiet;
        // An upload's body is left unread: the stand-in has stopped taking bytes.
        let Some((head, body)) = read_request(&mut conn, true).await else {
            return;
        };
        if head.contains("/upload") {
            let mut sink = [0u8; 1];
            // Neither reads nor answers; ends when the sender gives up.
            while conn.peek(&mut sink).await.is_ok_and(|n| n > 0) {
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
            return;
        }
        match behaviour {
            Behaviour::NeverAnswers => {
                let mut rest = [0u8; 64];
                // The sender hangs up when it gives up or is cancelled.
                if matches!(conn.read(&mut rest).await, Ok(0) | Err(_)) {
                    hung_up.store(true, Ordering::SeqCst);
                }
                return;
            }
            Behaviour::SaysNoAnswer => {
                reply(&mut conn, "403 Forbidden", &format!("{NO_ANSWER_HEADER}: 1\r\n"), "").await;
            }
            Behaviour::Declines => reply(&mut conn, "403 Forbidden", "", "").await,
            Behaviour::AcceptsThenGoesQuiet if uploading => {
                let asked: serde_json::Value = serde_json::from_slice(&body).unwrap();
                let tokens: serde_json::Map<String, serde_json::Value> = asked["files"]
                    .as_object()
                    .unwrap()
                    .keys()
                    .map(|id| (id.clone(), serde_json::Value::String(format!("t-{id}"))))
                    .collect();
                let answer = serde_json::json!({ "sessionId": "s-quiet", "files": tokens }).to_string();
                reply(&mut conn, "200 OK", "", &answer).await;
            }
            Behaviour::AcceptsThenGoesQuiet => unreachable!(),
        }
    }
}

fn me() -> RegisterDto {
    RegisterDto {
        alias: "Sender".into(),
        version: PROTOCOL_VERSION.into(),
        device_model: None,
        device_type: Some(DeviceType::Desktop),
        fingerprint: "sender-fp".into(),
        port: 1,
        protocol: ProtocolType::Http,
        download: false,
    }
}

fn receiver_at(port: u16) -> PeerDevice {
    PeerDevice::from_register(
        RegisterDto {
            alias: "Stand-in".into(),
            version: PROTOCOL_VERSION.into(),
            device_model: None,
            device_type: Some(DeviceType::Desktop),
            fingerprint: "stand-in-fp".into(),
            port,
            protocol: ProtocolType::Http,
            download: false,
        },
        "127.0.0.1".parse().unwrap(),
    )
}

fn a_file(size: usize) -> Vec<QueuedFile> {
    let data = bytes::Bytes::from(vec![7u8; size]);
    vec![QueuedFile::new(FileSource::Bytes {
        data,
        display_name: "photo.jpg".into(),
        mime_type: "image/jpeg".into(),
    })]
}

fn tuning(answer_wait: Duration, stall_limit: Duration) -> TransferTuningConfig {
    TransferTuningConfig { answer_wait, stall_limit, ..TransferTuningConfig::default() }
}

async fn send(
    port: u16,
    tuning: TransferTuningConfig,
    cancel: Arc<AtomicBool>,
) -> (Result<(), GlideSendError>, Duration) {
    let client = GlideSendClient::with_http(tuning, None).unwrap();
    let started = Instant::now();
    let result = tokio::time::timeout(
        Duration::from_secs(20),
        client.send_files(&me(), &receiver_at(port), a_file(64 * 1024), None, cancel, None),
    )
    .await
    .expect("the send never ended");
    (result, started.elapsed())
}

#[test]
fn the_sender_waits_a_little_longer_than_the_receiver_asks() {
    let defaults = TransferTuningConfig::default();
    assert_eq!(ANSWER_WAIT, Duration::from_secs(120));
    // The receiver's own "no answer" comes first; the sender's limit is only for a receiver
    // that cannot answer at all.
    assert!(defaults.answer_wait > ANSWER_WAIT);
    assert!(defaults.answer_wait <= ANSWER_WAIT + Duration::from_secs(15));
    assert_eq!(defaults.stall_limit, Duration::from_secs(120));
}

#[tokio::test]
async fn a_send_nobody_answers_ends_at_its_limit_and_hangs_up() {
    let receiver = stand_in(Behaviour::NeverAnswers).await;
    let limit = Duration::from_millis(800);
    let (result, took) = send(receiver.port, tuning(limit, Duration::from_secs(60)), Arc::default()).await;
    assert!(matches!(result, Err(GlideSendError::NoAnswer)), "{result:?}");
    assert!(took >= limit && took < limit + Duration::from_secs(3), "took {took:?}");
    // Hanging up is what takes the question down on a GlideSend receiver.
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(receiver.hung_up.load(Ordering::SeqCst), "the waiting request stayed open");
}

#[tokio::test]
async fn cancelling_a_waiting_send_ends_it_at_once() {
    let receiver = stand_in(Behaviour::NeverAnswers).await;
    let cancel = Arc::new(AtomicBool::new(false));
    let flag = cancel.clone();
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(300)).await;
        flag.store(true, Ordering::SeqCst);
    });
    let (result, took) =
        send(receiver.port, tuning(Duration::from_secs(60), Duration::from_secs(60)), cancel).await;
    assert!(matches!(result, Err(GlideSendError::Cancelled)), "{result:?}");
    assert!(took < Duration::from_secs(2), "took {took:?}");
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(receiver.hung_up.load(Ordering::SeqCst), "the cancelled request stayed open");
}

#[tokio::test]
async fn a_receiver_that_timed_out_is_not_reported_as_declining() {
    let quiet = stand_in(Behaviour::SaysNoAnswer).await;
    let (result, _) = send(quiet.port, TransferTuningConfig::default(), Arc::default()).await;
    assert!(matches!(result, Err(GlideSendError::NoAnswer)), "{result:?}");

    let declining = stand_in(Behaviour::Declines).await;
    let (result, _) = send(declining.port, TransferTuningConfig::default(), Arc::default()).await;
    assert!(matches!(result, Err(GlideSendError::Rejected)), "{result:?}");
}

#[tokio::test]
async fn a_receiver_that_stops_taking_bytes_ends_the_send() {
    let receiver = stand_in(Behaviour::AcceptsThenGoesQuiet).await;
    let limit = Duration::from_millis(1500);
    let (result, took) = send(receiver.port, tuning(Duration::from_secs(60), limit), Arc::default()).await;
    assert!(matches!(result, Err(GlideSendError::Stalled(_))), "{result:?}");
    assert!(took >= limit && took < limit + Duration::from_secs(4), "took {took:?}");
}
