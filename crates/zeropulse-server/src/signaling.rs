//! WebSocket(/TLS) signaling server with ephemeral peer registry and IP rate limiting.

use std::collections::HashMap;
use std::fs::File;
use std::io::BufReader;
use std::net::SocketAddr;
use std::sync::Arc;
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use futures_util::{SinkExt, StreamExt};
use tokio::io::{AsyncRead, AsyncWrite};
use tokio::net::TcpListener;
use tokio::sync::{mpsc, Mutex, RwLock};
use tokio_rustls::TlsAcceptor;
use tokio_tungstenite::tungstenite::protocol::WebSocketConfig;
use tokio_tungstenite::tungstenite::Message;
use zeropulse_net::{hex_encode_16, sign_relay_allocation, validate_peer_id, SignalingMessage};

use crate::stun_relay::RelayState;
use crate::{IpRateLimiter, ServerConfig};

/// Shared in-memory registry of connected signaling peers.
#[derive(Default)]
pub struct SignalingState {
    peers: RwLock<HashMap<String, mpsc::UnboundedSender<SignalingMessage>>>,
}

impl SignalingState {
    pub fn new() -> Self {
        Self::default()
    }

    /// Returns the current number of registered peers (useful for leak/cleanup checks).
    pub async fn peer_count(&self) -> usize {
        self.peers.read().await.len()
    }
}

/// Builds an optional `TlsAcceptor` when `ZEROPULSE_TLS_CERT_PATH` and `ZEROPULSE_TLS_KEY_PATH` are set.
pub fn build_tls_acceptor(config: &ServerConfig) -> Result<Option<TlsAcceptor>, std::io::Error> {
    let (Some(cert_path), Some(key_path)) = (&config.tls_cert_path, &config.tls_key_path) else {
        return Ok(None);
    };

    let cert_file = File::open(cert_path)?;
    let mut cert_reader = BufReader::new(cert_file);
    let certs: Vec<_> = rustls_pemfile::certs(&mut cert_reader).collect::<Result<_, _>>()?;

    let key_file = File::open(key_path)?;
    let mut key_reader = BufReader::new(key_file);
    let key = rustls_pemfile::private_key(&mut key_reader)?
        .ok_or_else(|| std::io::Error::new(std::io::ErrorKind::InvalidInput, "missing TLS key"))?;

    let tls_cfg = rustls::ServerConfig::builder()
        .with_no_client_auth()
        .with_single_cert(certs, key)
        .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidInput, e))?;

    Ok(Some(TlsAcceptor::from(Arc::new(tls_cfg))))
}

/// Accepts incoming TCP/TLS connections and upgrades them to WebSocket signaling sessions.
pub async fn run_signaling_loop(
    listener: TcpListener,
    tls_acceptor: Option<TlsAcceptor>,
    config: Arc<ServerConfig>,
    state: Arc<SignalingState>,
    relay_state: Arc<RelayState>,
    rate_limiter: Arc<Mutex<IpRateLimiter>>,
) {
    loop {
        let Ok((stream, addr)) = listener.accept().await else {
            continue;
        };

        let cfg = Arc::clone(&config);
        let st = Arc::clone(&state);
        let rel = Arc::clone(&relay_state);
        let rl = Arc::clone(&rate_limiter);
        let tls = tls_acceptor.clone();

        tokio::spawn(async move {
            if let Some(acceptor) = tls {
                if let Ok(tls_stream) = acceptor.accept(stream).await {
                    handle_ws_connection(tls_stream, addr, cfg, st, rel, rl).await;
                }
            } else {
                handle_ws_connection(stream, addr, cfg, st, rel, rl).await;
            }
        });
    }
}

