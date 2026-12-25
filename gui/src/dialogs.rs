//! Focused VinoUI dialogs and overlays:
//! - `confirm-run`: Review/edit a shell command before opening a terminal
//! - `pin-snippet`: Pin selected text as a reusable snippet
//! - `large-type`: Fullscreen giant text display
//! - `ocr-select`: Fullscreen dimmed screenshot region selector

use std::io::{self, Read, Write};
use std::path::PathBuf;
use std::process::ExitCode;

use serde::{Deserialize, Serialize};
use vino_ui::eframe::{self, egui};
use vino_ui::icons::Icon;
use vino_ui::widgets::{self, Button, Row};
use vino_ui::{theme, window};

use crate::outputs::{self, Pointer};
use crate::state::{APP_ID, SettingsStore};
use crate::window_chrome::{
    ChromeState, combo_list, fullscreen_options, install_theme, ocr_overlay_options,
    standard_options,
};

// ── Confirm Run in Terminal ───────────────────────────────────────────────────

#[derive(Debug, Clone, Deserialize)]
struct ConfirmRunInput {
    command: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(tag = "action", rename_all = "snake_case")]
pub enum ConfirmRunOutput {
    Run { command: String },
    Cancel,
}

pub struct ConfirmRunApp {
    pub command: String,
    pub editing: bool,
    pub result: Option<ConfirmRunOutput>,
    chrome: ChromeState,
}

impl ConfirmRunApp {
    pub fn new(command: String, theme_pref: &str) -> Self {
        Self {
            command,
            editing: false,
            result: None,
            chrome: ChromeState::new(theme_pref),
        }
    }

    fn finish(&mut self, ctx: &egui::Context, out: ConfirmRunOutput) {
        if let Ok(line) = serde_json::to_string(&out) {
            let mut stdout = io::stdout().lock();
            let _ = writeln!(stdout, "{line}");
            let _ = stdout.flush();
        }
        self.result = Some(out);
        ctx.send_viewport_cmd(egui::ViewportCommand::Close);
    }

    pub fn show(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        self.chrome.sync_on_focus(&ctx);
        let p = theme::palette(&ctx);

        let (esc, ctrl_enter, plain_enter) = ctx.input(|i| {
            let enter = i.key_pressed(egui::Key::Enter);
            (
                i.key_pressed(egui::Key::Escape),
                enter && i.modifiers.ctrl,
                enter && !i.modifiers.ctrl && !i.modifiers.shift,
            )
        });

        if esc {
            self.finish(&ctx, ConfirmRunOutput::Cancel);
            return;
        }
        let single_line = !self.command.contains('\n');
        let no_focus = ctx.memory(|m| m.focused().is_none());
        if ctrl_enter || (plain_enter && !self.editing && single_line && no_focus) {
            let cmd = self.command.clone();
            self.finish(&ctx, ConfirmRunOutput::Run { command: cmd });
            return;
        }

        if self.chrome.app_title_bar {
            window::bar(
                ui,
                20.0,
                |ui| {
                    widgets::window_title(ui, "Run in terminal", p.text);
                },
                |_ui| {},
            );
        }

        let mut run_now = false;
        let mut cancel_now = false;

        egui::CentralPanel::default()
            .frame(
                egui::Frame::NONE
                    .fill(p.bg)
                    .inner_margin(egui::Margin::same(20)),
            )
            .show(ui, |ui| {
                widgets::small(
                    ui,
                    "Review this command before running it in your terminal:",
                );
                ui.add_space(8.0);
                // Scrolls, so a long command never pushes the buttons out of view.
                egui::ScrollArea::vertical()
                    .max_height((ui.available_height() - 52.0).max(60.0))
                    .show(ui, |ui| {
                        let resp = ui.add(
                            egui::TextEdit::multiline(&mut self.command)
                                .font(egui::TextStyle::Monospace)
                                .desired_width(f32::INFINITY)
                                .desired_rows(5)
                                .interactive(self.editing),
                        );
                        ui.ctx().accesskit_node_builder(resp.id, |b| {
                            b.set_label("Command to run");
                        });
                    });
                ui.add_space(12.0);
                ui.horizontal(|ui| {
                    if ui.add(Button::secondary("Cancel").small()).clicked() {
                        cancel_now = true;
                    }
                    let edit_label = if self.editing { "Lock" } else { "Edit" };
                    if ui
                        .add(Button::secondary(edit_label).icon(Icon::Edit).small())
                        .clicked()
                    {
                        self.editing = !self.editing;
                    }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui
                            .add(Button::primary("Run").icon(Icon::Terminal).small())
                            .clicked()
                        {
                            run_now = true;
                        }
                    });
                });
            });

        if self.chrome.app_title_bar {
            window::edges(ui);
        }
        if run_now {
            let cmd = self.command.clone();
            self.finish(&ctx, ConfirmRunOutput::Run { command: cmd });
        } else if cancel_now {
            self.finish(&ctx, ConfirmRunOutput::Cancel);
        }
    }
}

