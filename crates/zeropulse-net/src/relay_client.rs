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
