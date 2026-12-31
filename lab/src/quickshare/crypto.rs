//! UKEY2 (P-256, SHA-512 commitment), the keys that come out of it, and the encrypted envelope
//! (AES-256-CBC with HMAC-SHA256). As described in NearDrop's PROTOCOL.md and Google's ukey2.

use aes::cipher::{block_padding::Pkcs7, BlockDecryptMut, BlockEncryptMut, KeyIvInit};
use hmac::{Hmac, Mac};
use p256::ecdh::diffie_hellman;
use p256::elliptic_curve::sec1::{FromEncodedPoint, ToEncodedPoint};
use p256::{EncodedPoint, PublicKey, SecretKey};
use prost::Message;
use rand::{rngs::OsRng, RngCore};
use sha2::{Digest, Sha256, Sha512};

use super::wire::*;

const NEXT_PROTOCOL: &str = "AES_256_CBC-HMAC_SHA256";

pub type Result<T> = std::result::Result<T, String>;

pub fn random<const N: usize>() -> [u8; N] {
    let mut out = [0; N];
    OsRng.fill_bytes(&mut out);
    out
}

pub fn hkdf<const N: usize>(ikm: &[u8], salt: &[u8], info: &[u8]) -> [u8; N] {
    let mut out = [0; N];
    hkdf::Hkdf::<Sha256>::new(Some(salt), ikm).expand(info, &mut out).expect("a short output");
    out
}

/// A coordinate as Java writes a number: with a zero in front when the first bit is set.
fn signed(coordinate: &[u8]) -> Vec<u8> {
    let start = coordinate.iter().position(|b| *b != 0).unwrap_or(coordinate.len().saturating_sub(1));
    let mut out = coordinate[start..].to_vec();
    if out.first().is_some_and(|b| b & 0x80 != 0) {
        out.insert(0, 0);
    }
    out
}

/// The 32 bytes of a coordinate, whatever zeros the other side added or left out.
fn unsigned(coordinate: &[u8]) -> Result<[u8; 32]> {
    let start = coordinate.iter().position(|b| *b != 0).unwrap_or(coordinate.len());
    let digits = &coordinate[start..];
    let mut out = [0; 32];
    let at = 32usize.checked_sub(digits.len()).ok_or("a key coordinate is too long")?;
    out[at..].copy_from_slice(digits);
    Ok(out)
}

fn write_key(key: &PublicKey) -> Vec<u8> {
    let point = key.to_encoded_point(false);
    GenericPublicKey {
        kind: 1,
        ec_p256: Some(EcP256PublicKey {
            x: signed(point.x().expect("not the point at infinity")),
            y: signed(point.y().expect("uncompressed")),
        }),
    }
    .encode_to_vec()
}

fn read_key(bytes: &[u8]) -> Result<PublicKey> {
    let key = GenericPublicKey::decode(bytes).map_err(|e| e.to_string())?;
    let ec = key.ec_p256.ok_or("the other device's key is of an unknown kind")?;
    let point =
        EncodedPoint::from_affine_coordinates(&unsigned(&ec.x)?.into(), &unsigned(&ec.y)?.into(), false);
    Option::from(PublicKey::from_encoded_point(&point)).ok_or_else(|| "a key off the curve".to_string())
}

fn ukey(kind: i32, data: Vec<u8>) -> Vec<u8> {
    Ukey2Message { message_type: Some(kind), message_data: Some(data) }.encode_to_vec()
}

fn open_ukey(raw: &[u8], wanted: i32) -> Result<Vec<u8>> {
    let message = Ukey2Message::decode(raw).map_err(|e| format!("key exchange: {e}"))?;
    let data = message.message_data.unwrap_or_default();
    match message.message_type {
        Some(kind) if kind == wanted => Ok(data),
        Some(UKEY_ALERT) => {
            let alert = Ukey2Alert::decode(&data[..]).unwrap_or_default();
            Err(format!(
                "the other device ended the key exchange (alert {}) {}",
                alert.kind.unwrap_or_default(),
                alert.error_message.unwrap_or_default()
            ))
        }
        kind => Err(format!("key exchange: message {kind:?} instead of {wanted}")),
    }
}

/// What the key exchange gives both sides.
pub struct Keys {
    pub encrypt: [u8; 32],
    pub decrypt: [u8; 32],
    pub sign: [u8; 32],
    pub verify: [u8; 32],
    /// The same on both sides; the four digits come from it.
    pub auth: [u8; 32],
}

