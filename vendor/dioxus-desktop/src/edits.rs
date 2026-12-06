//! The internal edit queue facilitating native <-> webview communication.
//!
//! Originally, we used long-polling on the wry custom protocol to send edits to the webview.
//! Due to bugs in wry on android, we switched to a websocket connection that the webview connects to.
//! We use the sledgehammer crate to build batches of edits and send them through the websocket to
//! the webview.
//!
//! Using a websocket lets us send binary data to the webview quite efficiently and does encounter
//! many of the issues with regular request/response protocols. Note that the websocket max frame
//! size is quite large (9.22 exabytes), so we can have very large batches without issue.
//!
//! Using websockets does mean we need to handle security and content security policies ourselves.
//! The code here generates a random key that the webview must use to connect to the websocket.
//! We use the initialization script API to setup the websocket connection without leaking the key
//! to the webview itself in case there's untrusted content in the webview.
//!
//! Some operating systems (like iOS) will kill the websocket connection when the device goes to sleep.
//! If this happens, we will automatically switch to a new port and notify the webview of the new location
//! and key. The webview will then reconnect to the new port and continue receiving edits.

use dioxus_interpreter_js::MutationState;
use futures_channel::oneshot;
use futures_util::FutureExt;
use rand::{RngCore, SeedableRng};
use std::cell::RefCell;
use std::collections::{HashMap, VecDeque};
use std::future::Future;
use std::net::{TcpListener, TcpStream};
use std::pin::Pin;
use std::rc::Rc;
use std::sync::atomic::AtomicU32;
use std::sync::Mutex;
use std::{
    net::IpAddr,
    sync::{Arc, RwLock},
};
use std::task::{Context, Poll, Waker};
use std::time::{Duration, Instant};
use tokio::sync::Notify;

/// GlideSend patch (vendor/README.md): how long a page may take to finish its websocket
/// handshake before its connection is dropped.
const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(10);
/// GlideSend patch: an edit that is not acknowledged within this time is sent again on the
/// same socket. The page skips a sequence number it already applied and acknowledges it
/// again, so a lost edit or a lost acknowledgement costs this long, not the app.
const RESEND_AFTER: Duration = Duration::from_secs(2);
/// GlideSend patch: how long the app waits for the page to apply a change before it goes on
/// without it. Android freezes a hidden WebView's page process even while the app itself
/// keeps running for a transfer, and the page then applies nothing until the app is opened
/// again. The app's own work (transfers, their notification, time limits) must not wait
/// for that. Changes made meanwhile are collected and sent as one when the page catches up.
pub(crate) const PAGE_BEHIND_AFTER: Duration = Duration::from_secs(1);

/// This handles communication between the requests that the webview makes and the interpreter.
#[derive(Clone)]
pub(crate) struct WryQueue {
    inner: Rc<RefCell<WryQueueInner>>,
}

