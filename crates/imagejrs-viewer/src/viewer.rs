use crate::canvas::{Canvas, Contrast};
use eframe::egui::{self, Color32, Key, KeyboardShortcut, Modifiers, TextEdit};
use imagejrs_core::{MeasurementError, Plane, RectRoi, RoiMeasurement, measure_rect};
use imagejrs_document::{export_roi_csv, load_session, save_session};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::{self, Receiver, TryRecvError};

const OPEN_PATH: KeyboardShortcut = KeyboardShortcut::new(Modifiers::COMMAND, Key::O);

pub(crate) struct Viewer {
    read: fn(&Path) -> Result<Plane, String>,
    path: String,
    session_path: String,
    csv_path: String,
    pending: Option<FileTask>,
    feedback: Option<Result<String, String>>,
    document: Option<Document>,
}

#[derive(Clone, Copy)]
enum FileAction {
    OpenTiff,
    OpenSession,
    SaveSession,
    ExportCsv,
}

impl FileAction {
    fn messages(self) -> (&'static str, Option<&'static str>, &'static str) {
        match self {
            Self::OpenTiff => ("Loading", None, "Could not open"),
            Self::OpenSession => (
                "Loading session",
                Some("Opened session"),
                "Could not open session",
            ),
            Self::SaveSession => (
                "Saving session",
                Some("Saved session"),
                "Could not save session",
            ),
            Self::ExportCsv => (
                "Exporting ROI CSV",
                Some("Exported ROI CSV"),
                "Could not export ROI CSV",
            ),
        }
    }
}

struct FileTask {
    action: FileAction,
    path: PathBuf,
    result: Receiver<Result<Option<Document>, String>>,
}

struct Document {
    path: PathBuf,
    plane: Arc<Plane>,
    canvas: Canvas,
    contrast: Contrast,
    measurement: Option<Result<RoiMeasurement, MeasurementError>>,
}

impl Document {
    fn new(
        path: PathBuf,
        plane: Plane,
        contrast: Contrast,
        measurement: Option<RoiMeasurement>,
    ) -> Self {
        Self {
            path,
            plane: Arc::new(plane),
            canvas: Canvas::default(),
            contrast,
            measurement: measurement.map(Ok),
        }
    }

    fn roi(&self) -> Option<RectRoi> {
        self.measurement
            .as_ref()
            .and_then(|result| result.as_ref().ok())
            .map(|measurement| measurement.roi)
    }
}

impl Viewer {
    pub(crate) fn new(
        ctx: &egui::Context,
        path: Option<PathBuf>,
        read: fn(&Path) -> Result<Plane, String>,
    ) -> Self {
        let mut viewer = Self {
            read,
            path: String::new(),
            session_path: String::new(),
            csv_path: String::new(),
            pending: None,
            feedback: None,
            document: None,
        };
        if let Some(path) = path {
            viewer.path = path.to_string_lossy().into_owned();
            viewer.run_file_action(ctx, FileAction::OpenTiff, path);
        }
        viewer
    }

