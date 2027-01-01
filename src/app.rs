// SPDX-License-Identifier: GPL-3.0-only
use crate::commands::{Command, Job, Reply};
use eframe::egui::{self, Color32, Frame, RichText, Stroke, Ui};
use plain_clean::{files::Item, preview::Preview};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

const MUTED: Color32 = Color32::from_gray(168);
const SUCCESS: Color32 = Color32::from_rgb(128, 222, 182);
const ERROR: Color32 = Color32::from_rgb(255, 147, 147);
const INTERVAL: Duration = Duration::from_secs(1);

// Describe the scope of the selected cleaner, independent of untrusted tag text.
fn retained(format: &str) -> Option<&'static str> {
    Some(match format {
        "GPX" => "Tracks, waypoint coordinates and times inside tracks stay in the file.",
        "PDF" => "Page content, annotations and attachments may still identify people.",
        "DOCX" | "XLSX" | "PPTX" | "DOTX" | "XLTX" | "POTX" | "PPSX" | "ODT" | "ODS"
        | "ODP" | "ODG" | "ODF" | "ODC" | "ODI" | "ODM" | "OTT" | "OTS" | "OTP" | "OTG"
        | "DOC" | "XLS" | "PPT" => {
            "Comments, revision authors, hidden content and embedded files may remain."
        }
        "ZIP" | "JAR" | "CBZ" | "TAR" | "CPIO" | "AR" | "DEB" => {
            "Entry names and the metadata inside each file remain."
        }
        "EML" | "MBOX" => "Senders, recipients, message text and attachments remain.",
        "ICS" | "vCard" => "Names, addresses, phone numbers and event details can remain.",
        "SQLite" => "All tables and rows remain. Only two database header fields change.",
        "SVG" | "HTML" => "Links, embedded files and scripts can remain.",
        "EPUB" => "Book text, images and filenames remain.",
        "TXT" => "Plain text is copied unchanged.",
        _ => return None,
    })
}

fn caption(text: &str) -> RichText {
    RichText::new(text).size(12.0).strong().color(MUTED)
}

fn button(text: &str) -> egui::Button<'_> {
    egui::Button::new(text).min_size(egui::vec2(80.0, 34.0))
}

fn panel(ctx: &egui::Context) -> Frame {
    Frame::new()
        .fill(ctx.style().visuals.panel_fill)
        .inner_margin(18)
}

// A label with a cut corner and a punched hole. No font or texture asset needed.
fn logo(ui: &mut Ui, size: f32) {
    const TEAL: Color32 = Color32::from_rgb(0, 102, 91);
    const MINT: Color32 = Color32::from_rgb(218, 242, 234);
    let (r, _) = ui.allocate_exact_size(egui::vec2(size, size), egui::Sense::hover());
    let p = |x, y| r.min + egui::vec2(x, y) * size;
    ui.painter().rect_filled(r, size * 0.25, TEAL);
    ui.painter().add(egui::Shape::convex_polygon(
        vec![
            p(0.20, 0.47),
            p(0.46, 0.21),
            p(0.78, 0.21),
            p(0.78, 0.53),
            p(0.52, 0.79),
        ],
        MINT,
        Stroke::NONE,
    ));
    ui.painter()
        .circle_filled(p(0.63, 0.36), size * 0.061, TEAL);
}

pub struct App {
    ctx: egui::Context,
    files: Arc<Vec<Item>>,
    results: Vec<Result<String, String>>,
    selected: usize,
    preview: Option<Result<Preview, String>>,
    message: String,
    job: Option<Job>,
    checked: Instant,
    progress: usize,
    confirm: bool,
    closing: bool,
}