impl WryQueue {
    pub(crate) fn with_mutation_state_mut<O: 'static>(
        &self,
        callback: impl FnOnce(&mut MutationState) -> O,
    ) -> O {
        let mut inner = self.inner.borrow_mut();
        callback(&mut inner.mutation_state)
    }

    /// Send a list of mutations to the webview
    pub(crate) fn send_edits(&self) {
        let mut myself = self.inner.borrow_mut();
        let webview_id = myself.location.webview_id;
        let serialized_edits = myself.mutation_state.export_memory();
        let receiver = myself.websocket.send_edits(webview_id, serialized_edits);
        myself.edits_in_progress = Some(receiver);
        myself.sent_at = Some(Instant::now());
        myself.unsent = false;
        myself.late_wake_set = false;
    }

    /// Wait until all pending edits have been rendered in the webview
    pub(crate) fn poll_edits_flushed(&self, cx: &mut Context<'_>) -> Poll<()> {
        let mut self_mut = self.inner.borrow_mut();
        let Some(receiver) = self_mut.edits_in_progress.as_mut() else {
            return Poll::Ready(());
        };
        match receiver.poll_unpin(cx) {
            Poll::Ready(_) => {
                self_mut.edits_in_progress = None;
                self_mut.sent_at = None;
                Poll::Ready(())
            }
            Poll::Pending => Poll::Pending,
        }
    }

    /// GlideSend patch: true once the change in flight has waited [`PAGE_BEHIND_AFTER`] for
    /// the page. Before that, `cx` is woken when the time is up, so the app goes on even if
    /// the page never answers.
    pub(crate) fn page_is_behind(&self, cx: &mut Context<'_>) -> bool {
        let mut inner = self.inner.borrow_mut();
        let Some(sent_at) = inner.sent_at else {
            return false;
        };
        let due = sent_at + PAGE_BEHIND_AFTER;
        if Instant::now() >= due {
            return true;
        }
        if !inner.late_wake_set {
            inner.late_wake_set = true;
            wake_at(due, cx.waker().clone());
        }
        false
    }

    /// GlideSend patch: changes were rendered while the page was behind; they go out with
    /// the next batch, once the page has applied the one in flight.
    pub(crate) fn note_unsent(&self) {
        self.inner.borrow_mut().unsent = true;
    }

    pub(crate) fn has_unsent(&self) -> bool {
        self.inner.borrow().unsent
    }

    /// Check if there is a new location for the websocket edits server.
    pub(crate) fn poll_new_edits_location(
        &self,
        cx: &mut std::task::Context<'_>,
    ) -> std::task::Poll<()> {
        let mut self_mut = self.inner.borrow_mut();
        let poll = self_mut
            .server_location_changed_future
            .as_mut()
            .poll_unpin(cx);
        if poll.is_ready() {
            // If the future is ready, we need to reset it to wait for the next change
            self_mut.server_location_changed_future =
                owned_notify_future(self_mut.server_location_changed.clone());
        }
        poll
    }

    /// Get the websocket path that the webview should connect to in order to receive edits
    pub(crate) fn edits_path(&self) -> String {
        let WebviewWebsocketLocation {
            webview_id, server, ..
        } = &self.inner.borrow().location;
        let server = server.lock().unwrap();
        let port = server.port;
        let key = &server.client_key;
        let key_hex = encode_key_string(key);
        format!("ws://127.0.0.1:{port}/{webview_id}/{key_hex}")
    }

    /// Get the key the client should expect from the server when connecting to the websocket.
    pub(crate) fn required_server_key(&self) -> String {
        let server = &self.inner.borrow().location.server;
        let server = server.lock().unwrap();
        encode_key_string(&server.server_key)
    }
}

pub(crate) struct WryQueueInner {
    location: WebviewWebsocketLocation,
    websocket: EditWebsocket,
    // If this webview is currently waiting for an edit to be flushed. We don't run the virtual dom while this is true to avoid running effects before the dom has been updated
    edits_in_progress: Option<oneshot::Receiver<()>>,
    /// GlideSend patch: when the change in flight was sent.
    sent_at: Option<Instant>,
    /// GlideSend patch: changes rendered while the page was behind, not sent yet.
    unsent: bool,
    /// GlideSend patch: a wake-up is set for when the change in flight is late.
    late_wake_set: bool,
    // The socket may be killed by the OS while running. If it does, this channel will receive the new server location
    server_location_changed: Arc<Notify>,
    server_location_changed_future: Pin<Box<dyn Future<Output = ()>>>,
    mutation_state: MutationState,
}

/// The location of a webview websocket connection. This is used to identify the webview and the port it is connected to.
#[derive(Clone)]
pub(crate) struct WebviewWebsocketLocation {
    /// The id of the webview that this websocket is connected to
    webview_id: u32,
    server: Arc<Mutex<ServerLocation>>,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) struct ServerLocation {
    /// The port the websocket is on
    port: u16,
    /// A key that every websocket connection that originates from this application will use to identify itself.
    /// We use this to make sure no external applications can connect to our websocket and receive UI updates.
    client_key: [u8; KEY_SIZE],
    /// The key that the server must respond with for the client to connect to the websocket
    server_key: [u8; KEY_SIZE],
}

