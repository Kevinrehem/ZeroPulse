//! Worker de rede em background (Tokio) para signaling, ICE/Relay, handshake E2EE e sessão ativa.

use std::collections::HashMap;
use std::net::SocketAddr;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::Arc;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use tokio::net::{lookup_host, UdpSocket};
use tokio::sync::mpsc::{unbounded_channel, UnboundedReceiver, UnboundedSender};
use zeropulse_audio::WasapiPlaybackBackend;
use zeropulse_capture::{enumerate_monitors, CaptureConfig, CaptureSession, DxgiDuplicator};
use zeropulse_codec::{OpenH264Decoder, OpenH264Encoder, OpusCodec, OpusConfig};
use zeropulse_core::{
    CapturedFrame, ControlMessage, DeviceIdentity, EncodedVideoChunk, EphemeralHandshake, Frame,
    HandshakeMessage, HandshakeRole, MediaPacket, MessageType, Permission, ProtocolMessage,
    ScreenCapture, SessionCipher, SessionPermissions, Transport, VideoEncoder,
};
use zeropulse_net::{
    discover_reflexive_addr, hex_decode_16, punch_hole, validate_peer_id, ChannelPriority,
    NetworkTransport, PrioritizedMux, RelayClient, SignalingClient, SignalingMessage,
    TransportMode,
};

use crate::audio::AppAudioController;
#[cfg(windows)]
use crate::input::{GatedInputHandler, Win32InputInjector};
use crate::session::AppConfig;

const MAX_UDP_CHUNK_PAYLOAD: usize = 1200;
const CHUNK_HEADER_LEN: usize = 8;
const E2EE_AAD: &[u8] = b"zeropulse-e2ee-frame-v1";

#[derive(Debug, Clone)]
pub enum NetCommand {
    Reconnect(AppConfig),
    SendOffer {
        target_peer_id: String,
        password: Option<String>,
    },
    AcceptOffer {
        peer_id: String,
        permissions_bitmask: u32,
    },
    RejectOffer {
        peer_id: String,
    },
    SessionProtocol(ProtocolMessage),
    UpdatePermissions(u32),
    UpdateAudioConfig {
        muted: bool,
        pids: Vec<u32>,
    },
    Disconnect,
}

#[derive(Debug, Clone)]
pub enum NetEvent {
    Connecting(String),
    Registered {
        peer_id: String,
        url: String,
    },
    IncomingOffer {
        from: String,
        password: Option<String>,
    },
    OfferRejected {
        from: String,
    },
    SessionEstablished {
        peer_id: String,
        mode: String,
        role: HandshakeRole,
        permissions: SessionPermissions,
    },
    PermissionsUpdated(SessionPermissions),
    VideoFrame(CapturedFrame),
    RemoteMonitorCount(usize),
    AudioState {
        selected_pids: Vec<u32>,
        warning: Option<String>,
    },
    SessionClosed(String),
    Error(String),
}

#[derive(Debug, Serialize, Deserialize)]
struct OfferPayload {
    #[serde(default)]
    password: Option<String>,
}

#[derive(Debug, Serialize, Deserialize)]
struct AnswerPayload {
    accepted: bool,
    permissions_bitmask: u32,
}

struct PendingSession {
    peer_id: String,
    role: HandshakeRole,
    permissions: SessionPermissions,
    socket: Option<Arc<UdpSocket>>,
    remote_candidates: Vec<SocketAddr>,
    transport_started: bool,
}

enum SessionThreadCmd {
    Send(ProtocolMessage),
    UpdatePermissions(u32),
    UpdateAudioConfig { muted: bool, pids: Vec<u32> },
    Disconnect,
}

