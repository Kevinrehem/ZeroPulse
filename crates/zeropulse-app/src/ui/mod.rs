//! Top-level `eframe::App` state and screen routing.

pub mod audio_panel;
pub mod consent_modal;
pub mod home;
pub mod service_panel;
pub mod viewport;

use std::sync::Arc;
use std::time::Duration;

use eframe::egui;
use zeropulse_audio::WasapiAudioBackend;
use zeropulse_capture::enumerate_monitors;
use zeropulse_core::{
    ControlMessage, ProtocolMessage, SessionMode, SessionPermissions, SessionState,
};
use zeropulse_net::validate_peer_id;

use crate::audio::AppAudioController;
use crate::input::GlobalShortcutGuard;
use crate::network::{NetCommand, NetEvent, NetworkWorker};
#[cfg(windows)]
use crate::service::{request_uac_install, uninstall_service};
use crate::session::{
    format_numeric_device_id, generate_adhoc_code, load_or_create_identity, normalize_peer_id,
    AppConfig, ConsentSelection, SessionController,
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
    adhoc_code: String,
    remote_peer_id: String,
    remote_code: String,
    config: AppConfig,
    config_path: std::path::PathBuf,
    network: Option<NetworkWorker>,
    status_msg: String,
    controller: SessionController,
    consent_selection: ConsentSelection,
    show_consent_modal: bool,
    incoming_peer: String,
    viewport: GpuVideoViewport,
    monitor_count: usize,
    is_fullscreen: bool,
    shortcut_guard: GlobalShortcutGuard,
    audio_controller: Option<AppAudioController<WasapiAudioBackend>>,
    unattended_auth: UnattendedAuthenticator,
    unattended_path: std::path::PathBuf,
    unattended_password_input: String,
}

