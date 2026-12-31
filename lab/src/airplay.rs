//! AirPlay: what the speakers and TVs around say they can do, and sound to those that take the
//! first AirPlay (RAOP) without encryption: 44.1 kHz stereo in uncompressed ALAC frames.
//!
//! Apple TVs, HomePods, Macs and most TVs ask for AirPlay 2's pairing, which this app does not
//! have. They are listed, marked as such.

use std::collections::VecDeque;
use std::net::{IpAddr, SocketAddr};
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use mdns_sd::{ServiceDaemon, ServiceEvent, TxtProperties};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::{TcpStream, UdpSocket};
use tokio::sync::Mutex;
use tokio::time::Instant;
use tokio_util::sync::CancellationToken;

use crate::event::Failure;

const SOUND: &str = "_raop._tcp.local.";
const SCREEN: &str = "_airplay._tcp.local.";
pub const RATE: u32 = 44_100;
const FRAMES: usize = 352;
/// The receiver plays this much behind what arrives.
const LATENCY: u32 = RATE * 2;

#[derive(Debug, Clone, PartialEq)]
pub enum Takes {
    /// Sound from this app.
    Sound,
    /// Not from this app, and why.
    No(&'static str),
}

#[derive(Debug, Clone, PartialEq)]
pub struct Speaker {
    pub id: String,
    pub name: String,
    pub model: String,
    pub address: SocketAddr,
    pub takes: Takes,
}

fn takes(txt: &TxtProperties) -> Takes {
    let list = |key: &str| -> Vec<String> {
        txt.get_property_val_str(key).unwrap_or("").split(',').map(|v| v.trim().to_string()).collect()
    };
    if txt.get_property_val_str("pw").is_some_and(|v| v == "true" || v == "1") {
        return Takes::No("password");
    }
    // et: encryption types (0: none). cn: codecs (1: ALAC).
    if !list("et").iter().any(|v| v == "0") {
        return Takes::No("pairing");
    }
    if !list("cn").iter().any(|v| v == "1") {
        return Takes::No("codec");
    }
    Takes::Sound
}

fn speaker(service: &mdns_sd::ResolvedService) -> Option<Speaker> {
    let txt = &service.txt_properties;
    let ip = service.addresses.iter().map(|a| a.to_ip_addr()).find(IpAddr::is_ipv4)?;
    let address = SocketAddr::new(ip, service.port);
    if let Some(instance) = service.fullname.strip_suffix(SOUND) {
        let instance = instance.trim_end_matches('.');
        let name = instance.split_once('@').map_or(instance, |(_, name)| name);
        let model = txt.get_property_val_str("am").unwrap_or_default().to_string();
        return Some(Speaker { id: instance.into(), name: name.into(), model, address, takes: takes(txt) });
    }
    // Screens that announce no sound of the first AirPlay.
    let instance = service.fullname.strip_suffix(SCREEN)?.trim_end_matches('.');
    let model = txt.get_property_val_str("model").unwrap_or_default().to_string();
    Some(Speaker { id: instance.into(), name: instance.into(), model, address, takes: Takes::No("pairing") })
}

/// Tells `seen` about every AirPlay device: `Err` with its id when it leaves.
pub async fn browse(
    mdns: ServiceDaemon,
    stop: CancellationToken,
    mut seen: impl FnMut(Result<Speaker, String>),
) {
    let (Ok(sound), Ok(screen)) = (mdns.browse(SOUND), mdns.browse(SCREEN)) else { return };
    loop {
        let event = tokio::select! {
            event = sound.recv_async() => event,
            event = screen.recv_async() => event,
            () = stop.cancelled() => return,
        };
        match event {
            Ok(ServiceEvent::ServiceResolved(service)) => {
                if let Some(speaker) = speaker(&service) {
                    seen(Ok(speaker));
                }
            }
            Ok(ServiceEvent::ServiceRemoved(kind, name)) => {
                let id = name.strip_suffix(&kind[..]).unwrap_or(&name).trim_end_matches('.');
                seen(Err(id.into()));
            }
            Ok(_) => {}
            Err(_) => return,
        }
    }
}

/// Sound ready to send: 44.1 kHz, left and right in turns.
pub type Pcm = Vec<i16>;

/// Three short notes, for a speaker's first try.
pub fn chime() -> Pcm {
    let mut out = Vec::new();
    for (i, pitch) in [523.25f32, 659.25, 783.99, 1046.5].into_iter().enumerate() {
        let frames = if i == 3 { RATE } else { RATE / 3 };
        for n in 0..frames {
            let t = n as f32 / RATE as f32;
            let fade = (t * 60.0).min(1.0) * (-3.5 * t).exp();
            let value = ((t * pitch * std::f32::consts::TAU).sin() * fade * 12_000.0) as i16;
            out.extend_from_slice(&[value, value]);
        }
    }
    out
}

/// Reads a sound file, whole, at the rate and shape speakers take.
pub fn decode(path: &Path) -> Result<Pcm, Failure> {
    use symphonia::core::{
        audio::SampleBuffer, codecs::DecoderOptions, formats::FormatOptions, io::MediaSourceStream,
        meta::MetadataOptions, probe::Hint,
    };
    let other =
        |e: symphonia::core::errors::Error| Failure::Other(format!("this sound file cannot be read: {e}"));
    let source = MediaSourceStream::new(Box::new(std::fs::File::open(path)?), Default::default());
    let mut hint = Hint::new();
    if let Some(ext) = path.extension().and_then(|e| e.to_str()) {
        hint.with_extension(ext);
    }
    let mut format = symphonia::default::get_probe()
        .format(&hint, source, &FormatOptions::default(), &MetadataOptions::default())
        .map_err(other)?
        .format;
    let track = format.default_track().ok_or_else(|| Failure::Other("no sound in this file".into()))?;
    let id = track.id;
    let mut decoder = symphonia::default::get_codecs()
        .make(&track.codec_params, &DecoderOptions::default())
        .map_err(other)?;
    let (mut out, mut rate) = (Vec::new(), RATE);
    // Fifteen minutes are enough for a try, and about 160 MB.
    let limit = RATE as usize * 2 * 60 * 15;
    while let Ok(packet) = format.next_packet() {
        if packet.track_id() != id {
            continue;
        }
        let sound = match decoder.decode(&packet) {
            Ok(sound) => sound,
            Err(symphonia::core::errors::Error::DecodeError(_)) => continue,
            Err(e) => return Err(other(e)),
        };
        let spec = *sound.spec();
        rate = spec.rate;
        let channels = spec.channels.count().max(1);
        let mut samples = SampleBuffer::<i16>::new(sound.capacity() as u64, spec);
        samples.copy_interleaved_ref(sound);
        for frame in samples.samples().chunks_exact(channels) {
            out.extend_from_slice(&[frame[0], *frame.get(1).unwrap_or(&frame[0])]);
        }
        if out.len() >= limit {
            break;
        }
    }
    if out.is_empty() {
        return Err(Failure::Other("no sound in this file".into()));
    }
    Ok(if rate == RATE { out } else { resample(&out, rate) })
}

/// Straight lines between samples: plain, and good enough to hear whether a speaker plays.
fn resample(from: &[i16], rate: u32) -> Pcm {
    let frames = from.len() / 2;
    let wanted = (frames as u64 * u64::from(RATE) / u64::from(rate.max(1))) as usize;
    let mut out = Vec::with_capacity(wanted * 2);
    for n in 0..wanted {
        let at = n as f64 * f64::from(rate) / f64::from(RATE);
        let (i, part) = (at as usize, at.fract());
        let next = (i + 1).min(frames - 1);
        for side in 0..2 {
            let (a, b) = (f64::from(from[i * 2 + side]), f64::from(from[next * 2 + side]));
            out.push((a + (b - a) * part) as i16);
        }
    }
    out
}

/// An ALAC frame that carries its samples as they are.
fn alac(pcm: &[i16]) -> Vec<u8> {
    struct Bits(Vec<u8>, u32);
    impl Bits {
        fn put(&mut self, value: u32, count: u32) {
            for i in (0..count).rev() {
                if self.1 == 0 {
                    self.0.push(0);
                }
                let bit = (value >> i) & 1;
                *self.0.last_mut().expect("just pushed") |= (bit as u8) << (7 - self.1);
                self.1 = (self.1 + 1) % 8;
            }
        }
    }
    let mut bits = Bits(Vec::with_capacity(pcm.len() * 2 + 16), 0);
    bits.put(1, 3); // two channels
    bits.put(0, 4);
    bits.put(0, 12);
    bits.put(1, 1); // the length follows
    bits.put(0, 2);
    bits.put(1, 1); // not compressed
    bits.put((pcm.len() / 2) as u32, 32);
    for sample in pcm {
        bits.put(u32::from(*sample as u16), 16);
    }
    bits.put(7, 3); // the end
    bits.0
}

/// Seconds since 1900 and their fraction, as the receiver's clock wants them.
fn ntp() -> [u8; 8] {
    let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default();
    let seconds = (now.as_secs() + 2_208_988_800) as u32;
    let fraction = ((u64::from(now.subsec_nanos()) << 32) / 1_000_000_000) as u32;
    let mut out = [0; 8];
    out[..4].copy_from_slice(&seconds.to_be_bytes());
    out[4..].copy_from_slice(&fraction.to_be_bytes());
    out
}

struct Rtsp {
    stream: BufReader<TcpStream>,
    url: String,
    seq: u32,
    session: Option<String>,
    instance: String,
}

struct Answer {
    headers: Vec<(String, String)>,
}

impl Answer {
    fn get(&self, name: &str) -> Option<&str> {
        self.headers.iter().find(|(n, _)| n.eq_ignore_ascii_case(name)).map(|(_, v)| &v[..])
    }