/// Gerencia o runtime Tokio em background e faz a ponte entre a UI e o `zeropulse-net`.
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
                        "Falha ao conectar no servidor de sinalização: {err}"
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
        let mut active_session_tx: Option<Sender<SessionThreadCmd>> = None;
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
                            if let Some(tx) = active_session_tx.take() {
                                let _ = tx.send(SessionThreadCmd::Disconnect);
                            }
                            config = new_cfg;
                            pending = None;
                            should_reconnect = true;
                        }
                        Some(NetCommand::SessionProtocol(msg)) => {
                            if let Some(tx) = &active_session_tx {
                                let _ = tx.send(SessionThreadCmd::Send(msg));
                            }
                        }
                        Some(NetCommand::UpdatePermissions(bitmask)) => {
                            if let Some(tx) = &active_session_tx {
                                let _ = tx.send(SessionThreadCmd::UpdatePermissions(bitmask));
                            }
                        }
                        Some(NetCommand::UpdateAudioConfig { muted, pids }) => {
                            if let Some(tx) = &active_session_tx {
                                let _ = tx.send(SessionThreadCmd::UpdateAudioConfig { muted, pids });
                            }
                        }
                        Some(NetCommand::Disconnect) => {
                            if let Some(tx) = active_session_tx.take() {
                                let _ = tx.send(SessionThreadCmd::Disconnect);
                            }
                            pending = None;
                            let _ = event_tx.send(NetEvent::SessionClosed("Sessão encerrada.".to_owned()));
                        }
                        Some(NetCommand::SendOffer { target_peer_id, password }) => {
                            if !validate_peer_id(&target_peer_id) {
                                let _ = event_tx.send(NetEvent::Error(
                                    "ID do peer inválido (use 4 a 64 caracteres alfanuméricos, '-' ou '_').".to_owned(),
                                ));
                                continue;
                            }
                            let sdp = serde_json::to_string(&OfferPayload { password })
                                .unwrap_or_default();
                            let msg = SignalingMessage::Offer {
                                from: local_peer_id.clone(),
                                to: target_peer_id.clone(),
                                sdp,
                            };
                            if let Err(err) = signaling.send(&msg).await {
                                let _ = event_tx.send(NetEvent::Error(format!("Falha ao enviar solicitação: {err}")));
                                should_reconnect = true;
                            } else {
                                pending = Some(PendingSession {
                                    peer_id: target_peer_id,
                                    role: HandshakeRole::Initiator,
                                    permissions: SessionPermissions::empty(),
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
                                let _ = event_tx.send(NetEvent::Error(format!("Falha ao enviar resposta: {err}")));
                                should_reconnect = true;
                                continue;
                            }

                            let mut sess = PendingSession {
                                peer_id: peer_id.clone(),
                                role: HandshakeRole::Responder,
                                permissions: SessionPermissions::from_bits_truncate(permissions_bitmask),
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
                                &mut active_session_tx,
                                &event_tx,
                            )
                            .await;
                        }
                        Ok(None) => {
                            let _ = event_tx.send(NetEvent::Error("Conexão de sinalização encerrada.".to_owned()));
                            should_reconnect = true;
                        }
                        Err(err) => {
                            let _ = event_tx.send(NetEvent::Error(format!("Erro de sinalização: {err}")));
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
    active_session_tx: &mut Option<Sender<SessionThreadCmd>>,
    event_tx: &Sender<NetEvent>,
) {
    match msg {
        SignalingMessage::Offer { from, sdp, .. } => {
            if let Ok(payload) = serde_json::from_str::<OfferPayload>(&sdp) {
                let _ = event_tx.send(NetEvent::IncomingOffer {
                    from,
                    password: payload.password,
                });
            } else {
                let _ = event_tx.send(NetEvent::IncomingOffer {
                    from,
                    password: None,
                });
            }
        }
        SignalingMessage::Answer { from, sdp, .. } => {
            let Ok(answer) = serde_json::from_str::<AnswerPayload>(&sdp) else {
                let _ = event_tx.send(NetEvent::Error(format!(
                    "Resposta malformada recebida de {from}"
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
                    sess.permissions =
                        SessionPermissions::from_bits_truncate(answer.permissions_bitmask);
                    if let Ok(sock) =
                        begin_ice_discovery(signaling, local_peer_id, &from, &config.relay_addr)
                            .await
                    {
                        sess.socket = Some(sock);
                    }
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
                            let (tx, rx) = mpsc::channel();
                            *active_session_tx = Some(tx);
                            spawn_active_session_thread(
                                TransportMode::DirectP2P {
                                    socket: sock,
                                    peer_addr,
                                },
                                "P2P Direto".to_owned(),
                                runtime.clone(),
                                Arc::clone(identity),
                                sess.role,
                                sess.permissions,
                                sess.peer_id.clone(),
                                rx,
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
                            let _ = event_tx.send(NetEvent::Error(format!(
                                "Falha ao abrir socket UDP: {e}"
                            )));
                            return;
                        }
                    },
                };
                let Some(relay_addr) = resolve_relay_addr(&config.relay_addr, relay_port).await
                else {
                    let _ = event_tx.send(NetEvent::Error(format!(
                        "Não foi possível resolver o endereço do relay '{}'",
                        config.relay_addr
                    )));
                    return;
                };
                let (Ok(alloc_bytes), Ok(tag_bytes)) =
                    (hex_decode_16(&allocation_id), hex_decode_16(&hmac_tag))
                else {
                    let _ = event_tx.send(NetEvent::Error(
                        "Token de relay inválido recebido do servidor.".to_owned(),
                    ));
                    return;
                };
                let relay = RelayClient::new(sock, relay_addr, alloc_bytes, tag_bytes);
                if let Err(err) = relay.register_allocation().await {
                    let _ = event_tx.send(NetEvent::Error(format!(
                        "Falha ao registrar alocação no relay: {err}"
                    )));
                    return;
                }
                sess.transport_started = true;
                let (tx, rx) = mpsc::channel();
                *active_session_tx = Some(tx);
                spawn_active_session_thread(
                    TransportMode::Relay(relay),
                    "Relay UDP".to_owned(),
                    runtime.clone(),
                    Arc::clone(identity),
                    sess.role,
                    sess.permissions,
                    sess.peer_id.clone(),
                    rx,
                    event_tx.clone(),
                );
            }
        }
        SignalingMessage::Error { message } => {
            *pending = None;
            let _ = event_tx.send(NetEvent::Error(format!("Servidor: {message}")));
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
    let resolved = lookup_host(&with_port).await.ok()?.next().map(|sa| {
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

#[allow(clippy::too_many_arguments)]
fn spawn_active_session_thread(
    mode: TransportMode,
    mode_label: String,
    runtime: tokio::runtime::Handle,
    identity: Arc<DeviceIdentity>,
    role: HandshakeRole,
    permissions: SessionPermissions,
    peer_id: String,
    cmd_rx: Receiver<SessionThreadCmd>,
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
                let _ = event_tx.send(NetEvent::Error(format!(
                    "Erro ao codificar handshake: {err}"
                )));
                return;
            }
        };

        if let Err(err) = transport.send_bytes(&frame) {
            let _ = event_tx.send(NetEvent::Error(format!(
                "Erro ao enviar handshake: {err}"
            )));
            return;
        }

        let deadline = Instant::now() + Duration::from_secs(5);
        let mut cipher_opt: Option<SessionCipher> = None;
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
                        Ok((_peer_vk, cipher)) => {
                            cipher_opt = Some(cipher);
                            break;
                        }
                        Err(err) => {
                            let _ = event_tx.send(NetEvent::Error(format!(
                                "Falha na verificação E2EE: {err}"
                            )));
                            return;
                        }
                    }
                }
                Ok(None) => std::thread::sleep(Duration::from_millis(10)),
                Err(err) => {
                    let _ = event_tx.send(NetEvent::Error(format!(
                        "Erro de transporte no handshake: {err}"
                    )));
                    return;
                }
            }
        }

        let Some(mut cipher) = cipher_opt else {
            let _ = event_tx.send(NetEvent::Error(
                "Tempo esgotado no handshake E2EE.".to_owned(),
            ));
            return;
        };

        let _ = event_tx.send(NetEvent::SessionEstablished {
            peer_id,
            mode: mode_label,
            role,
            permissions,
        });

        run_active_session_loop(
            &mut transport,
            &mut cipher,
            role,
            permissions,
            &cmd_rx,
            &event_tx,
        );
    });
}