impl eframe::App for ConfirmRunApp {
    fn raw_input_hook(&mut self, _ctx: &egui::Context, raw_input: &mut egui::RawInput) {
        vino_ui::input::faster_touchpad(raw_input);
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        self.show(ui);
    }
}

pub fn run_confirm_run() -> ExitCode {
    let store = SettingsStore::load();
    let theme_pref = store.get_str("theme", "dark");
    let mut buf = String::new();
    let _ = io::stdin().read_to_string(&mut buf);
    let cmd = serde_json::from_str::<ConfirmRunInput>(&buf)
        .map(|i| i.command)
        .unwrap_or_else(|_| buf.trim().to_owned());
    let app_title_bar = window::app_title_bar_unless(store.system_title_bar());
    let options = standard_options(APP_ID, [560.0, 260.0], [360.0, 220.0], app_title_bar);
    match eframe::run_native(
        "Run in terminal",
        options,
        Box::new(move |cc| {
            install_theme(&cc.egui_ctx, &theme_pref);
            let mut window = ConfirmRunApp::new(cmd, &theme_pref);
            window.chrome.app_title_bar = app_title_bar;
            Ok(Box::new(window))
        }),
    ) {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            eprintln!("[vinopop-gui] confirm-run failed: {err}");
            ExitCode::FAILURE
        }
    }
}

// ── Pin as Snippet ────────────────────────────────────────────────────────────

#[derive(Debug, Clone, Deserialize)]
struct PinSnippetInput {
    text: String,
    #[serde(default)]
    default_name: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(tag = "action", rename_all = "snake_case")]
pub enum PinSnippetOutput {
    Pin {
        name: String,
        trigger: String,
        category: String,
    },
    Cancel,
}

pub struct PinSnippetApp {
    pub preview: String,
    pub name: String,
    pub trigger: String,
    pub category: String,
    pub result: Option<PinSnippetOutput>,
    chrome: ChromeState,
}

impl PinSnippetApp {
    pub fn new(preview: String, default_name: String, theme_pref: &str) -> Self {
        Self {
            preview,
            name: default_name,
            trigger: String::new(),
            category: String::new(),
            result: None,
            chrome: ChromeState::new(theme_pref),
        }
    }

    fn finish(&mut self, ctx: &egui::Context, out: PinSnippetOutput) {
        if let Ok(line) = serde_json::to_string(&out) {
            let mut stdout = io::stdout().lock();
            let _ = writeln!(stdout, "{line}");
            let _ = stdout.flush();
        }
        self.result = Some(out);
        ctx.send_viewport_cmd(egui::ViewportCommand::Close);
    }

    pub fn show(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        self.chrome.sync_on_focus(&ctx);
        let p = theme::palette(&ctx);

        if ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
            self.finish(&ctx, PinSnippetOutput::Cancel);
            return;
        }

