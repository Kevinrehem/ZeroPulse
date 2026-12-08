//! Granular per-application audio selector panel.

use eframe::egui;
use zeropulse_audio::AudioBackend;

use super::theme::{card_frame, TEXT_MUTED};
use crate::audio::AppAudioController;

/// Renders the audio selector card and returns `true` if mute or PID selection changed.
pub fn render_audio_panel<B: AudioBackend>(
    ui: &mut egui::Ui,
    audio: &mut AppAudioController<B>,
) -> bool {
    let mut changed = false;

    card_frame().show(ui, |ui| {
        ui.horizontal(|ui| {
            ui.label(egui::RichText::new("Áudio (WASAPI)").strong().size(15.0));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.button("Atualizar").clicked() {
                    let _ = audio.refresh_processes();
                }
                let mut muted = audio.is_muted();
                if ui.checkbox(&mut muted, "Silenciar").changed() {
                    audio.set_muted(muted);
                    changed = true;
                }
            });
        });

        let processes = audio.known_processes().to_vec();
        if processes.is_empty() {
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
        let selected = audio.selected_pids().clone();
        ui.horizontal_wrapped(|ui| {
            for proc_info in processes {
                let mut is_selected = selected.contains(&proc_info.pid);
                let label = format!("{} ({})", proc_info.name, proc_info.pid);
                if ui.checkbox(&mut is_selected, label).changed() {
                    let _ = audio.toggle_pid(proc_info.pid);
                    changed = true;
                }
            }
        });
    });

    changed
}
