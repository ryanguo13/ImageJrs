//! Drives the production `Desktop` UI inside an isolated desktop session via command/ack files.
#![forbid(unsafe_code)]

#[path = "../src/canvas.rs"]
#[allow(dead_code)]
mod canvas;
#[path = "../src/desktop.rs"]
#[allow(dead_code)]
mod desktop;
#[path = "../src/selection.rs"]
#[allow(dead_code)]
mod selection;

use desktop::automation::{AutomationOutcome, summarize_and_save_capture};
use eframe::egui;
use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::time::Duration;

struct DesktopSmoke {
    desktop: desktop::Desktop,
    command_path: PathBuf,
    ack_path: PathBuf,
    pending_load: bool,
    pending_capture: Option<(mpsc::Receiver<egui::ColorImage>, Option<PathBuf>)>,
    pending_ack: Option<Result<String, String>>,
}

impl eframe::App for DesktopSmoke {
    fn clear_color(&self, visuals: &egui::Visuals) -> [f32; 4] {
        self.desktop.clear_color(visuals)
    }

    fn ui(&mut self, ui: &mut egui::Ui, frame: &mut eframe::Frame) {
        if let Some(outcome) = self.pending_ack.take() {
            write_ack(&self.ack_path, outcome);
        } else if let Some((rx, save_path)) = &self.pending_capture {
            if let Ok(image) = rx.try_recv() {
                let result = summarize_and_save_capture(&image, save_path.as_deref());
                self.pending_capture = None;
                write_ack(&self.ack_path, result);
            }
        } else if !self.pending_load
            && let Ok(command) = std::fs::read_to_string(&self.command_path)
        {
            std::fs::remove_file(&self.command_path).expect("remove consumed smoke command");
            match self.desktop.run_automation(ui.ctx(), command.trim()) {
                Ok(AutomationOutcome::Immediate(message)) => {
                    self.pending_ack = Some(Ok(message));
                }
                Ok(AutomationOutcome::WaitForLoad) => {
                    self.pending_load = true;
                }
                Ok(AutomationOutcome::WaitForCapture { rx, save_path }) => {
                    self.pending_capture = Some((rx, save_path));
                }
                Ok(AutomationOutcome::Quit(message)) => {
                    write_ack(&self.ack_path, Ok(message));
                }
                Err(error) => {
                    self.pending_ack = Some(Err(error));
                }
            }
        }

        self.desktop.ui(ui, frame);

        if self.pending_load && !self.desktop.is_loading() {
            self.pending_load = false;
            self.pending_ack = Some(self.desktop.open_outcome());
        }
        if let Some((rx, save_path)) = &self.pending_capture
            && let Ok(image) = rx.try_recv()
        {
            let result = summarize_and_save_capture(&image, save_path.as_deref());
            self.pending_capture = None;
            write_ack(&self.ack_path, result);
        }

        if self.pending_ack.is_some() || self.pending_load || self.pending_capture.is_some() {
            ui.ctx().request_repaint();
        } else {
            ui.ctx().request_repaint_after(Duration::from_millis(4));
        }
    }
}

fn write_ack(path: &Path, outcome: Result<String, String>) {
    let body = match outcome {
        Ok(message) => format!("OK {message}"),
        Err(error) => format!("ERR {error}"),
    };
    let tmp = path.with_extension("tmp");
    std::fs::write(&tmp, body).expect("write temporary ack file");
    std::fs::rename(&tmp, path).expect("publish ack file");
}

fn main() -> eframe::Result {
    let mut args = std::env::args_os().skip(1);
    let command_path = args
        .next()
        .map(PathBuf::from)
        .expect("desktop_smoke requires <command_file> <ack_file> [initial_image]");
    let ack_path = args
        .next()
        .map(PathBuf::from)
        .expect("desktop_smoke requires <command_file> <ack_file> [initial_image]");
    let initial = args.next().map(PathBuf::from);
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([530.0, 91.0])
            .with_min_inner_size([420.0, 91.0])
            .with_max_inner_size([1100.0, 430.0])
            .with_position([24.0, 24.0]),
        glow_options: eframe::egui_glow::GlowConfiguration {
            vsync: false,
            ..Default::default()
        },
        ..Default::default()
    };
    eframe::run_native(
        "ImageJRS",
        options,
        Box::new(move |cc| {
            Ok(Box::new(DesktopSmoke {
                desktop: desktop::Desktop::new(&cc.egui_ctx, initial),
                command_path,
                ack_path,
                pending_load: false,
                pending_capture: None,
                pending_ack: None,
            }))
        }),
    )
}