        if self.chrome.app_title_bar {
            window::bar(
                ui,
                20.0,
                |ui| {
                    widgets::window_title(ui, "Pin as snippet", p.text);
                },
                |_ui| {},
            );
        }

        let mut pin_now = false;
        let mut cancel_now = false;

        egui::CentralPanel::default()
            .frame(
                egui::Frame::NONE
                    .fill(p.bg)
                    .inner_margin(egui::Margin::same(20)),
            )
            .show(ui, |ui| {
                widgets::small(ui, &self.preview);
                ui.add_space(10.0);
                widgets::group(ui, |ui| {
                    Row::new("Name").show(ui, |ui, named| {
                        named(ui.add(widgets::field(&mut self.name, "Snippet name", 240.0)));
                    });
                    Row::new("Trigger (optional)").show(ui, |ui, named| {
                        named(ui.add(widgets::field(&mut self.trigger, ";trig", 160.0)));
                    });
                    Row::new("Category (optional)").show(ui, |ui, named| {
                        named(ui.add(widgets::field(&mut self.category, "General", 160.0)));
                    });
                });
                ui.add_space(12.0);
                ui.horizontal(|ui| {
                    if ui.add(Button::secondary("Cancel").small()).clicked() {
                        cancel_now = true;
                    }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui
                            .add(Button::primary("Pin").icon(Icon::Pin).small())
                            .clicked()
                        {
                            pin_now = true;
                        }
                    });
                });
            });

        if self.chrome.app_title_bar {
            window::edges(ui);
        }
        if pin_now {
            self.finish(
                &ctx,
                PinSnippetOutput::Pin {
                    name: self.name.clone(),
                    trigger: self.trigger.clone(),
                    category: self.category.clone(),
                },
            );
        } else if cancel_now {
            self.finish(&ctx, PinSnippetOutput::Cancel);
        }
    }
}

impl eframe::App for PinSnippetApp {
    fn raw_input_hook(&mut self, _ctx: &egui::Context, raw_input: &mut egui::RawInput) {
        vino_ui::input::faster_touchpad(raw_input);
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        self.show(ui);
    }
}

pub fn run_pin_snippet() -> ExitCode {
    let store = SettingsStore::load();
    let theme_pref = store.get_str("theme", "dark");
    let mut buf = String::new();
    let _ = io::stdin().read_to_string(&mut buf);
    let input = serde_json::from_str::<PinSnippetInput>(&buf).unwrap_or(PinSnippetInput {
        text: buf.trim().to_owned(),
        default_name: String::new(),
    });
    let app_title_bar = window::app_title_bar_unless(store.system_title_bar());
    let options = standard_options(APP_ID, [480.0, 320.0], [340.0, 260.0], app_title_bar);
    match eframe::run_native(
        "Pin as snippet",
        options,
        Box::new(move |cc| {
            install_theme(&cc.egui_ctx, &theme_pref);
            let mut window = PinSnippetApp::new(input.text, input.default_name, &theme_pref);
            window.chrome.app_title_bar = app_title_bar;
            Ok(Box::new(window))
        }),
    ) {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            eprintln!("[vinopop-gui] pin-snippet failed: {err}");
            ExitCode::FAILURE
        }
    }
}

// ── Large Type ────────────────────────────────────────────────────────────────

pub struct LargeTypeApp {
    pub text: String,
    pub dismissed: bool,
}

impl LargeTypeApp {
    pub fn new(text: String) -> Self {
        Self {
            text,
            dismissed: false,
        }
    }

