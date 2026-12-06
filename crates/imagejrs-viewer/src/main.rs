#![forbid(unsafe_code)]
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod canvas;
mod desktop;
mod selection;

mod viewer;

use eframe::egui;
use imagejrs_core::open_tiff;
use std::path::PathBuf;
use viewer::Viewer;

fn main() -> eframe::Result {
    let mut args = std::env::args_os().skip(1);
    let initial = args.next();
    let legacy = initial.as_deref().is_some_and(|arg| arg == "--legacy");
    let path = if legacy { args.next() } else { initial }.map(PathBuf::from);
    if !legacy {
        return eframe::run_native(
            "ImageJRS",
            eframe::NativeOptions {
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
            },
            Box::new(move |cc| Ok(Box::new(desktop::Desktop::new(&cc.egui_ctx, path)))),
        );
    }
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([900.0, 680.0])
            .with_min_inner_size([550.0, 360.0])
            .with_active(false),
        ..Default::default()
    };
    eframe::run_native(
        "ImageJRS",
        options,
        Box::new(move |cc| {
            Ok(Box::new(Viewer::new(&cc.egui_ctx, path, |path| {
                open_tiff(path).map_err(|error| error.to_string())
            })))
        }),
    )
}
