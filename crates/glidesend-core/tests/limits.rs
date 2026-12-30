//! A send never waits forever: not for an answer that does not come, and not for a receiver
//! that stopped taking bytes. On Android a waiting send keeps the transfer service (and its
//! notification) running, so these limits are what lets the phone rest.
use glidesend_core::model::PROTOCOL_VERSION;
use glidesend_core::server::{ANSWER_WAIT, NO_ANSWER_HEADER, WAIT_HEADER};
use glidesend_core::{
    DeviceType, FileSource, GlideSendClient, GlideSendError, PeerDevice, ProtocolType, QueuedFile,
    RegisterDto, TransferTuningConfig,
};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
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
    /// Answers 204: its user took none of the files, or it takes messages.
    TakesNothing,
    /// Turns the first requests away as too many messages, for a second each, then answers 204.
    /// With `false`, as a receiver that does not say it is about messages.
    TooManyMessages(bool),
    /// Accepts and answers 500 to the uploads of files whose id ends so, 200 to the others, as
    /// LocalSend does for a file it cannot save.
    CannotSave(&'static str),
}

struct StandIn {
    port: u16,
    /// Set when the sender closed a connection that was still waiting for an answer.
    hung_up: Arc<AtomicBool>,
    /// The request lines that came, in order.
    asked: Arc<Mutex<Vec<String>>>,
}