enum VideoWorkerCmd {
    SetEnabled(bool),
    SwitchMonitor(usize),
}

struct HostVideoWorker {
    cmd_tx: Sender<VideoWorkerCmd>,
    chunk_rx: Receiver<EncodedVideoChunk>,
    stop: Arc<AtomicBool>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl HostVideoWorker {
    fn spawn(initial_enabled: bool) -> Self {
        let (cmd_tx, cmd_rx) = mpsc::channel::<VideoWorkerCmd>();
        let (chunk_tx, chunk_rx) = mpsc::sync_channel::<EncodedVideoChunk>(2);
        let stop = Arc::new(AtomicBool::new(false));
        let stop_clone = Arc::clone(&stop);

        let handle = std::thread::Builder::new()
            .name("zeropulse-host-video".into())
            .spawn(move || {
                let mut enabled = initial_enabled;
                let mut capture_pair: Option<(CaptureSession<DxgiDuplicator>, OpenH264Encoder)> =
                    if enabled {
                        init_host_capture(SessionPermissions::all())
                    } else {
                        None
                    };
                let mut last_keyframe = Instant::now();
                let mut last_capture = Instant::now();

                while !stop_clone.load(Ordering::Relaxed) {
                    while let Ok(cmd) = cmd_rx.try_recv() {
                        match cmd {
                            VideoWorkerCmd::SetEnabled(on) => {
                                enabled = on;
                                if enabled && capture_pair.is_none() {
                                    capture_pair = init_host_capture(SessionPermissions::all());
                                    last_keyframe = Instant::now();
                                } else if !enabled {
                                    capture_pair = None;
                                }
                            }
                            VideoWorkerCmd::SwitchMonitor(idx) => {
                                if let Some((cap, enc)) = capture_pair.as_mut() {
                                    let _ = cap.switch_monitor(idx);
                                    enc.force_keyframe();
                                    last_keyframe = Instant::now();
                                }
                            }
                        }
                    }

                    if !enabled {
                        std::thread::sleep(Duration::from_millis(16));
                        continue;
                    }

                    if let Some((cap, enc)) = capture_pair.as_mut() {
                        if last_capture.elapsed() < Duration::from_millis(25) {
                            std::thread::sleep(Duration::from_millis(2));
                            continue;
                        }
                        last_capture = Instant::now();

                        if last_keyframe.elapsed() >= Duration::from_secs(2) {
                            enc.force_keyframe();
                            last_keyframe = Instant::now();
                        }

                        if let Ok(Some(frame)) = cap.capture_frame(16) {
                            if let Ok(chunk) = enc.encode(&frame) {
                                if !chunk.data.is_empty() {
                                    let _ = chunk_tx.try_send(chunk);
                                }
                            }
                        }
                    } else {
                        std::thread::sleep(Duration::from_millis(16));
                    }
                }
            })
            .ok();

        Self {
            cmd_tx,
            chunk_rx,
            stop,
            thread: handle,
        }
    }
}

impl Drop for HostVideoWorker {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(handle) = self.thread.take() {
            let _ = handle.join();
        }
    }
}

