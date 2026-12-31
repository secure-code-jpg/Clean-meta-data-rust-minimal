// SPDX-License-Identifier: GPL-3.0-only
use crate::commands::{Command, Job, Reply};
use eframe::egui::{self, Color32, Frame, RichText, Stroke, Ui};
use plain_clean::{files::Item, formats::Report};
use std::sync::Arc;
use std::time::{Duration, Instant};

const PAPER: Color32 = Color32::from_rgb(247, 249, 248);
const INK: Color32 = Color32::from_rgb(24, 44, 45);
const MUTED: Color32 = Color32::from_rgb(78, 99, 101);
const TEAL: Color32 = Color32::from_rgb(0, 102, 91);
const MINT: Color32 = Color32::from_rgb(218, 242, 234);
const LINE: Color32 = Color32::from_rgb(218, 228, 225);
const RED: Color32 = Color32::from_rgb(160, 44, 40);
const INTERVAL: Duration = Duration::from_secs(1);

fn caption(text: &str) -> RichText {
    RichText::new(text).size(12.0).strong().color(MUTED)
}

fn button(text: &str, fill: Color32) -> egui::Button<'_> {
    let foreground = if fill == TEAL || fill == RED {
        Color32::WHITE
    } else {
        INK
    };
    egui::Button::new(RichText::new(text).color(foreground).strong())
        .min_size(egui::vec2(80.0, 34.0))
        .corner_radius(7)
        .stroke(Stroke::new(
            1.0_f32,
            if fill == Color32::WHITE { LINE } else { fill },
        ))
        .fill(fill)
}

fn panel(fill: Color32) -> Frame {
    Frame::new()
        .fill(fill)
        .inner_margin(18)
        .stroke(Stroke::new(1.0_f32, LINE))
}

// A label with a cut corner and a punched hole. No font or texture asset needed.
fn logo(ui: &mut Ui, size: f32) {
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
    files: Arc<Vec<Item>>,
    results: Vec<Result<String, String>>,
    selected: usize,
    preview: Option<Result<Report, String>>,
    message: String,
    job: Option<Job>,
    checked: Instant,
    progress: usize,
    confirm: bool,
    closing: bool,
}

impl App {
    pub fn new(ctx: &egui::Context) -> Self {
        ctx.set_visuals(egui::Visuals::light());
        ctx.style_mut(|style| {
            style.visuals.override_text_color = Some(INK);
            style.visuals.selection.bg_fill = MINT;
            style.visuals.selection.stroke.color = TEAL;
            style.animation_time = 0.0;
            style.spacing.item_spacing = egui::vec2(9.0, 9.0);
            style.spacing.button_padding = egui::vec2(13.0, 6.0);
        });
        Self {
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
        }
    }

