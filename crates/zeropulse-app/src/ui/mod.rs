//! Top-level `eframe::App` state and screen routing.

pub mod audio_panel;
pub mod consent_modal;
pub mod home;
pub mod service_panel;
pub mod theme;
pub mod viewport;

use std::sync::Arc;
use std::time::{Duration, Instant};

use eframe::egui;
use zeropulse_capture::enumerate_monitors;
use zeropulse_core::{
    CapturedFrame, ControlMessage, HandshakeRole, Permission, ProtocolMessage, SessionMode,
    SessionState,
};
use zeropulse_net::validate_peer_id;

use crate::input::GlobalShortcutGuard;
use crate::network::{NetCommand, NetEvent, NetworkWorker};
#[cfg(windows)]
use crate::service::{request_uac_install, uninstall_service};
use crate::session::{
    format_numeric_device_id, load_or_create_identity, normalize_peer_id, AppConfig,
    ConsentSelection, SessionController,
};
use crate::unattended::UnattendedAuthenticator;
use audio_panel::render_audio_panel;
use consent_modal::{render_consent_modal, ConsentAction};
use home::{render_home, HomeAction};
#[cfg(windows)]
use service_panel::{render_service_panel, ServicePanelAction};
use viewport::{render_viewport, GpuVideoViewport, ViewportAction};

fn app_config_dir() -> std::path::PathBuf {
    #[cfg(target_os = "linux")]
    {
        if let Ok(xdg) = std::env::var("XDG_CONFIG_HOME") {
            if !xdg.is_empty() {
                return std::path::PathBuf::from(xdg).join("zeropulse");
            }
        }
        if let Ok(home) = std::env::var("HOME") {
            if !home.is_empty() {
                return std::path::PathBuf::from(home)
                    .join(".config")
                    .join("zeropulse");
            }
        }
        std::env::temp_dir().join("zeropulse")
    }
    #[cfg(not(target_os = "linux"))]
    {
        std::env::temp_dir().join("ZeroPulse")
    }
}

pub struct ZeroPulseApp {
    device_id_display: String,
    remote_peer_id: String,
    remote_password: String,
    config: AppConfig,
    config_path: std::path::PathBuf,
    network: Option<NetworkWorker>,
    status_msg: String,
    controller: SessionController,
    consent_selection: ConsentSelection,
    show_consent_modal: bool,
    incoming_peer: String,
    viewport: GpuVideoViewport,
    remote_monitor_count: usize,
    active_role: Option<HandshakeRole>,
    active_peer_id: String,
    active_mode: String,
    fps_frames: u32,
    fps_window_start: Instant,
    current_fps: f32,
    is_fullscreen: bool,
    shortcut_guard: GlobalShortcutGuard,
    audio_panel: Option<audio_panel::AudioPanelState>,
    unattended_auth: UnattendedAuthenticator,
    unattended_path: std::path::PathBuf,
    unattended_password_input: String,
}

impl ZeroPulseApp {
    pub fn new(cc: &eframe::CreationContext<'_>) -> Self {
        theme::apply_dark_theme(&cc.egui_ctx);
        let config_dir = app_config_dir();
        let config_path = config_dir.join("config.json");
        let config = AppConfig::load(&config_path);
        let identity_path = config_dir.join("identity.dpapi");
        let identity = Arc::new(load_or_create_identity(&identity_path));
        let (wire_id, device_id_display) = format_numeric_device_id(&identity.device_id());
        let monitor_count = enumerate_monitors().map(|m| m.len()).unwrap_or(1).max(1);
        let audio_panel = audio_panel::AudioPanelState::new_supported();
        let unattended_path = config_dir.join("unattended.dpapi");
        let unattended_auth =
            UnattendedAuthenticator::load_dpapi(&unattended_path).unwrap_or_default();
        let network = NetworkWorker::spawn(Arc::clone(&identity), wire_id, config.clone()).ok();

        Self {
            device_id_display,
            remote_peer_id: String::new(),
            remote_password: String::new(),
            config,
            config_path,
            network,
            status_msg: String::new(),
            controller: SessionController::new(SessionMode::AdHoc, monitor_count),
            consent_selection: ConsentSelection::default(),
            show_consent_modal: false,
            incoming_peer: String::new(),
            viewport: GpuVideoViewport::default(),
            remote_monitor_count: 1,
            active_role: None,
            active_peer_id: String::new(),
            active_mode: String::new(),
            fps_frames: 0,
            fps_window_start: Instant::now(),
            current_fps: 0.0,
            is_fullscreen: false,
            shortcut_guard: GlobalShortcutGuard::default(),
            audio_panel,
            unattended_auth,
            unattended_path,
            unattended_password_input: String::new(),
        }
    }
}