/// Start a new server on an available port on localhost. Return the server location and the TCP listener that is bound to the port.
pub(crate) fn start_server() -> (ServerLocation, TcpListener) {
    let client_key = create_secure_key();
    let server_key = create_secure_key();
    let server = TcpListener::bind((IpAddr::from([127, 0, 0, 1]), 0))
        .expect("Failed to bind local TCP listener for edit socket");
    let port = server.local_addr().unwrap().port();
    let location = ServerLocation {
        port,
        client_key,
        server_key,
    };
    (location, server)
}

/// The websocket listener that the webview will connect to in order to receive edits and send requests. There
/// is only one websocket listener per application even if there are multiple windows so we don't use all the
/// open ports.
#[derive(Clone)]
pub(crate) struct EditWebsocket {
    current_location: Arc<Mutex<ServerLocation>>,
    max_webview_id: Arc<AtomicU32>,
    connections: Arc<RwLock<HashMap<u32, Arc<WebviewEdits>>>>,
    server_location: Arc<Notify>,
}

impl EditWebsocket {
    pub(crate) fn start() -> Self {
        let connections = Arc::new(RwLock::new(HashMap::new()));

        let notify = Arc::new(Notify::new());
        let (location, server) = start_server();
        let current_location = Arc::new(Mutex::new(location));

        let connections_ = connections.clone();
        let current_location_ = current_location.clone();
        let notify_ = notify.clone();
        std::thread::spawn(move || {
            Self::accept_loop(notify_, server, current_location_, connections_)
        });

        Self {
            connections,
            max_webview_id: Default::default(),
            current_location,
            server_location: notify,
        }
    }

    /// Accepts incoming websocket connections and handles them in a loop.
    ///
    /// New sockets are accepted and then put in to a new thread to handle the connection.
    /// This is implemented using traditional sync code to allow us to be independent of the async runtime.
    fn accept_loop(
        notify: Arc<Notify>,
        mut server: TcpListener,
        current_location: Arc<Mutex<ServerLocation>>,
        connections: Arc<RwLock<HashMap<u32, Arc<WebviewEdits>>>>,
    ) {
        loop {
            // Accept connections until we hit an error. GlideSend patch: each connection's
            // handshake runs on its own thread, so one that never finishes it cannot hold up
            // the page's next connection; an aborted connection is not a reason to move.
            loop {
                match server.accept() {
                    Ok((stream, _)) => {
                        let location = current_location.clone();
                        let connections = connections.clone();
                        std::thread::spawn(move || Self::handle_connection(stream, location, connections));
                    }
                    Err(e)
                        if matches!(
                            e.kind(),
                            std::io::ErrorKind::ConnectionAborted | std::io::ErrorKind::Interrupted
                        ) => {}
                    Err(_) => break,
                }
            }

            // Switch ports and reconnect on a different port if the server is killed by the OS. This
            // will happen if an IOS device goes to sleep
            //
            // For security, it is important that the keys are also regenerated when the server is restarted.
            // The client may try to reconnect to the old port that is now being used by an attacker who steals the client
            // key and uses it to read the edits from the new port.
            //
            // GlideSend patch: the new location is stored before the webview is told to move,
            // so it never reads the old port and keys and retries them forever.
            let (location, new_server) = start_server();
            *current_location.lock().unwrap() = location;
            server = new_server;
            notify.notify_waiters();
        }
    }