    fn start(&mut self, command: Command) {
        if self.job.is_none() {
            self.progress = 0;
            self.checked = Instant::now();
            self.job = Some(Job::start(command));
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
                self.results.clear();
                self.selected = 0;
                self.preview = None;
                self.inspect();
            }
            Reply::Finished(results, replaced) => {
                let count = results.iter().filter(|r| r.is_ok()).count();
                self.message = format!(
                    "{count} done  ·  {} failed  ·  {} pending",
                    results.len() - count,
                    self.files.len() - results.len()
                );
                self.results = results;
                if let Some(updated) = replaced {
                    self.files = Arc::new(updated);
                    self.inspect();
                }
            }
        }
    }

    fn poll(&mut self) {
        let Some(job) = &self.job else { return };
        if self.checked.elapsed() >= INTERVAL {
            self.progress = job.completed();
            self.checked = Instant::now();
            if job.finished() {
                let job = self.job.take().unwrap();
                self.finish(job.join());
            }
        }
    }

    fn header(&mut self, ctx: &egui::Context) {
        egui::TopBottomPanel::top("header")
            .frame(panel(Color32::WHITE))
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    logo(ui, 36.0);
                    ui.label(RichText::new("plain-clean").strong().size(23.0));
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.add_enabled_ui(self.job.is_none(), |ui| {
                            if ui.add(button("Open folder", Color32::WHITE)).clicked() {
                                self.start(Command::Open { folder: true });
                            }
                            if ui.add(button("Open files", MINT)).clicked() {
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
            .frame(panel(Color32::WHITE))
            .show(ctx, |ui| {
                if let Some(job) = &self.job {
                    ui.horizontal(|ui| {
                        if job.cancellable() && ui.add(button("Cancel", Color32::WHITE)).clicked() {
                            job.cancel();
                        }
                        ui.label(job.status(self.progress, self.files.len()));
                    });
                    if job.writing() {
                        let fraction = self.progress as f32 / self.files.len().max(1) as f32;
                        ui.add(egui::ProgressBar::new(fraction).fill(TEAL).animate(false));
                    }
                } else {
                    ui.horizontal(|ui| {
                        ui.add_enabled_ui(!self.files.is_empty(), |ui| {
                            if ui.add(button("Save clean copies", TEAL)).clicked() {
                                self.start(Command::Save(self.files.clone()));
                            }
                            if ui
                                .add(button("Replace originals…", Color32::WHITE))
                                .clicked()
                            {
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
            .frame(panel(Color32::WHITE))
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
                                    ui.colored_label(TEAL, note);
                                }
                                Err(note) => {
                                    ui.colored_label(RED, note);
                                }
                            }
                        }
                        ui.separator();
                        match &self.preview {
                            None => {
                                ui.label("Reading tags…");
                            }
                            Some(Err(e)) => {
                                ui.colored_label(RED, e);
                            }
                            Some(Ok(report)) => {
                                ui.label(caption(&format!(
                                    "{}   /   {} removable blocks",
                                    report.format, report.blocks
                                )));
                                if report.blocks == 0 {
                                    ui.colored_label(TEAL, "No targeted metadata found.");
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
        egui::CentralPanel::default().frame(panel(PAPER)).show(ctx, |ui| {
            if self.files.is_empty() {
                ui.add_space((ui.available_height() * 0.31).max(12.0));
                ui.vertical_centered(|ui| {
                    logo(ui, 53.0);
                    ui.add_space(4.0);
                    ui.label(RichText::new("Remove embedded metadata").size(21.0).strong());
                    ui.label("Open files or scan a folder and its subfolders.");
                    ui.label(RichText::new("JPEG    PNG    WebP    GIF    FLAC").color(TEAL).strong());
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
            ui.small("Actions apply to all listed files. Removing tags can change rotation or color.");
            ui.separator();
            ui.add_enabled_ui(self.job.is_none(), |ui| {
                egui::ScrollArea::vertical().id_salt("files").auto_shrink([false, false])
                    .show_rows(ui, 31.0, self.files.len(), |ui, range| {
                    for index in range {
                        let current = index == self.selected;
                        let name = self.files[index].label();
                        let color = match self.results.get(index) {
                            Some(Ok(_)) => TEAL,
                            Some(Err(_)) => RED,
                            None => INK,
                        };
                        let prefix = match self.results.get(index) {
                            Some(Ok(_)) => "Done   /   ",
                            Some(Err(_)) => "Failed   /   ",
                            None => "",
                        };
                        let row = egui::Button::new(RichText::new(format!("{prefix}{name}")).color(color))
                            .fill(if current { MINT } else { Color32::WHITE })
                            .stroke(Stroke::new(1.0_f32, if current { TEAL } else { LINE }))
                            .truncate();
                        if ui.add_sized([ui.available_width(), 31.0], row).on_hover_text(&name).clicked() {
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
                if ui.add(button("Cancel", Color32::WHITE)).clicked() { self.confirm = false; }
                if ui.add(button("Replace originals", RED)).clicked() {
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
                if job.writing() {
                    job.cancel();
                    self.closing = true;
                    ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
                }
            }
        }
        if self.closing && !self.job.as_ref().is_some_and(Job::writing) {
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
