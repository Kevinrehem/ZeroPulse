//! Direct `wgpu` GPU video viewport, monitor switcher, fullscreen toggle, and drag & drop zone.

use std::path::PathBuf;

use eframe::egui;
use eframe::egui_wgpu::RenderState;
use zeropulse_core::{CapturedFrame, InputEvent, Permission, SessionPermissions};

use super::theme::{badge, danger_button, ACCENT_AMBER, ACCENT_BLUE, ACCENT_GREEN, TEXT_MUTED};
use crate::input::capture_viewport_input_events;

/// Manages a persistent `wgpu::Texture` registered with `egui_wgpu` for zero-copy-to-CPU BGRA8 uploads.
#[derive(Default)]
pub struct GpuVideoViewport {
    texture: Option<wgpu::Texture>,
    texture_id: Option<egui::TextureId>,
    width: u32,
    height: u32,
}

impl GpuVideoViewport {
    /// Uploads a decoded BGRA8 `CapturedFrame` directly to the GPU texture.
    pub fn upload_frame(&mut self, render_state: &RenderState, frame: &CapturedFrame) {
        self.upload_frame_with_format(render_state, frame, wgpu::TextureFormat::Bgra8UnormSrgb);
    }

    /// Uploads a decoded RGBA8 `CapturedFrame` directly to the GPU texture without CPU R/B swap.
    pub fn upload_frame_rgba(&mut self, render_state: &RenderState, frame: &CapturedFrame) {
        self.upload_frame_with_format(render_state, frame, wgpu::TextureFormat::Rgba8UnormSrgb);
    }