async fn handle_ws_connection<S>(
    stream: S,
    addr: SocketAddr,
    config: Arc<ServerConfig>,
    state: Arc<SignalingState>,
    relay_state: Arc<RelayState>,
    rate_limiter: Arc<Mutex<IpRateLimiter>>,
) where
    S: AsyncRead + AsyncWrite + Unpin + Send + 'static,
{
    let mut ws_cfg = WebSocketConfig::default();
    ws_cfg.max_message_size = Some(config.max_ws_msg_bytes);
    ws_cfg.max_frame_size = Some(config.max_ws_msg_bytes);

    let Ok(ws) = tokio_tungstenite::accept_async_with_config(stream, Some(ws_cfg)).await else {
        return;
    };

    let (mut ws_sink, mut ws_stream) = ws.split();
    let (tx, mut rx) = mpsc::unbounded_channel::<SignalingMessage>();

    let writer_task = tokio::spawn(async move {
        while let Some(msg) = rx.recv().await {
            if let Ok(json) = serde_json::to_string(&msg) {
                if ws_sink.send(Message::Text(json.into())).await.is_err() {
                    break;
                }
            }
        }
    });

    let mut registered_peer: Option<String> = None;

    while let Some(frame_res) = ws_stream.next().await {
        let Ok(frame) = frame_res else {
            break;
        };

        let allowed = {
            let mut rl = rate_limiter.lock().await;
            rl.check_and_increment(addr.ip(), Instant::now())
        };
        if !allowed {
            let _ = tx.send(SignalingMessage::Error {
                message: "rate limit exceeded".to_owned(),
            });
            continue;
        }

        let Message::Text(text) = frame else {
            continue;
        };
        if text.len() > config.max_ws_msg_bytes {
            let _ = tx.send(SignalingMessage::Error {
                message: "message exceeds max size".to_owned(),
            });
            break;
        }

        let Ok(msg) = serde_json::from_str::<SignalingMessage>(&text) else {
            let _ = tx.send(SignalingMessage::Error {
                message: "invalid signaling JSON".to_owned(),
            });
            continue;
        };

        match msg {
            SignalingMessage::Register { peer_id } => {
                if !validate_peer_id(&peer_id) {
                    let _ = tx.send(SignalingMessage::Error {
                        message: "invalid peer_id".to_owned(),
                    });
                    continue;
                }
                state.peers.write().await.insert(peer_id.clone(), tx.clone());
                registered_peer = Some(peer_id.clone());
                let _ = tx.send(SignalingMessage::Registered { peer_id });
            }
            SignalingMessage::Offer { ref to, .. }
            | SignalingMessage::Answer { ref to, .. }
            | SignalingMessage::IceCandidate { ref to, .. } => {
                if let Some(target_tx) = state.peers.read().await.get(to).cloned() {
                    let _ = target_tx.send(msg);
                } else {
                    let _ = tx.send(SignalingMessage::Error {
                        message: format!("peer '{to}' not found"),
                    });
                }
            }
            SignalingMessage::RelayTokenRequest {
                peer_id,
                target_peer_id,
            } => {
                if !validate_peer_id(&peer_id) || !validate_peer_id(&target_peer_id) {
                    let _ = tx.send(SignalingMessage::Error {
                        message: "invalid peer_id for relay allocation".to_owned(),
                    });
                    continue;
                }

                let now_unix = SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .unwrap_or_default()
                    .as_secs();
                let expires_at_unix = now_unix + 3600;

                let (alloc_a, alloc_b) = relay_state.allocate_pair(expires_at_unix).await;
                let tag_a = sign_relay_allocation(&config.relay_secret, &alloc_a);
                let tag_b = sign_relay_allocation(&config.relay_secret, &alloc_b);

                let _ = tx.send(SignalingMessage::RelayTokenResponse {
                    allocation_id: hex_encode_16(&alloc_a),
                    hmac_tag: hex_encode_16(&tag_a),
                    target_allocation_id: hex_encode_16(&alloc_b),
                    relay_port: config.relay_port,
                    expires_at_unix,
                });

                if let Some(target_tx) = state.peers.read().await.get(&target_peer_id).cloned() {
                    let _ = target_tx.send(SignalingMessage::RelayTokenResponse {
                        allocation_id: hex_encode_16(&alloc_b),
                        hmac_tag: hex_encode_16(&tag_b),
                        target_allocation_id: hex_encode_16(&alloc_a),
                        relay_port: config.relay_port,
                        expires_at_unix,
                    });
                }
            }
            SignalingMessage::Ping => {
                let _ = tx.send(SignalingMessage::Pong);
            }
            _ => {}
        }
    }

    if let Some(peer_id) = registered_peer {
        state.peers.write().await.remove(&peer_id);
    }
    writer_task.abort();
}