impl App {
    pub fn new(ctx: &egui::Context, paths: Vec<PathBuf>) -> Self {
        ctx.set_theme(egui::Theme::Dark);
        ctx.style_mut(|style| {
            style.animation_time = 0.0;
            style.spacing.item_spacing = egui::vec2(9.0, 9.0);
            style.spacing.button_padding = egui::vec2(13.0, 6.0);
        });
        let mut app = Self {
            ctx: ctx.clone(),
            files: Arc::default(),
            results: Vec::new(),
            selected: 0,
            preview: None,
            message: "Ready".into(),
            job: None,
            checked: Instant::now(),
            progress: 0,
            confirm: false,
            closing: false,
        };
        if !paths.is_empty() {
            app.start(Command::Forwarded(paths));
        }
        app
    }

    fn start(&mut self, command: Command) {
        if self.job.is_none() {
            self.progress = 0;
            self.checked = Instant::now();
            self.job = Some(Job::start(command, self.ctx.clone()));
        }
    }

    fn inspect(&mut self) {
        if let Some(item) = self.files.get(self.selected) {
            self.preview = None;
            self.start(Command::Inspect(item.clone()));
        }
    }

    fn finish(&mut self, reply: Reply) {
        match reply {
            Reply::Message(text) => self.message = text,
            Reply::Preview(info) => self.preview = Some(info),
            Reply::Opened(files, skipped) => {
                self.message = format!("{} files ready  ·  {skipped} skipped", files.len());
                self.files = Arc::new(files);
                self.results = Vec::new();
                self.selected = 0;
                self.preview = None;
                if !self.closing {
                    self.inspect();
                }
            }
            Reply::Finished(results, replaced) => {
                let count = results.iter().filter(|r| r.is_ok()).count();
                self.message = format!(
                    "{count} done  ·  {} failed  ·  {} pending",
                    results.len() - count,
                    self.files.len() - results.len()
                );
                self.results = results;
                if !replaced.is_empty() {
                    let files = Arc::make_mut(&mut self.files);
                    let mut changed = false;
                    for (index, stamp) in replaced {
                        files[index].refresh(stamp);
                        changed |= index == self.selected;
                    }
                    if changed && !self.closing {
                        self.inspect();
                    }
                }
            }
        }
    }

    fn poll(&mut self) {
        let Some(job) = &self.job else { return };
        if let Some(reply) = job.take_reply() {
            self.job = None;
            self.finish(reply);
        } else if self.checked.elapsed() >= INTERVAL {
            self.progress = job.completed();
            self.checked = Instant::now();
        }
    }