    fn port(&self, name: &str) -> Option<u16> {
        self.get("Transport")?
            .split(';')
            .find_map(|part| part.trim().strip_prefix(name)?.strip_prefix('=')?.parse().ok())
    }
}

impl Rtsp {
    async fn ask(&mut self, method: &str, headers: &[(&str, &str)], body: &str) -> Result<Answer, Failure> {
        tokio::time::timeout(Duration::from_secs(10), self.ask_now(method, headers, body))
            .await
            .map_err(|_| Failure::Other(format!("AirPlay {method}: no answer")))?
    }

    async fn ask_now(
        &mut self,
        method: &str,
        headers: &[(&str, &str)],
        body: &str,
    ) -> Result<Answer, Failure> {
        self.seq += 1;
        let target = if method == "OPTIONS" { "*" } else { &self.url };
        let mut out = format!(
            "{method} {target} RTSP/1.0\r\nCSeq: {}\r\nUser-Agent: iTunes/7.6.2 (Windows; N;)\r\nClient-Instance: {}\r\nDACP-ID: {}\r\n",
            self.seq, self.instance, self.instance
        );
        if let Some(session) = &self.session {
            out += &format!("Session: {session}\r\n");
        }
        for (name, value) in headers {
            out += &format!("{name}: {value}\r\n");
        }
        if !body.is_empty() {
            out += &format!("Content-Length: {}\r\n", body.len());
        }
        out += "\r\n";
        out += body;
        self.stream.get_mut().write_all(out.as_bytes()).await?;

        let mut head = Vec::new();
        loop {
            let mut line = String::new();
            if (&mut self.stream).take(8192).read_line(&mut line).await? == 0 {
                return Err(Failure::Other(format!("AirPlay {method}: the device hung up")));
            }
            let line = line.trim_end().to_string();
            if line.is_empty() {
                break;
            }
            if head.len() > 64 {
                return Err(Failure::Other(format!("AirPlay {method}: an endless answer")));
            }
            head.push(line);
        }
        let status = head.first().and_then(|l| l.split(' ').nth(1)).unwrap_or("?").to_string();
        let headers = head
            .iter()
            .skip(1)
            .filter_map(|l| l.split_once(':'))
            .map(|(n, v)| (n.trim().to_string(), v.trim().to_string()))
            .collect();
        let answer = Answer { headers };
        let length = answer.get("Content-Length").and_then(|v| v.parse::<u64>().ok()).unwrap_or(0).min(65536);
        tokio::io::copy(&mut (&mut self.stream).take(length), &mut tokio::io::sink()).await?;
        match &status[..] {
            "200" => Ok(answer),
            "401" => Err(Failure::Other("this device asks for a password".into())),
            "403" | "470" => Err(Failure::Other(format!("this device asks for pairing ({status})"))),
            "453" => Err(Failure::Other("this device is playing something else".into())),
            _ => Err(Failure::Other(format!("AirPlay {method}: the device answered {status}"))),
        }
    }
}

/// Plays `pcm` on `speaker` to its end, or until `stop`. `progress` hears the seconds sent.
pub async fn play(
    speaker: &Speaker,
    pcm: &[i16],
    volume: f32,
    stop: &CancellationToken,
    mut progress: impl FnMut(u64),
) -> Result<(), Failure> {
    let stream = tokio::time::timeout(Duration::from_secs(5), TcpStream::connect(speaker.address))
        .await
        .map_err(|_| Failure::CannotConnect(format!("{}: no answer", speaker.address)))?
        .map_err(|e| Failure::CannotConnect(format!("{}: {e}", speaker.address)))?;
    let (me, them) = (stream.local_addr()?.ip(), speaker.address.ip());
    let session: u32 = rand::random();
    let mut rtsp = Rtsp {
        stream: BufReader::new(stream),
        url: format!("rtsp://{me}/{session}"),
        seq: 0,
        session: None,
        instance: format!("{:016X}", rand::random::<u64>()),
    };
    let control = Arc::new(UdpSocket::bind((me, 0)).await?);
    let timing = UdpSocket::bind((me, 0)).await?;
    let audio = UdpSocket::bind((me, 0)).await?;
    let (control_port, timing_port) = (control.local_addr()?.port(), timing.local_addr()?.port());

    // The receiver asks for the time as soon as it is set up.
    let clock = tokio::spawn(async move {
        let mut buffer = [0; 128];
        while let Ok((size, from)) = timing.recv_from(&mut buffer).await {
            if size < 32 || buffer[1] & 0x7f != 0x52 {
                continue;
            }
            let received = ntp();
            let mut answer = [0u8; 32];
            answer[..4].copy_from_slice(&[0x80, 0xd3, 0, 7]);
            answer[8..16].copy_from_slice(&buffer[24..32]);
            answer[16..24].copy_from_slice(&received);
            answer[24..32].copy_from_slice(&ntp());
            let _ = timing.send_to(&answer, from).await;
        }
    });
    let sent: Arc<Mutex<VecDeque<(u16, Vec<u8>)>>> = Arc::default();
    let again = {
        let (sent, control) = (sent.clone(), control.clone());
        tokio::spawn(async move {
            let mut buffer = [0; 128];
            while let Ok((size, from)) = control.recv_from(&mut buffer).await {
                if size < 8 || buffer[1] & 0x7f != 0x55 {
                    continue;
                }
                let first = u16::from_be_bytes([buffer[4], buffer[5]]);
                let count = u16::from_be_bytes([buffer[6], buffer[7]]);
                let sent = sent.lock().await;
                for (seq, packet) in sent.iter() {
                    if seq.wrapping_sub(first) < count {
                        let answer = [&[0x80, 0xd6, 0, 1][..], packet].concat();
                        let _ = control.send_to(&answer, from).await;
                    }
                }
            }
        })
    };
    let result = async {
        let sdp = format!(
            "v=0\r\no=iTunes {session} 0 IN IP4 {me}\r\ns=iTunes\r\nc=IN IP4 {them}\r\nt=0 0\r\nm=audio 0 RTP/AVP 96\r\n\
             a=rtpmap:96 AppleLossless\r\na=fmtp:96 {FRAMES} 0 16 40 10 14 2 255 0 0 {RATE}\r\n"
        );
        rtsp.ask("ANNOUNCE", &[("Content-Type", "application/sdp")], &sdp).await?;
        let transport = format!(
            "RTP/AVP/UDP;unicast;interleaved=0-1;mode=record;control_port={control_port};timing_port={timing_port}"
        );
        let setup = rtsp.ask("SETUP", &[("Transport", &transport)], "").await?;
        rtsp.session = Some(setup.get("Session").unwrap_or("1").to_string());
        let audio_port = setup.port("server_port").ok_or_else(|| Failure::Other("AirPlay SETUP: no port".into()))?;
        let their_control = setup.port("control_port").unwrap_or(audio_port);
        let (mut seq, start): (u16, u32) = (rand::random(), rand::random());
        let info = format!("seq={seq};rtptime={start}");
        rtsp.ask("RECORD", &[("Range", "npt=0-"), ("RTP-Info", &info)], "").await?;
        // -30 dB is silent on most speakers, 0 dB as loud as they go.
        let level = format!("volume: {:.2}\r\n", -30.0 + 30.0 * volume.clamp(0.01, 1.0));
        rtsp.ask("SET_PARAMETER", &[("Content-Type", "text/parameters")], &level).await?;

        let begin = Instant::now();
        let mut time = start;
        let total = pcm.len().div_ceil(FRAMES * 2);
        for (n, frame) in pcm.chunks(FRAMES * 2).enumerate() {
            // A second of sound goes out at once, the rest as fast as it plays.
            let due = (n * FRAMES) as f64 / f64::from(RATE) - 1.0;
            if due > 0.0 {
                tokio::select! {
                    () = tokio::time::sleep_until(begin + Duration::from_secs_f64(due)) => {}
                    () = stop.cancelled() => return Err(Failure::Cancelled),
                }
            }
            if n % (RATE as usize / FRAMES) == 0 {
                // "What plays now is `time` less the latency": the beat both sides share.
                let mut sync = [0u8; 20];
                sync[..4].copy_from_slice(&[if n == 0 { 0x90 } else { 0x80 }, 0xd4, 0, 7]);
                let ahead = (begin.elapsed().as_secs_f64() * f64::from(RATE)) as u32;
                let now = start.wrapping_add(ahead);
                sync[4..8].copy_from_slice(&now.wrapping_sub(LATENCY).to_be_bytes());
                sync[8..16].copy_from_slice(&ntp());
                sync[16..20].copy_from_slice(&now.to_be_bytes());
                control.send_to(&sync, (them, their_control)).await?;
                progress((n * FRAMES / RATE as usize) as u64);
                // Keeps the conversation open on long pieces.
                if n > 0 && n % (RATE as usize / FRAMES * 20) == 0 {
                    rtsp.ask("OPTIONS", &[], "").await?;
                }
            }
            let mut full = frame.to_vec();
            full.resize(FRAMES * 2, 0);
            let mut packet = vec![0x80, if n == 0 { 0xe0 } else { 0x60 }];
            packet.extend_from_slice(&seq.to_be_bytes());
            packet.extend_from_slice(&time.to_be_bytes());
            packet.extend_from_slice(&session.to_be_bytes());
            packet.extend_from_slice(&alac(&full));
            audio.send_to(&packet, (them, audio_port)).await?;
            let mut kept = sent.lock().await;
            kept.push_back((seq, packet));
            if kept.len() > 1024 {
                kept.pop_front();
            }
            drop(kept);
            seq = seq.wrapping_add(1);
            time = time.wrapping_add(FRAMES as u32);
        }
        // Until the last sound has left the speaker.
        let end = begin + Duration::from_secs_f64((total * FRAMES) as f64 / f64::from(RATE) + 2.3);
        tokio::select! {
            () = tokio::time::sleep_until(end) => Ok(()),
            () = stop.cancelled() => Err(Failure::Cancelled),
        }
    }
    .await;
    if rtsp.session.is_some() {
        let _ = rtsp.ask("TEARDOWN", &[], "").await;
    }
    clock.abort();
    again.abort();
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_alac_frame_is_its_samples_behind_seven_bytes() {
        let frame = alac(&[0x1234, -1]);
        // 23 bits in front, then the samples from bit 7 of the third byte on.
        assert_eq!(frame.len(), (23 + 32 + 32 + 3usize).div_ceil(8));
        let bit = |i: usize| (frame[i / 8] >> (7 - i % 8)) & 1;
        let read = |at: usize, count: usize| (at..at + count).fold(0u32, |v, i| v << 1 | u32::from(bit(i)));
        assert_eq!((read(0, 3), read(19, 1), read(22, 1), read(23, 32)), (1, 1, 1, 1));
        assert_eq!((read(55, 16), read(71, 16)), (0x1234, 0xffff));
    }

    #[test]
    fn another_rate_keeps_its_length() {
        let second = vec![100i16; 48_000 * 2];
        let out = resample(&second, 48_000);
        assert_eq!(out.len(), 44_100 * 2);
        assert!(out.iter().all(|s| *s == 100));
    }
}
