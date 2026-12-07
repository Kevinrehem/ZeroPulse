//! Top-level `eframe::App` state and screen routing.

pub mod audio_panel;
pub mod consent_modal;
pub mod home;
pub mod service_panel;
pub mod viewport;

use eframe::egui;
use zeropulse_audio::WasapiAudioBackend;
use zeropulse_capture::enumerate_monitors;
use zeropulse_core::{
    ControlMessage, ProtocolMessage, SessionMode, SessionPermissions, SessionState,
};

use crate::audio::AppAudioController;
use crate::input::GlobalShortcutGuard;
#[cfg(windows)]
use crate::service::{request_uac_install, uninstall_service};
use crate::session::{
    generate_adhoc_code, load_or_create_identity, AppConfig, ConsentSelection, SessionController,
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
    device_id_hex: String,
    adhoc_code: String,
    remote_peer_id: String,
    remote_code: String,
    config: AppConfig,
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
        let identity_path = config_dir.join("identity.dpapi");
        let identity = load_or_create_identity(&identity_path);
        let device_id_hex = identity.device_id().short_hex();
        let monitor_count = enumerate_monitors().map(|m| m.len()).unwrap_or(1).max(1);
        let audio_controller =
            AppAudioController::new_wasapi(SessionPermissions::all()).ok();
        let unattended_path = config_dir.join("unattended.dpapi");
        let unattended_auth =
            UnattendedAuthenticator::load_dpapi(&unattended_path).unwrap_or_default();

        Self {
            device_id_hex,
            adhoc_code: generate_adhoc_code(),
            remote_peer_id: String::new(),
            remote_code: String::new(),
            config: AppConfig::default(),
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

        if self.show_consent_modal {
            match render_consent_modal(ctx, &self.incoming_peer, &mut self.consent_selection) {
                ConsentAction::Pending => {}
                ConsentAction::Accepted(sel) => {
                    let _ = self.controller.begin_handshake();
                    let _ = self.controller.accept_with_consent(sel);
                    self.show_consent_modal = false;
                    self.status_msg = "Session accepted and active.".to_owned();
                }
                ConsentAction::Rejected => {
                    let _ = self
                        .controller
                        .handle_control(&ControlMessage::Disconnect { reason_code: 403 });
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
                        let _ = self
                            .controller
                            .handle_control(&ControlMessage::Disconnect { reason_code: 0 });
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
                    &self.device_id_hex,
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
                        if self.remote_peer_id.trim().is_empty() {
                            self.status_msg = "Enter a remote Peer ID.".to_owned();
                        } else {
                            self.status_msg = format!(
                                "Connecting to {} via {}...",
                                self.remote_peer_id, self.config.signaling_url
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
