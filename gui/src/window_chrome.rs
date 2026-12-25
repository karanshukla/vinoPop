//! Shared eframe / VinoUI window chrome, desktop theme syncing, and native options.

use vino_ui::eframe::{self, egui, egui_glow};
use vino_ui::{theme, window};

use crate::state::SYSTEM_COLORS;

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

    /// Apply [`crate::state::SettingsStore::theme_pref`].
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
    theme::use_system_colours(ctx, pref == SYSTEM_COLORS);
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
    body: impl FnOnce(&mut vino_ui::ComboUi<'_>),
) -> egui::Response {
    vino_ui::widgets::combo(ui, id_salt, selected, width)
        .show_ui(ui, body)
        .response
}

/// Draggable titlebar handle for fixed-size (non-resizable) windows:
/// primary drag moves the window without attempting to maximize on double-click.
pub fn fixed_drag(ui: &egui::Ui, rect: egui::Rect, id: &str) {
    let resp = ui.interact(
        rect,
        egui::Id::unique(("vinopop-fixed-drag", id)),
        egui::Sense::drag(),
    );
    if resp.drag_started_by(egui::PointerButton::Primary) {
        ui.ctx().send_viewport_cmd(egui::ViewportCommand::StartDrag);
    }
}

/// Minimise and Close buttons only (matching VinoUI's `window::controls` look),
/// for fixed-size windows where Maximise would be a no-op.
pub fn fixed_controls(ui: &mut egui::Ui) {
    const BUTTON: f32 = window::BUTTON;
    const GAP: f32 = 6.0;
    const GLYPH_STROKE: f32 = 1.6;
    const CLOSE_PRESSED_DARKEN: f32 = 0.18;

    let p = theme::palette(ui.ctx());
    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
        ui.spacing_mut().item_spacing.x = GAP;
        for (is_close, label) in [(true, "Close"), (false, "Minimise")] {
            let (rect, resp) =
                ui.allocate_exact_size(egui::vec2(BUTTON, BUTTON), egui::Sense::click());
            resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, label));
            let resp = resp.on_hover_text(label);
            if ui.is_rect_visible(rect) {
                let pressed = resp.is_pointer_button_down_on();
                let hovered = resp.hovered();
                let (fill, color) = if is_close && pressed {
                    (
                        p.danger
                            .lerp_to_gamma(egui::Color32::BLACK, CLOSE_PRESSED_DARKEN),
                        p.danger_text,
                    )
                } else if is_close && hovered {
                    (p.danger, p.danger_text)
                } else if pressed {
                    (p.pressed, p.text)
                } else if hovered {
                    (p.field, p.text)
                } else {
                    (egui::Color32::TRANSPARENT, p.muted)
                };
                let painter = ui.painter();
                painter.rect_filled(rect, BUTTON / 2.0, fill);
                let stroke = egui::Stroke::new(GLYPH_STROKE, color);
                let c = rect.center();
                let half = (vino_ui::icons::SIZE * (5.0 / 24.0)).round();
                if is_close {
                    painter.line_segment(
                        [
                            egui::pos2(c.x - half, c.y - half),
                            egui::pos2(c.x + half, c.y + half),
                        ],
                        stroke,
                    );
                    painter.line_segment(
                        [
                            egui::pos2(c.x + half, c.y - half),
                            egui::pos2(c.x - half, c.y + half),
                        ],
                        stroke,
                    );
                } else {
                    painter.line_segment(
                        [egui::pos2(c.x - half, c.y), egui::pos2(c.x + half, c.y)],
                        stroke,
                    );
                }
                if resp.has_focus() {
                    painter.circle_stroke(
                        rect.center(),
                        BUTTON / 2.0 + 2.0,
                        egui::Stroke::new(2.0, p.accent),
                    );
                }
            }
            if resp.clicked() {
                ui.ctx().send_viewport_cmd(if is_close {
                    egui::ViewportCommand::Close
                } else {
                    egui::ViewportCommand::Minimized(true)
                });
            }
        }
    });
}

/// Subtle 1px outline around an undecorated fixed-size window so it separates cleanly
/// from windows of the same color behind it.
pub fn window_outline(ui: &egui::Ui) {
    let p = theme::palette(ui.ctx());
    let rect = ui.ctx().content_rect();
    ui.ctx()
        .layer_painter(egui::LayerId::new(
            egui::Order::Foreground,
            egui::Id::unique("vinopop-window-outline"),
        ))
        .rect_stroke(
            rect,
            0.0,
            egui::Stroke::new(1.0, p.rule),
            egui::StrokeKind::Inside,
        );
}