    pub fn show(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        let close_key = ctx.input(|i| {
            i.key_pressed(egui::Key::Escape)
                || i.key_pressed(egui::Key::Space)
                || i.key_pressed(egui::Key::Enter)
                || i.pointer.any_click()
        });
        if close_key {
            self.dismissed = true;
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            return;
        }

        egui::CentralPanel::default()
            .frame(egui::Frame::NONE.fill(egui::Color32::from_rgba_unmultiplied(12, 13, 16, 232)))
            .show(ui, |ui| {
                let len = self.text.chars().count();
                let font_size = if len <= 18 {
                    84.0
                } else if len <= 45 {
                    60.0
                } else if len <= 120 {
                    40.0
                } else {
                    28.0
                };
                ui.centered_and_justified(|ui| {
                    ui.add(
                        egui::Label::new(
                            egui::RichText::new(&self.text)
                                .size(font_size)
                                .strong()
                                .color(egui::Color32::WHITE),
                        )
                        .wrap(),
                    );
                });
            });
    }
}

impl eframe::App for LargeTypeApp {
    fn clear_color(&self, _visuals: &egui::Visuals) -> [f32; 4] {
        [0.0, 0.0, 0.0, 0.0]
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        self.show(ui);
    }
}

pub fn run_large_type(text_arg: Option<String>) -> ExitCode {
    let text = text_arg.unwrap_or_else(|| {
        let mut buf = String::new();
        let _ = io::stdin().read_to_string(&mut buf);
        buf.trim().to_owned()
    });
    let options = fullscreen_options(APP_ID);
    match eframe::run_native(
        "vinoPop Large Type",
        options,
        Box::new(move |cc| {
            install_theme(&cc.egui_ctx, "dark");
            Ok(Box::new(LargeTypeApp::new(text)))
        }),
    ) {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            eprintln!("[vinopop-gui] large-type failed: {err}");
            ExitCode::FAILURE
        }
    }
}

// ── Screen OCR Region Selector ────────────────────────────────────────────────

#[derive(Debug, Clone, Serialize)]
pub struct OcrRectOutput {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}

pub struct OcrSelectApp {
    image_path: PathBuf,
    output_path: Option<PathBuf>,
    decoded: Option<image::DynamicImage>,
    texture: Option<egui::TextureHandle>,
    image_size: [usize; 2],
    drag_start: Option<egui::Pos2>,
    drag_end: Option<egui::Pos2>,
    pub output: Option<OcrRectOutput>,
}

impl OcrSelectApp {
    #[cfg(test)]
    pub fn new(image_path: PathBuf, output_path: Option<PathBuf>) -> Self {
        Self {
            image_path,
            output_path,
            decoded: None,
            texture: None,
            image_size: [1, 1],
            drag_start: None,
            drag_end: None,
            output: None,
        }
    }

    fn with_decoded(
        image_path: PathBuf,
        output_path: Option<PathBuf>,
        decoded: image::DynamicImage,
    ) -> Self {
        let size = [decoded.width() as usize, decoded.height() as usize];
        Self {
            image_path,
            output_path,
            decoded: Some(decoded),
            texture: None,
            image_size: size,
            drag_start: None,
            drag_end: None,
            output: None,
        }
    }

    fn ensure_texture(&mut self, ctx: &egui::Context) {
        if self.texture.is_some() {
            return;
        }
        if self.decoded.is_none()
            && let Ok(img) = image::open(&self.image_path)
        {
            self.image_size = [img.width() as usize, img.height() as usize];
            self.decoded = Some(img);
        }
        if let Some(ref img) = self.decoded {
            let rgba = img.to_rgba8();
            let size = [rgba.width() as usize, rgba.height() as usize];
            self.image_size = size;
            let color_image = egui::ColorImage::from_rgba_unmultiplied(size, rgba.as_raw());
            self.texture =
                Some(ctx.load_texture("ocr_screenshot", color_image, egui::TextureOptions::LINEAR));
        }
    }

