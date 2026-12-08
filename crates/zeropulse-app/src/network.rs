//! Background Tokio networking worker for signaling, ICE/Relay, and E2EE handshake.

use std::net::SocketAddr;
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::Arc;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use tokio::net::{lookup_host, UdpSocket};
use tokio::sync::mpsc::{unbounded_channel, UnboundedReceiver, UnboundedSender};
use zeropulse_core::{
    DeviceIdentity, EphemeralHandshake, Frame, HandshakeMessage, HandshakeRole, MessageType,
    Transport,
};
use zeropulse_net::{
    discover_reflexive_addr, hex_decode_16, punch_hole, validate_peer_id, NetworkTransport,
    RelayClient, SignalingClient, SignalingMessage, TransportMode,
};

use crate::session::AppConfig;

#[derive(Debug, Clone)]
pub enum NetCommand {
    Reconnect(AppConfig),
    SendOffer {
        target_peer_id: String,
        adhoc_code: String,
    },
    AcceptOffer {
        peer_id: String,
        permissions_bitmask: u32,
    },
    RejectOffer {
        peer_id: String,
    },
    Disconnect,
}

#[derive(Debug, Clone)]
pub enum NetEvent {
    Connecting(String),
    Registered { peer_id: String, url: String },
    IncomingOffer { from: String, code: String },
    OfferRejected { from: String },
    SessionEstablished { peer_id: String, mode: String },
    SessionClosed(String),
    Error(String),
}

#[derive(Debug, Serialize, Deserialize)]
struct OfferPayload {
    code: String,
}

#[derive(Debug, Serialize, Deserialize)]
struct AnswerPayload {
    accepted: bool,
    permissions_bitmask: u32,
}

struct PendingSession {
    peer_id: String,
    role: HandshakeRole,
    socket: Option<Arc<UdpSocket>>,
    remote_candidates: Vec<SocketAddr>,
    transport_started: bool,
}

/// Owns the background Tokio runtime and bridges UI commands/events to `zeropulse-net`.
pub struct NetworkWorker {
    cmd_tx: UnboundedSender<NetCommand>,
    event_rx: Receiver<NetEvent>,
    _runtime: tokio::runtime::Runtime,
}

impl NetworkWorker {
    pub fn spawn(
        identity: Arc<DeviceIdentity>,
        local_peer_id: String,
        initial_config: AppConfig,
    ) -> std::io::Result<Self> {
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .build()?;
        let (cmd_tx, cmd_rx) = unbounded_channel();
        let (event_tx, event_rx) = mpsc::channel();
        let handle = runtime.handle().clone();

        runtime.spawn(run_worker_loop(
            handle,
            identity,
            local_peer_id,
            initial_config,
            cmd_rx,
            event_tx,
        ));

        Ok(Self {
            cmd_tx,
            event_rx,
            _runtime: runtime,
        })
    }

    pub fn send(&self, cmd: NetCommand) {
        let _ = self.cmd_tx.send(cmd);
    }

    pub fn try_recv(&self) -> Option<NetEvent> {
        self.event_rx.try_recv().ok()
    }
}

