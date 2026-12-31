//! How a device names itself: the mDNS service name, the "endpoint info" and the QR code.

use aes_gcm::{
    aead::{Aead, KeyInit, Payload},
    Aes128Gcm,
};
use base64::{
    engine::general_purpose::{GeneralPurpose, GeneralPurposeConfig, URL_SAFE_NO_PAD},
    engine::DecodePaddingMode,
    Engine,
};
use p256::ecdsa::{signature::Signer, Signature, SigningKey};
use rand::{rngs::OsRng, Rng};

use super::crypto::{hkdf, random};

pub const SERVICE: &str = "_FC9F5ED42C8A._tcp.local.";
const SERVICE_ID: [u8; 3] = [0xfc, 0x9f, 0x5e];
const LENIENT: GeneralPurpose = GeneralPurpose::new(
    &base64::alphabet::URL_SAFE,
    GeneralPurposeConfig::new().with_decode_padding_mode(DecodePaddingMode::Indifferent),
);

pub fn new_id() -> String {
    const LETTERS: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789";
    let mut rng = rand::thread_rng();
    (0..4).map(|_| LETTERS[rng.gen_range(0..LETTERS.len())] as char).collect()
}

/// The service's instance name for `id`.
pub fn instance(id: &str) -> String {
    let mut bytes = vec![0x23];
    bytes.extend_from_slice(id.as_bytes());
    bytes.extend_from_slice(&SERVICE_ID);
    bytes.extend_from_slice(&[0, 0]);
    URL_SAFE_NO_PAD.encode(bytes)
}

/// The endpoint's id in a service's instance name.
pub fn id_of(instance: &str) -> Option<String> {
    let bytes = LENIENT.decode(instance).ok()?;
    if bytes.len() < 8 || bytes[5..8] != SERVICE_ID {
        return None;
    }
    String::from_utf8(bytes[1..5].to_vec()).ok()
}

pub const PHONE: u8 = 1;
pub const TABLET: u8 = 2;
pub const COMPUTER: u8 = 3;

#[derive(Debug, Clone, Default, PartialEq)]
pub struct EndpointInfo {
    /// `None`: the device hides its name.
    pub name: Option<String>,
    pub kind: u8,
    /// Set by a phone that scanned a code (see [`QrCode::matches`]).
    pub qr: Option<Vec<u8>>,
}

impl EndpointInfo {
    pub fn computer(name: &str) -> Self {
        Self { name: Some(name.into()), kind: COMPUTER, qr: None }
    }

    pub fn to_bytes(&self) -> Vec<u8> {
        let mut out = vec![(u8::from(self.name.is_none()) << 4) | ((self.kind & 7) << 1)];
        out.extend_from_slice(&random::<16>());
        if let Some(name) = &self.name {
            let mut end = name.len().min(255);
            while !name.is_char_boundary(end) {
                end -= 1;
            }
            out.push(end as u8);
            out.extend_from_slice(&name.as_bytes()[..end]);
        }
        if let Some(qr) = &self.qr {
            out.extend_from_slice(&[1, qr.len() as u8]);
            out.extend_from_slice(qr);
        }
        out
    }

    pub fn from_bytes(bytes: &[u8]) -> Option<Self> {
        let first = *bytes.first()?;
        let mut rest = bytes.get(17..)?;
        let mut info = Self { kind: (first >> 1) & 7, ..Self::default() };
        if first & 0x10 == 0 {
            let (len, after) = rest.split_first()?;
            let name = after.get(..usize::from(*len))?;
            info.name = Some(String::from_utf8_lossy(name).into_owned()).filter(|n| !n.is_empty());
            rest = &after[usize::from(*len)..];
        }
        while let [kind, len, after @ ..] = rest {
            let Some(value) = after.get(..usize::from(*len)) else { break };
            if *kind == 1 {
                info.qr = Some(value.to_vec());
            }
            rest = &after[usize::from(*len)..];
        }
        Some(info)
    }

    pub fn to_text(&self) -> String {
        URL_SAFE_NO_PAD.encode(self.to_bytes())
    }

    pub fn from_text(text: &str) -> Option<Self> {
        Self::from_bytes(&LENIENT.decode(text).ok()?)
    }
}