    fn emit_rect(&mut self, ctx: &egui::Context, rect: egui::Rect, screen: egui::Rect) {
        let sx = (self.image_size[0] as f32) / screen.width().max(1.0);
        let sy = (self.image_size[1] as f32) / screen.height().max(1.0);
        let x = ((rect.min.x - screen.min.x).max(0.0) * sx).round() as i32;
        let y = ((rect.min.y - screen.min.y).max(0.0) * sy).round() as i32;
        let w = (rect.width().max(1.0) * sx).round() as i32;
        let h = (rect.height().max(1.0) * sy).round() as i32;
        if let Some(ref out_path) = self.output_path {
            let img_opt = self
                .decoded
                .as_ref()
                .cloned()
                .or_else(|| image::open(&self.image_path).ok());
            if let Some(img) = img_opt {
                let cx = (x.max(0) as u32).min(img.width().saturating_sub(1));
                let cy = (y.max(0) as u32).min(img.height().saturating_sub(1));
                let cw = (w.max(1) as u32).min(img.width().saturating_sub(cx));
                let ch = (h.max(1) as u32).min(img.height().saturating_sub(cy));
                let cropped = img.crop_imm(cx, cy, cw, ch);
                if let Err(err) = cropped.save(out_path) {
                    eprintln!("[vinopop-gui] ocr-select save failed: {err}");
                    ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                    return;
                }
            }
        }
        let out = OcrRectOutput { x, y, w, h };
        if let Ok(line) = serde_json::to_string(&out) {
            let mut stdout = io::stdout().lock();
            let _ = writeln!(stdout, "{line}");
            let _ = stdout.flush();
        }
        self.output = Some(out);
        ctx.send_viewport_cmd(egui::ViewportCommand::Close);
    }

    pub fn show(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        self.ensure_texture(&ctx);
        ctx.set_cursor_icon(egui::CursorIcon::Crosshair);

        if ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            return;
        }

        let screen = ctx.content_rect();
        let (k_enter, k_left, k_right, k_up, k_down, k_shift) = ctx.input(|i| {
            (
                i.key_pressed(egui::Key::Enter),
                i.key_pressed(egui::Key::ArrowLeft),
                i.key_pressed(egui::Key::ArrowRight),
                i.key_pressed(egui::Key::ArrowUp),
                i.key_pressed(egui::Key::ArrowDown),
                i.modifiers.shift,
            )
        });
        if k_left || k_right || k_up || k_down {
            let step = 24.0;
            let dx = if k_right {
                step
            } else if k_left {
                -step
            } else {
                0.0
            };
            let dy = if k_down {
                step
            } else if k_up {
                -step
            } else {
                0.0
            };
            let (a, b) = match (self.drag_start, self.drag_end) {
                (Some(a), Some(b)) => {
                    let r = egui::Rect::from_two_pos(a, b);
                    (r.min, r.max)
                }
                _ => {
                    let c = screen.center();
                    (c - egui::vec2(120.0, 60.0), c + egui::vec2(120.0, 60.0))
                }
            };
            let (new_a, new_b) = if k_shift {
                (
                    a,
                    egui::pos2(
                        (b.x + dx).clamp(a.x + 16.0, screen.max.x),
                        (b.y + dy).clamp(a.y + 16.0, screen.max.y),
                    ),
                )
            } else {
                let w = b.x - a.x;
                let h = b.y - a.y;
                let nx = (a.x + dx).clamp(screen.min.x, (screen.max.x - w).max(screen.min.x));
                let ny = (a.y + dy).clamp(screen.min.y, (screen.max.y - h).max(screen.min.y));
                (egui::pos2(nx, ny), egui::pos2(nx + w, ny + h))
            };
            self.drag_start = Some(new_a);
            self.drag_end = Some(new_b);
        }
        if k_enter {
            let chosen = match (self.drag_start, self.drag_end) {
                (Some(a), Some(b)) => egui::Rect::from_two_pos(a, b),
                _ => screen,
            };
            self.emit_rect(&ctx, chosen, screen);
            return;
        }