async fn run_worker_loop(
    runtime: tokio::runtime::Handle,
    identity: Arc<DeviceIdentity>,
    local_peer_id: String,
    mut config: AppConfig,
    mut cmd_rx: UnboundedReceiver<NetCommand>,
    event_tx: Sender<NetEvent>,
) {
    loop {
        if let Err(err) = config.validate_signaling_url() {
            let _ = event_tx.send(NetEvent::Error(err));
            match cmd_rx.recv().await {
                Some(NetCommand::Reconnect(new_cfg)) => {
                    config = new_cfg;
                    continue;
                }
                Some(_) => continue,
                None => return,
            }
        }

        let _ = event_tx.send(NetEvent::Connecting(config.signaling_url.clone()));
        let mut signaling =
            match SignalingClient::connect(&config.signaling_url, local_peer_id.clone()).await {
                Ok(client) => {
                    let _ = event_tx.send(NetEvent::Registered {
                        peer_id: local_peer_id.clone(),
                        url: config.signaling_url.clone(),
                    });
                    client
                }
                Err(err) => {
                    let _ = event_tx.send(NetEvent::Error(format!(
                        "Signaling connect failed: {err}"
                    )));
                    tokio::select! {
                        cmd = cmd_rx.recv() => {
                            match cmd {
                                Some(NetCommand::Reconnect(new_cfg)) => config = new_cfg,
                                None => return,
                                _ => {}
                            }
                        }
                        _ = tokio::time::sleep(Duration::from_secs(3)) => {}
                    }
                    continue;
                }
            };

        let mut pending: Option<PendingSession> = None;
        let mut keepalive = tokio::time::interval(Duration::from_secs(20));
        keepalive.tick().await;

        let mut should_reconnect = false;
        while !should_reconnect {
            tokio::select! {
                _ = keepalive.tick() => {
                    if signaling.send(&SignalingMessage::Ping).await.is_err() {
                        should_reconnect = true;
                    }
                }
                cmd = cmd_rx.recv() => {
                    match cmd {
                        None => return,
                        Some(NetCommand::Reconnect(new_cfg)) => {
                            config = new_cfg;
                            pending = None;
                            should_reconnect = true;
                        }
                        Some(NetCommand::Disconnect) => {
                            pending = None;
                            let _ = event_tx.send(NetEvent::SessionClosed("Disconnected.".to_owned()));
                        }
                        Some(NetCommand::SendOffer { target_peer_id, adhoc_code }) => {
                            if !validate_peer_id(&target_peer_id) {
                                let _ = event_tx.send(NetEvent::Error(
                                    "Invalid Peer ID (must be 4-64 alphanumeric, '-' or '_').".to_owned(),
                                ));
                                continue;
                            }
                            let sdp = serde_json::to_string(&OfferPayload { code: adhoc_code })
                                .unwrap_or_default();
                            let msg = SignalingMessage::Offer {
                                from: local_peer_id.clone(),
                                to: target_peer_id.clone(),
                                sdp,
                            };
                            if let Err(err) = signaling.send(&msg).await {
                                let _ = event_tx.send(NetEvent::Error(format!("Failed to send offer: {err}")));
                                should_reconnect = true;
                            } else {
                                pending = Some(PendingSession {
                                    peer_id: target_peer_id,
                                    role: HandshakeRole::Initiator,
                                    socket: None,
                                    remote_candidates: Vec::new(),
                                    transport_started: false,
                                });
                            }
                        }
                        Some(NetCommand::AcceptOffer { peer_id, permissions_bitmask }) => {
                            let sdp = serde_json::to_string(&AnswerPayload {
                                accepted: true,
                                permissions_bitmask,
                            })
                            .unwrap_or_default();
                            let msg = SignalingMessage::Answer {
                                from: local_peer_id.clone(),
                                to: peer_id.clone(),
                                sdp,
                            };
                            if let Err(err) = signaling.send(&msg).await {
                                let _ = event_tx.send(NetEvent::Error(format!("Failed to send answer: {err}")));
                                should_reconnect = true;
                                continue;
                            }

                            let mut sess = PendingSession {
                                peer_id: peer_id.clone(),
                                role: HandshakeRole::Responder,
                                socket: None,
                                remote_candidates: Vec::new(),
                                transport_started: false,
                            };
                            if let Ok(sock) = begin_ice_discovery(&mut signaling, &local_peer_id, &peer_id, &config.relay_addr).await {
                                sess.socket = Some(sock);
                            }
                            pending = Some(sess);
                        }
                        Some(NetCommand::RejectOffer { peer_id }) => {
                            let sdp = serde_json::to_string(&AnswerPayload {
                                accepted: false,
                                permissions_bitmask: 0,
                            })
                            .unwrap_or_default();
                            let _ = signaling
                                .send(&SignalingMessage::Answer {
                                    from: local_peer_id.clone(),
                                    to: peer_id,
                                    sdp,
                                })
                                .await;
                            pending = None;
                        }
                    }
                }
                incoming = signaling.recv() => {
                    match incoming {
                        Ok(Some(msg)) => {
                            handle_signaling_msg(
                                msg,
                                &mut signaling,
                                &runtime,
                                &identity,
                                &local_peer_id,
                                &config,
                                &mut pending,
                                &event_tx,
                            )
                            .await;
                        }
                        Ok(None) => {
                            let _ = event_tx.send(NetEvent::Error("Signaling connection closed.".to_owned()));
                            should_reconnect = true;
                        }
                        Err(err) => {
                            let _ = event_tx.send(NetEvent::Error(format!("Signaling error: {err}")));
                            should_reconnect = true;
                        }
                    }
                }
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
async fn handle_signaling_msg(
    msg: SignalingMessage,
    signaling: &mut SignalingClient,
    runtime: &tokio::runtime::Handle,
    identity: &Arc<DeviceIdentity>,
    local_peer_id: &str,
    config: &AppConfig,
    pending: &mut Option<PendingSession>,
    event_tx: &Sender<NetEvent>,
) {
    match msg {
        SignalingMessage::Offer { from, sdp, .. } => {
            if let Ok(payload) = serde_json::from_str::<OfferPayload>(&sdp) {
                let _ = event_tx.send(NetEvent::IncomingOffer {
                    from,
                    code: payload.code,
                });
            } else {
                let _ = event_tx.send(NetEvent::Error(format!(
                    "Malformed offer payload from {from}"
                )));
            }
        }
        SignalingMessage::Answer { from, sdp, .. } => {
            let Ok(answer) = serde_json::from_str::<AnswerPayload>(&sdp) else {
                let _ = event_tx.send(NetEvent::Error(format!(
                    "Malformed answer payload from {from}"
                )));
                return;
            };
            if !answer.accepted {
                *pending = None;
                let _ = event_tx.send(NetEvent::OfferRejected { from });
                return;
            }
            if let Some(sess) = pending.as_mut() {
                if sess.peer_id == from {
                    if let Ok(sock) =
                        begin_ice_discovery(signaling, local_peer_id, &from, &config.relay_addr)
                            .await
                    {
                        sess.socket = Some(sock);
                    }
                    // Initiator requests relay allocation fallback if hole punch doesn't complete.
                    let _ = signaling
                        .send(&SignalingMessage::RelayTokenRequest {
                            peer_id: local_peer_id.to_owned(),
                            target_peer_id: from,
                        })
                        .await;
                }
            }
        }
        SignalingMessage::IceCandidate {
            from, candidate, ..
        } => {
            if let Some(sess) = pending.as_mut() {
                if sess.peer_id == from && !sess.transport_started {
                    sess.remote_candidates.push(candidate);
                    if let Some(sock) = sess.socket.clone() {
                        if let Ok(peer_addr) =
                            punch_hole(&sock, &sess.remote_candidates, Duration::from_millis(900))
                                .await
                        {
                            sess.transport_started = true;
                            spawn_e2ee_handshake_thread(
                                TransportMode::DirectP2P {
                                    socket: sock,
                                    peer_addr,
                                },
                                "Direct P2P".to_owned(),
                                runtime.clone(),
                                Arc::clone(identity),
                                sess.role,
                                sess.peer_id.clone(),
                                event_tx.clone(),
                            );
                        }
                    }
                }
            }
        }
        SignalingMessage::RelayTokenResponse {
            allocation_id,
            hmac_tag,
            relay_port,
            ..
        } => {
            if let Some(sess) = pending.as_mut() {
                if sess.transport_started {
                    return;
                }
                let sock = match sess.socket.clone() {
                    Some(s) => s,
                    None => match UdpSocket::bind("0.0.0.0:0").await {
                        Ok(s) => Arc::new(s),
                        Err(e) => {
                            let _ = event_tx
                                .send(NetEvent::Error(format!("UDP bind failed: {e}")));
                            return;
                        }
                    },
                };
                let Some(relay_addr) = resolve_relay_addr(&config.relay_addr, relay_port).await
                else {
                    let _ = event_tx.send(NetEvent::Error(format!(
                        "Could not resolve relay address '{}'",
                        config.relay_addr
                    )));
                    return;
                };
                let (Ok(alloc_bytes), Ok(tag_bytes)) =
                    (hex_decode_16(&allocation_id), hex_decode_16(&hmac_tag))
                else {
                    let _ = event_tx.send(NetEvent::Error(
                        "Invalid relay token encoding from server.".to_owned(),
                    ));
                    return;
                };
                let relay = RelayClient::new(sock, relay_addr, alloc_bytes, tag_bytes);
                if let Err(err) = relay.register_allocation().await {
                    let _ = event_tx
                        .send(NetEvent::Error(format!("Relay registration failed: {err}")));
                    return;
                }
                sess.transport_started = true;
                spawn_e2ee_handshake_thread(
                    TransportMode::Relay(relay),
                    "UDP Relay".to_owned(),
                    runtime.clone(),
                    Arc::clone(identity),
                    sess.role,
                    sess.peer_id.clone(),
                    event_tx.clone(),
                );
            }
        }
        SignalingMessage::Error { message } => {
            *pending = None;
            let _ = event_tx.send(NetEvent::Error(format!("Server: {message}")));
        }
        SignalingMessage::Ping | SignalingMessage::Pong | SignalingMessage::Registered { .. } => {}
        SignalingMessage::Register { .. } | SignalingMessage::RelayTokenRequest { .. } => {}
    }
}

async fn begin_ice_discovery(
    signaling: &mut SignalingClient,
    local_peer_id: &str,
    target_peer_id: &str,
    relay_addr_str: &str,
) -> std::io::Result<Arc<UdpSocket>> {
    let sock = Arc::new(UdpSocket::bind("0.0.0.0:0").await?);
    if let Some(stun_addr) = resolve_relay_addr(relay_addr_str, 3478).await {
        if let Ok(reflexive) =
            discover_reflexive_addr(&sock, stun_addr, Duration::from_secs(2)).await
        {
            let _ = signaling
                .send(&SignalingMessage::IceCandidate {
                    from: local_peer_id.to_owned(),
                    to: target_peer_id.to_owned(),
                    candidate: reflexive,
                })
                .await;
        }
    }
    Ok(sock)
}

async fn resolve_relay_addr(addr: &str, default_port: u16) -> Option<SocketAddr> {
    if let Ok(parsed) = addr.parse::<SocketAddr>() {
        return Some(SocketAddr::new(parsed.ip(), default_port));
    }
    let with_port = if addr.contains(':') {
        addr.to_owned()
    } else {
        format!("{addr}:{default_port}")
    };
    let resolved = lookup_host(&with_port)
        .await
        .ok()?
        .next()
        .map(|sa| {
            SocketAddr::new(
                sa.ip(),
                if addr.contains(':') {
                    sa.port()
                } else {
                    default_port
                },
            )
        });
    resolved
}

fn spawn_e2ee_handshake_thread(
    mode: TransportMode,
    mode_label: String,
    runtime: tokio::runtime::Handle,
    identity: Arc<DeviceIdentity>,
    role: HandshakeRole,
    peer_id: String,
    event_tx: Sender<NetEvent>,
) {
    std::thread::spawn(move || {
        let mut transport = NetworkTransport::new(mode, runtime);
        let handshake = EphemeralHandshake::new(&identity);
        let msg_type = match role {
            HandshakeRole::Initiator => MessageType::HandshakeInit,
            HandshakeRole::Responder => MessageType::HandshakeResponse,
        };
        let frame = match Frame::new(msg_type, handshake.message().to_bytes().to_vec())
            .and_then(|f| f.encode())
        {
            Ok(bytes) => bytes,
            Err(err) => {
                let _ = event_tx.send(NetEvent::Error(format!("Handshake encode error: {err}")));
                return;
            }
        };

        if let Err(err) = transport.send_bytes(&frame) {
            let _ = event_tx.send(NetEvent::Error(format!("Handshake send error: {err}")));
            return;
        }

        let deadline = Instant::now() + Duration::from_secs(5);
        while Instant::now() < deadline {
            match transport.recv_bytes() {
                Ok(Some(raw)) => {
                    let Ok(peer_frame) = Frame::decode(&raw) else {
                        continue;
                    };
                    let Ok(peer_msg) = HandshakeMessage::from_bytes(&peer_frame.payload) else {
                        continue;
                    };
                    match handshake.finish(&peer_msg, role) {
                        Ok((_peer_vk, _cipher)) => {
                            let _ = event_tx.send(NetEvent::SessionEstablished {
                                peer_id,
                                mode: mode_label,
                            });
                            return;
                        }
                        Err(err) => {
                            let _ = event_tx
                                .send(NetEvent::Error(format!("E2EE verification failed: {err}")));
                            return;
                        }
                    }
                }
                Ok(None) => std::thread::sleep(Duration::from_millis(10)),
                Err(err) => {
                    let _ = event_tx.send(NetEvent::Error(format!("Transport recv error: {err}")));
                    return;
                }
            }
        }

        let _ = event_tx.send(NetEvent::Error("E2EE handshake timed out.".to_owned()));
    });
}
