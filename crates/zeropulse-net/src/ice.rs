//! STUN-lite reflexive address discovery and ICE-lite UDP hole punching.

use std::net::SocketAddr;
use std::time::{Duration, Instant};

use rand_core::{OsRng, RngCore};
use tokio::net::UdpSocket;

use crate::{NetError, StunKind, StunPacket, DEFAULT_MAX_UDP_BYTES};

/// Queries a ZeroPulse STUN-lite server to discover our reflexive public `SocketAddr`.
pub async fn discover_reflexive_addr(
    socket: &UdpSocket,
    stun_server: SocketAddr,
    timeout: Duration,
) -> Result<SocketAddr, NetError> {
    let mut tx_id = [0u8; 16];
    OsRng.fill_bytes(&mut tx_id);

    let req = StunPacket {
        kind: StunKind::Request,
        tx_id,
        mapped_addr: None,
    }
    .encode();

    let deadline = Instant::now() + timeout;
    let mut buf = [0u8; DEFAULT_MAX_UDP_BYTES];
    let mut retry_interval = tokio::time::interval(Duration::from_millis(400));

    loop {
        let now = Instant::now();
        if now >= deadline {
            return Err(NetError::StunTimeout);
        }
        let remaining = deadline - now;

        tokio::select! {
            _ = retry_interval.tick() => {
                let _ = socket.send_to(&req, stun_server).await;
            }
            recv_res = tokio::time::timeout(remaining, socket.recv_from(&mut buf)) => {
                match recv_res {
                    Ok(Ok((len, _from))) => {
                        if let Ok(pkt) = StunPacket::decode(&buf[..len]) {
                            if pkt.kind == StunKind::Response && pkt.tx_id == tx_id {
                                if let Some(addr) = pkt.mapped_addr {
                                    return Ok(addr);
                                }
                            }
                        }
                    }
                    Ok(Err(e)) if e.kind() == std::io::ErrorKind::ConnectionReset => {}
                    Ok(Err(e)) => return Err(NetError::Io(e)),
                    Err(_) => return Err(NetError::StunTimeout),
                }
            }
        }
    }
}

/// Performs ICE-lite UDP hole punching against `remote_candidates` until `timeout`.
///
/// Returns the first confirmed reachable remote `SocketAddr`.
pub async fn punch_hole(
    socket: &UdpSocket,
    remote_candidates: &[SocketAddr],
    timeout: Duration,
) -> Result<SocketAddr, NetError> {
    if remote_candidates.is_empty() {
        return Err(NetError::HolePunchTimeout);
    }

    let mut tx_id = [0u8; 16];
    OsRng.fill_bytes(&mut tx_id);

    let probe = StunPacket {
        kind: StunKind::HolePunch,
        tx_id,
        mapped_addr: None,
    }
    .encode();

    let deadline = Instant::now() + timeout;
    let mut buf = [0u8; DEFAULT_MAX_UDP_BYTES];
    let mut probe_interval = tokio::time::interval(Duration::from_millis(50));

    loop {
        let now = Instant::now();
        if now >= deadline {
            return Err(NetError::HolePunchTimeout);
        }
        let remaining = deadline - now;

        tokio::select! {
            _ = probe_interval.tick() => {
                for &cand in remote_candidates {
                    let _ = socket.send_to(&probe, cand).await;
                }
            }
            recv_res = tokio::time::timeout(remaining, socket.recv_from(&mut buf)) => {
                match recv_res {
                    Ok(Ok((len, from))) => {
                        if let Ok(pkt) = StunPacket::decode(&buf[..len]) {
                            match pkt.kind {
                                StunKind::HolePunch => {
                                    let ack = StunPacket {
                                        kind: StunKind::HolePunchAck,
                                        tx_id: pkt.tx_id,
                                        mapped_addr: None,
                                    };
                                    let _ = socket.send_to(&ack.encode(), from).await;
                                    return Ok(from);
                                }
                                StunKind::HolePunchAck if pkt.tx_id == tx_id => {
                                    return Ok(from);
                                }
                                _ => {}
                            }
                        }
                    }
                    Ok(Err(e)) if e.kind() == std::io::ErrorKind::ConnectionReset => {
                        // Windows returns WSAECONNRESET on ICMP Port Unreachable during simultaneous open; keep probing.
                    }
                    Ok(Err(e)) => return Err(NetError::Io(e)),
                    Err(_) => return Err(NetError::HolePunchTimeout),
                }
            }
        }
    }
}