impl eframe::App for ZeroPulseApp {
    fn update(&mut self, ctx: &egui::Context, frame: &mut eframe::Frame) {
        let focused = ctx.input(|i| i.focused);
        self.shortcut_guard.set_viewport_focused(focused);

        let mut latest_video_frame: Option<CapturedFrame> = None;
        while let Some(ev) = self.network.as_ref().and_then(|n| n.try_recv()) {
            match ev {
                NetEvent::Connecting(url) => {
                    self.status_msg = format!("Conectando ao servidor de sinalização {url}...");
                }
                NetEvent::Registered { url, .. } => {
                    self.status_msg =
                        format!("Online (ID: {}) em {}", self.device_id_display, url);
                }
                NetEvent::IncomingOffer { from, password } => {
                    if self.unattended_auth.config().enabled
                        && password.as_deref().is_some_and(|pw| !pw.is_empty())
                    {
                        let pw = password.as_deref().unwrap_or_default();
                        match self
                            .unattended_auth
                            .authenticate_password(&from, pw, Instant::now())
                        {
                            Ok(perms) => {
                                let _ = self.controller.begin_handshake();
                                let _ = self
                                    .controller
                                    .accept_with_consent(ConsentSelection::default());
                                let _ = self.controller.update_permissions(perms);
                                self.active_role = Some(HandshakeRole::Responder);
                                self.active_peer_id = from.clone();
                                if let Some(net) = &self.network {
                                    net.send(NetCommand::AcceptOffer {
                                        peer_id: from.clone(),
                                        permissions_bitmask: perms.bits(),
                                    });
                                }
                                self.status_msg = format!(
                                    "Acesso não assistido autorizado para {from}. Estabelecendo túnel E2EE..."
                                );
                            }
                            Err(err) => {
                                if let Some(net) = &self.network {
                                    net.send(NetCommand::RejectOffer {
                                        peer_id: from.clone(),
                                    });
                                }
                                self.status_msg = format!(
                                    "Conexão recusada de {from}: {err}"
                                );
                            }
                        }
                    } else {
                        let _ = self.controller.begin_handshake();
                        self.incoming_peer = from.clone();
                        self.show_consent_modal = true;
                        self.status_msg = format!("Pedido de conexão recebido de {from}...");
                    }
                }
                NetEvent::OfferRejected { from } => {
                    self.controller.reset(SessionMode::AdHoc);
                    self.active_role = None;
                    self.active_peer_id.clear();
                    self.active_mode.clear();
                    self.status_msg = format!("Conexão recusada por {from}.");
                }
                NetEvent::SessionEstablished {
                    peer_id,
                    mode,
                    role,
                    permissions,
                } => {
                    self.active_role = Some(role);
                    self.active_peer_id = peer_id.clone();
                    self.active_mode = mode.clone();
                    self.fps_frames = 0;
                    self.fps_window_start = Instant::now();
                    self.current_fps = 0.0;
                    if !matches!(self.controller.state(), SessionState::Active { .. }) {
                        let _ = self.controller.begin_handshake();
                        let _ = self
                            .controller
                            .accept_with_consent(ConsentSelection::default());
                        let _ = self.controller.update_permissions(permissions);
                    }
                    if role == HandshakeRole::Responder {
                        if let (Some(audio), Some(net)) = (&self.audio_panel, &self.network) {
                            net.send(NetCommand::UpdateAudioConfig {
                                muted: audio.muted,
                                pids: audio.selected_pids.iter().copied().collect(),
                            });
                        }
                    }
                    self.status_msg = format!("Sessão E2EE ativa com {peer_id} ({mode}).");
                }
                NetEvent::PermissionsUpdated(permissions) => {
                    let _ = self.controller.update_permissions(permissions);
                }
                NetEvent::VideoFrame(captured) => {
                    self.fps_frames += 1;
                    latest_video_frame = Some(captured);
                }
                NetEvent::RemoteMonitorCount(count) => {
                    let count = count.max(1);
                    self.remote_monitor_count = count;
                    let _ = self.controller.handle_control(&ControlMessage::MonitorCount {
                        count: count as u32,
                    });
                }
                NetEvent::AudioState {
                    selected_pids,
                    warning,
                } => {
                    if let Some(panel) = &mut self.audio_panel {
                        panel.selected_pids = selected_pids.into_iter().collect();
                        panel.warning = warning;
                    }
                }
                NetEvent::SessionClosed(msg) => {
                    self.controller.reset(SessionMode::AdHoc);
                    self.active_role = None;
                    self.active_peer_id.clear();
                    self.active_mode.clear();
                    self.remote_monitor_count = 1;
                    self.current_fps = 0.0;
                    self.is_fullscreen = false;
                    ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(false));
                    self.status_msg = msg;
                }
                NetEvent::Error(err) => {
                    self.status_msg = err;
                }
            }
        }

