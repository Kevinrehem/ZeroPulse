//! `zeropulse-net` — WebSocket signaling client, STUN-lite reflexive discovery,
//! ICE-lite UDP hole punching, opaque UDP Relay fallback, and prioritized E2EE transport.

pub mod ice;
pub mod relay_client;
pub mod signaling;
pub mod transport;

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};

use hmac::{Hmac, Mac};
use serde::{Deserialize, Serialize};
use sha2::Sha256;
use thiserror::Error;

pub use ice::{discover_reflexive_addr, punch_hole};
pub use relay_client::RelayClient;
pub use signaling::SignalingClient;
pub use transport::{ChannelPriority, NetworkTransport, PrioritizedMux, TransportMode};

type HmacSha256 = Hmac<Sha256>;

/// Magic bytes for STUN-lite UDP packets (`"ZSTN"`).
pub const STUN_MAGIC: [u8; 4] = *b"ZSTN";

/// Magic bytes for opaque Relay UDP datagrams (`"ZRLY"`).
pub const RELAY_MAGIC: [u8; 4] = *b"ZRLY";

/// Fixed STUN-lite header size: 4 (magic) + 1 (kind) + 16 (tx_id).
pub const STUN_HEADER_SIZE: usize = 21;

/// Fixed Relay header size: 4 (magic) + 16 (allocation_id) + 16 (hmac_tag).
pub const RELAY_HEADER_SIZE: usize = 36;

/// Default maximum UDP datagram size.
pub const DEFAULT_MAX_UDP_BYTES: usize = 1500;

/// Recommended UDP socket buffer size (4 MiB) for server/relay sockets.
pub const DEFAULT_UDP_SOCKET_BUFFER_BYTES: usize = 4 * 1024 * 1024;

/// Recommended UDP socket buffer size (2 MiB) for P2P client sockets.
pub const CLIENT_UDP_SOCKET_BUFFER_BYTES: usize = 2 * 1024 * 1024;

/// Best-effort tuning of kernel `SO_RCVBUF` and `SO_SNDBUF` on a Tokio `UdpSocket`
/// to prevent silent kernel tail-drops during video keyframe bursts.
pub fn tune_udp_socket(socket: &tokio::net::UdpSocket, recv_bytes: usize, send_bytes: usize) {
    let sock_ref = socket2::SockRef::from(socket);
    let _ = sock_ref.set_recv_buffer_size(recv_bytes);
    let _ = sock_ref.set_send_buffer_size(send_bytes);
}

/// Network and signaling errors.
#[derive(Debug, Error)]
pub enum NetError {
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),

    #[error("WebSocket error: {0}")]
    WebSocket(#[from] tokio_tungstenite::tungstenite::Error),

    #[error("JSON serialization error: {0}")]
    Json(#[from] serde_json::Error),

    #[error("invalid peer ID format")]
    InvalidPeerId,

    #[error("malformed STUN packet")]
    MalformedStunPacket,

    #[error("malformed Relay packet")]
    MalformedRelayPacket,

    #[error("UDP hole punching timed out")]
    HolePunchTimeout,

    #[error("STUN discovery timed out")]
    StunTimeout,

    #[error("signaling connection closed")]
    SignalingClosed,

    #[error("invalid hex token")]
    InvalidHexToken,
}

/// Validates a peer ID: 4..=64 ASCII alphanumeric, `-`, or `_` characters.
pub fn validate_peer_id(id: &str) -> bool {
    (4..=64).contains(&id.len())
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

/// JSON messages exchanged over the WebSocket signaling channel.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum SignalingMessage {
    Register {
        peer_id: String,
    },
    Registered {
        peer_id: String,
    },
    Offer {
        from: String,
        to: String,
        sdp: String,
    },
    Answer {
        from: String,
        to: String,
        sdp: String,
    },
    IceCandidate {
        from: String,
        to: String,
        candidate: SocketAddr,
    },
    RelayTokenRequest {
        peer_id: String,
        target_peer_id: String,
    },
    RelayTokenResponse {
        allocation_id: String,
        hmac_tag: String,
        target_allocation_id: String,
        relay_port: u16,
        expires_at_unix: u64,
    },
    Ping,
    Pong,
    Error {
        message: String,
    },
}

/// Discriminant for STUN-lite UDP probes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum StunKind {
    Request = 0x01,
    Response = 0x02,
    HolePunch = 0x03,
    HolePunchAck = 0x04,
}

impl TryFrom<u8> for StunKind {
    type Error = NetError;

    fn try_from(value: u8) -> Result<Self, Self::Error> {
        match value {
            0x01 => Ok(Self::Request),
            0x02 => Ok(Self::Response),
            0x03 => Ok(Self::HolePunch),
            0x04 => Ok(Self::HolePunchAck),
            _ => Err(NetError::MalformedStunPacket),
        }
    }
}

/// Compact STUN-lite UDP packet (`ZSTN`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StunPacket {
    pub kind: StunKind,
    pub tx_id: [u8; 16],
    pub mapped_addr: Option<SocketAddr>,
}