    fn handle_connection(
        stream: TcpStream,
        server_location: Arc<Mutex<ServerLocation>>,
        connections: Arc<RwLock<HashMap<u32, Arc<WebviewEdits>>>>,
    ) {
        use tungstenite::handshake::server::{Request, Response};

        let current_server_location = { *server_location.lock().unwrap() };
        let hex_encoded_client_key = encode_key_string(&current_server_location.client_key);
        let hex_encoded_server_key = encode_key_string(&current_server_location.server_key);
        let mut location = None;

        #[allow(clippy::result_large_err)]
        let on_request = |req: &Request, res| {
            // Try to parse the webview id and key from the path
            let path = req.uri().path();

            // The path should have two parts `/webview_id/key`
            let mut segments = path.trim_matches('/').split('/');
            let webview_id = segments
                .next()
                .and_then(|s| s.parse::<u32>().ok())
                .ok_or_else(|| {
                    Response::builder()
                        .status(400)
                        .body(Some("Bad Request: Invalid webview ID".to_string()))
                        .unwrap()
                })?;
            let key = segments.next().ok_or_else(|| {
                Response::builder()
                    .status(400)
                    .body(Some("Bad Request: Missing key".to_string()))
                    .unwrap()
            })?;

            // Make sure the key matches the expected key.
            // VERY IMPORTANT: We cannot use normal string comparison here because it reveals information
            // about the key based on timing information. Instead we use a constant time comparison method.
            let key_matches: bool =
                subtle::ConstantTimeEq::ct_eq(hex_encoded_client_key.as_ref(), key.as_bytes())
                    .into();
            if !key_matches {
                return Err(Response::builder()
                    .status(403)
                    .body(Some("Forbidden: Invalid key".to_string()))
                    .unwrap());
            }

            location = Some(WebviewWebsocketLocation {
                webview_id,
                server: server_location,
            });

            Ok(res)
        };

        // Accept the websocket connection while reading the path and setting the location
        let _ = stream.set_read_timeout(Some(HANDSHAKE_TIMEOUT));
        let mut websocket = match tungstenite::accept_hdr(stream, on_request) {
            Ok(ws) => ws,
            Err(e) => {
                tracing::error!("Error accepting websocket connection: {}", e);
                return;
            }
        };

        // Immediately send the key to authenticate the server
        if let Err(e) = websocket.send(tungstenite::Message::Text(hex_encoded_server_key.into())) {
            // Study apps patch: a socket that died during the handshake must not
            // take the accept loop down with it.
            tracing::error!("Error authenticating websocket connection: {}", e);
            return;
        }

        let location = match location {
            Some(loc) => loc,
            None => {
                tracing::error!("WebSocket connection without a valid webview ID");
                return;
            }
        };

        // Study apps patch (see vendor/README.md): a reconnecting webview takes
        // over from the socket it had before. Edits stay queued until the
        // webview acknowledges them by sequence number, so an edit that was
        // in flight when Android destroyed the socket is sent again on the
        // new one (the page skips a sequence number it already applied).
        let webview = connections
            .write()
            .unwrap()
            .entry(location.webview_id)
            .or_default()
            .clone();
        let generation = {
            let mut outbox = webview.outbox.lock().unwrap();
            outbox.generation += 1;
            outbox.generation
        };
        // Wakes the worker of the replaced socket so it ends.
        webview.wake.notify_all();
        // This connection already has its own thread (see `accept_loop`).
        let _ = websocket.get_ref().set_read_timeout(Some(RESEND_AFTER));
        serve_edits(websocket, webview, generation);
        tracing::trace!("Webview {} edits socket ended", location.webview_id);
    }

    pub(crate) fn create_queue(&self) -> WryQueue {
        let webview_id = self
            .max_webview_id
            .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        let server = self.current_location.clone();
        let server_location = self.server_location.clone();
        WryQueue {
            inner: Rc::new(RefCell::new(WryQueueInner {
                server_location_changed: server_location.clone(),
                server_location_changed_future: owned_notify_future(server_location),
                location: WebviewWebsocketLocation { webview_id, server },
                websocket: self.clone(),
                edits_in_progress: None,
                sent_at: None,
                unsent: false,
                late_wake_set: false,
                mutation_state: MutationState::default(),
            })),
        }
    }

