//! Runs every protocol and keeps what the window shows: devices, transfers, offers and how each
//! protocol did so far.

use std::collections::BTreeMap;
use std::io::Write;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use glidesend_core::model::PROTOCOL_VERSION;
use glidesend_core::{
    load_or_create_tls_identity, DeviceType, DiscoveryEvent, DiscoveryService, FileSource, GlideSendClient,
    GlideSendError, GlideSendServer, IncomingSessionDecision, NetworkWatch, PeerDevice, ProtocolType,
    QueuedFile, RegisterDto, ServerConfig, ServerEvent, TransferTuningConfig, UploadProgressEvent,
    DEFAULT_MULTICAST_ADDR, DEFAULT_PORT,
};
use mdns_sd::ServiceDaemon;
use tokio::net::TcpListener;
use tokio::sync::{mpsc, oneshot, watch};
use tokio_util::sync::CancellationToken;

use crate::airplay::{self, Speaker, Takes};
use crate::event::*;
use crate::quickshare::{self, endpoint, What};

#[derive(Debug, Clone, PartialEq)]
pub struct Device {
    pub key: String,
    pub proto: Proto,
    pub name: String,
    pub model: String,
    pub address: String,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Stage {
    Waiting,
    Moving,
    Done,
    Failed(Failure),
}

#[derive(Debug, Clone, PartialEq)]
pub struct Transfer {
    pub id: String,
    pub proto: Proto,
    pub incoming: bool,
    pub peer: String,
    pub what: String,
    pub pin: Option<String>,
    pub total: u64,
    pub done: u64,
    pub stage: Stage,
    /// Bytes in a second, over the whole transfer.
    pub speed: f64,
    pub text: Option<String>,
    pub files: Vec<PathBuf>,
}

/// How one direction of one protocol did so far.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Tally {
    pub ok: u32,
    pub failed: u32,
    /// The best speed of a transfer long enough to tell, in bytes a second.
    pub best: f64,
    pub last_failure: Option<Failure>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Service {
    Starting,
    On(String),
    Off(String),
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct State {
    pub name: String,
    pub dir: PathBuf,
    pub services: BTreeMap<&'static str, Service>,
    pub devices: Vec<Device>,
    pub speakers: Vec<Speaker>,
    pub offers: Vec<Offer>,
    /// Newest first.
    pub transfers: Vec<Transfer>,
    pub tallies: BTreeMap<(&'static str, bool), Tally>,
    /// The code on screen for a phone to scan, and the transfer that waits for it.
    pub code: Option<(String, String)>,
}

struct Inner {
    state: Mutex<State>,
    changed: watch::Sender<u64>,
    answers: Mutex<BTreeMap<String, oneshot::Sender<bool>>>,
    stops: Mutex<BTreeMap<String, Arc<dyn Fn() + Send + Sync>>>,
    found: Mutex<BTreeMap<String, quickshare::Found>>,
    peers: Mutex<BTreeMap<String, PeerDevice>>,
    began: Mutex<BTreeMap<String, Instant>>,
    events: Events,
    local: Mutex<Option<(GlideSendClient, RegisterDto)>>,
    my_id: String,
    log: Mutex<Option<std::fs::File>>,
}

#[derive(Clone)]
pub struct Engine(Arc<Inner>);

pub struct Options {
    pub name: String,
    /// Where files go; the log lives here too.
    pub dir: PathBuf,
    pub config: PathBuf,
    pub local_send_port: u16,
}

impl Default for Options {
    fn default() -> Self {
        let downloads = dirs::download_dir()
            .or_else(|| dirs::home_dir().map(|h| h.join("Downloads")))
            .unwrap_or_else(std::env::temp_dir);
        Self {
            name: format!("{} Lab", computer_name()),
            dir: downloads.join("GlideSend Lab"),
            config: dirs::config_dir().unwrap_or_else(std::env::temp_dir).join("glidesend-lab"),
            local_send_port: DEFAULT_PORT,
        }
    }
}

fn computer_name() -> String {
    let said = |program: &str, args: &[&str]| -> Option<String> {
        let out = std::process::Command::new(program).args(args).output().ok()?;
        let name = String::from_utf8_lossy(&out.stdout).trim().to_string();
        (out.status.success() && !name.is_empty()).then_some(name)
    };
    let name = match std::env::consts::OS {
        "macos" => said("scutil", &["--get", "ComputerName"]),
        "windows" => std::env::var("COMPUTERNAME").ok(),
        _ => std::fs::read_to_string("/etc/hostname").ok().map(|n| n.trim().to_string()),
    };
    name.filter(|n| !n.is_empty()).unwrap_or_else(|| "GlideSend".into())
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

impl Engine {
    /// Starts everything. Call it inside a tokio runtime that lives as long as the app.
    pub fn start(options: Options) -> Self {
        let (events, mut rx) = mpsc::unbounded_channel();
        let state = State { name: options.name.clone(), dir: options.dir.clone(), ..State::default() };
        let _ = std::fs::create_dir_all(&options.dir);
        let log =
            std::fs::File::options().create(true).append(true).open(options.dir.join("lab-log.txt")).ok();
        let engine = Self(Arc::new(Inner {
            state: Mutex::new(state),
            changed: watch::channel(0).0,
            answers: Mutex::default(),
            stops: Mutex::default(),
            found: Mutex::default(),
            peers: Mutex::default(),
            began: Mutex::default(),
            events,
            local: Mutex::default(),
            my_id: endpoint::new_id(),
            log: Mutex::new(log),
        }));
        engine.log(format!(
            "--- GlideSend Lab {} on {} {}",
            env!("CARGO_PKG_VERSION"),
            std::env::consts::OS,
            std::env::consts::ARCH
        ));
        let this = engine.clone();
        tokio::spawn(async move {
            while let Some(event) = rx.recv().await {
                this.take(event);
            }
        });
        for proto in Proto::ALL {
            engine.service(proto, Service::Starting);
        }
        engine.service(
            Proto::AirDrop,
            if crate::airdrop::HERE {
                Service::On("macOS".into())
            } else {
                Service::Off("needs Apple's Wi-Fi link".into())
            },
        );
        tokio::spawn(engine.clone().quick_share(options.dir.clone()));
        tokio::spawn(engine.clone().local_send(options));
        engine
    }

    pub fn state(&self) -> State {
        lock(&self.0.state).clone()
    }

    /// Tells when something on screen changed.
    pub fn watch(&self) -> watch::Receiver<u64> {
        self.0.changed.subscribe()
    }

    fn change(&self, with: impl FnOnce(&mut State)) {
        with(&mut lock(&self.0.state));
        self.0.changed.send_modify(|n| *n += 1);
    }

    pub fn log(&self, line: impl AsRef<str>) {
        let line = line.as_ref();
        tracing::info!("{line}");
        if let Some(file) = &mut *lock(&self.0.log) {
            let now = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_secs();
            let (h, m, s) = (now / 3600 % 24, now / 60 % 60, now % 60);
            let _ = writeln!(file, "{h:02}:{m:02}:{s:02} UTC  {line}");
        }
    }

    fn service(&self, proto: Proto, service: Service) {
        self.log(format!("{}: {service:?}", proto.name()));
        self.change(|s| {
            s.services.insert(proto.name(), service);
        });
    }

    fn take(&self, event: Event) {
        match event {
            Event::Offered(offer, answer) => {
                self.log(format!(
                    "{}: {} offers {} file(s), {} bytes, text: {}, pin {:?}",
                    offer.proto.name(),
                    offer.from,
                    offer.files.len(),
                    offer.total(),
                    offer.text.is_some(),
                    offer.pin
                ));
                lock(&self.0.answers).insert(offer.id.clone(), answer);
                let what = describe(&offer.files, offer.text.as_deref());
                self.change(|s| {
                    s.transfers.insert(
                        0,
                        Transfer {
                            id: offer.id.clone(),
                            proto: offer.proto,
                            incoming: true,
                            peer: offer.from.clone(),
                            what,
                            pin: offer.pin.clone(),
                            total: offer.total(),
                            done: 0,
                            stage: Stage::Waiting,
                            speed: 0.0,
                            text: None,
                            files: vec![],
                        },
                    );
                    s.offers.push(offer);
                });
            }
            Event::Started { id, total, .. } => {
                lock(&self.0.began).insert(id.clone(), Instant::now());
                self.transfer(&id, |t| {
                    t.stage = Stage::Moving;
                    t.total = total;
                });
            }
            Event::Pin { id, pin } => self.transfer(&id, |t| t.pin = Some(pin)),
            Event::Progress { id, done } => {
                let began = *lock(&self.0.began).entry(id.clone()).or_insert_with(Instant::now);
                self.transfer(&id, |t| {
                    t.done = done;
                    t.stage = Stage::Moving;
                    t.speed = done as f64 / began.elapsed().as_secs_f64().max(0.05);
                });
            }
            Event::Finished { id, result } => self.finished(&id, result),
        }
    }

    fn transfer(&self, id: &str, with: impl FnOnce(&mut Transfer)) {
        self.change(|s| {
            if let Some(t) = s.transfers.iter_mut().find(|t| t.id == id) {
                with(t);
            }
        });
    }

    fn finished(&self, id: &str, result: Result<Outcome, Failure>) {
        lock(&self.0.answers).remove(id);
        lock(&self.0.stops).remove(id);
        let took = lock(&self.0.began).remove(id).map(|b| b.elapsed().as_secs_f64());
        let mut line = None;
        self.change(|s| {
            s.offers.retain(|o| o.id != id);
            if s.code.as_ref().is_some_and(|c| c.0 == id) {
                s.code = None;
            }
            let Some(t) = s.transfers.iter_mut().find(|t| t.id == id) else { return };
            let tally = s.tallies.entry((t.proto.name(), t.incoming)).or_default();
            match result {
                Ok(out) => {
                    t.stage = Stage::Done;
                    t.done = out.bytes.max(t.done);
                    // Half a megabyte is over too soon to tell a speed.
                    if let Some(took) = took.filter(|_| out.bytes > 500_000) {
                        t.speed = out.bytes as f64 / took.max(0.001);
                        tally.best = tally.best.max(t.speed);
                    } else {
                        t.speed = 0.0;
                    }
                    t.text = out.text;
                    t.files = out.files;
                    tally.ok += 1;
                    line = Some(format!(
                        "{}: {} {} OK, {} bytes in {:.1} s ({:.1} MB/s)",
                        t.proto.name(),
                        if t.incoming { "from" } else { "to" },
                        t.peer,
                        out.bytes,
                        took.unwrap_or(0.0),
                        t.speed / 1e6
                    ));
                }
                Err(why) => {
                    line = Some(format!(
                        "{}: {} {} FAILED after {} bytes: {why}",
                        t.proto.name(),
                        if t.incoming { "from" } else { "to" },
                        t.peer,
                        t.done
                    ));
                    t.stage = Stage::Failed(why.clone());
                    // A person's own choice says nothing about the protocol.
                    if !matches!(
                        why,
                        Failure::Rejected | Failure::RejectedHere | Failure::Cancelled | Failure::NotScanned
                    ) {
                        tally.failed += 1;
                        tally.last_failure = Some(why);
                    }
                }
            }
        });
        if let Some(line) = line {
            self.log(line);
        }
    }

    pub fn answer(&self, id: &str, yes: bool) {
        if let Some(answer) = lock(&self.0.answers).remove(id) {
            let _ = answer.send(yes);
        }
        self.change(|s| s.offers.retain(|o| o.id != id));
    }

    pub fn stop(&self, id: &str) {
        let stop = lock(&self.0.stops).get(id).cloned();
        if let Some(stop) = stop {
            stop();
        }
    }

    // ---- Quick Share, and AirPlay's list, on one mDNS service

    async fn quick_share(self, dir: PathBuf) {
        let mdns = match ServiceDaemon::new() {
            Ok(mdns) => mdns,
            Err(e) => {
                self.service(Proto::QuickShare, Service::Off(e.to_string()));
                return self.service(Proto::AirPlay, Service::Off(e.to_string()));
            }
        };
        let stop = CancellationToken::new();
        match TcpListener::bind((Ipv4Addr::UNSPECIFIED, 0)).await {
            Ok(listener) => {
                let port = listener.local_addr().map(|a| a.port()).unwrap_or_default();
                let info = endpoint::EndpointInfo::computer(&self.state().name);
                match quickshare::announce(&mdns, &self.0.my_id, &info, port) {
                    Ok(_) => self.service(Proto::QuickShare, Service::On(format!("port {port}"))),
                    Err(e) => self.service(Proto::QuickShare, Service::Off(e)),
                }
                tokio::spawn(quickshare::serve(listener, dir, self.0.events.clone(), stop.clone()));
            }
            Err(e) => self.service(Proto::QuickShare, Service::Off(e.to_string())),
        }
        self.service(Proto::AirPlay, Service::On("looking".into()));
        let speakers = self.clone();
        tokio::spawn(airplay::browse(mdns.clone(), stop.clone(), move |seen| match seen {
            Ok(speaker) => {
                speakers.change(|s| {
                    // One device can announce both a sound and a screen: the sound says more.
                    if speaker.takes != Takes::Sound
                        && s.speakers
                            .iter()
                            .any(|o| o.name == speaker.name && o.id != speaker.id && o.id.contains('@'))
                    {
                        return;
                    }
                    s.speakers
                        .retain(|o| o.id != speaker.id && (o.name != speaker.name || o.id.contains('@')));
                    s.speakers.push(speaker);
                    s.speakers.sort_by(|a, b| a.name.cmp(&b.name));
                });
            }
            Err(id) => speakers.change(|s| s.speakers.retain(|o| o.id != id)),
        }));
        let this = self.clone();
        quickshare::browse(mdns, stop, move |seen| match seen {
            quickshare::Seen::Here(found) if found.id != this.0.my_id => {
                let key = format!("qs:{}", found.id);
                let fresh = lock(&this.0.found).insert(key.clone(), found.clone()).as_ref() != Some(&found);
                if fresh {
                    this.log(format!(
                        "Quick Share: sees {:?} at {:?} (kind {}, code answer: {})",
                        found.info.name,
                        found.addresses,
                        found.info.kind,
                        found.info.qr.is_some()
                    ));
                }
                this.0.changed.send_modify(|n| *n += 1);
                // One that hides its name is there only for the code it scanned.
                let Some(name) = found.info.name.clone() else { return };
                let model = match found.info.kind {
                    endpoint::PHONE => "phone",
                    endpoint::TABLET => "tablet",
                    endpoint::COMPUTER => "computer",
                    _ => "",
                };
                let address = found.addresses[0].to_string();
                this.device(Device { key, proto: Proto::QuickShare, name, model: model.into(), address });
            }
            quickshare::Seen::Here(_) => {}
            quickshare::Seen::Gone(id) => {
                let key = format!("qs:{id}");
                lock(&this.0.found).remove(&key);
                this.change(|s| s.devices.retain(|d| d.key != key));
            }
        })
        .await;
    }

    fn device(&self, device: Device) {
        let known = lock(&self.0.state).devices.contains(&device);
        if known {
            return;
        }
        self.change(|s| {
            s.devices.retain(|d| d.key != device.key);
            s.devices.push(device);
            s.devices.sort_by(|a, b| (a.proto.name(), &a.name).cmp(&(b.proto.name(), &b.name)));
        });
    }

    fn begin(&self, proto: Proto, peer: &str, what: &What) -> String {
        let id = uuid::Uuid::new_v4().to_string();
        let (total, what) = match what {
            What::Files(paths) => {
                let files: Vec<(String, u64)> = paths
                    .iter()
                    .map(|p| {
                        let name = p.file_name().unwrap_or_default().to_string_lossy().into_owned();
                        (name, p.metadata().map(|m| m.len()).unwrap_or(0))
                    })
                    .collect();
                (files.iter().map(|f| f.1).sum(), describe(&files, None))
            }
            What::Text(text) => (text.len() as u64, describe(&[], Some(text))),
        };
        self.log(format!("{}: sending {total} bytes to {peer}", proto.name()));
        let transfer = Transfer {
            id: id.clone(),
            proto,
            incoming: false,
            peer: peer.into(),
            what,
            pin: None,
            total,
            done: 0,
            stage: Stage::Waiting,
            speed: 0.0,
            text: None,
            files: vec![],
        };
        self.change(|s| s.transfers.insert(0, transfer));
        id
    }

    fn token(&self, id: &str) -> CancellationToken {
        let token = CancellationToken::new();
        let stop = token.clone();
        lock(&self.0.stops).insert(id.into(), Arc::new(move || stop.cancel()));
        token
    }

    /// Sends to a device of the list. Call it inside the runtime.
    pub fn send(&self, key: &str, what: What) {
        let found = lock(&self.0.found).get(key).cloned();
        let peer = lock(&self.0.peers).get(key).cloned();
        if let Some(found) = found {
            let peer = found.info.name.clone().unwrap_or_default();
            let id = self.begin(Proto::QuickShare, &peer, &what);
            let (this, stop) = (self.clone(), self.token(&id));
            tokio::spawn(async move {
                this.quick_share_to(&id, &found.addresses, &what, None, &stop).await;
            });
        } else if let Some(peer) = peer {
            let id = self.begin(Proto::LocalSend, &peer.alias, &what);
            // On a thread of its own: the compiler cannot tell that the send may move between them.
            let (this, runtime) = (self.clone(), tokio::runtime::Handle::current());
            tokio::task::spawn_blocking(move || runtime.block_on(this.local_send_to(id, peer, what)));
        }
    }

    /// Sends to an address typed by hand (Quick Share).
    pub fn send_to_address(&self, address: SocketAddr, what: What) {
        let id = self.begin(Proto::QuickShare, &address.to_string(), &what);
        let (this, stop) = (self.clone(), self.token(&id));
        tokio::spawn(async move { this.quick_share_to(&id, &[address], &what, None, &stop).await });
    }

    async fn quick_share_to(
        &self,
        id: &str,
        addresses: &[SocketAddr],
        what: &What,
        code: Option<&endpoint::QrCode>,
        stop: &CancellationToken,
    ) {
        let name = self.state().name;
        let job = quickshare::Job { id, my_name: &name, what, code, events: &self.0.events, stop };
        let result = quickshare::send(addresses, job).await;
        let _ = self.0.events.send(Event::Finished { id: id.into(), result });
    }

    /// Shows a code and sends to the phone that scans it.
    pub fn send_by_code(&self, what: What) {
        let code = endpoint::QrCode::new();
        let id = self.begin(Proto::QuickShare, "QR", &what);
        let stop = self.token(&id);
        self.change(|s| s.code = Some((id.clone(), code.url.clone())));
        let this = self.clone();
        tokio::spawn(async move {
            let mut changed = this.watch();
            let scanned = async {
                loop {
                    let hit = lock(&this.0.found)
                        .values()
                        .find_map(|f| Some((code.matches(&f.info)?, f.addresses.clone())));
                    if let Some(hit) = hit {
                        return hit;
                    }
                    let _ = changed.changed().await;
                }
            };
            let hit = tokio::select! {
                hit = scanned => Ok(hit),
                () = stop.cancelled() => Err(Failure::Cancelled),
                () = tokio::time::sleep(Duration::from_secs(180)) => Err(Failure::NotScanned),
            };
            match hit {
                Ok((name, addresses)) => {
                    this.log(format!("Quick Share: {name} scanned the code"));
                    this.change(|s| s.code = None);
                    this.transfer(&id, |t| t.peer = name);
                    this.quick_share_to(&id, &addresses, &what, Some(&code), &stop).await;
                }
                Err(why) => {
                    let _ = this.0.events.send(Event::Finished { id, result: Err(why) });
                }
            }
        });
    }

    // ---- AirPlay and AirDrop

    /// Plays a file, or the chime without one, on a speaker of the list.
    pub fn play(&self, speaker: Speaker, file: Option<PathBuf>) {
        let id = self.begin(Proto::AirPlay, &speaker.name, &What::Files(file.iter().cloned().collect()));
        let (this, stop) = (self.clone(), self.token(&id));
        tokio::spawn(async move {
            let sound = tokio::task::spawn_blocking(move || match file {
                Some(path) => airplay::decode(&path),
                None => Ok(airplay::chime()),
            })
            .await
            .unwrap_or_else(|_| Err(Failure::Other("this sound file cannot be read".into())));
            let result = match sound {
                Err(why) => Err(why),
                Ok(pcm) => {
                    let seconds = pcm.len() as u64 / 2 / u64::from(airplay::RATE);
                    this.transfer(&id, |t| {
                        t.stage = Stage::Moving;
                        t.total = seconds.max(1);
                    });
                    let step = |done| this.transfer(&id, |t| t.done = done);
                    airplay::play(&speaker, &pcm, 0.5, &stop, step).await
                }
            };
            let _ = this.0.events.send(Event::Finished { id, result: result.map(|()| Outcome::default()) });
        });
    }

    /// Hands files to the Mac's AirDrop. Call it on the main thread.
    pub fn air_drop(&self, files: Vec<PathBuf>) {
        let id = self.begin(Proto::AirDrop, "AirDrop", &What::Files(files.clone()));
        let events = self.0.events.clone();
        crate::airdrop::send(&files, move |result| {
            let result = result.map(|()| Outcome { files: vec![], ..Outcome::default() });
            let _ = events.send(Event::Finished { id, result });
        });
    }

    // ---- LocalSend, by GlideSend's engine

    async fn local_send(self, options: Options) {
        if let Err(why) = self.clone().local_send_now(options).await {
            self.service(Proto::LocalSend, Service::Off(why));
        }
    }

    async fn local_send_now(self, options: Options) -> Result<(), String> {
        let identity = load_or_create_tls_identity(&options.config).map_err(|e| e.to_string())?;
        // GlideSend or LocalSend on the same computer may hold the usual port.
        let port = (options.local_send_port..options.local_send_port + 10)
            .find(|p| std::net::TcpListener::bind((Ipv4Addr::UNSPECIFIED, *p)).is_ok())
            .ok_or("no free port")?;
        let me = RegisterDto {
            alias: options.name.clone(),
            version: PROTOCOL_VERSION.into(),
            device_model: Some("GlideSend Lab".into()),
            device_type: Some(DeviceType::Desktop),
            fingerprint: identity.fingerprint.clone(),
            port,
            protocol: ProtocolType::Https,
            download: false,
        };
        let tuning = TransferTuningConfig::default();
        let client =
            GlideSendClient::new(tuning.clone(), Some(identity.clone())).map_err(|e| e.to_string())?;
        *lock(&self.0.local) = Some((client.clone(), me.clone()));
        let (tx, rx) = mpsc::unbounded_channel();
        let server = GlideSendServer::new(
            ServerConfig {
                bind_addr: SocketAddr::new(IpAddr::V4(Ipv4Addr::UNSPECIFIED), port),
                destination_dir: options.dir,
                documents: None,
                self_info: me.clone(),
                pin: None,
                auto_accept: false,
                tuning,
                tls_identity: Some(identity),
                session_idle_timeout: Duration::from_secs(60),
            },
            tx,
        );
        tokio::spawn(self.clone().local_send_events(rx));
        tokio::spawn(self.clone().local_send_discovery(me, client));
        self.service(Proto::LocalSend, Service::On(format!("port {port}")));
        server.serve().await.map_err(|e| e.to_string())
    }

    async fn local_send_discovery(self, me: RegisterDto, client: GlideSendClient) {
        let (tx, mut rx) = mpsc::unbounded_channel();
        let this = self.clone();
        let my_fingerprint = me.fingerprint.clone();
        tokio::spawn(async move {
            while let Some(DiscoveryEvent::PeerDiscovered(peer)) = rx.recv().await {
                if peer.fingerprint != my_fingerprint {
                    this.peer(peer);
                }
            }
        });
        let mut networks = NetworkWatch::new();
        let mut running: Option<tokio::task::JoinHandle<()>> = None;
        let mut start = true;
        loop {
            if start {
                if let Some(task) = running.take() {
                    task.abort();
                    let _ = task.await;
                }
                match DiscoveryService::bind(DEFAULT_MULTICAST_ADDR, DEFAULT_PORT, me.clone()) {
                    Ok(found) => running = Some(tokio::spawn(found.run_loop(tx.clone(), client.clone()))),
                    Err(e) => tracing::warn!("LocalSend: cannot look for devices: {e}"),
                }
            }
            tokio::time::sleep(Duration::from_secs(4)).await;
            let woke = networks.woke(Duration::from_secs(4));
            start =
                networks.note(NetworkWatch::networks(), woke, Instant::now()).is_some() || running.is_none();
        }
    }

    fn peer(&self, peer: PeerDevice) {
        let key = format!("ls:{}", peer.fingerprint);
        let device = Device {
            key: key.clone(),
            proto: Proto::LocalSend,
            name: peer.alias.clone(),
            model: peer.device_model.clone().unwrap_or_default(),
            address: format!("{}:{}", peer.ip, peer.port),
        };
        lock(&self.0.peers).insert(key, peer);
        self.device(device);
    }

    async fn local_send_events(self, mut rx: mpsc::UnboundedReceiver<ServerEvent>) {
        struct Coming {
            files: BTreeMap<String, (u64, bool)>,
            saved: Vec<PathBuf>,
        }
        let mut coming: BTreeMap<String, Coming> = BTreeMap::new();
        let events = self.0.events.clone();
        while let Some(event) = rx.recv().await {
            match event {
                ServerEvent::PeerRegistered(peer) => self.peer(peer),
                ServerEvent::IncomingTransferRequest { session_id, peer, files, decision_tx, .. } => {
                    let message = match &files[..] {
                        [only] if only.file_type.starts_with("text/") => only.preview.clone(),
                        _ => None,
                    };
                    let offer = Offer {
                        id: session_id.clone(),
                        proto: Proto::LocalSend,
                        from: peer.alias.clone(),
                        pin: None,
                        files: if message.is_some() {
                            vec![]
                        } else {
                            files.iter().map(|f| (f.file_name.clone(), f.size)).collect()
                        },
                        text: message.as_ref().map(|t| t.chars().take(60).collect()),
                    };
                    let (tx, answer) = oneshot::channel();
                    let _ = events.send(Event::Offered(offer, tx));
                    let events = events.clone();
                    tokio::spawn(async move {
                        let yes = matches!(
                            tokio::time::timeout(Duration::from_secs(60), answer).await,
                            Ok(Ok(true))
                        );
                        let _ = decision_tx.send(match yes {
                            true => IncomingSessionDecision::AcceptAll,
                            false => IncomingSessionDecision::Reject,
                        });
                        // A message is over with its answer; a refusal ends anything.
                        let result = match (yes, message) {
                            (false, _) => Err(Failure::RejectedHere),
                            (true, Some(text)) => {
                                Ok(Outcome { bytes: text.len() as u64, text: Some(text), files: vec![] })
                            }
                            (true, None) => return,
                        };
                        let _ = events.send(Event::Finished { id: session_id, result });
                    });
                }
                ServerEvent::SessionStarted { session_id, peer, files, .. } => {
                    let total = files.iter().map(|f| f.size).sum();
                    let all = files.iter().map(|f| (f.id.clone(), (0, false))).collect();
                    coming.insert(session_id.clone(), Coming { files: all, saved: vec![] });
                    let _ = events.send(Event::Started {
                        id: session_id,
                        proto: Proto::LocalSend,
                        incoming: true,
                        peer: peer.alias,
                        total,
                    });
                }
                ServerEvent::FileProgress { session_id, file_id, received_bytes, .. } => {
                    if let Some(session) = coming.get_mut(&session_id) {
                        session.files.entry(file_id).or_default().0 = received_bytes;
                        let done = session.files.values().map(|f| f.0).sum();
                        let _ = events.send(Event::Progress { id: session_id, done });
                    }
                }
                ServerEvent::FileCompleted { session_id, file_id, saved_path } => {
                    if let Some(session) = coming.get_mut(&session_id) {
                        session.files.entry(file_id).or_default().1 = true;
                        session.saved.push(saved_path);
                        if session.files.values().all(|f| f.1) {
                            let session = coming.remove(&session_id).expect("just used");
                            let bytes = session.files.values().map(|f| f.0).sum();
                            let outcome = Outcome { files: session.saved, text: None, bytes };
                            let _ = events.send(Event::Finished { id: session_id, result: Ok(outcome) });
                        }
                    }
                }
                ServerEvent::FileNotSaved { session_id, reason, .. } => {
                    if coming.remove(&session_id).is_some() {
                        let result = Err(Failure::Other(format!("not saved: {reason:?}")));
                        let _ = events.send(Event::Finished { id: session_id, result });
                    }
                }
                ServerEvent::NoRoom { session_id, .. } => {
                    let _ = events.send(Event::Finished { id: session_id, result: Err(Failure::NoSpace) });
                }
                ServerEvent::SessionCancelled { session_id } | ServerEvent::SessionStopped { session_id } => {
                    coming.remove(&session_id);
                    let _ = events.send(Event::Finished { id: session_id, result: Err(Failure::Cancelled) });
                }
                _ => {}
            }
        }
    }

    async fn local_send_to(self, id: String, peer: PeerDevice, what: What) {
        let finish = |result| {
            let _ = self.0.events.send(Event::Finished { id: id.clone(), result });
        };
        let Some((client, me)) = lock(&self.0.local).clone() else {
            return finish(Err(Failure::Other("LocalSend is off".into())));
        };
        let (mut queued, mut total) = (Vec::new(), 0);
        match &what {
            What::Files(paths) => {
                for path in paths {
                    let size = match path.metadata() {
                        Ok(meta) => meta.len(),
                        Err(e) => return finish(Err(e.into())),
                    };
                    total += size;
                    queued.push(QueuedFile::new(FileSource::Path {
                        path: path.clone(),
                        display_name: path.file_name().unwrap_or_default().to_string_lossy().into_owned(),
                        size,
                        mime_type: mime_guess::from_path(path).first_or_octet_stream().to_string(),
                    }));
                }
            }
            What::Text(text) => {
                total = text.len() as u64;
                queued.push(QueuedFile::new(FileSource::Bytes {
                    data: text.clone().into(),
                    display_name: "message.txt".into(),
                    mime_type: "text/plain".into(),
                }));
            }
        }
        let cancel = Arc::new(AtomicBool::new(false));
        let flag = cancel.clone();
        lock(&self.0.stops).insert(id.clone(), Arc::new(move || flag.store(true, Ordering::SeqCst)));
        let (tx, mut rx) = mpsc::unbounded_channel();
        let (events, moving) = (self.0.events.clone(), id.clone());
        let progress = tokio::spawn(async move {
            let mut files: BTreeMap<String, u64> = BTreeMap::new();
            while let Some(event) = rx.recv().await {
                if let UploadProgressEvent::FileProgress { file_id, sent_bytes, .. } = event {
                    files.insert(file_id, sent_bytes);
                    let _ = events.send(Event::Progress { id: moving.clone(), done: files.values().sum() });
                }
            }
        });
        let result = client.send_files(&me, &peer, queued, None, cancel.clone(), Some(tx)).await;
        let _ = progress.await;
        finish(match result {
            Ok(()) => Ok(Outcome { files: vec![], text: None, bytes: total }),
            Err(GlideSendError::Cancelled) => Err(Failure::Cancelled),
            Err(_) if cancel.load(Ordering::SeqCst) => Err(Failure::Cancelled),
            Err(GlideSendError::Rejected) => Err(Failure::Rejected),
            Err(GlideSendError::NoAnswer) => Err(Failure::NotAnswered),
            Err(GlideSendError::InsufficientStorage(_)) => Err(Failure::NoSpace),
            Err(e) => Err(Failure::Other(e.to_string())),
        });
    }
}

fn describe(files: &[(String, u64)], text: Option<&str>) -> String {
    match (files, text) {
        ([], Some(text)) => text.chars().take(60).collect(),
        ([], None) => String::new(),
        ([one], _) => one.0.clone(),
        ([first, rest @ ..], _) => format!("{} +{}", first.0, rest.len()),
    }
}