impl Keys {
    pub fn pin(&self) -> String {
        let (mut hash, mut multiplier) = (0i32, 1i32);
        for byte in self.auth {
            hash = (hash + i32::from(byte as i8) * multiplier) % 9973;
            multiplier = (multiplier * 31) % 9973;
        }
        format!("{:04}", hash.abs())
    }
}

fn keys(secret: &SecretKey, peer: &PublicKey, init: &[u8], reply: &[u8], server: bool) -> Keys {
    let shared = diffie_hellman(secret.to_nonzero_scalar(), peer.as_affine());
    let derived = Sha256::digest(shared.raw_secret_bytes());
    let info = [init, reply].concat();
    let auth = hkdf(&derived, b"UKEY2 v1 auth", &info);
    let next: [u8; 32] = hkdf(&derived, b"UKEY2 v1 next", &info);
    let d2d_salt = Sha256::digest(b"D2D");
    let message_salt = Sha256::digest(b"SecureMessage");
    let pair = |role: &[u8]| -> ([u8; 32], [u8; 32]) {
        let key: [u8; 32] = hkdf(&next, &d2d_salt, role);
        (hkdf(&key, &message_salt, b"ENC:2"), hkdf(&key, &message_salt, b"SIG:1"))
    };
    let (client, serving) = (pair(b"client"), pair(b"server"));
    let (mine, theirs) = if server { (serving, client) } else { (client, serving) };
    Keys { encrypt: mine.0, sign: mine.1, decrypt: theirs.0, verify: theirs.1, auth }
}

/// The side that connects (it sends the files).
pub struct Client {
    secret: SecretKey,
    pub init: Vec<u8>,
    pub finish: Vec<u8>,
}

impl Client {
    #[allow(clippy::new_without_default)]
    pub fn new() -> Self {
        let secret = SecretKey::random(&mut OsRng);
        let finish = ukey(
            UKEY_CLIENT_FINISH,
            Ukey2ClientFinished { public_key: Some(write_key(&secret.public_key())) }.encode_to_vec(),
        );
        let init = ukey(
            UKEY_CLIENT_INIT,
            Ukey2ClientInit {
                version: Some(1),
                random: Some(random::<32>().to_vec()),
                cipher_commitments: vec![CipherCommitment {
                    handshake_cipher: Some(P256_SHA512),
                    commitment: Some(Sha512::digest(&finish).to_vec()),
                }],
                next_protocol: Some(NEXT_PROTOCOL.into()),
            }
            .encode_to_vec(),
        );
        Self { secret, init, finish }
    }

    pub fn keys(&self, reply: &[u8]) -> Result<Keys> {
        let data = open_ukey(reply, UKEY_SERVER_INIT)?;
        let server = Ukey2ServerInit::decode(&data[..]).map_err(|e| e.to_string())?;
        if server.version != Some(1) || server.handshake_cipher != Some(P256_SHA512) {
            return Err("the other device chose an unknown key exchange".into());
        }
        let peer = read_key(&server.public_key.unwrap_or_default())?;
        Ok(keys(&self.secret, &peer, &self.init, reply, false))
    }
}

/// The side that waits for a connection (it receives the files).
pub struct Server {
    secret: SecretKey,
    init: Vec<u8>,
    commitment: Vec<u8>,
    pub reply: Vec<u8>,
}

impl Server {
    pub fn answer(init: Vec<u8>) -> Result<Self> {
        let data = open_ukey(&init, UKEY_CLIENT_INIT)?;
        let client = Ukey2ClientInit::decode(&data[..]).map_err(|e| e.to_string())?;
        if client.version != Some(1) || client.next_protocol.as_deref() != Some(NEXT_PROTOCOL) {
            return Err("the other device asks for an unknown key exchange".into());
        }
        let commitment = client
            .cipher_commitments
            .into_iter()
            .find(|c| c.handshake_cipher == Some(P256_SHA512))
            .and_then(|c| c.commitment)
            .ok_or("the other device offers no cipher known here")?;
        let secret = SecretKey::random(&mut OsRng);
        let reply = ukey(
            UKEY_SERVER_INIT,
            Ukey2ServerInit {
                version: Some(1),
                random: Some(random::<32>().to_vec()),
                handshake_cipher: Some(P256_SHA512),
                public_key: Some(write_key(&secret.public_key())),
            }
            .encode_to_vec(),
        );
        Ok(Self { secret, init, commitment, reply })
    }