    fn send_edits(&mut self, webview: u32, edits: Vec<u8>) -> oneshot::Receiver<()> {
        let webview = self.connections.write().unwrap().entry(webview).or_default().clone();
        webview.push(edits)
    }
}

/// One webview's edits (Study apps patch). Every edit waits in `unacked`, in
/// order, until the webview acknowledges its sequence number: a socket that
/// dies, or is replaced, loses nothing. `generation` names the socket that
/// currently serves the webview; a worker whose socket was replaced ends.
#[derive(Default)]
pub(crate) struct WebviewEdits {
    outbox: Mutex<Outbox>,
    wake: std::sync::Condvar,
}

#[derive(Default)]
struct Outbox {
    generation: u64,
    next_seq: u64,
    unacked: VecDeque<(u64, MsgPair)>,
}

impl WebviewEdits {
    /// Queues `edits` and returns a receiver resolved once the webview has applied them.
    fn push(&self, edits: Vec<u8>) -> oneshot::Receiver<()> {
        let (response, receiver) = oneshot::channel();
        let mut outbox = self.outbox.lock().unwrap();
        outbox.next_seq += 1;
        let seq = outbox.next_seq;
        outbox.unacked.push_back((seq, MsgPair { edits, response }));
        drop(outbox);
        self.wake.notify_all();
        receiver
    }

    /// The oldest unacknowledged edit as a frame (8-byte little-endian
    /// sequence number, then the edits), waiting for one; `None` once this
    /// socket's `generation` was replaced.
    fn next_frame(&self, generation: u64) -> Option<(u64, Vec<u8>)> {
        let mut outbox = self.outbox.lock().unwrap();
        loop {
            if outbox.generation != generation {
                return None;
            }
            if let Some((seq, pair)) = outbox.unacked.front() {
                let mut frame = Vec::with_capacity(8 + pair.edits.len());
                frame.extend_from_slice(&seq.to_le_bytes());
                frame.extend_from_slice(&pair.edits);
                return Some((*seq, frame));
            }
            outbox = self.wake.wait(outbox).unwrap();
        }
    }

    /// The webview applied every edit up to `seq`: resolves them. False once
    /// this socket's `generation` was replaced.
    fn ack(&self, generation: u64, seq: u64) -> bool {
        let mut outbox = self.outbox.lock().unwrap();
        if outbox.generation != generation {
            return false;
        }
        while outbox.unacked.front().is_some_and(|(s, _)| *s <= seq) {
            if let Some((_, pair)) = outbox.unacked.pop_front() {
                _ = pair.response.send(());
            }
        }
        true
    }
}

/// Sends a webview its edits one at a time, each once acknowledged, until
/// the socket fails or a newer socket for the same webview replaces it.
///
/// GlideSend patch: the socket has a read timeout of [`RESEND_AFTER`]. When it passes with
/// no acknowledgement, the edit is sent again: the page skips a sequence number it already
/// applied and acknowledges it, so a lost edit or acknowledgement no longer holds the app.
fn serve_edits(mut websocket: tungstenite::WebSocket<TcpStream>, webview: Arc<WebviewEdits>, generation: u64) {
    while let Some((seq, frame)) = webview.next_frame(generation) {
        let frame = tungstenite::Bytes::from(frame);
        if let Err(e) = websocket.send(tungstenite::Message::Binary(frame.clone())) {
            tracing::error!("Error sending edits to webview: {}", e);
            return;
        }
        loop {
            match websocket.read() {
                Err(tungstenite::Error::Io(e))
                    if matches!(e.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut) =>
                {
                    // A newer socket took over: it sends this edit itself.
                    if webview.outbox.lock().unwrap().generation != generation {
                        return;
                    }
                    if let Err(e) = websocket.send(tungstenite::Message::Binary(frame.clone())) {
                        tracing::error!("Error sending edits to webview again: {}", e);
                        return;
                    }
                }
                Ok(tungstenite::Message::Binary(ack)) => {
                    let Some(acked) = ack.get(..8).and_then(|b| b.try_into().ok()).map(u64::from_le_bytes) else {
                        continue;
                    };
                    if !webview.ack(generation, acked) {
                        return;
                    }
                    if acked >= seq {
                        break;
                    }
                }
                // A closed or broken socket acknowledges nothing: the edit
                // stays queued for the socket the webview opens next.
                Ok(tungstenite::Message::Close(_)) | Err(_) => return,
                Ok(_) => {}
            }
        }
    }
}

