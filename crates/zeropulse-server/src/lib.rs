//! `zeropulse-server` — Unified WebSocket/TLS signaling, STUN-lite, and opaque UDP Relay server.

pub mod signaling;
pub mod stun_relay;

use std::collections::HashMap;
use std::net::{IpAddr, SocketAddr};
use std::sync::Arc;
use std::time::{Duration, Instant};

use rand_core::{OsRng, RngCore};
use tokio::net::{TcpListener, UdpSocket};
use tokio::sync::Mutex;
use tokio::task::JoinHandle;

use crate::signaling::SignalingState;
use crate::stun_relay::RelayState;

/// Configuration for `zeropulse-server`, loaded exclusively from `ZEROPULSE_*` env vars.
#[derive(Debug, Clone)]
pub struct ServerConfig {
    pub signaling_bind: SocketAddr,
    pub relay_bind: SocketAddr,
    pub relay_port: u16,
    pub relay_secret: Vec<u8>,
    pub tls_cert_path: Option<String>,
    pub tls_key_path: Option<String>,
    pub max_ws_msg_bytes: usize,
    pub max_udp_bytes: usize,
    pub rate_limit_per_sec: u32,
}

impl ServerConfig {
    /// Loads configuration from `ZEROPULSE_*` environment variables with safe defaults.
    pub fn from_env() -> Self {
        let signaling_bind = std::env::var("ZEROPULSE_SIGNALING_BIND")
            .ok()
            .and_then(|s| s.parse().ok())
            .unwrap_or_else(|| "0.0.0.0:8080".parse().unwrap());

        let relay_bind: SocketAddr = std::env::var("ZEROPULSE_RELAY_BIND")
            .ok()
            .and_then(|s| s.parse().ok())
            .unwrap_or_else(|| "0.0.0.0:3478".parse().unwrap());

        let relay_port = std::env::var("ZEROPULSE_RELAY_PORT")
            .ok()
            .and_then(|s| s.parse().ok())
            .unwrap_or_else(|| relay_bind.port());

        let relay_secret = match std::env::var("ZEROPULSE_RELAY_SECRET") {
            Ok(val) if !val.is_empty() => val.into_bytes(),
            _ => {
                let mut ephemeral = vec![0u8; 32];
                OsRng.fill_bytes(&mut ephemeral);
                ephemeral
            }
        };

        let tls_cert_path = std::env::var("ZEROPULSE_TLS_CERT_PATH")
            .ok()
            .filter(|s| !s.is_empty());
        let tls_key_path = std::env::var("ZEROPULSE_TLS_KEY_PATH")
            .ok()
            .filter(|s| !s.is_empty());

        let max_ws_msg_bytes = std::env::var("ZEROPULSE_MAX_WS_MSG_BYTES")
            .ok()
            .and_then(|s| s.parse().ok())
            .unwrap_or(65_536);

        let max_udp_bytes = std::env::var("ZEROPULSE_MAX_UDP_BYTES")
            .ok()
            .and_then(|s| s.parse().ok())
            .unwrap_or(1500);

        let rate_limit_per_sec = std::env::var("ZEROPULSE_RATE_LIMIT_PER_SEC")
            .ok()
            .and_then(|s| s.parse().ok())
            .unwrap_or(60);

        Self {
            signaling_bind,
            relay_bind,
            relay_port,
            relay_secret,
            tls_cert_path,
            tls_key_path,
            max_ws_msg_bytes,
            max_udp_bytes,
            rate_limit_per_sec,
        }
    }
}

/// Per-IP 1-second sliding window rate limiter.
#[derive(Debug)]
pub struct IpRateLimiter {
    limit_per_sec: u32,
    buckets: HashMap<IpAddr, (Instant, u32)>,
}

impl IpRateLimiter {
    pub fn new(limit_per_sec: u32) -> Self {
        Self {
            limit_per_sec,
            buckets: HashMap::new(),
        }
    }

    /// Returns `true` if `ip` is within its per-second quota, `false` if rate-limited.
    pub fn check_and_increment(&mut self, ip: IpAddr, now: Instant) -> bool {
        let entry = self.buckets.entry(ip).or_insert((now, 0));
        if now.duration_since(entry.0) >= Duration::from_secs(1) {
            *entry = (now, 1);
            true
        } else if entry.1 < self.limit_per_sec {
            entry.1 += 1;
            true
        } else {
            false
        }
    }
}

/// Running server handles and bound local addresses.
pub struct ServerHandle {
    pub signaling_addr: SocketAddr,
    pub relay_addr: SocketAddr,
    signaling_task: JoinHandle<()>,
    relay_task: JoinHandle<()>,
}

impl ServerHandle {
    /// Aborts background server tasks cleanly.
    pub fn shutdown(self) {
        self.signaling_task.abort();
        self.relay_task.abort();
    }
}

/// Starts both the WebSocket(/TLS) signaling server and the UDP STUN/Relay server.
pub async fn start_server(config: ServerConfig) -> Result<ServerHandle, std::io::Error> {
    let tcp_listener = TcpListener::bind(config.signaling_bind).await?;
    let signaling_addr = tcp_listener.local_addr()?;

    let udp_socket = Arc::new(UdpSocket::bind(config.relay_bind).await?);
    zeropulse_net::tune_udp_socket(
        &udp_socket,
        zeropulse_net::DEFAULT_UDP_SOCKET_BUFFER_BYTES,
        zeropulse_net::DEFAULT_UDP_SOCKET_BUFFER_BYTES,
    );
    let relay_addr = udp_socket.local_addr()?;

    let mut config = config;
    if config.relay_port == 0 {
        config.relay_port = relay_addr.port();
    }
    let config = Arc::new(config);

    let relay_state = Arc::new(RelayState::new());
    let signaling_state = Arc::new(SignalingState::new());
    let rate_limiter = Arc::new(Mutex::new(IpRateLimiter::new(config.rate_limit_per_sec)));

    let tls_acceptor = signaling::build_tls_acceptor(&config)?;

    let sig_cfg = Arc::clone(&config);
    let sig_state = Arc::clone(&signaling_state);
    let sig_relay = Arc::clone(&relay_state);
    let sig_rl = Arc::clone(&rate_limiter);
    let signaling_task = tokio::spawn(async move {
        signaling::run_signaling_loop(
            tcp_listener,
            tls_acceptor,
            sig_cfg,
            sig_state,
            sig_relay,
            sig_rl,
        )
        .await;
    });

    let udp_cfg = Arc::clone(&config);
    let udp_relay = Arc::clone(&relay_state);
    let udp_rl = Arc::clone(&rate_limiter);
    let relay_task = tokio::spawn(async move {
        stun_relay::run_stun_relay_loop(udp_socket, udp_cfg, udp_relay, udp_rl).await;
    });

    Ok(ServerHandle {
        signaling_addr,
        relay_addr,
        signaling_task,
        relay_task,
    })
}
