//! The parts of Quick Share's protocol buffers this app reads and writes. Field numbers are the
//! protocol's; fields left out here are skipped when they arrive. Enums are plain integers, so
//! that a value from a newer phone is an unknown number instead of an error.

use prost::Message;

// UKEY2, the key exchange.
pub const UKEY_ALERT: i32 = 1;
pub const UKEY_CLIENT_INIT: i32 = 2;
pub const UKEY_SERVER_INIT: i32 = 3;
pub const UKEY_CLIENT_FINISH: i32 = 4;
pub const P256_SHA512: i32 = 100;

#[derive(Clone, PartialEq, Message)]
pub struct Ukey2Message {
    #[prost(int32, optional, tag = "1")]
    pub message_type: Option<i32>,
    #[prost(bytes = "vec", optional, tag = "2")]
    pub message_data: Option<Vec<u8>>,
}

#[derive(Clone, PartialEq, Message)]
pub struct Ukey2Alert {
    #[prost(int32, optional, tag = "1")]
    pub kind: Option<i32>,
    #[prost(string, optional, tag = "2")]
    pub error_message: Option<String>,
}

#[derive(Clone, PartialEq, Message)]
pub struct CipherCommitment {
    #[prost(int32, optional, tag = "1")]
    pub handshake_cipher: Option<i32>,
    #[prost(bytes = "vec", optional, tag = "2")]
    pub commitment: Option<Vec<u8>>,
}

#[derive(Clone, PartialEq, Message)]
pub struct Ukey2ClientInit {
    #[prost(int32, optional, tag = "1")]
    pub version: Option<i32>,
    #[prost(bytes = "vec", optional, tag = "2")]
    pub random: Option<Vec<u8>>,
    #[prost(message, repeated, tag = "3")]
    pub cipher_commitments: Vec<CipherCommitment>,
    #[prost(string, optional, tag = "4")]
    pub next_protocol: Option<String>,
}

#[derive(Clone, PartialEq, Message)]
pub struct Ukey2ServerInit {
    #[prost(int32, optional, tag = "1")]
    pub version: Option<i32>,
    #[prost(bytes = "vec", optional, tag = "2")]
    pub random: Option<Vec<u8>>,
    #[prost(int32, optional, tag = "3")]
    pub handshake_cipher: Option<i32>,
    #[prost(bytes = "vec", optional, tag = "4")]
    pub public_key: Option<Vec<u8>>,
}

#[derive(Clone, PartialEq, Message)]
pub struct Ukey2ClientFinished {
    #[prost(bytes = "vec", optional, tag = "1")]
    pub public_key: Option<Vec<u8>>,
}

#[derive(Clone, PartialEq, Message)]
pub struct EcP256PublicKey {
    #[prost(bytes = "vec", required, tag = "1")]
    pub x: Vec<u8>,
    #[prost(bytes = "vec", required, tag = "2")]
    pub y: Vec<u8>,
}

#[derive(Clone, PartialEq, Message)]
pub struct GenericPublicKey {
    /// 1: a P-256 key.
    #[prost(int32, required, tag = "1")]
    pub kind: i32,
    #[prost(message, optional, tag = "2")]
    pub ec_p256: Option<EcP256PublicKey>,
}

// The encrypted envelope.
#[derive(Clone, PartialEq, Message)]
pub struct SecureMessage {
    #[prost(bytes = "vec", required, tag = "1")]
    pub header_and_body: Vec<u8>,
    #[prost(bytes = "vec", required, tag = "2")]
    pub signature: Vec<u8>,
}

#[derive(Clone, PartialEq, Message)]
pub struct Header {
    /// 1: HMAC-SHA256.
    #[prost(int32, required, tag = "1")]
    pub signature_scheme: i32,
    /// 2: AES-256-CBC.
    #[prost(int32, required, tag = "2")]
    pub encryption_scheme: i32,
    #[prost(bytes = "vec", optional, tag = "5")]
    pub iv: Option<Vec<u8>>,
    #[prost(bytes = "vec", optional, tag = "6")]
    pub public_metadata: Option<Vec<u8>>,
}

#[derive(Clone, PartialEq, Message)]
pub struct HeaderAndBody {
    #[prost(message, required, tag = "1")]
    pub header: Header,
    #[prost(bytes = "vec", required, tag = "2")]
    pub body: Vec<u8>,
}

