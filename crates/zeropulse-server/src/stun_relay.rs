//! UDP STUN-lite and opaque E2EE Relay server.

use std::collections::HashMap;
use std::net::SocketAddr;
use std::sync::Arc;
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use rand_core::{OsRng, RngCore};
use tokio::net::UdpSocket;
use tokio::sync::{Mutex, RwLock};
use zeropulse_net::{
    verify_relay_allocation, RelayPacket, StunKind, StunPacket, RELAY_MAGIC, STUN_MAGIC,
};

use crate::{IpRateLimiter, ServerConfig};

/// Paired allocation entry for opaque Relay forwarding.
#[derive(Debug, Clone)]
pub struct RelayAllocation {
    pub peer_allocation_id: [u8; 16],
    pub addr: Option<SocketAddr>,
    pub expires_at_unix: u64,
}

/// Thread-safe in-memory table of active Relay allocations.
#[derive(Default)]
pub struct RelayState {
    allocations: RwLock<HashMap<[u8; 16], RelayAllocation>>,
}

impl RelayState {
    pub fn new() -> Self {
        Self::default()
    }

    /// Creates a symmetric pair of Relay allocation IDs for two peers.
    pub async fn allocate_pair(&self, expires_at_unix: u64) -> ([u8; 16], [u8; 16]) {
        let mut alloc_a = [0u8; 16];
        let mut alloc_b = [0u8; 16];
        OsRng.fill_bytes(&mut alloc_a);
        OsRng.fill_bytes(&mut alloc_b);

        let mut map = self.allocations.write().await;
        map.insert(
            alloc_a,
            RelayAllocation {
                peer_allocation_id: alloc_b,
                addr: None,
                expires_at_unix,
            },
        );
        map.insert(
            alloc_b,
            RelayAllocation {
                peer_allocation_id: alloc_a,
                addr: None,
                expires_at_unix,
            },
        );

        (alloc_a, alloc_b)
    }
}

/// Runs the UDP STUN-lite & opaque Relay forwarding loop.
pub async fn run_stun_relay_loop(
    socket: Arc<UdpSocket>,
    config: Arc<ServerConfig>,
    relay_state: Arc<RelayState>,
    rate_limiter: Arc<Mutex<IpRateLimiter>>,
) {
    let mut buf = vec![0u8; config.max_udp_bytes.max(1500) + 64];

    loop {
        let Ok((len, from)) = socket.recv_from(&mut buf).await else {
            continue;
        };

        if len > config.max_udp_bytes || len < 4 {
            continue;
        }

        let allowed = {
            let mut rl = rate_limiter.lock().await;
            rl.check_and_increment(from.ip(), Instant::now())
        };
        if !allowed {
            continue;
        }

        let data = &buf[..len];
        if data[0..4] == STUN_MAGIC {
            if let Ok(pkt) = StunPacket::decode(data) {
                if pkt.kind == StunKind::Request {
                    let resp = StunPacket {
                        kind: StunKind::Response,
                        tx_id: pkt.tx_id,
                        mapped_addr: Some(from),
                    };
                    let _ = socket.send_to(&resp.encode(), from).await;
                }
            }
        } else if data[0..4] == RELAY_MAGIC {
            let Ok(pkt) = RelayPacket::decode(data) else {
                continue;
            };
            if !verify_relay_allocation(&config.relay_secret, &pkt.allocation_id, &pkt.hmac_tag) {
                continue;
            }

            let now_unix = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_secs();

            let target_addr = {
                let map = relay_state.allocations.read().await;
                let Some(entry) = map.get(&pkt.allocation_id) else {
                    continue;
                };
                if entry.expires_at_unix < now_unix {
                    continue;
                }
                if entry.addr == Some(from) {
                    map.get(&entry.peer_allocation_id).and_then(|peer| peer.addr)
                } else {
                    drop(map);
                    let mut map = relay_state.allocations.write().await;
                    let Some(entry) = map.get_mut(&pkt.allocation_id) else {
                        continue;
                    };
                    if entry.expires_at_unix < now_unix {
                        continue;
                    }
                    entry.addr = Some(from);
                    let peer_id = entry.peer_allocation_id;
                    map.get(&peer_id).and_then(|peer| peer.addr)
                }
            };

            if !pkt.payload.is_empty() {
                if let Some(dest) = target_addr {
                    let _ = socket.send_to(data, dest).await;
                }
            }
        }
    }
}