/// GlideSend patch: wakes `waker` at `due`, from one timer thread shared by every webview,
/// instead of a thread per change.
fn wake_at(due: Instant, waker: Waker) {
    struct Timer {
        due: Mutex<Vec<(Instant, Waker)>>,
        changed: std::sync::Condvar,
    }
    static TIMER: std::sync::OnceLock<Arc<Timer>> = std::sync::OnceLock::new();
    let timer = TIMER.get_or_init(|| {
        let timer = Arc::new(Timer { due: Mutex::new(Vec::new()), changed: std::sync::Condvar::new() });
        let worker = timer.clone();
        std::thread::Builder::new()
            .name("dioxus-page-late".into())
            .spawn(move || {
                let mut due = worker.due.lock().unwrap();
                loop {
                    let now = Instant::now();
                    due.retain(|(at, waker)| {
                        if *at <= now {
                            waker.wake_by_ref();
                            false
                        } else {
                            true
                        }
                    });
                    due = match due.iter().map(|(at, _)| *at).min() {
                        Some(next) => worker.changed.wait_timeout(due, next - now).unwrap().0,
                        None => worker.changed.wait(due).unwrap(),
                    };
                }
            })
            .expect("timer thread");
        timer
    });
    timer.due.lock().unwrap().push((due, waker));
    timer.changed.notify_one();
}

struct MsgPair {
    edits: Vec<u8>,
    response: oneshot::Sender<()>,
}

const KEY_SIZE: usize = 256;
type EncodedKey = [u8; KEY_SIZE];

/// Base64 encode the key to a string to be used in the websocket URL.
fn encode_key_string(key: &EncodedKey) -> String {
    base64::Engine::encode(&base64::engine::general_purpose::URL_SAFE, key)
}

/// Create a secure key for the websocket connection.
/// Returns the key as a byte array and a hex-encoded string representation of the key.
fn create_secure_key() -> EncodedKey {
    // Helper function to assert that the RNG is a CryptoRng - make sure we use a secure RNG
    fn assert_crypto_random<R: rand::CryptoRng>(val: R) -> R {
        val
    }

    let mut secure_rng = assert_crypto_random(rand::rngs::StdRng::from_os_rng());
    let mut expected_key: EncodedKey = [0u8; KEY_SIZE];
    secure_rng.fill_bytes(&mut expected_key);
    expected_key
}

#[test]
fn test_key_encoding_length() {
    let mut rand = rand::rngs::StdRng::from_os_rng();
    for _ in 0..100 {
        let mut key: EncodedKey = [0u8; KEY_SIZE];
        rand.fill_bytes(&mut key);
        let encoded = encode_key_string(&key);
        // The encoded key length should be the same regardless of the value of the key
        assert_eq!(encoded.len(), 344);
    }
}

// Take an Arc<Notify> and create a future that waits for the notify to be triggered.
fn owned_notify_future(notify: Arc<Notify>) -> Pin<Box<dyn Future<Output = ()>>> {
    let mut notify_owned = Box::pin(async move {
        let notified = notify.notified();

        // The future should be after this statement once it is polled bellow
        tokio::task::yield_now().await;
        notified.await;
    });

    // Start tracking notify before the output future is polled
    _ = (&mut notify_owned).now_or_never();
    notify_owned
}