        egui::CentralPanel::default()
            .frame(egui::Frame::NONE.fill(egui::Color32::BLACK))
            .show(ui, |ui| {
                let (rect, resp) = ui.allocate_exact_size(ui.available_size(), egui::Sense::drag());
                resp.widget_info(|| {
                    egui::WidgetInfo::labeled(
                        egui::Role::Image,
                        true,
                        "Screen capture region selector",
                    )
                });
                let painter = ui.painter();
                if let Some(ref tex) = self.texture {
                    painter.image(
                        tex.id(),
                        rect,
                        egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
                        egui::Color32::WHITE,
                    );
                }
                // Dim overlay.
                painter.rect_filled(
                    rect,
                    0.0,
                    egui::Color32::from_rgba_unmultiplied(0, 0, 0, 115),
                );

                if resp.drag_started() {
                    self.drag_start = resp.interact_pointer_pos();
                    self.drag_end = self.drag_start;
                }
                if resp.dragged()
                    && let Some(pos) = resp.interact_pointer_pos()
                {
                    self.drag_end = Some(pos);
                }
                if resp.drag_stopped()
                    && let Some(pos) = resp.interact_pointer_pos()
                {
                    self.drag_end = Some(pos);
                }
                if let (Some(a), Some(b)) = (self.drag_start, self.drag_end) {
                    let sel = egui::Rect::from_two_pos(a, b);
                    if let Some(ref tex) = self.texture {
                        let uv_min = egui::pos2(
                            ((sel.min.x - rect.min.x) / rect.width().max(1.0)).clamp(0.0, 1.0),
                            ((sel.min.y - rect.min.y) / rect.height().max(1.0)).clamp(0.0, 1.0),
                        );
                        let uv_max = egui::pos2(
                            ((sel.max.x - rect.min.x) / rect.width().max(1.0)).clamp(0.0, 1.0),
                            ((sel.max.y - rect.min.y) / rect.height().max(1.0)).clamp(0.0, 1.0),
                        );
                        painter.image(
                            tex.id(),
                            sel,
                            egui::Rect::from_min_max(uv_min, uv_max),
                            egui::Color32::WHITE,
                        );
                    }
                    let p = theme::palette(&ctx);
                    painter.rect_stroke(
                        sel,
                        0.0,
                        egui::Stroke::new(2.0, p.accent),
                        egui::StrokeKind::Outside,
                    );
                    if resp.drag_stopped() {
                        if sel.width() >= 4.0 && sel.height() >= 4.0 {
                            self.emit_rect(&ctx, sel, rect);
                        } else {
                            self.drag_start = None;
                            self.drag_end = None;
                        }
                    }
                } else {
                    let hint = "Drag or Arrow keys to select · Shift+Arrows to resize · Enter to capture · Esc to cancel";
                    let galley = painter.layout_no_wrap(
                        hint.to_owned(),
                        egui::FontId::proportional(13.0),
                        egui::Color32::WHITE,
                    );
                    let pill_size = galley.size() + egui::vec2(24.0, 12.0);
                    let pill = egui::Rect::from_center_size(
                        egui::pos2(rect.center().x, rect.min.y + 32.0),
                        pill_size,
                    );
                    painter.rect_filled(
                        pill,
                        pill_size.y * 0.5,
                        egui::Color32::from_rgba_unmultiplied(15, 17, 23, 210),
                    );
                    painter.galley(
                        egui::pos2(
                            pill.center().x - galley.size().x * 0.5,
                            pill.center().y - galley.size().y * 0.5,
                        ),
                        galley,
                        egui::Color32::WHITE,
                    );
                }
            });
    }
}

impl eframe::App for OcrSelectApp {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        self.show(ui);
    }
}