struct ClientVideoWorker {
    pkt_tx: mpsc::SyncSender<(Vec<u8>, u64)>,
    stop: Arc<AtomicBool>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl ClientVideoWorker {
    fn spawn(event_tx: Sender<NetEvent>) -> Self {
        let (pkt_tx, pkt_rx) = mpsc::sync_channel::<(Vec<u8>, u64)>(8);
        let stop = Arc::new(AtomicBool::new(false));
        let stop_clone = Arc::clone(&stop);

        let handle = std::thread::Builder::new()
            .name("zeropulse-client-video".into())
            .spawn(move || {
                let Ok(mut decoder) = OpenH264Decoder::new() else {
                    return;
                };
                while !stop_clone.load(Ordering::Relaxed) {
                    match pkt_rx.recv_timeout(Duration::from_millis(20)) {
                        Ok((data, timestamp_us)) => {
                            if let Ok(Some(frame)) = decoder.decode_packet_rgba(&data, timestamp_us)
                            {
                                let _ = event_tx.send(NetEvent::VideoFrame(frame));
                            }
                        }
                        Err(mpsc::RecvTimeoutError::Timeout) => {}
                        Err(mpsc::RecvTimeoutError::Disconnected) => break,
                    }
                }
            })
            .ok();

        Self {
            pkt_tx,
            stop,
            thread: handle,
        }
    }
}

impl Drop for ClientVideoWorker {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(handle) = self.thread.take() {
            let _ = handle.join();
        }
    }
}

