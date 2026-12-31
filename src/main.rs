// SPDX-License-Identifier: GPL-3.0-only
#![forbid(unsafe_code)]

mod app;
mod commands;

use eframe::egui;

fn main() -> eframe::Result {
    if !std::path::Path::new("/.flatpak-info").is_file()
        || (std::env::var_os("WAYLAND_DISPLAY").is_none()
            && std::env::var_os("WAYLAND_SOCKET").is_none())
    {
        eprintln!("plain-clean requires a Wayland session inside Flatpak.");
        std::process::exit(1);
    }
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_app_id("io.github.secure_code_jpg.plain-clean")
            .with_inner_size([930.0, 600.0])
            .with_min_inner_size([740.0, 450.0]),
        renderer: eframe::Renderer::Glow,
        persist_window: false,
        ..Default::default()
    };
    // Flatpak maps the desktop file's %F arguments into the sandbox.
    let paths = std::env::args_os().skip(1).map(Into::into).collect();
    eframe::run_native(
        "plain-clean",
        options,
        Box::new(move |cc| Ok(Box::new(app::App::new(&cc.egui_ctx, paths)))),
    )
}