/// Cut a whole-desktop screenshot down to the pointer's monitor. Returns that
/// monitor's index too, for the overlay to open on.
fn crop_to_pointer_monitor(
    shot: image::DynamicImage,
    pointer: Pointer,
) -> (image::DynamicImage, Option<usize>) {
    let monitors = outputs::session_monitors();
    let target = outputs::monitor_under(&monitors, pointer).and_then(|monitor| {
        let size = (shot.width(), shot.height());
        outputs::crop_in_screenshot(&monitors, monitor, size).map(|area| (monitor.index, area))
    });
    match target {
        Some((index, (x, y, w, h))) => (shot.crop_imm(x, y, w, h), Some(index)),
        None => (shot, None),
    }
}

pub fn run_ocr_select(
    image_path: PathBuf,
    output_path: Option<PathBuf>,
    pointer: Option<Pointer>,
) -> ExitCode {
    let decoded = match image::open(&image_path) {
        Ok(img) => img,
        Err(err) => {
            eprintln!(
                "[vinopop-gui] ocr-select could not open {}: {err}",
                image_path.display()
            );
            return ExitCode::FAILURE;
        }
    };
    let (decoded, monitor) = match pointer {
        Some(pointer) => crop_to_pointer_monitor(decoded, pointer),
        _ => (decoded, None),
    };
    let mut options = ocr_overlay_options(APP_ID);
    if let Some(index) = monitor {
        options.viewport = options.viewport.with_monitor(index);
    }
    match eframe::run_native(
        "vinoPop Screen OCR",
        options,
        Box::new(move |cc| {
            install_theme(&cc.egui_ctx, "dark");
            Ok(Box::new(OcrSelectApp::with_decoded(
                image_path,
                output_path,
                decoded,
            )))
        }),
    ) {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            eprintln!("[vinopop-gui] ocr-select failed: {err}");
            ExitCode::FAILURE
        }
    }
}

// ── Ask Placeholders ({ask:...} snippet variables) ────────────────────────────

/// One `{ask:Label}` field, or `{ask:Label|A|B}` with its choices.
#[derive(Debug, Clone, Deserialize)]
pub struct AskField {
    pub label: String,
    #[serde(default)]
    pub options: Vec<String>,
}

#[derive(Debug, Clone, Deserialize)]
struct AskPlaceholdersInput {
    fields: Vec<AskField>,
}

#[derive(Debug, Clone, Serialize)]
struct AskPlaceholdersOutput {
    cancelled: bool,
    values: std::collections::BTreeMap<String, String>,
}

pub struct AskPlaceholdersApp {
    fields: Vec<(AskField, String)>,
    chrome: ChromeState,
    pub submitted: Option<bool>,
}

impl AskPlaceholdersApp {
    pub fn new(fields: Vec<AskField>, theme_pref: &str) -> Self {
        Self {
            fields: fields
                .into_iter()
                .map(|f| {
                    let first = f.options.first().cloned().unwrap_or_default();
                    (f, first)
                })
                .collect(),
            chrome: ChromeState::new(theme_pref),
            submitted: None,
        }
    }

    pub fn values(&self) -> std::collections::BTreeMap<String, String> {
        self.fields
            .iter()
            .map(|(field, value)| (field.label.clone(), value.clone()))
            .collect()
    }

    fn finish(&mut self, ctx: &egui::Context, cancelled: bool) {
        let values = if cancelled {
            std::collections::BTreeMap::new()
        } else {
            self.values()
        };
        let out = AskPlaceholdersOutput { cancelled, values };
        if let Ok(line) = serde_json::to_string(&out) {
            let mut stdout = io::stdout().lock();
            let _ = writeln!(stdout, "{line}");
            let _ = stdout.flush();
        }
        self.submitted = Some(!cancelled);
        ctx.send_viewport_cmd(egui::ViewportCommand::Close);
    }