fn run_active_session_loop(
    transport: &mut NetworkTransport,
    cipher: &mut SessionCipher,
    role: HandshakeRole,
    initial_permissions: SessionPermissions,
    cmd_rx: &Receiver<SessionThreadCmd>,
    event_tx: &Sender<NetEvent>,
) {
    let mut permissions = initial_permissions;
    let mut next_msg_id: u32 = 1;
    let mut reassembler = ChunkReassembler::default();
    let mut mux = PrioritizedMux::new(2048, Duration::ZERO);
    let mut audio_seq: u64 = 0;

    let host_video = if role == HandshakeRole::Responder {
        let count = enumerate_monitors().map(|m| m.len()).unwrap_or(1).max(1) as u32;
        enqueue_e2ee_protocol(
            &mut mux,
            cipher,
            &mut next_msg_id,
            &ProtocolMessage::Control(ControlMessage::MonitorCount { count }),
        );
        Some(HostVideoWorker::spawn(permissions.has(Permission::ViewScreen)))
    } else {
        None
    };

    let mut host_audio = if role == HandshakeRole::Responder {
        AppAudioController::new_wasapi(SessionPermissions::all()).ok()
    } else {
        None
    };

    let mut opus = OpusCodec::new(OpusConfig::default()).ok();

    let client_playback = if role == HandshakeRole::Initiator {
        WasapiPlaybackBackend::new().ok()
    } else {
        None
    };

    #[cfg(windows)]
    let mut host_input = if role == HandshakeRole::Responder {
        let (w, h) = enumerate_monitors()
            .ok()
            .and_then(|m| m.into_iter().next())
            .map(|m| (m.width, m.height))
            .unwrap_or((1920, 1080));
        Some(GatedInputHandler::new(Win32InputInjector, true, w, h))
    } else {
        None
    };

    let client_decoder = if role == HandshakeRole::Initiator {
        Some(ClientVideoWorker::spawn(event_tx.clone()))
    } else {
        None
    };

    loop {
        let mut did_work = false;

        while let Ok(cmd) = cmd_rx.try_recv() {
            did_work = true;
            match cmd {
                SessionThreadCmd::Send(msg) => {
                    if let ProtocolMessage::Control(ControlMessage::MonitorSwitch {
                        monitor_index,
                    }) = &msg
                    {
                        if let Some(worker) = &host_video {
                            let _ = worker
                                .cmd_tx
                                .send(VideoWorkerCmd::SwitchMonitor(*monitor_index as usize));
                        }
                    }
                    enqueue_e2ee_protocol(&mut mux, cipher, &mut next_msg_id, &msg);
                }
                SessionThreadCmd::UpdatePermissions(bitmask) => {
                    if role == HandshakeRole::Responder {
                        permissions = SessionPermissions::from_bits_truncate(bitmask);
                        if let Some(worker) = &host_video {
                            let _ = worker.cmd_tx.send(VideoWorkerCmd::SetEnabled(
                                permissions.has(Permission::ViewScreen),
                            ));
                        }
                        enqueue_e2ee_protocol(
                            &mut mux,
                            cipher,
                            &mut next_msg_id,
                            &ProtocolMessage::Control(ControlMessage::PermissionUpdate { bitmask }),
                        );
                        let _ = event_tx.send(NetEvent::PermissionsUpdated(permissions));
                    }
                }
                SessionThreadCmd::UpdateAudioConfig { muted, pids } => {
                    if let Some(audio) = host_audio.as_mut() {
                        audio.set_muted(muted);
                        let _ = audio.refresh_processes();
                        let valid_pids = audio.filter_known_pids(&pids);
                        if let Err(err) = audio.set_selected_pids(&valid_pids) {
                            let _ = event_tx.send(NetEvent::AudioState {
                                selected_pids: audio.selected_pids().iter().copied().collect(),
                                warning: Some(format!(
                                    "Falha ao capturar áudio por aplicativo (mantendo loopback global): {err}"
                                )),
                            });
                        } else if !valid_pids.is_empty() && audio.selected_pids().is_empty() {
                            let _ = event_tx.send(NetEvent::AudioState {
                                selected_pids: Vec::new(),
                                warning: Some(
                                    "Process Loopback não suportado neste Windows; usando loopback global."
                                        .to_owned(),
                                ),
                            });
                        } else if valid_pids.len() != pids.len() {
                            let _ = event_tx.send(NetEvent::AudioState {
                                selected_pids: audio.selected_pids().iter().copied().collect(),
                                warning: None,
                            });
                        }
                    }
                }
                SessionThreadCmd::Disconnect => {
                    enqueue_e2ee_protocol(
                        &mut mux,
                        cipher,
                        &mut next_msg_id,
                        &ProtocolMessage::Control(ControlMessage::Disconnect { reason_code: 0 }),
                    );
                    while let Some((_, pkt)) = mux.poll_next(Instant::now()) {
                        let _ = transport.send_bytes(&pkt);
                    }
                    return;
                }
            }
        }

        loop {
            match transport.recv_bytes() {
                Ok(Some(packet)) => {
                    did_work = true;
                    if let Some(assembled) = reassembler.push(&packet) {
                        if let Some(msg) = decrypt_e2ee_protocol(cipher, &assembled) {
                            match msg {
                                ProtocolMessage::Control(ControlMessage::Disconnect { .. }) => {
                                    let _ = event_tx.send(NetEvent::SessionClosed(
                                        "Sessão encerrada pelo peer remoto.".to_owned(),
                                    ));
                                    return;
                                }
                                ProtocolMessage::Control(ControlMessage::MonitorCount {
                                    count,
                                }) => {
                                    let _ = event_tx.send(NetEvent::RemoteMonitorCount(
                                        (count as usize).max(1),
                                    ));
                                }
                                ProtocolMessage::Control(ControlMessage::MonitorSwitch {
                                    monitor_index,
                                }) => {
                                    if let Some(worker) = &host_video {
                                        let _ = worker.cmd_tx.send(VideoWorkerCmd::SwitchMonitor(
                                            monitor_index as usize,
                                        ));
                                    }
                                    #[cfg(windows)]
                                    if let Some(m) = enumerate_monitors()
                                        .ok()
                                        .and_then(|ms| ms.into_iter().nth(monitor_index as usize))
                                    {
                                        if let Some(handler) = &mut host_input {
                                            handler.set_screen_dimensions(m.width, m.height);
                                        }
                                    }
                                }
                                ProtocolMessage::Control(ControlMessage::PermissionUpdate {
                                    bitmask,
                                }) => {
                                    if role == HandshakeRole::Initiator {
                                        permissions =
                                            SessionPermissions::from_bits_truncate(bitmask);
                                        let _ = event_tx
                                            .send(NetEvent::PermissionsUpdated(permissions));
                                    }
                                }
                                ProtocolMessage::Control(ControlMessage::SendSas) => {
                                    #[cfg(windows)]
                                    if permissions.has(Permission::ControlInput) {
                                        let _ = crate::service::trigger_sas();
                                    }
                                }
                                ProtocolMessage::Input(ev) => {
                                    #[cfg(windows)]
                                    if let Some(handler) = &mut host_input {
                                        let _ = handler.handle_event(permissions, &ev);
                                    }
                                    #[cfg(not(windows))]
                                    let _ = ev;
                                }
                                ProtocolMessage::MediaVideo(pkt) => {
                                    if let Some(worker) = &client_decoder {
                                        let _ = worker.pkt_tx.try_send((pkt.data, pkt.timestamp_us));
                                    }
                                }
                                ProtocolMessage::MediaAudio(pkt)
                                    if permissions.has(Permission::Audio) =>
                                {
                                    if let (Some(dec), Some(pb)) =
                                        (opus.as_mut(), client_playback.as_ref())
                                    {
                                        if let Ok(frame) =
                                            dec.decode(&pkt.data, pkt.timestamp_us)
                                        {
                                            pb.push_frame(frame);
                                        }
                                    }
                                }
                                _ => {}
                            }
                        }
                    }
                }
                Ok(None) => break,
                Err(_) => break,
            }
        }

        if let Some(worker) = &host_video {
            let mut latest_chunk: Option<EncodedVideoChunk> = None;
            while let Ok(chunk) = worker.chunk_rx.try_recv() {
                latest_chunk = Some(chunk);
            }
            if let Some(chunk) = latest_chunk {
                if chunk.keyframe || mux.media_queue_len() <= 48 {
                    did_work = true;
                    let pkt = ProtocolMessage::MediaVideo(MediaPacket {
                        sequence: chunk.sequence,
                        timestamp_us: chunk.timestamp_us,
                        keyframe: chunk.keyframe,
                        data: chunk.data,
                    });
                    enqueue_e2ee_protocol(&mut mux, cipher, &mut next_msg_id, &pkt);
                }
            }
        }

        if permissions.has(Permission::Audio) {
            if let (Some(audio), Some(enc)) = (host_audio.as_mut(), opus.as_mut()) {
                for _ in 0..4 {
                    match audio.poll_audio(permissions) {
                        Ok(Some(frame)) => {
                            if let Ok(encoded) = enc.encode(&frame) {
                                did_work = true;
                                let pkt = ProtocolMessage::MediaAudio(MediaPacket {
                                    sequence: audio_seq,
                                    timestamp_us: frame.timestamp_us,
                                    keyframe: true,
                                    data: encoded,
                                });
                                audio_seq = audio_seq.wrapping_add(1);
                                enqueue_e2ee_protocol(&mut mux, cipher, &mut next_msg_id, &pkt);
                            }
                        }
                        Ok(None) => break,
                        Err(err) => {
                            if !audio.selected_pids().is_empty() {
                                let _ = audio.set_selected_pids(&[]);
                                let _ = event_tx.send(NetEvent::AudioState {
                                    selected_pids: Vec::new(),
                                    warning: Some(format!(
                                        "Captura por aplicativo interrompida ({err}); retornando para loopback global."
                                    )),
                                });
                            }
                            break;
                        }
                    }
                }
            }
        }

        // Send all high-priority Control/Input chunks immediately, and burst up to 8 media
        // chunks per tick so large keyframes never starve incoming input or recv_bytes.
        let mut media_sent = 0usize;
        while let Some((prio, pkt)) = mux.poll_next(Instant::now()) {
            did_work = true;
            let _ = transport.send_bytes(&pkt);
            if prio == ChannelPriority::RealtimeMedia {
                media_sent += 1;
                if media_sent >= 8 {
                    std::thread::sleep(Duration::from_micros(200));
                    break;
                }
            }
        }

        if !did_work {
            std::thread::sleep(Duration::from_millis(1));
        }
    }
}