#[derive(Clone, PartialEq, Message)]
pub struct GcmMetadata {
    /// 13: a device-to-device message.
    #[prost(int32, required, tag = "1")]
    pub kind: i32,
    #[prost(int32, optional, tag = "2")]
    pub version: Option<i32>,
}

#[derive(Clone, PartialEq, Message)]
pub struct DeviceToDeviceMessage {
    #[prost(bytes = "vec", optional, tag = "1")]
    pub message: Option<Vec<u8>>,
    #[prost(int32, optional, tag = "2")]
    pub sequence_number: Option<i32>,
}

// Nearby Connections, the transport.
pub const CONNECTION_REQUEST: i32 = 1;
pub const CONNECTION_RESPONSE: i32 = 2;
pub const PAYLOAD_TRANSFER: i32 = 3;
pub const KEEP_ALIVE: i32 = 5;
pub const DISCONNECTION: i32 = 6;
pub const WIFI_LAN: i32 = 5;

#[derive(Clone, PartialEq, Message)]
pub struct OfflineFrame {
    #[prost(int32, optional, tag = "1")]
    pub version: Option<i32>,
    #[prost(message, optional, tag = "2")]
    pub v1: Option<OfflineV1>,
}

#[derive(Clone, PartialEq, Message)]
pub struct OfflineV1 {
    #[prost(int32, optional, tag = "1")]
    pub kind: Option<i32>,
    #[prost(message, optional, tag = "2")]
    pub connection_request: Option<ConnectionRequest>,
    #[prost(message, optional, tag = "3")]
    pub connection_response: Option<ConnectionResponse>,
    #[prost(message, optional, tag = "4")]
    pub payload_transfer: Option<PayloadTransfer>,
    #[prost(message, optional, tag = "6")]
    pub keep_alive: Option<KeepAlive>,
    #[prost(message, optional, tag = "7")]
    pub disconnection: Option<Disconnection>,
}

#[derive(Clone, PartialEq, Message)]
pub struct ConnectionRequest {
    #[prost(string, optional, tag = "1")]
    pub endpoint_id: Option<String>,
    /// Bytes on the wire as text: some phones put more than a name in here.
    #[prost(bytes = "vec", optional, tag = "2")]
    pub endpoint_name: Option<Vec<u8>>,
    #[prost(int32, repeated, packed = "false", tag = "5")]
    pub mediums: Vec<i32>,
    #[prost(bytes = "vec", optional, tag = "6")]
    pub endpoint_info: Option<Vec<u8>>,
}

#[derive(Clone, PartialEq, Message)]
pub struct ConnectionResponse {
    #[prost(int32, optional, tag = "1")]
    pub status: Option<i32>,
    /// 1: accept, 2: reject.
    #[prost(int32, optional, tag = "3")]
    pub response: Option<i32>,
    #[prost(message, optional, tag = "4")]
    pub os_info: Option<OsInfo>,
}

#[derive(Clone, PartialEq, Message)]
pub struct OsInfo {
    /// 1: Android, 2: ChromeOS, 3: Windows, 4: Apple, 100: Linux.
    #[prost(int32, optional, tag = "1")]
    pub kind: Option<i32>,
}

pub const PAYLOAD_BYTES: i32 = 1;
pub const PAYLOAD_FILE: i32 = 2;
pub const PACKET_DATA: i32 = 1;
pub const PACKET_CONTROL: i32 = 2;

#[derive(Clone, PartialEq, Message)]
pub struct PayloadTransfer {
    #[prost(int32, optional, tag = "1")]
    pub packet_type: Option<i32>,
    #[prost(message, optional, tag = "2")]
    pub header: Option<PayloadHeader>,
    #[prost(message, optional, tag = "3")]
    pub chunk: Option<PayloadChunk>,
    #[prost(message, optional, tag = "4")]
    pub control: Option<PayloadControl>,
}

#[derive(Clone, PartialEq, Message)]
pub struct PayloadHeader {
    #[prost(int64, optional, tag = "1")]
    pub id: Option<i64>,
    #[prost(int32, optional, tag = "2")]
    pub kind: Option<i32>,
    #[prost(int64, optional, tag = "3")]
    pub total_size: Option<i64>,
    #[prost(bool, optional, tag = "4")]
    pub is_sensitive: Option<bool>,
}