    fn header(&mut self, ctx: &egui::Context) {
        egui::TopBottomPanel::top("header")
            .frame(panel(ctx))
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    logo(ui, 36.0);
                    ui.label(RichText::new("plain-clean").strong().size(23.0));
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.add_enabled_ui(self.job.is_none(), |ui| {
                            if ui.add(button("Open folder")).clicked() {
                                self.start(Command::Open { folder: true });
                            }
                            if ui.add(button("Open files")).clicked() {
                                self.start(Command::Open { folder: false });
                            }
                            if !self.files.is_empty() && ui.button("Clear").clicked() {
                                self.finish(Reply::Opened(Vec::new(), 0));
                                self.message = "Ready".into();
                            }
                        });
                    });
                });
            });
    }

    fn footer(&mut self, ctx: &egui::Context) {
        egui::TopBottomPanel::bottom("actions")
            .frame(panel(ctx))
            .show(ctx, |ui| {
                if let Some(job) = &self.job {
                    ui.horizontal(|ui| {
                        if job.cancellable() && ui.add(button("Cancel")).clicked() {
                            job.cancel();
                        }
                        ui.label(job.status(self.progress, self.files.len()));
                    });
                    if job.writing() {
                        let fraction = self.progress as f32 / self.files.len().max(1) as f32;
                        ui.add(egui::ProgressBar::new(fraction).animate(false));
                    }
                } else {
                    ui.horizontal(|ui| {
                        ui.add_enabled_ui(!self.files.is_empty(), |ui| {
                            let save =
                                button("Save clean copies").fill(ui.visuals().selection.bg_fill);
                            if ui.add(save).clicked() {
                                self.start(Command::Save(self.files.clone()));
                            }
                            if ui.add(button("Replace originals…")).clicked() {
                                self.confirm = true;
                            }
                        });
                        ui.add(egui::Label::new(RichText::new(&self.message).color(MUTED)).wrap());
                    });
                }
            });
    }

    fn details(&self, ctx: &egui::Context) {
        egui::SidePanel::right("metadata")
            .resizable(true)
            .default_width(330.0)
            .width_range(270.0..=430.0)
            .frame(panel(ctx))
            .show(ctx, |ui| {
                ui.heading("Current metadata");
                ui.add_space(6.0);
                let Some(item) = self.files.get(self.selected) else {
                    ui.label(
                        RichText::new("Select a file to see its embedded tags here.").color(MUTED),
                    );
                    return;
                };
                egui::ScrollArea::vertical()
                    .id_salt("tags")
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        ui.strong(item.label());
                        ui.label(RichText::new(format!("{} bytes", item.size())).color(MUTED));
                        if let Some(result) = self.results.get(self.selected) {
                            match result {
                                Ok(note) => {
                                    ui.colored_label(SUCCESS, note);
                                }
                                Err(note) => {
                                    ui.colored_label(ERROR, note);
                                }
                            }
                        }
                        ui.separator();
                        match &self.preview {
                            None => {
                                ui.label("Reading tags…");
                            }
                            Some(Err(e)) => {
                                ui.colored_label(ERROR, e);
                            }
                            Some(Ok(report)) => {
                                let unit = if report.blocks == 1 {
                                    "block"
                                } else {
                                    "blocks"
                                };
                                ui.label(caption(&format!(
                                    "{}   /   {} removable {unit}",
                                    report.format, report.blocks
                                )));
                                if report.blocks == 0 {
                                    ui.colored_label(SUCCESS, "No targeted metadata found.");
                                }
                                if let Some(note) = retained(&report.format) {
                                    ui.add_space(6.0);
                                    ui.label(caption("What stays"));
                                    ui.label(note);
                                }
                                for (field, value) in &report.rows {
                                    ui.add_space(3.0);
                                    ui.label(caption(field));
                                    ui.add(egui::Label::new(value).wrap().selectable(true));
                                }
                                if report.truncated {
                                    ui.label(
                                        "Preview limited. All targeted blocks will be removed.",
                                    );
                                }
                            }
                        }
                    });
            });
    }

    fn queue(&mut self, ctx: &egui::Context) {
        egui::CentralPanel::default().frame(panel(ctx)).show(ctx, |ui| {
            if self.files.is_empty() {
                ui.add_space((ui.available_height() * 0.31).max(12.0));
                ui.vertical_centered(|ui| {
                    logo(ui, 53.0);
                    ui.add_space(4.0);
                    ui.label(RichText::new("Remove embedded metadata").size(21.0).strong());
                    ui.label("Open files or scan a folder and its subfolders.");
                    ui.label(RichText::new("Images    ·    Audio    ·    Documents    ·    Archives").color(ui.visuals().hyperlink_color).strong());
                });
                return;
            }
            ui.horizontal(|ui| {
                ui.heading(format!("Files ({})", self.files.len()));
                if ui.add_enabled(self.job.is_none(), egui::Button::new("Remove selected"))
                    .on_hover_text("Remove from the list only").clicked()
                {
                    Arc::make_mut(&mut self.files).remove(self.selected);
                    if self.selected < self.results.len() { self.results.remove(self.selected).ok(); }
                    self.selected = self.selected.min(self.files.len().saturating_sub(1));
                    self.message = format!("{} files in the list", self.files.len());
                    self.inspect();
                }
            });
            ui.small("Actions apply to all listed files. Tags can affect rotation or color. Document comments and revisions remain.");
            ui.separator();
            ui.add_enabled_ui(self.job.is_none(), |ui| {
                egui::ScrollArea::vertical().id_salt("files").auto_shrink([false, false])
                    .show_rows(ui, 31.0, self.files.len(), |ui, range| {
                    for index in range {
                        let current = index == self.selected;
                        let name = self.files[index].label();
                        let text = match self.results.get(index) {
                            Some(Ok(_)) => RichText::new(format!("Done   /   {name}")).color(SUCCESS),
                            Some(Err(_)) => RichText::new(format!("Failed   /   {name}")).color(ERROR),
                            None => RichText::new(&name),
                        };
                        let row = egui::Button::new(text).selected(current).truncate();
                        if ui.add_sized([ui.available_width(), 31.0], row).on_hover_text(&name).clicked()
                            && (!current || !matches!(self.preview, Some(Ok(_)))) {
                            self.selected = index;
                            self.inspect();
                        }
                    }
                });
            });
        });
    }

    fn confirm_edit(&mut self, ctx: &egui::Context) {
        let response = egui::Modal::new(egui::Id::new("confirm")).show(ctx, |ui| {
            ui.set_max_width(385.0);
            ui.heading(format!("Replace {} original files?", self.files.len()));
            ui.label("This cannot be undone. Tags, color profiles and rotation information may be lost. Replacements use private file permissions. Keep a backup.");
            ui.horizontal(|ui| {
                if ui.add(button("Cancel")).clicked() { self.confirm = false; }
                let replace = egui::Button::new(RichText::new("Replace originals").color(ERROR));
                if ui.add(replace).clicked() {
                    self.confirm = false;
                    self.start(Command::Replace(self.files.clone()));
                }
            });
        });
        if response.should_close() {
            self.confirm = false;
        }
    }
}