fn init_host_capture(
    permissions: SessionPermissions,
) -> Option<(CaptureSession<DxgiDuplicator>, OpenH264Encoder)> {
    if !permissions.has(Permission::ViewScreen) {
        return None;
    }
    let dup = DxgiDuplicator::new(0).ok()?;
    let cap = CaptureSession::new(dup, permissions, CaptureConfig::default()).ok()?;
    let enc = OpenH264Encoder::new(1_200_000).ok()?;
    Some((cap, enc))
}

fn message_priority(msg: &ProtocolMessage) -> ChannelPriority {
    match msg {
        ProtocolMessage::Control(_) | ProtocolMessage::Input(_) | ProtocolMessage::KeepAlive => {
            ChannelPriority::Control
        }
        ProtocolMessage::Clipboard(_)
        | ProtocolMessage::ClipboardImage(_)
        | ProtocolMessage::FileTransfer(_) => ChannelPriority::Reliable,
        ProtocolMessage::MediaVideo(_) | ProtocolMessage::MediaAudio(_) => {
            ChannelPriority::RealtimeMedia
        }
    }
}

fn enqueue_e2ee_protocol(
    mux: &mut PrioritizedMux,
    cipher: &mut SessionCipher,
    next_msg_id: &mut u32,
    msg: &ProtocolMessage,
) {
    let Ok(encoded_frame) = msg.to_frame().and_then(|f| f.encode()) else {
        return;
    };
    let Ok(encrypted) = cipher.encrypt(E2EE_AAD, &encoded_frame) else {
        return;
    };

    let prio = message_priority(msg);
    let msg_id = *next_msg_id;
    *next_msg_id = next_msg_id.wrapping_add(1);

    let chunks: Vec<&[u8]> = encrypted.chunks(MAX_UDP_CHUNK_PAYLOAD).collect();
    let total = chunks.len().max(1) as u16;
    for (idx, chunk) in chunks.into_iter().enumerate() {
        let mut packet = Vec::with_capacity(CHUNK_HEADER_LEN + chunk.len());
        packet.extend_from_slice(&msg_id.to_be_bytes());
        packet.extend_from_slice(&(idx as u16).to_be_bytes());
        packet.extend_from_slice(&total.to_be_bytes());
        packet.extend_from_slice(chunk);
        mux.enqueue(prio, packet);
    }
}

