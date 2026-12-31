//! Quick Share between two ends of this app: one takes, one sends.

use std::net::{Ipv4Addr, SocketAddr};
use std::path::PathBuf;

use glidelab::event::*;
use glidelab::quickshare::{self, endpoint::QrCode, Job, What};
use tokio::net::TcpListener;
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

struct Taker {
    address: SocketAddr,
    dir: tempfile::TempDir,
    events: mpsc::UnboundedReceiver<Event>,
    stop: CancellationToken,
}

async fn taker() -> Taker {
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
    let address = listener.local_addr().unwrap();
    let dir = tempfile::tempdir().unwrap();
    let (tx, events) = mpsc::unbounded_channel();
    let stop = CancellationToken::new();
    tokio::spawn(quickshare::serve(listener, dir.path().into(), tx, stop.clone()));
    Taker { address, dir, events, stop }
}

struct Sent {
    result: Result<Outcome, Failure>,
    pin: Option<String>,
}

fn start(address: SocketAddr, what: What, stop: CancellationToken) -> tokio::task::JoinHandle<Sent> {
    tokio::spawn(async move {
        let (events, mut rx) = mpsc::unbounded_channel();
        let code = QrCode::new();
        let job =
            Job {
                id: "1", my_name: "كمبيوتر", what: &what, code: Some(&code), events: &events, stop: &stop
            };
        let result = quickshare::send(&[address], job).await;
        let mut pin = None;
        while let Ok(event) = rx.try_recv() {
            if let Event::Pin { pin: p, .. } = event {
                pin = Some(p);
            }
        }
        Sent { result, pin }
    })
}

async fn offer(taker: &mut Taker) -> (Offer, tokio::sync::oneshot::Sender<bool>) {
    match taker.events.recv().await.unwrap() {
        Event::Offered(offer, answer) => (offer, answer),
        other => panic!("{other:?}"),
    }
}

async fn end(taker: &mut Taker) -> Result<Outcome, Failure> {
    loop {
        if let Event::Finished { result, .. } = taker.events.recv().await.unwrap() {
            return result;
        }
    }
}

fn file(dir: &tempfile::TempDir, name: &str, size: usize) -> PathBuf {
    let path = dir.path().join(name);
    std::fs::write(&path, (0..size).map(|i| (i * 31 % 251) as u8).collect::<Vec<_>>()).unwrap();
    path
}

#[tokio::test(flavor = "multi_thread")]
async fn files_arrive_whole_with_the_same_code_on_both_sides() {
    let mut taker = taker().await;
    let from = tempfile::tempdir().unwrap();
    let paths = vec![
        file(&from, "صورة.jpg", 3_000_001),
        file(&from, "empty.txt", 0),
        file(&from, "a.bin", 512 * 1024),
    ];
    std::fs::write(taker.dir.path().join("a.bin"), "here before").unwrap();
    let sending = start(taker.address, What::Files(paths.clone()), CancellationToken::new());
    let (offer, answer) = offer(&mut taker).await;
    assert_eq!(offer.from, "كمبيوتر");
    assert_eq!(offer.files[0], ("صورة.jpg".to_string(), 3_000_001));
    answer.send(true).unwrap();
    let got = end(&mut taker).await.unwrap();
    let sent = sending.await.unwrap();
    assert_eq!(sent.result.unwrap().bytes, got.bytes);
    assert_eq!(sent.pin, offer.pin);
    assert_eq!(got.files.len(), 3);
    for (path, original) in got.files.iter().map(|p| (p, std::fs::read(p).unwrap())) {
        assert!(paths.iter().any(|p| std::fs::read(p).unwrap() == original), "{path:?}");
    }
    assert_eq!(std::fs::read(taker.dir.path().join("a.bin")).unwrap(), b"here before");
    assert_eq!(std::fs::read_dir(taker.dir.path()).unwrap().count(), 4, "no unfinished file stays");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_text_arrives() {
    let mut taker = taker().await;
    let text = "https://example.com/صفحة?x=1";
    let sending = start(taker.address, What::Text(text.into()), CancellationToken::new());
    let (offer, answer) = offer(&mut taker).await;
    assert_eq!(offer.text.as_deref(), Some("example.com"));
    answer.send(true).unwrap();
    assert_eq!(end(&mut taker).await.unwrap().text.as_deref(), Some(text));
    sending.await.unwrap().result.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn no_means_no() {
    let mut taker = taker().await;
    let from = tempfile::tempdir().unwrap();
    let sending = start(taker.address, What::Files(vec![file(&from, "a", 10)]), CancellationToken::new());
    offer(&mut taker).await.1.send(false).unwrap();
    assert_eq!(end(&mut taker).await, Err(Failure::RejectedHere));
    assert_eq!(sending.await.unwrap().result, Err(Failure::Rejected));
    assert_eq!(std::fs::read_dir(taker.dir.path()).unwrap().count(), 0);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_cancel_on_either_side_leaves_nothing_behind() {
    for by_sender in [true, false] {
        let mut taker = taker().await;
        let from = tempfile::tempdir().unwrap();
        let stop = CancellationToken::new();
        let sending = start(taker.address, What::Files(vec![file(&from, "a", 80_000_000)]), stop.clone());
        offer(&mut taker).await.1.send(true).unwrap();
        while !matches!(taker.events.recv().await.unwrap(), Event::Progress { .. }) {}
        if by_sender {
            stop.cancel()
        } else {
            taker.stop.cancel()
        }
        assert_eq!(end(&mut taker).await, Err(Failure::Cancelled), "{by_sender}");
        assert_eq!(sending.await.unwrap().result, Err(Failure::Cancelled), "{by_sender}");
        assert_eq!(std::fs::read_dir(taker.dir.path()).unwrap().count(), 0);
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn junk_does_not_stop_the_service() {
    // A stranger's bytes end the connection and nothing else.
    use tokio::io::AsyncWriteExt;
    let mut taker = taker().await;
    for junk in [&b"GET / HTTP/1.1\r\n\r\n"[..], &[0, 0, 0, 4, 1, 2, 3, 4], &[0xff; 64]] {
        let mut stream = tokio::net::TcpStream::connect(taker.address).await.unwrap();
        stream.write_all(junk).await.unwrap();
        stream.shutdown().await.unwrap();
    }
    let sending = start(taker.address, What::Text("still here".into()), CancellationToken::new());
    offer(&mut taker).await.1.send(true).unwrap();
    end(&mut taker).await.unwrap();
    sending.await.unwrap().result.unwrap();
}