#[derive(Clone, PartialEq, Message)]
pub struct PayloadChunk {
    /// Bit 0: the last chunk.
    #[prost(int32, optional, tag = "1")]
    pub flags: Option<i32>,
    #[prost(int64, optional, tag = "2")]
    pub offset: Option<i64>,
    #[prost(bytes = "vec", optional, tag = "3")]
    pub body: Option<Vec<u8>>,
}

#[derive(Clone, PartialEq, Message)]
pub struct PayloadControl {
    /// 1: error, 2: cancelled.
    #[prost(int32, optional, tag = "1")]
    pub event: Option<i32>,
    #[prost(int64, optional, tag = "2")]
    pub offset: Option<i64>,
}

#[derive(Clone, PartialEq, Message)]
pub struct KeepAlive {
    #[prost(bool, optional, tag = "1")]
    pub ack: Option<bool>,
}

#[derive(Clone, PartialEq, Message)]
pub struct Disconnection {}

// Sharing, on top of the transport.
pub const INTRODUCTION: i32 = 1;
pub const RESPONSE: i32 = 2;
pub const PAIRED_KEY_ENCRYPTION: i32 = 3;
pub const PAIRED_KEY_RESULT: i32 = 4;
pub const CANCEL: i32 = 6;

pub const ACCEPT: i32 = 1;
pub const REJECT: i32 = 2;
pub const NOT_ENOUGH_SPACE: i32 = 3;
pub const UNSUPPORTED: i32 = 4;
pub const TIMED_OUT: i32 = 5;

#[derive(Clone, PartialEq, Message)]
pub struct Frame {
    #[prost(int32, optional, tag = "1")]
    pub version: Option<i32>,
    #[prost(message, optional, tag = "2")]
    pub v1: Option<FrameV1>,
}

#[derive(Clone, PartialEq, Message)]
pub struct FrameV1 {
    #[prost(int32, optional, tag = "1")]
    pub kind: Option<i32>,
    #[prost(message, optional, tag = "2")]
    pub introduction: Option<Introduction>,
    #[prost(message, optional, tag = "3")]
    pub response: Option<Response>,
    #[prost(message, optional, tag = "4")]
    pub paired_key_encryption: Option<PairedKeyEncryption>,
    #[prost(message, optional, tag = "5")]
    pub paired_key_result: Option<PairedKeyResult>,
}

#[derive(Clone, PartialEq, Message)]
pub struct Introduction {
    #[prost(message, repeated, tag = "1")]
    pub files: Vec<FileMetadata>,
    #[prost(message, repeated, tag = "2")]
    pub texts: Vec<TextMetadata>,
    #[prost(message, repeated, tag = "4")]
    pub wifi: Vec<WifiCredentials>,
}

/// A network's password sent as an attachment. This app does not take those.
#[derive(Clone, PartialEq, Message)]
pub struct WifiCredentials {
    #[prost(string, optional, tag = "2")]
    pub ssid: Option<String>,
}

#[derive(Clone, PartialEq, Message)]
pub struct FileMetadata {
    #[prost(string, optional, tag = "1")]
    pub name: Option<String>,
    #[prost(int32, optional, tag = "2")]
    pub kind: Option<i32>,
    #[prost(int64, optional, tag = "3")]
    pub payload_id: Option<i64>,
    #[prost(int64, optional, tag = "4")]
    pub size: Option<i64>,
    #[prost(string, optional, tag = "5")]
    pub mime_type: Option<String>,
    #[prost(int64, optional, tag = "6")]
    pub id: Option<i64>,
}

#[derive(Clone, PartialEq, Message)]
pub struct TextMetadata {
    #[prost(string, optional, tag = "2")]
    pub title: Option<String>,
    /// 1: text, 2: a link.
    #[prost(int32, optional, tag = "3")]
    pub kind: Option<i32>,
    #[prost(int64, optional, tag = "4")]
    pub payload_id: Option<i64>,
    #[prost(int64, optional, tag = "5")]
    pub size: Option<i64>,
    #[prost(int64, optional, tag = "6")]
    pub id: Option<i64>,
}

#[derive(Clone, PartialEq, Message)]
pub struct Response {
    #[prost(int32, optional, tag = "1")]
    pub status: Option<i32>,
}

#[derive(Clone, PartialEq, Message)]
pub struct PairedKeyEncryption {
    #[prost(bytes = "vec", optional, tag = "1")]
    pub signed_data: Option<Vec<u8>>,
    #[prost(bytes = "vec", optional, tag = "2")]
    pub secret_id_hash: Option<Vec<u8>>,
    #[prost(bytes = "vec", optional, tag = "4")]
    pub qr_code_handshake_data: Option<Vec<u8>>,
}

