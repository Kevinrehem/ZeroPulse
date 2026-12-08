//! Opaque UDP Relay client for automatic fallback when direct P2P hole punching fails.

use std::net::SocketAddr;
use std::sync::Arc;

use tokio::net::UdpSocket;

use crate::{NetError, RelayPacket, DEFAULT_MAX_UDP_BYTES};

/// Client handle for sending and receiving opaque E2EE payloads via `zeropulse-server` Relay.
#[derive(Clone)]
pub struct RelayClient {
    socket: Arc<UdpSocket>,
    relay_server: SocketAddr,
    allocation_id: [u8; 16],
    hmac_tag: [u8; 16],
}

impl RelayClient {
    /// Creates a new `RelayClient` bound to `socket` and targeting `relay_server`.
    pub fn new(
        socket: Arc<UdpSocket>,
        relay_server: SocketAddr,
        allocation_id: [u8; 16],
        hmac_tag: [u8; 16],
    ) -> Self {
        Self {
            socket,
            relay_server,
            allocation_id,
            hmac_tag,
        }
    }

    /// Sends an empty Relay packet so the server binds our UDP NAT mapping to `allocation_id`.
    pub async fn register_allocation(&self) -> Result<(), NetError> {
        self.send_opaque(&[]).await
    }

    /// Wraps an opaque E2EE payload in a `RelayPacket` (`ZRLY`) and sends it to the Relay server.
    pub async fn send_opaque(&self, aead_payload: &[u8]) -> Result<(), NetError> {
        let pkt = RelayPacket {
            allocation_id: self.allocation_id,
            hmac_tag: self.hmac_tag,
            payload: aead_payload.to_vec(),
        };
        self.socket.send_to(&pkt.encode(), self.relay_server).await?;
        Ok(())
    }

    /// Attempts a non-blocking send of `aead_payload` wrapped in `RelayPacket` (`ZRLY`).
    /// Returns `Ok(true)` if sent, `Ok(false)` on `WouldBlock`.
    pub fn try_send_opaque(&self, aead_payload: &[u8]) -> Result<bool, NetError> {
        let mut wire = Vec::with_capacity(crate::RELAY_HEADER_SIZE + aead_payload.len());
        wire.extend_from_slice(&crate::RELAY_MAGIC);
        wire.extend_from_slice(&self.allocation_id);
        wire.extend_from_slice(&self.hmac_tag);
        wire.extend_from_slice(aead_payload);
        match self.socket.try_send_to(&wire, self.relay_server) {
            Ok(_) => Ok(true),
            Err(ref e) if e.kind() == std::io::ErrorKind::WouldBlock => Ok(false),
            Err(e) => Err(NetError::Io(e)),
        }
    }

    /// Attempts a non-blocking receive of the next opaque E2EE payload from the Relay server,
    /// reusing `scratch` to avoid per-poll allocations.
    pub fn try_recv_opaque(&self, scratch: &mut [u8]) -> Result<Option<Vec<u8>>, NetError> {
        loop {
            match self.socket.try_recv_from(scratch) {
                Ok((len, from)) => {
                    if from != self.relay_server {
                        continue;
                    }
                    if let Ok(pkt) = RelayPacket::decode(&scratch[..len]) {
                        if !pkt.payload.is_empty() {
                            return Ok(Some(pkt.payload));
                        }
                    }
                }
                Err(ref e)
                    if e.kind() == std::io::ErrorKind::WouldBlock
                        || e.kind() == std::io::ErrorKind::ConnectionReset =>
                {
                    return Ok(None);
                }
                Err(e) => return Err(NetError::Io(e)),
            }
        }
    }

    /// Receives and unwraps the next opaque E2EE payload from the Relay server.
    pub async fn recv_opaque(&self) -> Result<Vec<u8>, NetError> {
        let mut buf = vec![0u8; DEFAULT_MAX_UDP_BYTES + 64];
        loop {
            let (len, from) = self.socket.recv_from(&mut buf).await?;
            if from != self.relay_server {
                continue;
            }
            if let Ok(pkt) = RelayPacket::decode(&buf[..len]) {
                if !pkt.payload.is_empty() {
                    return Ok(pkt.payload);
                }
            }
        }
    }
}
