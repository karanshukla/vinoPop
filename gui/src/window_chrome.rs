//! Shared eframe / VinoUI window chrome, desktop theme syncing, and native options.

use vino_ui::eframe::{self, egui, egui_glow};
use vino_ui::{theme, window};

/// Shared focus/theme/text-scale state held by standard desktop windows.
pub struct ChromeState {
    pub app_title_bar: bool,
    pub kde_header: Option<theme::KdeHeader>,
    focused: bool,
    text_scale: Option<f32>,
    theme_override: String,
}

impl ChromeState {
    pub fn new(theme_override: &str) -> Self {
        Self {
            app_title_bar: window::app_title_bar(),
            kde_header: theme::kde_header(),
            focused: false,
            text_scale: None,
            theme_override: theme_override.to_owned(),
        }
    }

    /// Apply configured theme (`"dark"`, `"light"`, or `"system"`).
    pub fn apply_theme(&mut self, ctx: &egui::Context, pref: &str) {
        self.theme_override = pref.to_owned();
        apply_theme_pref(ctx, pref);
    }

    /// Sync desktop theme, KDE header colors, and text scale when regaining focus.
    pub fn sync_on_focus(&mut self, ctx: &egui::Context) {
        let now_focused = ctx.input(|i| i.focused);
        if now_focused && !self.focused {
            if self.theme_override != "dark" && self.theme_override != "light" {
                theme::follow_desktop(ctx);
            }
            self.kde_header = theme::kde_header();
            let scale = theme::desktop_text_scale();
            if scale != self.text_scale {
                self.text_scale = scale;
                ctx.set_zoom_factor(scale.unwrap_or(1.0));
            }
        }
        self.focused = now_focused;
    }

    pub fn header_colors(&self, ctx: &egui::Context) -> theme::Header {
        theme::header(ctx, self.kde_header.as_ref(), self.focused)
    }
}

pub fn apply_theme_pref(ctx: &egui::Context, pref: &str) {
    match pref {
        "dark" => {
            ctx.set_theme(egui::Theme::Dark);
            theme::apply(ctx);
        }
        "light" => {
            ctx.set_theme(egui::Theme::Light);
            theme::apply(ctx);
        }
        _ => theme::follow_desktop(ctx),
    }
}

/// Standard VinoUI `NativeOptions` for a desktop window (Settings, Plugins, Clipboard, etc.).
pub fn standard_options(
    app_id: &str,
    size: [f32; 2],
    min_size: [f32; 2],
    app_title_bar: bool,
) -> eframe::NativeOptions {
    let builder = egui::ViewportBuilder::default()
        .with_app_id(app_id)
        .with_inner_size(size)
        .with_min_inner_size(min_size);
    let viewport = window::viewport(builder, app_title_bar);
    eframe::NativeOptions {
        viewport,
        glow_options: egui_glow::GlowConfiguration {
            vsync: false,
            ..Default::default()
        },
        ..Default::default()
    }
}

/// VinoUI `NativeOptions` for a regular desktop window (draggable, minimizable, closeable,
/// taskbar-visible) with a fixed size (non-resizable).
pub fn fixed_window_options(
    app_id: &str,
    size: [f32; 2],
    pos: Option<[f32; 2]>,
    app_title_bar: bool,
) -> eframe::NativeOptions {
    let mut builder = egui::ViewportBuilder::default()
        .with_app_id(app_id)
        .with_inner_size(size)
        .with_resizable(false);
    if let Some(p) = pos {
        builder = builder.with_position(p);
    }
    let viewport = window::viewport(builder, app_title_bar);
    eframe::NativeOptions {
        viewport,
        glow_options: egui_glow::GlowConfiguration {
            vsync: false,
            ..Default::default()
        },
        ..Default::default()
    }
}

/// NativeOptions for an undecorated floating overlay (Popup bar).
pub fn floating_options(
    app_id: &str,
    size: [f32; 2],
    pos: Option<[f32; 2]>,
    active: bool,
) -> eframe::NativeOptions {
    let mut viewport = egui::ViewportBuilder::default()
        .with_app_id(app_id)
        .with_inner_size(size)
        .with_decorations(false)
        .with_transparent(true)
        .with_resizable(false)
        .with_always_on_top()
        .with_taskbar(false)
        .with_active(active);
    if let Some(p) = pos {
        viewport = viewport.with_position(p);
    }
    eframe::NativeOptions {
        viewport,
        glow_options: egui_glow::GlowConfiguration {
            vsync: false,
            ..Default::default()
        },
        ..Default::default()
    }
}

/// NativeOptions for a fullscreen overlay (Large Type).
pub fn fullscreen_options(app_id: &str) -> eframe::NativeOptions {
    let viewport = egui::ViewportBuilder::default()
        .with_app_id(app_id)
        .with_decorations(false)
        .with_transparent(true)
        .with_always_on_top()
        .with_active(true)
        .with_fullscreen(true);
    eframe::NativeOptions {
        viewport,
        glow_options: egui_glow::GlowConfiguration {
            vsync: false,
            ..Default::default()
        },
        ..Default::default()
    }
}

/// NativeOptions for the opaque, active fullscreen Screen OCR selector.
pub fn ocr_overlay_options(app_id: &str) -> eframe::NativeOptions {
    let viewport = egui::ViewportBuilder::default()
        .with_app_id(app_id)
        .with_decorations(false)
        .with_transparent(false)
        .with_always_on_top()
        .with_active(true)
        .with_fullscreen(true);
    eframe::NativeOptions {
        viewport,
        glow_options: egui_glow::GlowConfiguration {
            vsync: false,
            ..Default::default()
        },
        ..Default::default()
    }
}

/// Install VinoUI theme + configured preference in `eframe::run_native` creation callback.
pub fn install_theme(ctx: &egui::Context, pref: &str) {
    theme::install(ctx);
    apply_theme_pref(ctx, pref);
}

/// Helper to draw a VinoUI combo box returning whether the selected index changed.
pub fn combo_list(
    ui: &mut egui::Ui,
    id_salt: &str,
    idx: &mut usize,
    labels: &[&str],
    width: f32,
) -> egui::Response {
    let selected = labels.get(*idx).copied().unwrap_or("").to_owned();
    let mut changed = false;
    let mut resp = widgets_combo(ui, id_salt, selected, width, |ui| {
        for (i, label) in labels.iter().enumerate() {
            if ui.selectable_label(*idx == i, *label).clicked() && *idx != i {
                *idx = i;
                changed = true;
            }
        }
    });
    if changed {
        resp.mark_changed();
    }
    resp
}

fn widgets_combo(
    ui: &mut egui::Ui,
    id_salt: &str,
    selected: String,
    width: f32,
    body: impl FnOnce(&mut egui::Ui),
) -> egui::Response {
    vino_ui::widgets::combo(ui, id_salt, selected, width)
        .show_ui(ui, body)
        .response
}
