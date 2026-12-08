//! Home screen UI: Device ID, ad-hoc code, peer connection, and server config.

use eframe::egui;

use super::theme::{badge, card_frame, primary_button, ACCENT_BLUE, ACCENT_GREEN, TEXT_MUTED};
use crate::session::{auto_format_peer_id_input, AppConfig};

pub enum HomeAction {
    None,
    ConnectToPeer,
    SimulateIncomingRequest,
    SaveAndReconnect,
}

pub fn render_home(
    ui: &mut egui::Ui,
    device_id_hex: &str,
    remote_peer_id: &mut String,
    remote_password: &mut String,
    config: &mut AppConfig,
    status_msg: &str,
) -> HomeAction {
    let mut action = HomeAction::None;

    ui.horizontal(|ui| {
        ui.vertical(|ui| {
            ui.heading(egui::RichText::new("ZeroPulse").size(24.0).strong());
            ui.label(
                egui::RichText::new("Acesso Remoto P2P Criptografado (E2EE)")
                    .color(TEXT_MUTED)
                    .small(),
            );
        });
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            badge(ui, "E2EE ChaCha20", ACCENT_GREEN);
        });
    });

    ui.add_space(10.0);

    ui.columns(2, |cols| {
        card_frame().show(&mut cols[0], |ui| {
            ui.set_min_height(145.0);
            ui.label(egui::RichText::new("Este Dispositivo (Host)").strong().size(15.0));
            ui.label(
                egui::RichText::new("Compartilhe seu ID para receber acesso (com aceite ou senha)")
                    .color(TEXT_MUTED)
                    .small(),
            );
            ui.add_space(12.0);

            ui.horizontal(|ui| {
                ui.label(egui::RichText::new("ID:").color(TEXT_MUTED));
                ui.label(
                    egui::RichText::new(device_id_hex)
                        .monospace()
                        .size(18.0)
                        .color(ACCENT_BLUE)
                        .strong(),
                );
                if ui.button("Copiar").clicked() {
                    ui.ctx().copy_text(device_id_hex.to_owned());
                }
            });
        });

        card_frame().show(&mut cols[1], |ui| {
            ui.set_min_height(145.0);
            ui.label(
                egui::RichText::new("Conectar a um Dispositivo")
                    .strong()
                    .size(15.0),
            );
            ui.label(
                egui::RichText::new("Informe o ID do host (ou ID + senha não assistida)")
                    .color(TEXT_MUTED)
                    .small(),
            );
            ui.add_space(8.0);

            egui::Grid::new("connect_grid")
                .num_columns(2)
                .spacing([8.0, 6.0])
                .show(ui, |ui| {
                    ui.label(egui::RichText::new("ID Remoto:").color(TEXT_MUTED));
                    let id_edit_id = egui::Id::new("remote_peer_id_input");
                    let id_resp = ui.add(
                        egui::TextEdit::singleline(remote_peer_id)
                            .id(id_edit_id)
                            .hint_text("Ex.: 0 000 000 000")
                            .desired_width(180.0),
                    );
                    if id_resp.changed() {
                        let formatted = auto_format_peer_id_input(remote_peer_id);
                        if formatted != *remote_peer_id {
                            let old_text = remote_peer_id.clone();
                            *remote_peer_id = formatted;
                            if let Some(mut state) = egui::TextEdit::load_state(ui.ctx(), id_edit_id)
                            {
                                let old_idx = state
                                    .cursor
                                    .char_range()
                                    .map(|r| r.primary.index)
                                    .unwrap_or_else(|| old_text.chars().count());
                                let new_idx = cursor_pos_after_format(
                                    &old_text,
                                    remote_peer_id,
                                    old_idx,
                                );
                                state.cursor.set_char_range(Some(
                                    egui::text::CCursorRange::one(egui::text::CCursor::new(new_idx)),
                                ));
                                state.store(ui.ctx(), id_edit_id);
                            }
                        }
                    }
                    ui.end_row();

                    ui.label(egui::RichText::new("Senha:").color(TEXT_MUTED));
                    ui.add(
                        egui::TextEdit::singleline(remote_password)
                            .password(true)
                            .hint_text("Opcional (não assistido)")
                            .desired_width(180.0),
                    );
                    ui.end_row();
                });

            ui.add_space(6.0);
            ui.horizontal(|ui| {
                if ui.add(primary_button("Conectar")).clicked() {
                    action = HomeAction::ConnectToPeer;
                }
                if ui.button("Testar Consentimento").clicked() {
                    action = HomeAction::SimulateIncomingRequest;
                }
            });

            if !config.recent_peer_ids.is_empty() {
                ui.add_space(6.0);
                ui.horizontal_wrapped(|ui| {
                    ui.label(egui::RichText::new("Recentes:").color(TEXT_MUTED).small());
                    for recent in &config.recent_peer_ids {
                        if ui
                            .small_button(egui::RichText::new(recent).monospace())
                            .clicked()
                        {
                            *remote_peer_id = recent.clone();
                        }
                    }
                });
            }
        });
    });

    ui.add_space(8.0);

    card_frame().show(ui, |ui| {
        egui::CollapsingHeader::new(
            egui::RichText::new("Servidor de Sinalização & Relay").strong(),
        )
        .default_open(false)
        .show(ui, |ui| {
            ui.add_space(4.0);
            egui::Grid::new("server_cfg_grid")
                .num_columns(2)
                .spacing([10.0, 6.0])
                .show(ui, |ui| {
                    ui.label(egui::RichText::new("URL de Sinalização:").color(TEXT_MUTED));
                    ui.add(
                        egui::TextEdit::singleline(&mut config.signaling_url).desired_width(320.0),
                    );
                    ui.end_row();

                    ui.label(egui::RichText::new("Endereço Relay:").color(TEXT_MUTED));
                    ui.add(
                        egui::TextEdit::singleline(&mut config.relay_addr).desired_width(320.0),
                    );
                    ui.end_row();
                });
            ui.add_space(6.0);
            if ui.add(primary_button("Salvar e Reconectar")).clicked() {
                action = HomeAction::SaveAndReconnect;
            }
        });
    });

    if !status_msg.is_empty() {
        ui.add_space(8.0);
        card_frame().show(ui, |ui| {
            ui.horizontal(|ui| {
                badge(ui, "Status", ACCENT_BLUE);
                ui.label(status_msg);
            });
        });
    }

    action
}

fn cursor_pos_after_format(old_text: &str, new_text: &str, old_char_idx: usize) -> usize {
    let digits_before = old_text
        .chars()
        .take(old_char_idx)
        .filter(|c| c.is_ascii_digit())
        .count();
    if digits_before == 0 {
        return 0;
    }
    let mut seen_digits = 0usize;
    for (idx, ch) in new_text.chars().enumerate() {
        if ch.is_ascii_digit() {
            seen_digits += 1;
            if seen_digits == digits_before {
                return idx + 1;
            }
        }
    }
    new_text.chars().count()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cursor_tracks_digit_position_after_auto_format() {
        assert_eq!(cursor_pos_after_format("48", "4 8", 2), 3);
        assert_eq!(cursor_pos_after_format("4 8291", "4 829 1", 6), 7);
        assert_eq!(cursor_pos_after_format("4 ", "4", 2), 1);
    }
}
