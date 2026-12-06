//! Drives the production viewer's egui input in a separate native test window.
#![forbid(unsafe_code)]

#[path = "../src/canvas.rs"]
#[allow(dead_code)]
mod canvas;
#[path = "../src/viewer.rs"]
mod viewer;

use eframe::egui::{self, Event, Modifiers, MouseWheelSource, MouseWheelUnit, PointerButton};
use imagejrs_core::{Plane, open_tiff};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

struct Smoke {
    viewer: viewer::Viewer,
    input: PathBuf,
}

impl eframe::App for Smoke {
    fn raw_input_hook(&mut self, _: &egui::Context, input: &mut egui::RawInput) {
        let Ok(command) = std::fs::read_to_string(&self.input) else {
            return;
        };
        std::fs::remove_file(&self.input).expect("remove consumed smoke command");
        let mut fields = command.split_whitespace();
        let action = fields.next().expect("smoke action");
        let mut number = || {
            fields
                .next()
                .expect("smoke argument")
                .parse::<f32>()
                .expect("number")
        };
        let pos = egui::pos2(number(), number());
        input.events.push(Event::PointerMoved(pos));
        match action {
            "move" => {}
            "wheel" => input.events.push(Event::MouseWheel {
                unit: MouseWheelUnit::Line,
                delta: egui::vec2(0.0, number()),
                modifiers: Modifiers::NONE,
                source: MouseWheelSource::Wheel,
                phase: egui::TouchPhase::Move,
            }),
            "down" | "up" => input.events.push(Event::PointerButton {
                pos,
                button: PointerButton::Primary,
                pressed: action == "down",
                modifiers: Modifiers::NONE,
            }),
            _ => panic!("unknown smoke action {action}"),
        }
    }

    fn ui(&mut self, ui: &mut egui::Ui, frame: &mut eframe::Frame) {
        self.viewer.ui(ui, frame);
        ui.ctx().request_repaint_after(Duration::from_millis(20));
    }
}

fn test_read(path: &Path) -> Result<Plane, String> {
    if path.file_name().is_some_and(|name| name == "loading.tif") {
        let started = Instant::now();
        while !path.with_extension("release").exists() {
            if started.elapsed() > Duration::from_secs(20) {
                return Err("Smoke test did not release its worker".into());
            }
            std::thread::sleep(Duration::from_millis(10));
        }
    }
    open_tiff(path).map_err(|error| error.to_string())
}

fn main() -> eframe::Result {
    let mut args = std::env::args_os().skip(1);
    let input = args.next().map(PathBuf::from).expect("smoke input path");
    let initial = args.next().map(PathBuf::from);
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([900., 680.])
            .with_active(false),
        ..Default::default()
    };
    eframe::run_native(
        "ImageJRS Smoke",
        options,
        Box::new(move |cc| {
            Ok(Box::new(Smoke {
                viewer: viewer::Viewer::new(&cc.egui_ctx, initial, test_read),
                input,
            }))
        }),
    )
}