#[derive(Clone, PartialEq, Message)]
pub struct PairedKeyResult {
    /// 3: unable.
    #[prost(int32, optional, tag = "1")]
    pub status: Option<i32>,
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use std::process::{Command, Stdio};

    /// What `protoc` reads in `bytes` with the protocol's own definitions.
    fn read(dir: &str, file: &str, message: &str, bytes: Vec<u8>) -> String {
        let mut protoc = Command::new("protoc")
            .args([&format!("--proto_path={dir}"), &format!("--decode={message}"), file])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        protoc.stdin.take().unwrap().write_all(&bytes).unwrap();
        let out = protoc.wait_with_output().unwrap();
        assert!(out.status.success(), "{message}");
        String::from_utf8(out.stdout).unwrap().split_whitespace().collect::<Vec<_>>().join(" ")
    }

    /// Needs protoc and Google's .proto files (NearDrop keeps them) in GLIDELAB_PROTOS.
    #[test]
    #[ignore]
    fn field_numbers_are_the_protocols_own() {
        let dir = std::env::var("GLIDELAB_PROTOS").unwrap();
        let share = |v1| {
            read(
                &dir,
                "wire_format.proto",
                "sharing.nearby.Frame",
                Frame { version: Some(1), v1: Some(v1) }.encode_to_vec(),
            )
        };
        let intro = Introduction {
            files: vec![FileMetadata {
                name: Some("a.jpg".into()),
                kind: Some(1),
                payload_id: Some(-5),
                size: Some(9),
                mime_type: Some("image/jpeg".into()),
                id: Some(7),
            }],
            texts: vec![TextMetadata {
                title: Some("t".into()),
                kind: Some(2),
                payload_id: Some(4),
                size: Some(3),
                id: Some(2),
            }],
            wifi: vec![WifiCredentials { ssid: Some("w".into()) }],
        };
        assert_eq!(
            share(FrameV1 { kind: Some(INTRODUCTION), introduction: Some(intro), ..Default::default() }),
            "version: V1 v1 { type: INTRODUCTION introduction { file_metadata { name: \"a.jpg\" type: IMAGE payload_id: -5 size: 9 mime_type: \"image/jpeg\" id: 7 } text_metadata { text_title: \"t\" type: URL payload_id: 4 size: 3 id: 2 } wifi_credentials_metadata { ssid: \"w\" } } }"
        );
        for (status, name) in [
            (ACCEPT, "ACCEPT"),
            (REJECT, "REJECT"),
            (NOT_ENOUGH_SPACE, "NOT_ENOUGH_SPACE"),
            (UNSUPPORTED, "UNSUPPORTED_ATTACHMENT_TYPE"),
            (TIMED_OUT, "TIMED_OUT"),
        ] {
            let v1 = FrameV1 {
                kind: Some(RESPONSE),
                response: Some(Response { status: Some(status) }),
                ..Default::default()
            };
            assert_eq!(
                share(v1),
                format!("version: V1 v1 {{ type: RESPONSE connection_response {{ status: {name} }} }}")
            );
        }
        let paired = PairedKeyEncryption {
            signed_data: Some(b"s".to_vec()),
            secret_id_hash: Some(b"h".to_vec()),
            qr_code_handshake_data: Some(b"q".to_vec()),
        };
        assert_eq!(
            share(FrameV1 { kind: Some(PAIRED_KEY_ENCRYPTION), paired_key_encryption: Some(paired), ..Default::default() }),
            "version: V1 v1 { type: PAIRED_KEY_ENCRYPTION paired_key_encryption { signed_data: \"s\" secret_id_hash: \"h\" qr_code_handshake_data: \"q\" } }"
        );
        assert_eq!(
            share(super::super::paired_key_result()),
            "version: V1 v1 { type: PAIRED_KEY_RESULT paired_key_result { status: UNABLE } }"
        );
        assert_eq!(
            share(FrameV1 { kind: Some(CANCEL), ..Default::default() }),
            "version: V1 v1 { type: CANCEL }"
        );

        let off = |v1| {
            read(
                &dir,
                "offline_wire_formats.proto",
                "location.nearby.connections.OfflineFrame",
                OfflineFrame { version: Some(1), v1: Some(v1) }.encode_to_vec(),
            )
        };
        let base = |kind| OfflineV1 { kind: Some(kind), ..Default::default() };
        let request = ConnectionRequest {
            endpoint_id: Some("ABCD".into()),
            endpoint_name: Some(b"n".to_vec()),
            mediums: vec![WIFI_LAN],
            endpoint_info: Some(b"i".to_vec()),
        };
        assert_eq!(
            off(OfflineV1 { connection_request: Some(request), ..base(CONNECTION_REQUEST) }),
            "version: V1 v1 { type: CONNECTION_REQUEST connection_request { endpoint_id: \"ABCD\" endpoint_name: \"n\" mediums: WIFI_LAN endpoint_info: \"i\" } }"
        );
        assert!(off(super::super::accepted()).starts_with("version: V1 v1 { type: CONNECTION_RESPONSE connection_response { status: 0 response: ACCEPT os_info { type: "));
        for (kind, name) in [(PAYLOAD_BYTES, "BYTES"), (PAYLOAD_FILE, "FILE")] {
            let transfer = PayloadTransfer {
                packet_type: Some(PACKET_DATA),
                header: Some(PayloadHeader {
                    id: Some(3),
                    kind: Some(kind),
                    total_size: Some(8),
                    is_sensitive: Some(false),
                }),
                chunk: Some(PayloadChunk { flags: Some(1), offset: Some(6), body: Some(b"b".to_vec()) }),
                control: Some(PayloadControl { event: Some(2), offset: Some(1) }),
            };
            assert_eq!(
                off(OfflineV1 { payload_transfer: Some(transfer), ..base(PAYLOAD_TRANSFER) }),
                format!("version: V1 v1 {{ type: PAYLOAD_TRANSFER payload_transfer {{ packet_type: DATA payload_header {{ id: 3 type: {name} total_size: 8 is_sensitive: false }} payload_chunk {{ flags: 1 offset: 6 body: \"b\" }} control_message {{ event: PAYLOAD_CANCELED offset: 1 }} }} }}")
            );
        }
        assert_eq!(
            off(OfflineV1 { keep_alive: Some(KeepAlive { ack: Some(true) }), ..base(KEEP_ALIVE) }),
            "version: V1 v1 { type: KEEP_ALIVE keep_alive { ack: true } }"
        );
        assert_eq!(
            off(OfflineV1 { disconnection: Some(Disconnection {}), ..base(DISCONNECTION) }),
            "version: V1 v1 { type: DISCONNECTION disconnection { } }"
        );

        let client = super::super::crypto::Client::new();
        for (raw, kind) in [(&client.init, "CLIENT_INIT"), (&client.finish, "CLIENT_FINISH")] {
            let text = read(&dir, "ukey.proto", "securegcm.Ukey2Message", raw.clone());
            assert!(text.starts_with(&format!("message_type: {kind} message_data: ")), "{text}");
        }
        let init = Ukey2Message::decode(&client.init[..]).unwrap().message_data.unwrap();
        let text = read(&dir, "ukey.proto", "securegcm.Ukey2ClientInit", init);
        assert!(
            text.contains("handshake_cipher: P256_SHA512")
                && text.contains("next_protocol: \"AES_256_CBC-HMAC_SHA256\"")
        );
        let finish = Ukey2Message::decode(&client.finish[..]).unwrap().message_data.unwrap();
        let key = Ukey2ClientFinished::decode(&finish[..]).unwrap().public_key.unwrap();
        let text = read(&dir, "securemessage.proto", "securemessage.GenericPublicKey", key);
        assert!(text.starts_with("type: EC_P256 ec_p256_public_key { x: "), "{text}");
        let header = Header {
            signature_scheme: 1,
            encryption_scheme: 2,
            iv: Some(b"v".to_vec()),
            public_metadata: Some(b"m".to_vec()),
        };
        assert_eq!(
            read(&dir, "securemessage.proto", "securemessage.HeaderAndBody", HeaderAndBody { header, body: b"b".to_vec() }.encode_to_vec()),
            "header { signature_scheme: HMAC_SHA256 encryption_scheme: AES_256_CBC iv: \"v\" public_metadata: \"m\" } body: \"b\""
        );
        assert_eq!(
            read(
                &dir,
                "securegcm.proto",
                "securegcm.GcmMetadata",
                GcmMetadata { kind: 13, version: Some(1) }.encode_to_vec()
            ),
            "type: DEVICE_TO_DEVICE_MESSAGE version: 1"
        );
    }
}