/// Study apps patch: the socket a webview reconnects with takes over, and an
/// edit sent on a socket that then died is sent again, not lost.
#[cfg(test)]
mod reconnect_tests {
    use super::*;
    use std::time::Duration;
    use tungstenite::Message;

    fn connect(port: u16, id: u32, key: &str) -> tungstenite::WebSocket<tungstenite::stream::MaybeTlsStream<TcpStream>> {
        let (mut ws, _) = tungstenite::connect(format!("ws://127.0.0.1:{port}/{id}/{key}")).unwrap();
        // The server's key comes first.
        assert!(matches!(ws.read().unwrap(), Message::Text(_)));
        ws
    }

    fn frame(ws: &mut tungstenite::WebSocket<tungstenite::stream::MaybeTlsStream<TcpStream>>) -> (u64, Vec<u8>) {
        match ws.read().unwrap() {
            Message::Binary(b) => (u64::from_le_bytes(b[..8].try_into().unwrap()), b[8..].to_vec()),
            other => panic!("expected edits, got {other:?}"),
        }
    }

    fn ack(ws: &mut tungstenite::WebSocket<tungstenite::stream::MaybeTlsStream<TcpStream>>, seq: u64) {
        ws.send(Message::Binary(seq.to_le_bytes().to_vec().into())).unwrap();
    }