    pub fn show(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        self.chrome.sync_on_focus(&ctx);
        let p = theme::palette(&ctx);

        let (esc, ctrl_enter, enter) = ctx.input(|i| {
            (
                i.key_pressed(egui::Key::Escape),
                i.key_pressed(egui::Key::Enter) && (i.modifiers.ctrl || i.modifiers.command),
                i.key_pressed(egui::Key::Enter),
            )
        });
        if esc {
            self.finish(&ctx, true);
            return;
        }
        if ctrl_enter && !self.fields.is_empty() {
            self.finish(&ctx, false);
            return;
        }

        if self.chrome.app_title_bar {
            window::bar(
                ui,
                20.0,
                |ui| {
                    widgets::window_title(ui, "Fill in snippet fields", p.text);
                },
                |_ui| {},
            );
        }

        let mut submit_now = false;
        let mut cancel_now = false;

        egui::CentralPanel::default()
            .frame(
                egui::Frame::NONE
                    .fill(p.bg)
                    .inner_margin(egui::Margin::same(18)),
            )
            .show(ui, |ui| {
                let field_count = self.fields.len();
                egui::ScrollArea::vertical()
                    .max_height((ui.available_height() - 52.0).max(80.0))
                    .show(ui, |ui| {
                        widgets::group(ui, |ui| {
                            for (i, (field, value)) in self.fields.iter_mut().enumerate() {
                                let is_last = i + 1 == field_count;
                                let label = &field.label;
                                Row::new(label).show(ui, |ui, named| {
                                    if field.options.is_empty() {
                                        let resp =
                                            named(ui.add(widgets::field(value, label, 240.0)));
                                        if is_last && enter && resp.lost_focus() {
                                            submit_now = true;
                                        }
                                        return;
                                    }
                                    let labels: Vec<&str> =
                                        field.options.iter().map(String::as_str).collect();
                                    let mut idx =
                                        labels.iter().position(|o| o == value).unwrap_or(0);
                                    if named(combo_list(ui, label, &mut idx, &labels, 240.0))
                                        .changed()
                                    {
                                        *value = field.options[idx].clone();
                                    }
                                });
                            }
                        });
                    });
                ui.add_space(14.0);
                ui.horizontal(|ui| {
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui.add(Button::primary("Insert").small()).clicked() {
                            submit_now = true;
                        }
                        if ui.add(Button::ghost("Cancel").small()).clicked() {
                            cancel_now = true;
                        }
                    });
                });
            });

        if self.chrome.app_title_bar {
            window::edges(ui);
        }
        if submit_now {
            self.finish(&ctx, false);
        } else if cancel_now {
            self.finish(&ctx, true);
        }
    }
}

impl eframe::App for AskPlaceholdersApp {
    fn raw_input_hook(&mut self, _ctx: &egui::Context, raw_input: &mut egui::RawInput) {
        vino_ui::input::faster_touchpad(raw_input);
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        self.show(ui);
    }
}

pub fn run_ask_placeholders() -> ExitCode {
    let store = SettingsStore::load();
    let theme_pref = store.get_str("theme", "dark");
    let mut buf = String::new();
    let _ = io::stdin().read_to_string(&mut buf);
    let input = match serde_json::from_str::<AskPlaceholdersInput>(&buf) {
        Ok(input) => input,
        Err(err) => {
            eprintln!("[vinopop-gui] ask-placeholders bad input: {err}");
            return ExitCode::from(2);
        }
    };
    let app_title_bar = window::app_title_bar_unless(store.system_title_bar());
    let h = (140.0 + (input.fields.len().max(1) as f32) * 48.0).min(480.0);
    let options = standard_options(APP_ID, [460.0, h], [340.0, 180.0], app_title_bar);
    match eframe::run_native(
        "Fill in snippet fields",
        options,
        Box::new(move |cc| {
            install_theme(&cc.egui_ctx, &theme_pref);
            let mut window = AskPlaceholdersApp::new(input.fields, &theme_pref);
            window.chrome.app_title_bar = app_title_bar;
            Ok(Box::new(window))
        }),
    ) {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            eprintln!("[vinopop-gui] ask-placeholders failed: {err}");
            ExitCode::FAILURE
        }
    }
}