impl StunPacket {
    /// Encodes the STUN-lite packet into bytes.
    pub fn encode(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(STUN_HEADER_SIZE + 19);
        out.extend_from_slice(&STUN_MAGIC);
        out.push(self.kind as u8);
        out.extend_from_slice(&self.tx_id);
        if let Some(addr) = self.mapped_addr {
            match addr {
                SocketAddr::V4(v4) => {
                    out.push(4);
                    out.extend_from_slice(&v4.ip().octets());
                    out.extend_from_slice(&v4.port().to_be_bytes());
                }
                SocketAddr::V6(v6) => {
                    out.push(6);
                    out.extend_from_slice(&v6.ip().octets());
                    out.extend_from_slice(&v6.port().to_be_bytes());
                }
            }
        }
        out
    }

    /// Decodes a STUN-lite packet, validating magic bytes and length before allocation.
    pub fn decode(bytes: &[u8]) -> Result<Self, NetError> {
        if bytes.len() < STUN_HEADER_SIZE || bytes[0..4] != STUN_MAGIC {
            return Err(NetError::MalformedStunPacket);
        }
        let kind = StunKind::try_from(bytes[4])?;
        let tx_id: [u8; 16] = bytes[5..21].try_into().unwrap();
        let rest = &bytes[21..];
        let mapped_addr = if rest.is_empty() {
            None
        } else {
            match rest[0] {
                4 if rest.len() == 7 => {
                    let ip = Ipv4Addr::new(rest[1], rest[2], rest[3], rest[4]);
                    let port = u16::from_be_bytes([rest[5], rest[6]]);
                    Some(SocketAddr::new(IpAddr::V4(ip), port))
                }
                6 if rest.len() == 19 => {
                    let mut octets = [0u8; 16];
                    octets.copy_from_slice(&rest[1..17]);
                    let port = u16::from_be_bytes([rest[17], rest[18]]);
                    Some(SocketAddr::new(IpAddr::V6(Ipv6Addr::from(octets)), port))
                }
                _ => return Err(NetError::MalformedStunPacket),
            }
        };
        Ok(Self {
            kind,
            tx_id,
            mapped_addr,
        })
    }
}

/// Opaque Relay UDP datagram (`ZRLY`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RelayPacket {
    pub allocation_id: [u8; 16],
    pub hmac_tag: [u8; 16],
    pub payload: Vec<u8>,
}

impl RelayPacket {
    /// Encodes a Relay datagram.
    pub fn encode(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(RELAY_HEADER_SIZE + self.payload.len());
        out.extend_from_slice(&RELAY_MAGIC);
        out.extend_from_slice(&self.allocation_id);
        out.extend_from_slice(&self.hmac_tag);
        out.extend_from_slice(&self.payload);
        out
    }

    /// Decodes a Relay datagram after validating `RELAY_MAGIC` and minimum header size.
    pub fn decode(bytes: &[u8]) -> Result<Self, NetError> {
        if bytes.len() < RELAY_HEADER_SIZE || bytes[0..4] != RELAY_MAGIC {
            return Err(NetError::MalformedRelayPacket);
        }
        Ok(Self {
            allocation_id: bytes[4..20].try_into().unwrap(),
            hmac_tag: bytes[20..36].try_into().unwrap(),
            payload: bytes[36..].to_vec(),
        })
    }
}

/// Computes a 16-byte HMAC-SHA256 tag for a Relay allocation ID.
pub fn sign_relay_allocation(secret: &[u8], allocation_id: &[u8; 16]) -> [u8; 16] {
    let mut mac = HmacSha256::new_from_slice(secret).expect("HMAC accepts any key length");
    mac.update(b"zeropulse-relay-alloc-v1");
    mac.update(allocation_id);
    let result = mac.finalize().into_bytes();
    let mut tag = [0u8; 16];
    tag.copy_from_slice(&result[..16]);
    tag
}

/// Verifies a Relay allocation HMAC tag in constant time.
pub fn verify_relay_allocation(secret: &[u8], allocation_id: &[u8; 16], tag: &[u8; 16]) -> bool {
    let mut mac = HmacSha256::new_from_slice(secret).expect("HMAC accepts any key length");
    mac.update(b"zeropulse-relay-alloc-v1");
    mac.update(allocation_id);
    mac.verify_truncated_left(tag).is_ok()
}

/// Encodes a 16-byte array as lowercase hex.
pub fn hex_encode_16(bytes: &[u8; 16]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// Decodes a 32-char hex string into a 16-byte array.
pub fn hex_decode_16(hex: &str) -> Result<[u8; 16], NetError> {
    if hex.len() != 32 {
        return Err(NetError::InvalidHexToken);
    }
    let mut out = [0u8; 16];
    let (chunks, _) = hex.as_bytes().as_chunks::<2>();
    for (i, chunk) in chunks.iter().enumerate() {
        let s = std::str::from_utf8(chunk).map_err(|_| NetError::InvalidHexToken)?;
        out[i] = u8::from_str_radix(s, 16).map_err(|_| NetError::InvalidHexToken)?;
    }
    Ok(out)
}