    fn resolved(rx: &mut oneshot::Receiver<()>) -> bool {
        for _ in 0..200 {
            if let Ok(Some(())) = rx.try_recv() {
                return true;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        false
    }

    #[test]
    fn edits_survive_a_dead_socket_and_a_reconnect() {
        let mut server = EditWebsocket::start();
        let (port, key) = {
            let l = server.current_location.lock().unwrap();
            (l.port, encode_key_string(&l.client_key))
        };

        // First socket: one edit sent and applied.
        let mut first = connect(port, 0, &key);
        let mut rx = server.send_edits(0, vec![1]);
        assert_eq!(frame(&mut first), (1, vec![1]));
        ack(&mut first, 1);
        assert!(resolved(&mut rx));

        // The next edit goes out, then the socket dies before its ack.
        let mut rx = server.send_edits(0, vec![2]);
        assert_eq!(frame(&mut first), (2, vec![2]));
        drop(first);

        // The page reconnects: the same edit comes again on the new socket.
        let mut second = connect(port, 0, &key);
        assert_eq!(frame(&mut second), (2, vec![2]));
        ack(&mut second, 2);
        assert!(resolved(&mut rx));

        // A reconnect while the old socket is still open and idle takes over.
        let mut third = connect(port, 0, &key);
        let mut rx = server.send_edits(0, vec![3]);
        assert_eq!(frame(&mut third), (3, vec![3]));
        ack(&mut third, 3);
        assert!(resolved(&mut rx));
        drop(second);
    }

    fn location(server: &EditWebsocket) -> (u16, String) {
        let l = server.current_location.lock().unwrap();
        (l.port, encode_key_string(&l.client_key))
    }

    /// GlideSend patch: an edit whose acknowledgement never comes (the edit or the
    /// acknowledgement was lost) is sent again on the same socket, instead of holding the
    /// app forever.
    #[test]
    fn an_unacknowledged_edit_is_sent_again() {
        let mut server = EditWebsocket::start();
        let (port, key) = location(&server);
        let mut page = connect(port, 0, &key);
        // Fail rather than hang if the edit never comes again.
        if let tungstenite::stream::MaybeTlsStream::Plain(stream) = page.get_ref() {
            stream.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
        }
        let mut rx = server.send_edits(0, vec![7]);
        assert_eq!(frame(&mut page), (1, vec![7]));
        // No acknowledgement: the same edit arrives again after RESEND_AFTER.
        let started = std::time::Instant::now();
        assert_eq!(frame(&mut page), (1, vec![7]));
        assert!(started.elapsed() >= RESEND_AFTER - Duration::from_millis(200));
        assert!(!resolved_now(&mut rx), "resolved without an acknowledgement");
        ack(&mut page, 1);
        assert!(resolved(&mut rx));
    }

    fn resolved_now(rx: &mut oneshot::Receiver<()>) -> bool {
        matches!(rx.try_recv(), Ok(Some(())))
    }

    /// GlideSend patch: a page that stops applying changes (Android froze it) no longer holds
    /// the app. Once PAGE_BEHIND_AFTER has passed the app is woken and told the page is
    /// behind; what it renders meanwhile goes out as one change once the page catches up.
    #[test]
    fn a_page_that_stops_answering_does_not_hold_the_app() {
        struct Flag(std::sync::atomic::AtomicBool);
        impl std::task::Wake for Flag {
            fn wake(self: Arc<Self>) {
                self.0.store(true, std::sync::atomic::Ordering::SeqCst);
            }
        }
        let woken = |f: &Flag| f.0.load(std::sync::atomic::Ordering::SeqCst);

        let server = EditWebsocket::start();
        let (port, key) = location(&server);
        let queue = server.create_queue();
        let id = queue.inner.borrow().location.webview_id;
        let mut page = connect(port, id, &key);
        let flag = Arc::new(Flag(std::sync::atomic::AtomicBool::new(false)));
        let waker = Waker::from(flag.clone());
        let mut cx = Context::from_waker(&waker);

        queue.send_edits();
        assert_eq!(frame(&mut page).0, 1);
        assert!(queue.poll_edits_flushed(&mut cx).is_pending());
        assert!(!queue.page_is_behind(&mut cx), "behind at once");

        // The page says nothing: the app is woken when the time is up, and goes on.
        let started = Instant::now();
        while !woken(&flag) && started.elapsed() < PAGE_BEHIND_AFTER * 3 {
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(woken(&flag), "the app was never woken");
        assert!(started.elapsed() >= PAGE_BEHIND_AFTER - Duration::from_millis(100));
        assert!(queue.page_is_behind(&mut cx));
        queue.note_unsent();

        // The page catches up: the change in flight is done and the collected one goes next.
        ack(&mut page, 1);
        let started = Instant::now();
        while queue.poll_edits_flushed(&mut cx).is_pending() {
            assert!(started.elapsed() < Duration::from_secs(5), "the acknowledgement was lost");
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(queue.has_unsent());
        queue.send_edits();
        assert!(!queue.has_unsent());
        // The first change may come once more (sent again after RESEND_AFTER): skip it.
        let mut next = frame(&mut page).0;
        if next == 1 {
            next = frame(&mut page).0;
        }
        assert_eq!(next, 2);
        assert!(!queue.page_is_behind(&mut cx), "a fresh change counted as late");
    }

    /// GlideSend patch: a connection that never finishes its handshake does not keep the
    /// page's next connection from being served.
    #[test]
    fn a_stalled_handshake_does_not_block_the_next_connection() {
        let mut server = EditWebsocket::start();
        let (port, key) = location(&server);
        let _stalled = TcpStream::connect(("127.0.0.1", port)).unwrap();
        std::thread::sleep(Duration::from_millis(100));

        let (done_tx, done_rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let page = connect(port, 0, &key);
            let _ = done_tx.send(page);
        });
        let mut page = done_rx
            .recv_timeout(Duration::from_secs(5))
            .expect("the next connection waited behind the stalled handshake");
        let mut rx = server.send_edits(0, vec![9]);
        assert_eq!(frame(&mut page), (1, vec![9]));
        ack(&mut page, 1);
        assert!(resolved(&mut rx));
    }
}