    fn run_file_action(&mut self, ctx: &egui::Context, action: FileAction, path: PathBuf) {
        if matches!(action, FileAction::SaveSession | FileAction::ExportCsv)
            && path.extension().is_some_and(|extension| {
                extension.eq_ignore_ascii_case("tif") || extension.eq_ignore_ascii_case("tiff")
            })
        {
            self.file_error(
                action,
                &path,
                "TIFF paths are read-only. Choose a JSON or CSV destination.",
            );
            return;
        }
        match action {
            FileAction::OpenTiff => {
                let read = self.read;
                self.start_file_task(ctx, action, path, move |path| {
                    read(path).map(|plane| {
                        Some(Document::new(
                            path.to_owned(),
                            plane,
                            Contrast::default(),
                            None,
                        ))
                    })
                });
            }
            FileAction::OpenSession => self.start_file_task(ctx, action, path, |path| {
                load_session(path)
                    .map(|session| {
                        Some(Document::new(
                            session.source,
                            session.plane,
                            Contrast::from_levels(session.black, session.white),
                            session.measurement,
                        ))
                    })
                    .map_err(|error| error.to_string())
            }),
            FileAction::SaveSession => {
                let Some(document) = &self.document else {
                    return;
                };
                let source = document.path.clone();
                let plane = Arc::clone(&document.plane);
                let roi = document.roi();
                let (black, white) = document.contrast.levels();
                self.start_file_task(ctx, action, path, move |path| {
                    save_session(path, &source, &plane, roi, black, white)
                        .map(|()| None)
                        .map_err(|error| error.to_string())
                });
            }
            FileAction::ExportCsv => {
                let Some(document) = &self.document else {
                    return;
                };
                let Some(roi) = document.roi() else { return };
                let source = document.path.clone();
                let plane = Arc::clone(&document.plane);
                self.start_file_task(ctx, action, path, move |path| {
                    export_roi_csv(path, &source, &plane, roi)
                        .map(|()| None)
                        .map_err(|error| error.to_string())
                });
            }
        }
    }

    fn start_file_task(
        &mut self,
        ctx: &egui::Context,
        action: FileAction,
        path: PathBuf,
        work: impl FnOnce(&Path) -> Result<Option<Document>, String> + Send + 'static,
    ) {
        if self.pending.is_some() {
            return;
        }
        self.feedback = None;
        let worker_path = path.clone();
        let repaint = ctx.clone();
        let (sender, result) = mpsc::channel();
        let worker = std::thread::Builder::new()
            .name("imagejrs-file".into())
            .spawn(move || {
                let _ = sender.send(work(&worker_path));
                repaint.request_repaint();
            });

        match worker {
            Ok(_) => {
                self.pending = Some(FileTask {
                    action,
                    path,
                    result,
                })
            }
            Err(error) => self.file_error(action, &path, &error.to_string()),
        }
    }

    fn receive(&mut self, ctx: &egui::Context) {
        let Some(task) = &self.pending else { return };
        let outcome = match task.result.try_recv() {
            Ok(result) => result,
            Err(TryRecvError::Empty) => return,
            Err(TryRecvError::Disconnected) => Err("The background file operation stopped".into()),
        };
        let FileTask { action, path, .. } = self.pending.take().unwrap();
        match outcome {
            Ok(document) => {
                if let Some(mut document) = document {
                    document
                        .canvas
                        .update_display(ctx, &document.plane, document.contrast);
                    self.document = Some(document);
                }
                if let (_, Some(success), _) = action.messages() {
                    self.feedback = Some(Ok(format!("{success} {}", path.display())));
                }
            }
            Err(error) => self.file_error(action, &path, &error),
        }
    }

    fn file_error(&mut self, action: FileAction, path: &Path, reason: &str) {
        let (_, _, failure) = action.messages();
        self.feedback = Some(Err(format!("{failure} {}. {reason}", path.display())));
    }