        if let Some(captured) = latest_video_frame {
            if let Some(rs) = frame.wgpu_render_state() {
                self.viewport.upload_frame_rgba(rs, &captured);
            }
        }
        let fps_elapsed = self.fps_window_start.elapsed().as_secs_f32();
        if fps_elapsed >= 1.0 {
            self.current_fps = (self.fps_frames as f32) / fps_elapsed;
            self.fps_frames = 0;
            self.fps_window_start = Instant::now();
        }
        ctx.request_repaint_after(Duration::from_millis(16));

        if self.show_consent_modal {
            match render_consent_modal(ctx, &self.incoming_peer, &mut self.consent_selection) {
                ConsentAction::Pending => {}
                ConsentAction::Accepted(sel) => {
                    let _ = self.controller.begin_handshake();
                    let _ = self.controller.accept_with_consent(sel);
                    self.active_role = Some(HandshakeRole::Responder);
                    self.active_peer_id = self.incoming_peer.clone();
                    if let Some(net) = &self.network {
                        net.send(NetCommand::AcceptOffer {
                            peer_id: self.incoming_peer.clone(),
                            permissions_bitmask: sel.to_permissions().bits(),
                        });
                    }
                    self.show_consent_modal = false;
                    self.status_msg = "Sessão aceita. Estabelecendo túnel E2EE...".to_owned();
                }
                ConsentAction::Rejected => {
                    if let Some(net) = &self.network {
                        net.send(NetCommand::RejectOffer {
                            peer_id: self.incoming_peer.clone(),
                        });
                    }
                    self.controller.reset(SessionMode::AdHoc);
                    self.show_consent_modal = false;
                    self.status_msg = "Solicitação de sessão recusada.".to_owned();
                }
            }
        }