impl eframe::App for App {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.poll();
        if ctx.input(|i| i.viewport().close_requested()) {
            if let Some(job) = &self.job {
                if job.wait_on_close() {
                    job.cancel();
                    self.closing = true;
                    ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
                }
            }
        }
        if self.closing && self.job.is_none() {
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }
        self.header(ctx);
        self.footer(ctx);
        self.details(ctx);
        self.queue(ctx);
        if self.confirm {
            self.confirm_edit(ctx);
        }
        // Include jobs created by a button in this frame, even with no further input.
        if self.job.is_some() {
            ctx.request_repaint_after(INTERVAL.saturating_sub(self.checked.elapsed()));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn startup_overrides_a_light_theme() {
        let ctx = egui::Context::default();
        ctx.set_theme(egui::Theme::Light);
        let app = App::new(&ctx, Vec::new());
        assert!(app.job.is_none());
        assert_eq!(ctx.theme(), egui::Theme::Dark);
        assert!(ctx.style().visuals.dark_mode);
    }

    #[test]
    fn forwarded_files_are_discovered_without_waiting_for_a_progress_tick() {
        let dir = std::env::temp_dir().join(format!("plain-clean-open-{}", std::process::id()));
        std::fs::create_dir(&dir).unwrap();
        let first = dir.join("a photo #1.pgm");
        let second = dir.join("b photo.pgm");
        let source = b"P5\n#camera\n1 1\n255\nX";
        std::fs::write(&first, source).unwrap();
        std::fs::write(&second, source).unwrap();
        let ctx = egui::Context::default();
        let mut app = App::new(&ctx, vec![first.clone(), second.clone()]);
        let job = app.job.take().unwrap();
        assert!(!job.writing());
        let deadline = Instant::now() + Duration::from_secs(5);
        let reply = loop {
            if let Some(reply) = job.take_reply() {
                break reply;
            }
            assert!(Instant::now() < deadline);
            std::thread::sleep(Duration::from_millis(1));
        };
        let Reply::Opened(files, 0) = reply else {
            panic!("Expected both forwarded files");
        };
        assert_eq!(files.len(), 2);
        assert_eq!(files[0].label(), "a photo #1.pgm");
        assert_eq!(std::fs::read(&first).unwrap(), source);
        assert_eq!(std::fs::read(&second).unwrap(), source);
        std::fs::remove_dir_all(dir).unwrap();
    }
}