fn decrypt_e2ee_protocol(cipher: &mut SessionCipher, encrypted: &[u8]) -> Option<ProtocolMessage> {
    let plain = cipher.decrypt(E2EE_AAD, encrypted).ok()?;
    let frame = Frame::decode(&plain).ok()?;
    ProtocolMessage::from_frame(&frame).ok()
}

struct InflightChunks {
    total: u16,
    created_at: Instant,
    parts: Vec<Option<Vec<u8>>>,
}

#[derive(Default)]
struct ChunkReassembler {
    inflight: HashMap<u32, InflightChunks>,
}

impl ChunkReassembler {
    fn push(&mut self, packet: &[u8]) -> Option<Vec<u8>> {
        if packet.len() < CHUNK_HEADER_LEN {
            return None;
        }
        let msg_id = u32::from_be_bytes([packet[0], packet[1], packet[2], packet[3]]);
        let idx = u16::from_be_bytes([packet[4], packet[5]]) as usize;
        let total = u16::from_be_bytes([packet[6], packet[7]]);
        if total == 0 || idx >= total as usize {
            return None;
        }
        let payload = packet[CHUNK_HEADER_LEN..].to_vec();
        if total == 1 {
            return Some(payload);
        }

        let now = Instant::now();
        if self.inflight.len() > 32 {
            self.inflight
                .retain(|_, v| now.duration_since(v.created_at) < Duration::from_millis(300));
        }

        let entry = self.inflight.entry(msg_id).or_insert_with(|| InflightChunks {
            total,
            created_at: now,
            parts: vec![None; total as usize],
        });
        if entry.total != total || entry.parts.len() != total as usize {
            return None;
        }
        entry.parts[idx] = Some(payload);
        if entry.parts.iter().all(|c| c.is_some()) {
            let done = self.inflight.remove(&msg_id)?;
            let mut full = Vec::new();
            for part in done.parts.into_iter().flatten() {
                full.extend_from_slice(&part);
            }
            return Some(full);
        }
        None
    }
}
