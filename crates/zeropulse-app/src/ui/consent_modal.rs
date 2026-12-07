//! Host granular consent modal for ad-hoc session requests.

use eframe::egui;

use crate::session::ConsentSelection;

pub enum ConsentAction {
    Pending,
    Accepted(ConsentSelection),
    Rejected,
}

pub fn render_consent_modal(
    ctx: &egui::Context,
    requester_id: &str,
    selection: &mut ConsentSelection,
) -> ConsentAction {
    let mut action = ConsentAction::Pending;

    egui::Window::new("Incoming Ad-Hoc Session Request")
        .collapsible(false)
        .resizable(false)
        .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
        .show(ctx, |ui| {
            ui.label(format!("Peer '{requester_id}' requests access to this device."));
            ui.add_space(6.0);
            ui.label("Grant permissions:");
            ui.checkbox(&mut selection.view_screen, "View Screen (ViewScreen)");
            ui.checkbox(&mut selection.control_input, "Control Mouse & Keyboard (ControlInput)");
            ui.checkbox(&mut selection.clipboard, "Clipboard Sync (Clipboard)");
            ui.checkbox(&mut selection.file_transfer, "File Transfer (FileTransfer)");
            ui.checkbox(&mut selection.audio, "Audio Streaming (Audio)");
            ui.add_space(10.0);
            ui.horizontal(|ui| {
                if ui.button("Accept").clicked() {
                    action = ConsentAction::Accepted(*selection);
                }
                if ui.button("Reject").clicked() {
                    action = ConsentAction::Rejected;
                }
            });
        });

    action
}