async fn stand_in(behaviour: Behaviour) -> StandIn {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let hung_up = Arc::new(AtomicBool::new(false));
    let flag = hung_up.clone();
    let asked = Arc::new(Mutex::new(Vec::new()));
    let log = asked.clone();
    tokio::spawn(async move {
        loop {
            let Ok((conn, _)) = listener.accept().await else {
                return;
            };
            tokio::spawn(serve(conn, behaviour, flag.clone(), log.clone()));
        }
    });
    StandIn { port, hung_up, asked }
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

async fn serve(
    mut conn: TcpStream,
    behaviour: Behaviour,
    hung_up: Arc<AtomicBool>,
    asked: Arc<Mutex<Vec<String>>>,
) {
    loop {
        let uploading = matches!(behaviour, Behaviour::AcceptsThenGoesQuiet | Behaviour::CannotSave(_));
        // An upload's body is left unread: the stand-in has stopped taking bytes.
        let Some((head, body)) = read_request(&mut conn, true).await else {
            return;
        };
        let count = {
            let mut asked = asked.lock().unwrap();
            asked.push(head.lines().next().unwrap_or_default().to_string());
            asked.len()
        };
        if head.contains("/cancel") {
            reply(&mut conn, "200 OK", "", "").await;
            continue;
        }
        if let (true, Behaviour::CannotSave(end)) = (head.contains("/upload"), behaviour) {
            let bad = head.contains(&format!("{end}&token"));
            reply(&mut conn, if bad { "500 Internal Server Error" } else { "200 OK" }, "", "").await;
            continue;
        }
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
            Behaviour::AcceptsThenGoesQuiet | Behaviour::CannotSave(_) if uploading => {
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
            Behaviour::TooManyMessages(said) if count <= 2 => {
                let wait = if said { format!("{WAIT_HEADER}: 1\r\n") } else { String::new() };
                reply(&mut conn, "429 Too Many Requests", &wait, "").await;
            }
            Behaviour::TakesNothing | Behaviour::TooManyMessages(_) => {
                let _ = conn.write_all(b"HTTP/1.1 204 No Content\r\n\r\n").await;
            }
            Behaviour::AcceptsThenGoesQuiet | Behaviour::CannotSave(_) => unreachable!(),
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
    send_these(port, a_file(64 * 1024), tuning, cancel).await
}

async fn send_these(
    port: u16,
    files: Vec<QueuedFile>,
    tuning: TransferTuningConfig,
    cancel: Arc<AtomicBool>,
) -> (Result<(), GlideSendError>, Duration) {
    let client = GlideSendClient::with_http(tuning, None).unwrap();
    let started = Instant::now();
    let result = tokio::time::timeout(
        Duration::from_secs(20),
        client.send_files(&me(), &receiver_at(port), files, None, cancel, None),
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

/// LocalSend's user unticked every file: that is no success. Only a text that went with the
/// request itself is answered so when it arrived.
#[tokio::test]
async fn an_answer_that_takes_no_file_is_a_refusal_unless_it_was_a_message() {
    let receiver = stand_in(Behaviour::TakesNothing).await;
    let defaults = TransferTuningConfig::default;
    let (result, _) = send(receiver.port, defaults(), Arc::default()).await;
    assert!(matches!(result, Err(GlideSendError::Rejected)), "{result:?}");
    let text = |t: &str| QueuedFile::new(FileSource::from_text_message(t));
    let (result, _) = send_these(receiver.port, vec![text("hi")], defaults(), Arc::default()).await;
    result.expect("a message");
    for files in [vec![text("one"), text("two")], vec![text(&"long ".repeat(1000))]] {
        let (result, _) = send_these(receiver.port, files, defaults(), Arc::default()).await;
        assert!(matches!(result, Err(GlideSendError::Rejected)), "{result:?}");
    }
}

/// Many texts in a row: the receiver says when it takes the next, and the send waits for that,
/// or ends at once when cancelled. A 429 that does not say so is still about wrong PINs.
#[tokio::test]
async fn a_text_that_comes_too_soon_waits_its_turn() {
    let defaults = TransferTuningConfig::default;
    let text = || vec![QueuedFile::new(FileSource::from_text_message("hi"))];
    let receiver = stand_in(Behaviour::TooManyMessages(true)).await;
    let (result, took) = send_these(receiver.port, text(), defaults(), Arc::default()).await;
    result.expect("the third try is taken");
    assert!(took >= Duration::from_secs(2), "took {took:?}");

    let receiver = stand_in(Behaviour::TooManyMessages(true)).await;
    let cancel = Arc::new(AtomicBool::new(false));
    let flag = cancel.clone();
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(400)).await;
        flag.store(true, Ordering::SeqCst);
    });
    let (result, took) = send_these(receiver.port, text(), defaults(), cancel).await;
    assert!(matches!(result, Err(GlideSendError::Cancelled)), "{result:?}");
    assert!(took < Duration::from_millis(900), "took {took:?}");

    let receiver = stand_in(Behaviour::TooManyMessages(false)).await;
    let (result, _) = send_these(receiver.port, text(), defaults(), Arc::default()).await;
    assert!(matches!(result, Err(GlideSendError::TooManyPinAttempts)), "{result:?}");
}

/// LocalSend answers 500 for a file it cannot save and takes the others. The rest go, the one is
/// named, and the session is ended. A receiver that can save nothing is not sent everything.
#[tokio::test]
async fn a_file_answered_500_does_not_stop_the_others() {
    let files = |ids: std::ops::Range<usize>| -> Vec<QueuedFile> {
        ids.map(|i| {
            let mut file = a_file(1000).remove(0);
            file.id = format!("f{i}");
            file
        })
        .collect()
    };
    let receiver = stand_in(Behaviour::CannotSave("f3")).await;
    let defaults = TransferTuningConfig::default;
    let (result, _) = send_these(receiver.port, files(0..10), defaults(), Arc::default()).await;
    match result {
        Err(GlideSendError::FilesFailed { unread, not_saved }) => {
            assert_eq!((unread.len(), not_saved.len()), (0, 1))
        }
        other => panic!("{other:?}"),
    }
    let count = |r: &StandIn, what: &str| r.asked.lock().unwrap().iter().filter(|a| a.contains(what)).count();
    assert_eq!((count(&receiver, "/upload"), count(&receiver, "/cancel")), (10, 1));

    let receiver = stand_in(Behaviour::CannotSave("")).await;
    let (result, _) = send_these(receiver.port, files(0..500), defaults(), Arc::default()).await;
    match result {
        // Also those that were not tried any more: none of them arrived.
        Err(GlideSendError::FilesFailed { not_saved, .. }) => assert_eq!(not_saved.len(), 500),
        other => panic!("{other:?}"),
    }
    assert!(count(&receiver, "/upload") < 30, "{} uploads", count(&receiver, "/upload"));
    assert_eq!(count(&receiver, "/cancel"), 1);
}