/// The code a phone scans to be found by this computer. It is the only way to reach Samsung
/// phones, and the phone then takes the files without asking again.
pub struct QrCode {
    key: SigningKey,
    token: [u8; 16],
    name_key: [u8; 16],
    pub url: String,
}

impl QrCode {
    #[allow(clippy::new_without_default)]
    pub fn new() -> Self {
        let key = SigningKey::random(&mut OsRng);
        let mut data = vec![0, 0];
        data.extend_from_slice(key.verifying_key().to_encoded_point(true).as_bytes());
        let url = format!("https://quickshare.google/qrcode#key={}", URL_SAFE_NO_PAD.encode(&data));
        let (token, name_key) = derive(&data);
        Self { key, token, name_key, url }
    }

    /// The name of the device behind `info` when it scanned this code.
    pub fn matches(&self, info: &EndpointInfo) -> Option<String> {
        let qr = info.qr.as_deref()?;
        if qr == self.token {
            return Some(info.name.clone().unwrap_or_else(|| "Android".into()));
        }
        let (iv, sealed) = (qr.get(..12)?, qr.get(12..)?);
        let name = Aes128Gcm::new(&self.name_key.into())
            .decrypt(iv.into(), Payload { msg: sealed, aad: &self.token })
            .ok()?;
        Some(String::from_utf8_lossy(&name).into_owned())
    }

    pub fn sign(&self, auth: &[u8]) -> Vec<u8> {
        let signature: Signature = self.key.sign(auth);
        signature.to_bytes().to_vec()
    }
}

fn derive(key: &[u8]) -> ([u8; 16], [u8; 16]) {
    (hkdf(key, b"", b"advertisingContext"), hkdf(key, b"", b"encryptionKey"))
}

/// What a phone answers a scanned code with. Only tests play the phone.
pub fn answer_to(url: &str, hidden_name: Option<&str>) -> Option<Vec<u8>> {
    let key = LENIENT.decode(url.split_once("#key=")?.1).ok()?;
    let (token, name_key) = derive(&key);
    let Some(name) = hidden_name else { return Some(token.to_vec()) };
    let iv = random::<12>();
    let sealed = Aes128Gcm::new(&name_key.into())
        .encrypt(&iv.into(), Payload { msg: name.as_bytes(), aad: &token })
        .ok()?;
    Some([&iv[..], &sealed].concat())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_and_infos_come_back() {
        let id = new_id();
        assert_eq!(id_of(&instance(&id)).as_deref(), Some(&id[..]));
        assert_eq!(id_of("not-one-of-ours"), None);
        for info in [
            EndpointInfo::computer("كمبيوتر محمد"),
            EndpointInfo { name: None, kind: PHONE, qr: Some(vec![7; 40]) },
            EndpointInfo { name: Some("S24 Ultra".into()), kind: PHONE, qr: Some(vec![1; 16]) },
        ] {
            assert_eq!(EndpointInfo::from_text(&info.to_text()), Some(info));
        }
        // A name too long for its length byte ends at a whole letter.
        let long = EndpointInfo::from_bytes(&EndpointInfo::computer(&"س".repeat(200)).to_bytes()).unwrap();
        assert_eq!(long.name.unwrap().chars().count(), 127);
        for cut in 0..40 {
            let bytes = EndpointInfo { name: Some("x".into()), kind: 1, qr: Some(vec![1; 16]) }.to_bytes();
            let _ = EndpointInfo::from_bytes(&bytes[..cut.min(bytes.len())]);
        }
    }

    #[test]
    fn a_scanned_code_is_recognised_open_and_hidden() {
        let code = QrCode::new();
        let open = EndpointInfo { name: Some("S24".into()), kind: PHONE, qr: answer_to(&code.url, None) };
        assert_eq!(code.matches(&open).as_deref(), Some("S24"));
        let hidden = EndpointInfo { name: None, kind: PHONE, qr: answer_to(&code.url, Some("تابلت")) };
        assert_eq!(code.matches(&hidden).as_deref(), Some("تابلت"));
        assert_eq!(QrCode::new().matches(&open), None);
        assert_eq!(QrCode::new().matches(&hidden), None);
    }
}