    fn upload_frame_with_format(
        &mut self,
        render_state: &RenderState,
        frame: &CapturedFrame,
        format: wgpu::TextureFormat,
    ) {
        if frame.width == 0 || frame.height == 0 {
            return;
        }
        let expected_len = (frame.width as usize) * (frame.height as usize) * 4;
        if frame.data.len() < expected_len {
            return;
        }

        let needs_recreate =
            self.texture.is_none() || self.width != frame.width || self.height != frame.height;

        if needs_recreate {
            let texture = render_state.device.create_texture(&wgpu::TextureDescriptor {
                label: Some("zeropulse_remote_video"),
                size: wgpu::Extent3d {
                    width: frame.width,
                    height: frame.height,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format,
                usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
                view_formats: &[],
            });
            let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
            let mut renderer = render_state.renderer.write();
            let id = match self.texture_id {
                Some(existing) => {
                    renderer.update_egui_texture_from_wgpu_texture(
                        &render_state.device,
                        &view,
                        wgpu::FilterMode::Linear,
                        existing,
                    );
                    existing
                }
                None => renderer.register_native_texture(
                    &render_state.device,
                    &view,
                    wgpu::FilterMode::Linear,
                ),
            };
            self.texture = Some(texture);
            self.texture_id = Some(id);
            self.width = frame.width;
            self.height = frame.height;
        }

        if let Some(tex) = &self.texture {
            render_state.queue.write_texture(
                wgpu::ImageCopyTexture {
                    texture: tex,
                    mip_level: 0,
                    origin: wgpu::Origin3d::ZERO,
                    aspect: wgpu::TextureAspect::All,
                },
                &frame.data[..expected_len],
                wgpu::ImageDataLayout {
                    offset: 0,
                    bytes_per_row: Some(frame.width * 4),
                    rows_per_image: Some(frame.height),
                },
                wgpu::Extent3d {
                    width: frame.width,
                    height: frame.height,
                    depth_or_array_layers: 1,
                },
            );
        }
    }

    pub fn texture_id(&self) -> Option<(egui::TextureId, egui::Vec2)> {
        self.texture_id
            .map(|id| (id, egui::vec2(self.width as f32, self.height as f32)))
    }
}

pub enum ViewportAction {
    None,
    SwitchMonitor(usize),
    ToggleFullscreen,
    Disconnect,
    SendSas,
    InputEvents(Vec<InputEvent>),
    DropFiles(Vec<PathBuf>),
}

#[allow(clippy::too_many_arguments)]
pub fn render_viewport(
    ctx: &egui::Context,
    ui: &mut egui::Ui,
    viewport: &GpuVideoViewport,
    permissions: SessionPermissions,
    monitor_count: usize,
    active_monitor: usize,
    is_fullscreen: bool,
    fps: f32,
    connection_mode: &str,
) -> ViewportAction {
    let mut action = ViewportAction::None;

    ui.horizontal_wrapped(|ui| {
        ui.label(egui::RichText::new("ZeroPulse").strong());
        if !connection_mode.is_empty() {
            badge(ui, connection_mode, ACCENT_GREEN);
        }
        badge(ui, &format!("{fps:.0} FPS"), ACCENT_BLUE);
        if !permissions.has(Permission::ControlInput) {
            badge(ui, "Somente Leitura", ACCENT_AMBER);
        }
        if permissions.has(Permission::Audio) {
            badge(ui, "Áudio", ACCENT_GREEN);
        }

        ui.separator();
        ui.label(egui::RichText::new("Monitor:").color(TEXT_MUTED));
        for idx in 0..monitor_count.max(1) {
            if ui
                .selectable_label(idx == active_monitor, format!("#{}", idx + 1))
                .clicked()
            {
                action = ViewportAction::SwitchMonitor(idx);
            }
        }

        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if ui.add(danger_button("Desconectar")).clicked() {
                action = ViewportAction::Disconnect;
            }
            if ui
                .add_enabled(
                    permissions.has(Permission::ControlInput),
                    egui::Button::new("Ctrl+Alt+Del (SAS)"),
                )
                .clicked()
            {
                action = ViewportAction::SendSas;
            }
            let fs_label = if is_fullscreen {
                "Sair da Tela Cheia"
            } else {
                "Tela Cheia"
            };
            if ui.button(fs_label).clicked() {
                action = ViewportAction::ToggleFullscreen;
            }
        });
    });

    ui.separator();

    let viewport_rect = if !permissions.has(Permission::ViewScreen) {
        ui.centered_and_justified(|ui| {
            ui.label(
                egui::RichText::new("Visualização de tela desativada pelo host.")
                    .color(TEXT_MUTED)
                    .size(16.0),
            );
        })
        .response
        .rect
    } else if let Some((tex_id, size)) = viewport.texture_id() {
        let available = ui.available_size();
        let scale = (available.x / size.x).min(available.y / size.y).min(1.0);
        let display_size = size * scale.max(0.1);
        ui.image((tex_id, display_size)).rect
    } else {
        ui.centered_and_justified(|ui| {
            ui.label(
                egui::RichText::new("Aguardando fluxo de vídeo remoto (wgpu)...")
                    .color(TEXT_MUTED)
                    .size(15.0),
            );
        })
        .response
        .rect
    };

    if matches!(action, ViewportAction::None) && permissions.has(Permission::ControlInput) {
        let (remote_w, remote_h) = viewport
            .texture_id()
            .map(|(_, s)| (s.x.max(1.0) as u32, s.y.max(1.0) as u32))
            .unwrap_or((1920, 1080));
        let events = capture_viewport_input_events(ctx, viewport_rect, remote_w, remote_h);
        if !events.is_empty() {
            action = ViewportAction::InputEvents(events);
        }
    }

    // Handle drag & drop files gated on Permission::FileTransfer
    let dropped = ctx.input(|i| i.raw.dropped_files.clone());
    if !dropped.is_empty() && permissions.has(Permission::FileTransfer) {
        let paths: Vec<PathBuf> = dropped.into_iter().filter_map(|f| f.path).collect();
        if !paths.is_empty() {
            action = ViewportAction::DropFiles(paths);
        }
    }

    action
}
