//! Granular per-application audio selector panel (metadata & selection only; live capture
//! runs on the network session thread).

use std::collections::BTreeSet;

use eframe::egui;
use zeropulse_audio::{enumerate_audio_processes, AudioProcessInfo};

use super::theme::{card_frame, ACCENT_RED, TEXT_MUTED};

/// Lightweight UI state for the WASAPI process audio selector.
pub struct AudioPanelState {
    pub known_processes: Vec<AudioProcessInfo>,
    pub selected_pids: BTreeSet<u32>,
    pub muted: bool,
    pub warning: Option<String>,
}

impl AudioPanelState {
    /// Initializes process enumeration on supported platforms (Windows).
    pub fn new_supported() -> Option<Self> {
        let processes = enumerate_audio_processes().ok()?;
        Some(Self {
            known_processes: processes,
            selected_pids: BTreeSet::new(),
            muted: false,
            warning: None,
        })
    }

    pub fn refresh_processes(&mut self) {
        if let Ok(processes) = enumerate_audio_processes() {
            self.known_processes = processes;
            self.selected_pids
                .retain(|pid| self.known_processes.iter().any(|p| p.pid == *pid));
        }
    }
}

/// Renders the audio selector card and returns `true` if mute or PID selection changed.
pub fn render_audio_panel(ui: &mut egui::Ui, state: &mut AudioPanelState) -> bool {
    let mut changed = false;

    card_frame().show(ui, |ui| {
        ui.horizontal(|ui| {
            ui.label(egui::RichText::new("Áudio (WASAPI)").strong().size(15.0));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.button("Atualizar").clicked() {
                    state.refresh_processes();
                }
                if ui.checkbox(&mut state.muted, "Silenciar").changed() {
                    changed = true;
                }
            });
        });

        if let Some(warning) = &state.warning {
            ui.add_space(4.0);
            ui.label(egui::RichText::new(warning).color(ACCENT_RED).small());
        }

        if state.known_processes.is_empty() {
            ui.label(
                egui::RichText::new(
                    "Nenhuma sessão de áudio por aplicativo selecionada (usando loopback global).",
                )
                .color(TEXT_MUTED)
                .small(),
            );
            return;
        }

        ui.add_space(4.0);
        let selected = state.selected_pids.clone();
        ui.horizontal_wrapped(|ui| {
            for proc_info in &state.known_processes {
                let mut is_selected = selected.contains(&proc_info.pid);
                let label = format!("{} ({})", proc_info.name, proc_info.pid);
                if ui.checkbox(&mut is_selected, label).changed() {
                    state.warning = None;
                    if is_selected {
                        state.selected_pids.insert(proc_info.pid);
                    } else {
                        state.selected_pids.remove(&proc_info.pid);
                    }
                    changed = true;
                }
            }
        });
    });

    changed
}
