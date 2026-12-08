//! Granular per-application audio selector panel.

use eframe::egui;
use zeropulse_audio::AudioBackend;

use crate::audio::AppAudioController;

pub fn render_audio_panel<B: AudioBackend>(
    ui: &mut egui::Ui,
    audio: &mut AppAudioController<B>,
) {
    ui.group(|ui| {
        ui.horizontal(|ui| {
            ui.heading("Aplicativos de Áudio");
            let mut muted = audio.is_muted();
            if ui.checkbox(&mut muted, "Silenciar").changed() {
                audio.set_muted(muted);
            }
            if ui.button("Atualizar").clicked() {
                let _ = audio.refresh_processes();
            }
        });

        let processes = audio.known_processes().to_vec();
        if processes.is_empty() {
            ui.label("Nenhuma sessão de áudio por aplicativo detectada (usando loopback global).");
            return;
        }

        let selected = audio.selected_pids().clone();
        for proc_info in processes {
            let mut is_selected = selected.contains(&proc_info.pid);
            let label = format!("{} (PID {})", proc_info.name, proc_info.pid);
            if ui.checkbox(&mut is_selected, label).changed() {
                let _ = audio.toggle_pid(proc_info.pid);
            }
        }
    });
}