impl ZeroPulseApp {
    pub fn new(_cc: &eframe::CreationContext<'_>) -> Self {
        let config_dir = app_config_dir();
        let config_path = config_dir.join("config.json");
        let config = AppConfig::load(&config_path);
        let identity_path = config_dir.join("identity.dpapi");
        let identity = Arc::new(load_or_create_identity(&identity_path));
        let (wire_id, device_id_display) = format_numeric_device_id(&identity.device_id());
        let monitor_count = enumerate_monitors().map(|m| m.len()).unwrap_or(1).max(1);
        let audio_controller =
            AppAudioController::new_wasapi(SessionPermissions::all()).ok();
        let unattended_path = config_dir.join("unattended.dpapi");
        let unattended_auth =
            UnattendedAuthenticator::load_dpapi(&unattended_path).unwrap_or_default();
        let network = NetworkWorker::spawn(Arc::clone(&identity), wire_id, config.clone()).ok();

        Self {
            device_id_display,
            adhoc_code: generate_adhoc_code(),
            remote_peer_id: String::new(),
            remote_code: String::new(),
            config,
            config_path,
            network,
            status_msg: String::new(),
            controller: SessionController::new(SessionMode::AdHoc, monitor_count),
            consent_selection: ConsentSelection::default(),
            show_consent_modal: false,
            incoming_peer: String::new(),
            viewport: GpuVideoViewport::default(),
            monitor_count,
            is_fullscreen: false,
            shortcut_guard: GlobalShortcutGuard::default(),
            audio_controller,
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

        while let Some(ev) = self.network.as_ref().and_then(|n| n.try_recv()) {
            match ev {
                NetEvent::Connecting(url) => {
                    self.status_msg = format!("Connecting to signaling server {url}...");
                }
                NetEvent::Registered { url, .. } => {
                    self.status_msg =
                        format!("Online (ID: {}) at {}", self.device_id_display, url);
                }
                NetEvent::IncomingOffer { from, code } => {
                    if code.trim() == self.adhoc_code {
                        let _ = self.controller.begin_handshake();
                        self.incoming_peer = from.clone();
                        self.show_consent_modal = true;
                        self.status_msg = format!("Incoming connection request from {from}...");
                    } else {
                        if let Some(net) = &self.network {
                            net.send(NetCommand::RejectOffer {
                                peer_id: from.clone(),
                            });
                        }
                        self.status_msg =
                            format!("Rejected connection from {from}: invalid ad-hoc code.");
                    }
                }
                NetEvent::OfferRejected { from } => {
                    self.controller.reset(SessionMode::AdHoc);
                    self.status_msg = format!("Connection rejected by {from}.");
                }
                NetEvent::SessionEstablished { peer_id, mode } => {
                    if !matches!(self.controller.state(), SessionState::Active { .. }) {
                        let _ = self.controller.begin_handshake();
                        let _ = self
                            .controller
                            .accept_with_consent(ConsentSelection::default());
                    }
                    self.status_msg = format!("E2EE session active with {peer_id} ({mode}).");
                }
                NetEvent::SessionClosed(msg) => {
                    self.controller.reset(SessionMode::AdHoc);
                    self.status_msg = msg;
                }
                NetEvent::Error(err) => {
                    self.status_msg = err;
                }
            }
        }
        ctx.request_repaint_after(Duration::from_millis(100));

        if self.show_consent_modal {
            match render_consent_modal(ctx, &self.incoming_peer, &mut self.consent_selection) {
                ConsentAction::Pending => {}
                ConsentAction::Accepted(sel) => {
                    let _ = self.controller.begin_handshake();
                    let _ = self.controller.accept_with_consent(sel);
                    if let Some(net) = &self.network {
                        net.send(NetCommand::AcceptOffer {
                            peer_id: self.incoming_peer.clone(),
                            permissions_bitmask: sel.to_permissions().bits(),
                        });
                    }
                    self.show_consent_modal = false;
                    self.status_msg = "Session accepted. Establishing E2EE tunnel...".to_owned();
                }
                ConsentAction::Rejected => {
                    if let Some(net) = &self.network {
                        net.send(NetCommand::RejectOffer {
                            peer_id: self.incoming_peer.clone(),
                        });
                    }
                    self.controller.reset(SessionMode::AdHoc);
                    self.show_consent_modal = false;
                    self.status_msg = "Session request rejected.".to_owned();
                }
            }
        }

        egui::CentralPanel::default().show(ctx, |ui| match self.controller.state() {
            SessionState::Active { permissions, .. } => {
                let action = render_viewport(
                    ctx,
                    ui,
                    &self.viewport,
                    permissions,
                    self.monitor_count,
                    self.controller.active_monitor_index(),
                    self.is_fullscreen,
                );
                match action {
                    ViewportAction::None => {}
                    ViewportAction::SwitchMonitor(idx) => {
                        let _ = self.controller.handle_control(&ControlMessage::MonitorSwitch {
                            monitor_index: idx as u32,
                        });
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
                    }
                    ViewportAction::SendSas => {
                        match self.controller.handle_control(&ControlMessage::SendSas) {
                            Ok(()) => {
                                self.status_msg =
                                    "Sent Ctrl+Alt+Del (SAS) to remote host.".to_owned();
                            }
                            Err(e) => {
                                self.status_msg = format!("SendSAS blocked: {e}");
                            }
                        }
                    }
                    ViewportAction::InputEvents(events) => {
                        for ev in events {
                            let _ = self.controller.authorize(&ProtocolMessage::Input(ev));
                        }
                    }
                    ViewportAction::DropFiles(paths) => {
                        self.status_msg = format!("Queued {} file(s) for transfer.", paths.len());
                    }
                }
            }
            _ => {
                match render_home(
                    ui,
                    &self.device_id_display,
                    &self.adhoc_code,
                    &mut self.remote_peer_id,
                    &mut self.remote_code,
                    &mut self.config,
                    &self.status_msg,
                ) {
                    HomeAction::None => {}
                    HomeAction::RegenerateCode => {
                        self.adhoc_code = generate_adhoc_code();
                    }
                    HomeAction::ConnectToPeer => {
                        let target = normalize_peer_id(&self.remote_peer_id);
                        if !validate_peer_id(&target) {
                            self.status_msg =
                                "Enter a valid Peer ID (e.g. 10-digit ID).".to_owned();
                        } else if self.remote_code.trim().is_empty() {
                            self.status_msg = "Enter the remote Ad-Hoc Code.".to_owned();
                        } else {
                            if let Some(net) = &self.network {
                                net.send(NetCommand::SendOffer {
                                    target_peer_id: target.clone(),
                                    adhoc_code: self.remote_code.trim().to_owned(),
                                });
                            }
                            self.status_msg = format!(
                                "Connecting to {} via {}...",
                                target, self.config.signaling_url
                            );
                        }
                    }
                    HomeAction::SimulateIncomingRequest => {
                        self.incoming_peer = if self.remote_peer_id.trim().is_empty() {
                            "support-tech-01".to_owned()
                        } else {
                            self.remote_peer_id.clone()
                        };
                        self.show_consent_modal = true;
                    }
                    HomeAction::SaveAndReconnect => {
                        if let Err(err) = self.config.validate_signaling_url() {
                            self.status_msg = err;
                        } else if let Err(err) = self.config.save(&self.config_path) {
                            self.status_msg = format!("Failed to save config: {err}");
                        } else if let Some(net) = &self.network {
                            net.send(NetCommand::Reconnect(self.config.clone()));
                            self.status_msg = format!(
                                "Saved config. Reconnecting to {}...",
                                self.config.signaling_url
                            );
                        }
                    }
                }

                ui.add_space(10.0);
                if let Some(audio) = &mut self.audio_controller {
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
                                    Ok(()) => self.status_msg = "Requested UAC service install.".to_owned(),
                                    Err(e) => self.status_msg = format!("Service install failed: {e}"),
                                }
                            }
                        }
                        ServicePanelAction::UninstallService => match uninstall_service() {
                            Ok(()) => self.status_msg = "Service uninstalled.".to_owned(),
                            Err(e) => self.status_msg = format!("Uninstall failed: {e}"),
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
                                        "Unattended password saved (Argon2id + DPAPI).".to_owned();
                                }
                                Err(e) => self.status_msg = format!("Password error: {e}"),
                            }
                        }
                    }
                }
                #[cfg(not(windows))]
                {
                    ui.add_space(10.0);
                    ui.label("Linux Client Mode (Windows Host Service controls disabled on this OS).");
                    let _ = &self.unattended_auth;
                    let _ = &self.unattended_path;
                    let _ = &self.unattended_password_input;
                }
            }
        });

        let _ = frame.wgpu_render_state();
    }
}