        egui::CentralPanel::default().show(ctx, |ui| match self.controller.state() {
            SessionState::Active { permissions, .. }
                if self.active_role == Some(HandshakeRole::Responder) =>
            {
                egui::ScrollArea::vertical().show(ui, |ui| {
                    theme::card_frame().show(ui, |ui| {
                        ui.horizontal(|ui| {
                            ui.vertical(|ui| {
                                ui.heading(
                                    egui::RichText::new("Sessão Host Ativa").size(20.0).strong(),
                                );
                                ui.label(
                                    egui::RichText::new(format!(
                                        "Cliente conectado: {}",
                                        self.active_peer_id
                                    ))
                                    .color(theme::TEXT_MUTED),
                                );
                            });
                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    if ui.add(theme::danger_button("Desconectar")).clicked() {
                                        if let Some(net) = &self.network {
                                            net.send(NetCommand::Disconnect);
                                        }
                                        self.controller.reset(SessionMode::AdHoc);
                                        self.active_role = None;
                                        self.active_peer_id.clear();
                                        self.active_mode.clear();
                                        self.status_msg = "Sessão encerrada pelo host.".to_owned();
                                    }
                                    if !self.active_mode.is_empty() {
                                        theme::badge(ui, &self.active_mode, theme::ACCENT_GREEN);
                                    }
                                },
                            );
                        });
                    });

                    ui.add_space(10.0);

                    theme::card_frame().show(ui, |ui| {
                        ui.label(
                            egui::RichText::new("Permissões em Tempo Real")
                                .strong()
                                .size(15.0),
                        );
                        ui.label(
                            egui::RichText::new(
                                "Altere o que o cliente pode acessar durante esta sessão",
                            )
                            .color(theme::TEXT_MUTED)
                            .small(),
                        );
                        ui.add_space(6.0);

                        let mut updated = permissions;
                        let mut perm_changed = false;
                        let items = [
                            (Permission::ViewScreen, "Visualizar Tela"),
                            (Permission::ControlInput, "Controlar Mouse e Teclado"),
                            (Permission::Clipboard, "Área de Transferência"),
                            (Permission::FileTransfer, "Transferência de Arquivos"),
                            (Permission::Audio, "Transmissão de Áudio"),
                        ];
                        ui.horizontal_wrapped(|ui| {
                            for (perm, label) in items {
                                let mut checked = updated.has(perm);
                                if ui.checkbox(&mut checked, label).changed() {
                                    if checked {
                                        updated.grant(perm);
                                    } else {
                                        updated.revoke(perm);
                                    }
                                    perm_changed = true;
                                }
                            }
                        });

                        if perm_changed {
                            let _ = self.controller.update_permissions(updated);
                            if let Some(net) = &self.network {
                                net.send(NetCommand::UpdatePermissions(updated.bits()));
                            }
                        }
                    });

                    ui.add_space(10.0);
                    if let Some(audio) = &mut self.audio_panel {
                        if render_audio_panel(ui, audio) {
                            if let Some(net) = &self.network {
                                net.send(NetCommand::UpdateAudioConfig {
                                    muted: audio.muted,
                                    pids: audio.selected_pids.iter().copied().collect(),
                                });
                            }
                        }
                    }

                    if !self.status_msg.is_empty() {
                        ui.add_space(10.0);
                        theme::card_frame().show(ui, |ui| {
                            ui.horizontal(|ui| {
                                theme::badge(ui, "Status", theme::ACCENT_BLUE);
                                ui.label(&self.status_msg);
                            });
                        });
                    }
                });
            }
            SessionState::Active { permissions, .. } => {
                let action = render_viewport(
                    ctx,
                    ui,
                    &self.viewport,
                    permissions,
                    self.remote_monitor_count,
                    self.controller.active_monitor_index(),
                    self.is_fullscreen,
                    self.current_fps,
                    &self.active_mode,
                );
                match action {
                    ViewportAction::None => {}
                    ViewportAction::SwitchMonitor(idx) => {
                        let ctrl = ControlMessage::MonitorSwitch {
                            monitor_index: idx as u32,
                        };
                        let _ = self.controller.handle_control(&ctrl);
                        if let Some(net) = &self.network {
                            net.send(NetCommand::SessionProtocol(ProtocolMessage::Control(ctrl)));
                        }
                    }
                    ViewportAction::ToggleFullscreen => {
                        self.is_fullscreen = !self.is_fullscreen;
                        ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(self.is_fullscreen));
                    }
                    ViewportAction::Disconnect => {
                        if let Some(net) = &self.network {
                            net.send(NetCommand::Disconnect);
                        }
                        self.controller.reset(SessionMode::AdHoc);
                        self.active_role = None;
                        self.active_peer_id.clear();
                        self.remote_monitor_count = 1;
                    }
                    ViewportAction::SendSas => {
                        match self.controller.handle_control(&ControlMessage::SendSas) {
                            Ok(()) => {
                                if let Some(net) = &self.network {
                                    net.send(NetCommand::SessionProtocol(
                                        ProtocolMessage::Control(ControlMessage::SendSas),
                                    ));
                                }
                                self.status_msg =
                                    "Ctrl+Alt+Del (SAS) enviado ao host remoto.".to_owned();
                            }
                            Err(e) => {
                                self.status_msg = format!("SendSAS bloqueado: {e}");
                            }
                        }
                    }
                    ViewportAction::InputEvents(events) => {
                        for ev in events {
                            let msg = ProtocolMessage::Input(ev);
                            if self.controller.authorize(&msg).is_ok() {
                                if let Some(net) = &self.network {
                                    net.send(NetCommand::SessionProtocol(msg));
                                }
                            }
                        }
                    }
                    ViewportAction::DropFiles(paths) => {
                        self.status_msg =
                            format!("{} arquivo(s) na fila para transferência.", paths.len());
                    }
                }
            }
            _ => {
                egui::ScrollArea::vertical().show(ui, |ui| {
                    match render_home(
                        ui,
                        &self.device_id_display,
                        &mut self.remote_peer_id,
                        &mut self.remote_password,
                        &mut self.config,
                        &self.status_msg,
                    ) {
                    HomeAction::None => {}
                    HomeAction::ConnectToPeer => {
                        let target = normalize_peer_id(&self.remote_peer_id);
                        if !validate_peer_id(&target) {
                            self.status_msg =
                                "Informe um ID válido (ex.: ID de 10 dígitos).".to_owned();
                        } else {
                            self.config.record_recent_peer(&target);
                            let _ = self.config.save(&self.config_path);
                            let password = if self.remote_password.is_empty() {
                                None
                            } else {
                                Some(self.remote_password.clone())
                            };
                            if let Some(net) = &self.network {
                                net.send(NetCommand::SendOffer {
                                    target_peer_id: target.clone(),
                                    password,
                                });
                            }
                            self.status_msg = format!(
                                "Conectando a {} via {}...",
                                target, self.config.signaling_url
                            );
                        }
                    }
                    HomeAction::SimulateIncomingRequest => {
                        self.incoming_peer = if self.remote_peer_id.trim().is_empty() {
                            "suporte-01".to_owned()
                        } else {
                            self.remote_peer_id.clone()
                        };
                        self.show_consent_modal = true;
                    }
                    HomeAction::SaveAndReconnect => {
                        if let Err(err) = self.config.validate_signaling_url() {
                            self.status_msg = err;
                        } else if let Err(err) = self.config.save(&self.config_path) {
                            self.status_msg = format!("Falha ao salvar configuração: {err}");
                        } else if let Some(net) = &self.network {
                            net.send(NetCommand::Reconnect(self.config.clone()));
                            self.status_msg = format!(
                                "Configuração salva. Reconectando a {}...",
                                self.config.signaling_url
                            );
                        }
                    }
                }

                ui.add_space(10.0);
                if let Some(audio) = &mut self.audio_panel {
                    render_audio_panel(ui, audio);
                }

                #[cfg(windows)]
                {
                    ui.add_space(10.0);
                    let mut unattended_enabled = self.unattended_auth.config().enabled;
                    match render_service_panel(
                        ui,
                        &mut unattended_enabled,
                        &mut self.unattended_password_input,
                    ) {
                        ServicePanelAction::None => {}
                        ServicePanelAction::InstallService => {
                            if let Ok(exe) = std::env::current_exe() {
                                match request_uac_install(&exe) {
                                    Ok(()) => {
                                        self.status_msg =
                                            "Instalação do serviço via UAC solicitada.".to_owned()
                                    }
                                    Err(e) => {
                                        self.status_msg =
                                            format!("Falha ao instalar serviço: {e}")
                                    }
                                }
                            }
                        }
                        ServicePanelAction::UninstallService => match uninstall_service() {
                            Ok(()) => self.status_msg = "Serviço desinstalado.".to_owned(),
                            Err(e) => self.status_msg = format!("Falha ao desinstalar: {e}"),
                        },
                        ServicePanelAction::ToggleUnattended(enabled) => {
                            self.unattended_auth.set_enabled(enabled);
                            let _ = self.unattended_auth.save_dpapi(&self.unattended_path);
                        }
                        ServicePanelAction::SaveUnattendedPassword(pw) => {
                            match self.unattended_auth.set_password(&pw) {
                                Ok(()) => {
                                    let _ = self.unattended_auth.save_dpapi(&self.unattended_path);
                                    self.status_msg =
                                        "Senha não assistida salva (Argon2id + DPAPI).".to_owned();
                                }
                                Err(e) => self.status_msg = format!("Erro na senha: {e}"),
                            }
                        }
                    }
                }
                #[cfg(not(windows))]
                {
                    ui.add_space(10.0);
                    ui.label("Modo Cliente Linux (controles do Serviço Windows desativados neste SO).");
                    let _ = &self.unattended_auth;
                    let _ = &self.unattended_path;
                    let _ = &self.unattended_password_input;
                }
                });
            }
        });

        let _ = frame.wgpu_render_state();
    }
}