    fn file_controls(&mut self, ui: &mut egui::Ui) {
        let busy = self.pending.is_some();
        let submit_tiff = ui.horizontal(|ui| {
            let input = path_input(ui, &mut self.path, "TIFF path", "Path to a TIFF file", 64.0);
            if ui.input_mut(|input| input.consume_shortcut(&OPEN_PATH)) {
                input.request_focus();
            }
            let enabled = !busy && !self.path.trim().is_empty();
            ui.add_enabled(enabled, egui::Button::new("Open")).clicked()
                || (enabled
                    && input.lost_focus()
                    && ui.input(|input| input.key_pressed(Key::Enter)))
        });
        let session_action = ui.horizontal(|ui| {
            path_input(
                ui,
                &mut self.session_path,
                "Session path",
                "Path to a session JSON file",
                185.0,
            );
            let enabled = !busy && !self.session_path.trim().is_empty();
            let open = ui.add_enabled(enabled, egui::Button::new("Open Session"));
            let save = ui.add_enabled(
                enabled && self.document.is_some(),
                egui::Button::new("Save Session"),
            );
            if open.clicked() {
                Some(FileAction::OpenSession)
            } else if save.clicked() {
                Some(FileAction::SaveSession)
            } else {
                None
            }
        });
        let has_roi = self.document.as_ref().and_then(Document::roi).is_some();
        let submit_csv = ui.horizontal(|ui| {
            path_input(
                ui,
                &mut self.csv_path,
                "CSV path",
                "Path to a measurement CSV file",
                105.0,
            );
            ui.add_enabled(
                !busy && has_roi && !self.csv_path.trim().is_empty(),
                egui::Button::new("Export CSV"),
            )
            .clicked()
        });

        if submit_tiff.inner {
            self.run_file_action(ui.ctx(), FileAction::OpenTiff, PathBuf::from(&self.path));
        } else if let Some(action) = session_action.inner {
            self.run_file_action(ui.ctx(), action, PathBuf::from(&self.session_path));
        } else if submit_csv.inner {
            self.run_file_action(
                ui.ctx(),
                FileAction::ExportCsv,
                PathBuf::from(&self.csv_path),
            );
        }
        if let Some(task) = &self.pending {
            let (working, _, _) = task.action.messages();
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label(format!("{working} {}", task.path.display()));
            });
        }
        match &self.feedback {
            Some(Ok(message)) => {
                ui.label(message);
            }
            Some(Err(error)) => {
                ui.colored_label(Color32::LIGHT_RED, error);
            }
            None => {}
        }
    }
}

fn path_input(
    ui: &mut egui::Ui,
    path: &mut String,
    label: &str,
    hint: &str,
    buttons_width: f32,
) -> egui::Response {
    let label = ui.add_sized([74.0, 24.0], egui::Label::new(label));
    ui.add_sized(
        [(ui.available_width() - buttons_width).max(100.0), 24.0],
        TextEdit::singleline(path).hint_text(hint),
    )
    .labelled_by(label.id)
}

impl eframe::App for Viewer {
    fn ui(&mut self, ui: &mut egui::Ui, _: &mut eframe::Frame) {
        self.receive(ui.ctx());
        self.file_controls(ui);
        ui.separator();
        let Some(document) = &mut self.document else {
            ui.label("Open a grayscale 16-bit TIFF to inspect its pixels.");
            return;
        };

        ui.label(format!(
            "{}  •  X {} × Y {}  •  u16  •  Physical spacing unknown",
            document
                .path
                .file_name()
                .unwrap_or(document.path.as_os_str())
                .to_string_lossy(),
            document.plane.width(),
            document.plane.height()
        ))
        .on_hover_text(document.path.display().to_string());
        document.canvas.controls(ui);
        if document.contrast.controls(ui) {
            document
                .canvas
                .update_display(ui.ctx(), &document.plane, document.contrast);
        }
        let selection = document.roi();
        let output = document.canvas.show(ui, &document.plane, selection);
        if let Some(roi) = output.selection
            && selection != Some(roi)
        {
            document.measurement = Some(measure_rect(&document.plane, roi));
        }
        let probe_text = match output.probe {
            Some((x, y, value)) => format!("Source pixel ({x}, {y}) = {value}"),
            None => "Source pixel —".into(),
        };
        ui.horizontal(|ui| {
            ui.label(format!("Zoom {:.1}%", document.canvas.scale() * 100.0));
            ui.separator();
            ui.label(probe_text);
        });
        match &document.measurement {
            Some(Ok(measurement)) => {
                let roi = measurement.roi;
                ui.label(format!(
                    "ROI [{}, {}) × [{}, {}) · Count {} · Sum {} · Mean {} (source intensity units)",
                    roi.x0, roi.x1, roi.y0, roi.y1, measurement.count, measurement.sum, measurement.mean
                ));
            }
            Some(Err(error)) => {
                ui.colored_label(
                    Color32::LIGHT_RED,
                    format!("Could not measure ROI. {error}"),
                );
            }
            None => {
                ui.label("No rectangle selected");
            }
        }
    }
}
