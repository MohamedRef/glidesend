//! One connection: frames with a length in front, first plain, then sealed, with whole small
//! payloads put together and file payloads passed on piece by piece.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use prost::Message;
use tokio::io::{AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::{tcp::OwnedReadHalf, tcp::OwnedWriteHalf, TcpStream};
use tokio::sync::{mpsc, Mutex};

use super::crypto::{random, Keys, Opener, Sealer};
use super::wire::*;
use crate::event::Failure;

const MAX_FRAME: usize = 5 * 1024 * 1024;
const KEEP_ALIVE_EVERY: Duration = Duration::from_secs(10);
/// Phones send a keep-alive every ten seconds, so this long without a word means they are gone.
/// Longer than a person takes to answer, for apps that send none.
const SILENCE: Duration = Duration::from_secs(130);

pub fn bad(why: impl std::fmt::Display) -> Failure {
    Failure::Other(why.to_string())
}

pub fn offline(kind: i32) -> OfflineV1 {
    OfflineV1 { kind: Some(kind), ..Default::default() }
}

fn frame(v1: OfflineV1) -> OfflineFrame {
    OfflineFrame { version: Some(1), v1: Some(v1) }
}

/// The connection before it is encrypted.
pub struct Plain {
    read: BufReader<OwnedReadHalf>,
    write: OwnedWriteHalf,
}

async fn read_raw(read: &mut BufReader<OwnedReadHalf>) -> std::io::Result<Vec<u8>> {
    let size = read.read_u32().await? as usize;
    if size > MAX_FRAME {
        return Err(std::io::Error::other(format!("a frame of {size} bytes")));
    }
    let mut out = vec![0; size];
    read.read_exact(&mut out).await?;
    Ok(out)
}

async fn write_raw(write: &mut OwnedWriteHalf, bytes: &[u8]) -> std::io::Result<()> {
    let mut out = Vec::with_capacity(bytes.len() + 4);
    out.extend_from_slice(&(bytes.len() as u32).to_be_bytes());
    out.extend_from_slice(bytes);
    write.write_all(&out).await
}

impl Plain {
    pub fn new(stream: TcpStream) -> Self {
        let _ = stream.set_nodelay(true);
        let (read, write) = stream.into_split();
        Self { read: BufReader::with_capacity(256 * 1024, read), write }
    }

    pub async fn read(&mut self) -> Result<Vec<u8>, Failure> {
        tokio::time::timeout(Duration::from_secs(20), read_raw(&mut self.read))
            .await
            .map_err(|_| bad("the other device went quiet during the handshake"))?
            .map_err(|e| bad(format!("handshake: {e}")))
    }

    pub async fn write(&mut self, bytes: &[u8]) -> Result<(), Failure> {
        write_raw(&mut self.write, bytes).await.map_err(|e| bad(format!("handshake: {e}")))
    }

    pub async fn write_offline(&mut self, v1: OfflineV1) -> Result<(), Failure> {
        self.write(&frame(v1).encode_to_vec()).await
    }

    /// The next plain frame of `kind`; others (keep-alives) are passed over.
    pub async fn read_offline(&mut self, kind: i32) -> Result<OfflineV1, Failure> {
        for _ in 0..8 {
            let raw = self.read().await?;
            let v1 = OfflineFrame::decode(&raw[..]).map_err(bad)?.v1.unwrap_or_default();
            if v1.kind == Some(kind) {
                return Ok(v1);
            }
            tracing::debug!("handshake: passed over frame {:?}", v1.kind);
        }
        Err(bad("the other device does not get on with the handshake"))
    }

    pub fn secure(self, keys: &Keys) -> (Sender, Receiver) {
        let (seal, open) = keys.split();
        let sender = Sender { inner: Arc::new(Mutex::new((self.write, seal))) };
        let (tx, rx) = mpsc::channel(8);
        let reader = tokio::spawn(read_all(self.read, open, sender.clone(), tx));
        let beat = {
            let sender = sender.clone();
            tokio::spawn(async move {
                loop {
                    tokio::time::sleep(KEEP_ALIVE_EVERY).await;
                    let alive =
                        OfflineV1 { keep_alive: Some(KeepAlive { ack: Some(false) }), ..offline(KEEP_ALIVE) };
                    if sender.send(alive).await.is_err() {
                        return;
                    }
                }
            })
        };
        (sender, Receiver { rx, tasks: [reader, beat] })
    }
}

#[derive(Clone)]
pub struct Sender {
    inner: Arc<Mutex<(OwnedWriteHalf, Sealer)>>,
}

impl Sender {
    pub async fn send(&self, v1: OfflineV1) -> Result<(), Failure> {
        let mut inner = self.inner.clone().lock_owned().await;
        // In a task of its own: a stop in the middle must not leave half a frame on the wire, or
        // the other side could not read the cancel that follows.
        let written = tokio::spawn(async move {
            let (write, seal) = &mut *inner;
            let sealed = seal.seal(&frame(v1));
            write_raw(write, &sealed).await
        });
        match written.await {
            Ok(Ok(())) => Ok(()),
            Ok(Err(e)) => Err(bad(format!("the connection broke: {e}"))),
            Err(e) => Err(bad(e)),
        }
    }

    async fn chunk(
        &self,
        header: PayloadHeader,
        offset: i64,
        body: Vec<u8>,
        last: bool,
    ) -> Result<(), Failure> {
        self.send(OfflineV1 {
            payload_transfer: Some(PayloadTransfer {
                packet_type: Some(PACKET_DATA),
                header: Some(header),
                chunk: Some(PayloadChunk {
                    flags: Some(i32::from(last)),
                    offset: Some(offset),
                    body: Some(body),
                }),
                control: None,
            }),
            ..offline(PAYLOAD_TRANSFER)
        })
        .await
    }

    /// A small payload in one piece, and its end in a second, as Android does it.
    pub async fn bytes(&self, id: i64, data: Vec<u8>) -> Result<(), Failure> {
        let size = data.len() as i64;
        let header = PayloadHeader {
            id: Some(id),
            kind: Some(PAYLOAD_BYTES),
            total_size: Some(size),
            is_sensitive: Some(false),
        };
        self.chunk(header.clone(), 0, data, false).await?;
        self.chunk(header, size, Vec::new(), true).await
    }

    pub async fn sharing(&self, v1: FrameV1) -> Result<(), Failure> {
        let id = i64::from_le_bytes(random());
        self.bytes(id, Frame { version: Some(1), v1: Some(v1) }.encode_to_vec()).await
    }

    pub async fn file(
        &self,
        id: i64,
        total: u64,
        offset: u64,
        body: Vec<u8>,
        last: bool,
    ) -> Result<(), Failure> {
        let header = PayloadHeader {
            id: Some(id),
            kind: Some(PAYLOAD_FILE),
            total_size: Some(total as i64),
            is_sensitive: Some(false),
        };
        self.chunk(header, offset as i64, body, last).await
    }

    /// Tells the other side that the transfer is off, and closes this side.
    pub async fn call_off(&self) {
        let _ = tokio::time::timeout(Duration::from_secs(5), async {
            let _ = self.sharing(FrameV1 { kind: Some(CANCEL), ..Default::default() }).await;
            self.close().await;
        })
        .await;
    }

    /// Says goodbye and closes this side.
    pub async fn close(&self) {
        let _ =
            self.send(OfflineV1 { disconnection: Some(Disconnection {}), ..offline(DISCONNECTION) }).await;
        let _ = self.inner.lock().await.0.shutdown().await;
    }
}

#[derive(Debug)]
pub enum Incoming {
    Bytes {
        id: i64,
        data: Vec<u8>,
    },
    Chunk {
        id: i64,
        offset: i64,
        body: Vec<u8>,
        last: bool,
    },
    /// The other side gave this payload up.
    PayloadCancelled,
    /// The end: how the connection closed, in words.
    Closed(String),
}

pub struct Receiver {
    rx: mpsc::Receiver<Incoming>,
    tasks: [tokio::task::JoinHandle<()>; 2],
}

impl Drop for Receiver {
    fn drop(&mut self) {
        self.tasks.iter().for_each(|t| t.abort());
    }
}

impl Receiver {
    pub async fn next(&mut self) -> Incoming {
        self.rx.recv().await.unwrap_or_else(|| Incoming::Closed("closed".into()))
    }

    /// Reads on until the other side closes, for `limit` at most. Closing with data unread resets
    /// the connection, and the other side could lose the last words sent to it.
    pub async fn drain(&mut self, limit: Duration) {
        let _ =
            tokio::time::timeout(limit, async { while !matches!(self.next().await, Incoming::Closed(_)) {} })
                .await;
    }

    /// Something that is here already, without waiting.
    pub fn waiting(&mut self) -> Option<Incoming> {
        self.rx.try_recv().ok()
    }

    /// The next sharing frame of `kind`. A cancel ends the wait.
    pub async fn sharing(&mut self, kind: i32, limit: Duration) -> Result<FrameV1, Failure> {
        let wait = async {
            loop {
                match self.next().await {
                    Incoming::Bytes { data, .. } => {
                        let v1 = Frame::decode(&data[..]).map_err(bad)?.v1.unwrap_or_default();
                        match v1.kind {
                            Some(k) if k == kind => return Ok(v1),
                            Some(CANCEL) => return Err(Failure::Cancelled),
                            other => tracing::debug!("passed over sharing frame {other:?}"),
                        }
                    }
                    Incoming::PayloadCancelled => return Err(Failure::Cancelled),
                    Incoming::Closed(why) => return Err(bad(format!("the other device left: {why}"))),
                    Incoming::Chunk { .. } => return Err(bad("a file before it was agreed on")),
                }
            }
        };
        tokio::time::timeout(limit, wait).await.map_err(|_| Failure::NotAnswered)?
    }
}

/// True for the frame with which the other side calls the transfer off.
pub fn is_cancel(data: &[u8]) -> bool {
    Frame::decode(data).ok().and_then(|f| f.v1).is_some_and(|v| v.kind == Some(CANCEL))
}

async fn read_all(
    mut read: BufReader<OwnedReadHalf>,
    mut open: Opener,
    sender: Sender,
    tx: mpsc::Sender<Incoming>,
) {
    let mut pieces = Pieces::default();
    let why = loop {
        let raw = match tokio::time::timeout(SILENCE, read_raw(&mut read)).await {
            Err(_) => break "the other device went quiet".to_string(),
            Ok(Err(e)) if e.kind() == std::io::ErrorKind::UnexpectedEof => break "closed".into(),
            Ok(Err(e)) => break e.to_string(),
            Ok(Ok(raw)) => raw,
        };
        match open.open(&raw) {
            Err(why) => break why,
            Ok(frame) => match handle(frame.v1.unwrap_or_default(), &mut pieces, &sender).await {
                Ok(Next::Nothing) => {}
                Ok(Next::Tell(incoming)) => {
                    if tx.send(incoming).await.is_err() {
                        return;
                    }
                }
                Ok(Next::End) => break "closed".into(),
                Err(why) => break why,
            },
        }
    };
    let _ = tx.send(Incoming::Closed(why)).await;
}

/// Small payloads under way, at most a few at a time and of a sane size.
#[derive(Default)]
struct Pieces(HashMap<i64, Vec<u8>>);

impl Pieces {
    fn add(&mut self, id: i64, offset: i64, body: &[u8], last: bool) -> Result<Option<Vec<u8>>, String> {
        if self.0.len() > 16 && !self.0.contains_key(&id) {
            return Err("too many payloads at once".into());
        }
        let buffer = self.0.entry(id).or_default();
        if offset != buffer.len() as i64 {
            return Err(format!("a piece at {offset} where {} was due", buffer.len()));
        }
        if buffer.len() + body.len() > MAX_FRAME {
            return Err("a message that is too long".into());
        }
        buffer.extend_from_slice(body);
        Ok(if last { self.0.remove(&id) } else { None })
    }
}

enum Next {
    Nothing,
    Tell(Incoming),
    End,
}

async fn handle(v1: OfflineV1, pieces: &mut Pieces, sender: &Sender) -> Result<Next, String> {
    match v1.kind {
        Some(KEEP_ALIVE) => {
            if v1.keep_alive.and_then(|k| k.ack) != Some(true) {
                let answer =
                    OfflineV1 { keep_alive: Some(KeepAlive { ack: Some(true) }), ..offline(KEEP_ALIVE) };
                let _ = sender.send(answer).await;
            }
            Ok(Next::Nothing)
        }
        Some(DISCONNECTION) => Ok(Next::End),
        Some(PAYLOAD_TRANSFER) => {
            let transfer = v1.payload_transfer.ok_or("a transfer frame without a transfer")?;
            if transfer.packet_type == Some(PACKET_CONTROL) {
                return Ok(match transfer.control.and_then(|c| c.event) {
                    Some(1 | 2) => Next::Tell(Incoming::PayloadCancelled),
                    _ => Next::Nothing,
                });
            }
            let header = transfer.header.ok_or("a piece without a header")?;
            let Some(chunk) = transfer.chunk else { return Ok(Next::Nothing) };
            let id = header.id.ok_or("a piece without an id")?;
            let (offset, last) = (chunk.offset.unwrap_or(0), chunk.flags.unwrap_or(0) & 1 == 1);
            let body = chunk.body.unwrap_or_default();
            Ok(match header.kind {
                Some(PAYLOAD_FILE) => Next::Tell(Incoming::Chunk { id, offset, body, last }),
                Some(PAYLOAD_BYTES) => match pieces.add(id, offset, &body, last)? {
                    Some(data) => Next::Tell(Incoming::Bytes { id, data }),
                    None => Next::Nothing,
                },
                _ => Next::Nothing,
            })
        }
        other => {
            tracing::debug!("passed over frame {other:?}");
            Ok(Next::Nothing)
        }
    }
}