    pub fn keys(&self, finish: &[u8]) -> Result<Keys> {
        let data = open_ukey(finish, UKEY_CLIENT_FINISH)?;
        if Sha512::digest(finish).as_slice() != self.commitment {
            return Err("the other device's key is not the one it promised".into());
        }
        let client = Ukey2ClientFinished::decode(&data[..]).map_err(|e| e.to_string())?;
        let peer = read_key(&client.public_key.unwrap_or_default())?;
        Ok(keys(&self.secret, &peer, &self.init, &self.reply, true))
    }
}

pub struct Sealer {
    encrypt: [u8; 32],
    sign: [u8; 32],
    sequence: i32,
}

pub struct Opener {
    decrypt: [u8; 32],
    verify: [u8; 32],
    sequence: i32,
}

impl Keys {
    pub fn split(&self) -> (Sealer, Opener) {
        (
            Sealer { encrypt: self.encrypt, sign: self.sign, sequence: 0 },
            Opener { decrypt: self.decrypt, verify: self.verify, sequence: 0 },
        )
    }
}

impl Sealer {
    pub fn seal(&mut self, frame: &OfflineFrame) -> Vec<u8> {
        self.sequence += 1;
        let plain = DeviceToDeviceMessage {
            message: Some(frame.encode_to_vec()),
            sequence_number: Some(self.sequence),
        }
        .encode_to_vec();
        let iv = random::<16>();
        let body = cbc::Encryptor::<aes::Aes256>::new(&self.encrypt.into(), &iv.into())
            .encrypt_padded_vec_mut::<Pkcs7>(&plain);
        let header = Header {
            signature_scheme: 1,
            encryption_scheme: 2,
            iv: Some(iv.to_vec()),
            public_metadata: Some(GcmMetadata { kind: 13, version: Some(1) }.encode_to_vec()),
        };
        let header_and_body = HeaderAndBody { header, body }.encode_to_vec();
        let mut mac = Hmac::<Sha256>::new_from_slice(&self.sign).expect("any length");
        mac.update(&header_and_body);
        let signature = mac.finalize().into_bytes().to_vec();
        SecureMessage { header_and_body, signature }.encode_to_vec()
    }
}

impl Opener {
    pub fn open(&mut self, raw: &[u8]) -> Result<OfflineFrame> {
        let message = SecureMessage::decode(raw).map_err(|e| e.to_string())?;
        let mut mac = Hmac::<Sha256>::new_from_slice(&self.verify).expect("any length");
        mac.update(&message.header_and_body);
        mac.verify_slice(&message.signature).map_err(|_| "a message with a wrong signature")?;
        let inner = HeaderAndBody::decode(&message.header_and_body[..]).map_err(|e| e.to_string())?;
        let iv: [u8; 16] =
            inner.header.iv.unwrap_or_default().try_into().map_err(|_| "a message without an IV")?;
        let plain = cbc::Decryptor::<aes::Aes256>::new(&self.decrypt.into(), &iv.into())
            .decrypt_padded_vec_mut::<Pkcs7>(&inner.body)
            .map_err(|_| "a message that does not decrypt")?;
        let message = DeviceToDeviceMessage::decode(&plain[..]).map_err(|e| e.to_string())?;
        self.sequence += 1;
        if message.sequence_number != Some(self.sequence) {
            return Err(format!("message {:?} where {} was due", message.sequence_number, self.sequence));
        }
        OfflineFrame::decode(&message.message.unwrap_or_default()[..]).map_err(|e| e.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn both_sides_agree_and_read_each_other() {
        for _ in 0..200 {
            let client = Client::new();
            let server = Server::answer(client.init.clone()).unwrap();
            let c = client.keys(&server.reply).unwrap();
            let s = server.keys(&client.finish).unwrap();
            assert_eq!(c.pin(), s.pin());
            assert_eq!(c.pin().len(), 4);
            let frame = OfflineFrame { version: Some(1), v1: None };
            let (mut seal, _) = c.split();
            let (_, mut open) = s.split();
            assert_eq!(open.open(&seal.seal(&frame)).unwrap(), frame);
            // A message played again is refused.
            let again = seal.seal(&frame);
            open.open(&again).unwrap();
            assert!(open.open(&again).is_err());
        }
    }

    #[test]
    fn a_key_that_was_not_promised_is_refused() {
        let client = Client::new();
        let server = Server::answer(client.init.clone()).unwrap();
        assert!(server.keys(&Client::new().finish).is_err());
    }

    #[test]
    fn coordinates_survive_added_and_missing_zeros() {
        let mut short = [0u8; 32];
        short[5] = 0x91;
        assert_eq!(signed(&short)[..2], [0, 0x91]);
        assert_eq!(unsigned(&signed(&short)).unwrap(), short);
    }
}
