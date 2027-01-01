//! Floating selection action bar (`popup` / `popup --serve`) built with VinoUI.
//!
//! Supports both one-shot invocation (reading a single JSON payload on stdin)
//! and persistent `--serve` mode (JSON-lines commands on stdin, JSON-lines events
//! on stdout) so the Python daemon can keep a warm popup process.

use std::io::{self, BufRead, Write};
use std::process::ExitCode;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use vino_ui::eframe::{self, egui};
use vino_ui::icons::{self, Icon};
use vino_ui::theme;

use crate::outputs::{self, Monitor};
use crate::state::{APP_ID, SettingsStore};
use crate::window_chrome::{floating_options, install_theme};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PopupButtonSpec {
    pub id: String,
    pub label: String,
    #[serde(default)]
    pub icon: String,
    #[serde(default)]
    pub tooltip: String,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(tag = "cmd", rename_all = "snake_case")]
pub enum PopupCommand {
    Show {
        buttons: Vec<PopupButtonSpec>,
        x: f32,
        y: f32,
        #[serde(default)]
        via_hotkey: bool,
        #[serde(default)]
        button_size: Option<f32>,
        #[serde(default)]
        text_labels: Option<bool>,
        #[serde(default)]
        max_buttons: Option<usize>,
        #[serde(default)]
        overflow_mode: Option<String>,
        #[serde(default)]
        icon_style: Option<String>,
        #[serde(default)]
        initial_grace_ms: Option<u64>,
        #[serde(default)]
        leave_grace_ms: Option<u64>,
        #[serde(default)]
        theme: Option<String>,
    },
    Hide,
    Quit,
}

#[derive(Debug, Clone, Serialize)]
#[serde(tag = "event", rename_all = "snake_case")]
pub enum PopupEvent {
    Invoke { id: String, force_copy: bool },
    OpenPluginOrder,
    Hidden,
}

pub struct PopupState {
    pub visible: bool,
    pub buttons: Vec<PopupButtonSpec>,
    pub pos: [f32; 2],
    pub selected: Option<usize>,
    pub expanded: bool,
    pub button_size: f32,
    pub text_labels: bool,
    pub max_buttons: usize,
    pub overflow_mode: String,
    pub icon_style: String,
    pub initial_grace: Duration,
    pub leave_grace: Duration,
    pub shown_at: Instant,
    pub pointer_entered: bool,
    pub left_at: Option<Instant>,
    pub pending_theme: Option<String>,
    pub should_quit: bool,
    pub dirty_viewport: bool,
    /// Opened by the hotkey: the layer-shell popup takes the keyboard.
    pub via_hotkey: bool,
    pub egui_ctx: Option<egui::Context>,
}

impl Default for PopupState {
    fn default() -> Self {
        Self {
            visible: false,
            buttons: Vec::new(),
            pos: [100.0, 100.0],
            selected: None,
            expanded: false,
            button_size: 22.0,
            text_labels: false,
            max_buttons: 24,
            overflow_mode: "expand".to_owned(),
            icon_style: "color".to_owned(),
            initial_grace: Duration::from_millis(6500),
            leave_grace: Duration::from_millis(4000),
            shown_at: Instant::now(),
            pointer_entered: false,
            left_at: None,
            pending_theme: None,
            should_quit: false,
            dirty_viewport: false,
            via_hotkey: false,
            egui_ctx: None,
        }
    }
}

impl PopupState {
    pub fn apply_command(&mut self, cmd: PopupCommand) {
        match cmd {
            PopupCommand::Show {
                buttons,
                x,
                y,
                via_hotkey,
                button_size,
                text_labels,
                max_buttons,
                overflow_mode,
                icon_style,
                initial_grace_ms,
                leave_grace_ms,
                theme,
            } => {
                self.buttons = buttons;
                self.pos = [x, y];
                self.via_hotkey = via_hotkey;
                self.selected = if via_hotkey && !self.buttons.is_empty() {
                    Some(0)
                } else {
                    None
                };
                self.expanded = false;
                if let Some(sz) = button_size {
                    self.button_size = sz.clamp(16.0, 32.0);
                }
                if let Some(tl) = text_labels {
                    self.text_labels = tl;
                }
                if let Some(mb) = max_buttons {
                    self.max_buttons = mb.clamp(4, 40);
                }
                if let Some(om) = overflow_mode {
                    self.overflow_mode = om;
                }
                if let Some(style) = icon_style {
                    self.icon_style = style.trim().to_ascii_lowercase();
                }
                if let Some(ms) = initial_grace_ms {
                    self.initial_grace = Duration::from_millis(ms);
                }
                if let Some(ms) = leave_grace_ms {
                    self.leave_grace = Duration::from_millis(ms);
                }
                self.pending_theme = theme;
                self.visible = !self.buttons.is_empty();
                self.shown_at = Instant::now();
                self.pointer_entered = false;
                self.left_at = None;
                self.dirty_viewport = true;
            }
            PopupCommand::Hide => {
                self.visible = false;
                self.dirty_viewport = true;
            }
            PopupCommand::Quit => {
                self.visible = false;
                self.should_quit = true;
            }
        }
    }

    pub fn estimated_size(&self) -> [f32; 2] {
        let count = self.visible_row1_count().max(1);
        let has_overflow = self.buttons.len() > self.max_buttons;
        let extra_slot = if has_overflow && self.overflow_mode != "wrap" {
            1
        } else {
            0
        };
        let row1_w: f32 = if self.text_labels && !self.buttons.is_empty() {
            let btns_w: f32 = self.buttons[..self.visible_row1_count()]
                .iter()
                .map(|b| self.button_size + 24.0 + b.label.chars().count() as f32 * 7.4)
                .sum();
            btns_w + (extra_slot as f32) * (self.button_size + 18.0) + 24.0
        } else {
            (count + extra_slot) as f32 * (self.button_size + 18.0) + 18.0
        };
        let rows = if has_overflow && (self.overflow_mode == "wrap" || self.expanded) {
            2.0
        } else {
            1.0
        };
        let w = row1_w.clamp(120.0, 1600.0);
        let h = rows * (self.button_size + 16.0) + 14.0;
        [w, h]
    }

    fn visible_row1_count(&self) -> usize {
        self.buttons.len().min(self.max_buttons)
    }
}

pub struct PopupApp {
    pub state: Arc<Mutex<PopupState>>,
    pub emitted: Vec<PopupEvent>,
    serve_mode: bool,
    /// Keep events back until [`Self::release_events`]: the layer-shell
    /// backend sends a click only once the bar is gone, so the action's
    /// keystrokes reach the app underneath, not the bar.
    pub hold_events: bool,
    held: Vec<String>,
    applied_theme: Option<String>,
    /// The X11 monitors, read at each showing. Empty for the layer-shell
    /// backend, which places the bar itself.
    monitors: Vec<Monitor>,
    pub on_x11: bool,
    focused: bool,
}

impl PopupApp {
    pub fn new(state: Arc<Mutex<PopupState>>, serve_mode: bool) -> Self {
        Self {
            state,
            emitted: Vec::new(),
            serve_mode,
            hold_events: false,
            held: Vec::new(),
            applied_theme: None,
            monitors: Vec::new(),
            on_x11: false,
            focused: false,
        }
    }

    /// Size the window and keep all of it on the monitor.
    fn place(&self, ctx: &egui::Context, pos: [f32; 2], size: egui::Vec2) {
        ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(size));
        let ppp = ctx.pixels_per_point();
        let px = |points: f32| (points * ppp).round() as i32;
        let (x, y) = outputs::keep_on_monitor(
            &self.monitors,
            (px(pos[0]), px(pos[1])),
            (px(size.x), px(size.y)),
            px(EDGE_MARGIN),
        );
        ctx.send_viewport_cmd(egui::ViewportCommand::OuterPosition(egui::pos2(
            x as f32 / ppp,
            y as f32 / ppp,
        )));
    }

    fn emit(&mut self, ev: PopupEvent) {
        if let Ok(line) = serde_json::to_string(&ev) {
            if self.hold_events {
                self.held.push(line);
            } else {
                write_event_line(&line);
            }
        }
        if cfg!(test) {
            self.emitted.push(ev);
        }
    }

    /// Send the events [`Self::hold_events`] kept back.
    pub fn release_events(&mut self) {
        for line in std::mem::take(&mut self.held) {
            write_event_line(&line);
        }
    }

    pub fn show(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());

        if st.should_quit {
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            return;
        }

        if let Some(pref) = st.pending_theme.take()
            && self.applied_theme.as_deref() != Some(pref.as_str())
        {
            crate::window_chrome::apply_theme_pref(&ctx, &pref);
            self.applied_theme = Some(pref);
        }

        let now_focused = ctx.input(|i| i.focused);
        let focus_gained = now_focused && !self.focused;
        self.focused = now_focused;

        if st.dirty_viewport {
            st.dirty_viewport = false;
            ctx.send_viewport_cmd(egui::ViewportCommand::Visible(st.visible));
            if st.visible {
                theme::follow_desktop(&ctx);
                if self.on_x11 {
                    self.monitors = outputs::session_monitors();
                }
                self.place(&ctx, st.pos, st.estimated_size().into());
            }
        } else if focus_gained && st.visible {
            theme::follow_desktop(&ctx);
        }

        if !st.visible {
            ctx.request_repaint_after(Duration::from_millis(80));
            return;
        }

        // Auto-hide timer checks.
        let now = Instant::now();
        let pointer_inside = ctx.input(|i| i.pointer.has_pointer());
        if pointer_inside {
            st.pointer_entered = true;
            st.left_at = None;
        } else if st.pointer_entered && st.left_at.is_none() {
            st.left_at = Some(now);
        }

        let timed_out = if !st.pointer_entered {
            st.initial_grace > Duration::ZERO && now.duration_since(st.shown_at) >= st.initial_grace
        } else if let Some(left) = st.left_at {
            st.leave_grace > Duration::ZERO && now.duration_since(left) >= st.leave_grace
        } else {
            false
        };

        // Keyboard navigation.
        let (esc, enter, left_key, right_key, up_key, down_key, shift_held) = ctx.input(|i| {
            let tab = i.key_pressed(egui::Key::Tab);
            (
                i.key_pressed(egui::Key::Escape),
                i.key_pressed(egui::Key::Enter) || i.key_pressed(egui::Key::Space),
                i.key_pressed(egui::Key::ArrowLeft) || (tab && i.modifiers.shift),
                i.key_pressed(egui::Key::ArrowRight) || (tab && !i.modifiers.shift),
                i.key_pressed(egui::Key::ArrowUp),
                i.key_pressed(egui::Key::ArrowDown),
                i.modifiers.shift,
            )
        });

        let p = theme::palette(&ctx);
        let row1_end = st.visible_row1_count();
        let has_overflow = st.buttons.len() > row1_end;
        let show_row2 = has_overflow && (st.overflow_mode == "wrap" || st.expanded);
        let overflow_slot =
            has_overflow && !show_row2 && matches!(st.overflow_mode.as_str(), "cap" | "expand");
        let total = if show_row2 {
            st.buttons.len()
        } else if overflow_slot {
            row1_end + 1
        } else {
            row1_end
        };
        if let Some(sel) = st.selected
            && sel >= total
        {
            st.selected = if total > 0 { Some(total - 1) } else { None };
        }
        if right_key && total > 0 {
            st.selected = Some(match st.selected {
                Some(idx) => (idx + 1) % total,
                None => 0,
            });
        }
        if left_key && total > 0 {
            st.selected = Some(match st.selected {
                Some(0) | None => total - 1,
                Some(idx) => idx - 1,
            });
        }
        if show_row2 && down_key && total > row1_end {
            let cur = st.selected.unwrap_or(0);
            if cur < row1_end {
                st.selected = Some((row1_end + cur).min(total - 1));
            }
        }
        if show_row2 && up_key && total > row1_end {
            let cur = st.selected.unwrap_or(0);
            if cur >= row1_end {
                st.selected = Some((cur - row1_end).min(row1_end.saturating_sub(1)));
            }
        }

        let mut invoked: Option<(String, bool)> = None;
        let mut open_order = false;
        let mut hide_now = esc || timed_out;

        if enter
            && let Some(idx) = st.selected
            && idx < total
        {
            if overflow_slot && idx == row1_end {
                if st.overflow_mode == "cap" {
                    open_order = true;
                    hide_now = true;
                } else if st.overflow_mode == "expand" {
                    st.expanded = !st.expanded;
                    st.dirty_viewport = true;
                }
            } else if let Some(btn) = st.buttons.get(idx) {
                invoked = Some((btn.id.clone(), shift_held));
                hide_now = true;
            }
        }

        let button_size = st.button_size;
        let text_labels = st.text_labels;
        let color_tiles = !matches!(st.icon_style.as_str(), "glyph" | "symbolic");
        let selected = st.selected;
        let buttons = st.buttons.clone();
        let overflow_mode = st.overflow_mode.clone();

        let content = egui::CentralPanel::default()
            .frame(
                egui::Frame::NONE
                    .fill(p.surface)
                    .stroke(egui::Stroke::new(1.0, p.rule_strong))
                    .corner_radius(theme::shape::LARGE)
                    .inner_margin(egui::Margin::symmetric(
                        POPUP_PAD_X as i8,
                        POPUP_PAD_Y as i8,
                    )),
            )
            .show(ui, |ui| {
                ui.vertical(|ui| {
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 4.0;
                        for (idx, spec) in buttons[..row1_end].iter().enumerate() {
                            if draw_popup_button(
                                ui,
                                spec,
                                button_size,
                                text_labels,
                                color_tiles,
                                selected == Some(idx),
                                p,
                            ) {
                                invoked = Some((spec.id.clone(), shift_held));
                                hide_now = true;
                            }
                        }
                        if has_overflow {
                            let hidden = buttons.len() - row1_end;
                            let overflow_selected = overflow_slot && selected == Some(row1_end);
                            if overflow_mode == "cap" {
                                let resp = ui
                                    .add(vino_ui::Button::secondary(format!("+{hidden}")).small())
                                    .on_hover_text("Customize popup button order");
                                if overflow_selected {
                                    ui.painter().rect_stroke(
                                        resp.rect,
                                        theme::shape::full(resp.rect.height()),
                                        egui::Stroke::new(1.5, p.accent),
                                        egui::StrokeKind::Inside,
                                    );
                                }
                                if resp.clicked() {
                                    open_order = true;
                                    hide_now = true;
                                }
                            } else if overflow_mode == "expand" {
                                let resp = vino_ui::widgets::icon_button(
                                    ui,
                                    vino_ui::ButtonKind::Ghost,
                                    Icon::ChevronDown,
                                    "More actions",
                                );
                                if overflow_selected {
                                    ui.painter().rect_stroke(
                                        resp.rect,
                                        theme::shape::full(resp.rect.height()),
                                        egui::Stroke::new(1.5, p.accent),
                                        egui::StrokeKind::Inside,
                                    );
                                }
                                if resp.clicked() {
                                    st.expanded = !st.expanded;
                                    st.dirty_viewport = true;
                                }
                            }
                        }
                    });
                    if show_row2 {
                        ui.add_space(4.0);
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 4.0;
                            for (offset, spec) in buttons[row1_end..].iter().enumerate() {
                                let idx = row1_end + offset;
                                if draw_popup_button(
                                    ui,
                                    spec,
                                    button_size,
                                    text_labels,
                                    color_tiles,
                                    selected == Some(idx),
                                    p,
                                ) {
                                    invoked = Some((spec.id.clone(), shift_held));
                                    hide_now = true;
                                }
                            }
                        });
                    }
                })
                .response
                .rect
                .size()
            })
            .inner;

        // estimated_size() only guesses: fit the window to what was drawn, or
        // buttons past its right edge are cut off.
        if !hide_now {
            let want = egui::vec2(
                (content.x + 2.0 * (POPUP_PAD_X + 1.0)).ceil(),
                (content.y + 2.0 * (POPUP_PAD_Y + 1.0)).ceil(),
            );
            let have = ctx.content_rect().size();
            if (want - have).abs().max_elem() > 1.0 {
                if self.on_x11 {
                    self.place(&ctx, st.pos, want);
                } else {
                    ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(want));
                }
            }
        }

        if hide_now {
            st.visible = false;
            st.dirty_viewport = true;
            if !self.serve_mode {
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            } else {
                ctx.send_viewport_cmd(egui::ViewportCommand::Visible(false));
            }
        }
        drop(st);

        if let Some((id, force_copy)) = invoked {
            self.emit(PopupEvent::Invoke { id, force_copy });
        }
        if open_order {
            self.emit(PopupEvent::OpenPluginOrder);
        }
        if hide_now {
            self.emit(PopupEvent::Hidden);
        }

        ctx.request_repaint_after(Duration::from_millis(120));
    }
}

fn write_event_line(line: &str) {
    let mut out = io::stdout().lock();
    let _ = writeln!(out, "{line}");
    let _ = out.flush();
}

/// Semantic tile accent color for Color tiles mode, harmonised for both light and dark themes.
fn tile_accent_for(icon: &str, dark: bool, p: &theme::Palette) -> egui::Color32 {
    let name = icon.to_ascii_lowercase();
    if name.contains("translate")
        || name.contains("locale")
        || name.contains("vinospeak")
        || name.contains("audio")
        || name.contains("summary")
        || name.contains("question")
        || name.contains("document-edit")
        || name.contains("view-list")
    {
        // AI & voice actions: vino green accent.
        p.accent
    } else if name.contains("web")
        || name.contains("search")
        || name.contains("find")
        || name.contains("google")
        || name.contains("wiki")
        || name.contains("youtube")
        || name.contains("maps")
        || name.contains("location")
        || name.contains("mail")
        || name.contains("url")
    {
        // Web, search & links: crisp blue.
        if dark {
            egui::Color32::from_rgb(96, 165, 250)
        } else {
            egui::Color32::from_rgb(37, 99, 235)
        }
    } else if name.contains("clipboard")
        || name.contains("star")
        || name.contains("pin")
        || name.contains("copy")
        || name.contains("paste")
        || name.contains("cut")
    {
        // Clipboard & essentials: warm amber.
        if dark {
            egui::Color32::from_rgb(251, 191, 36)
        } else {
            egui::Color32::from_rgb(180, 110, 12)
        }
    } else if name.contains("terminal")
        || name.contains("development")
        || name.contains("json")
        || name.contains("base64")
        || name.contains("html")
        || name.contains("hash")
        || name.contains("md5")
        || name.contains("sha")
        || name.contains("uuid")
        || name.contains("npm")
        || name.contains("pypi")
        || name.contains("calculator")
        || name.contains("qr")
    {
        // Developer & code tools: violet.
        if dark {
            egui::Color32::from_rgb(192, 132, 252)
        } else {
            egui::Color32::from_rgb(124, 58, 237)
        }
    } else if name.contains("clear") || name.contains("delete") || name.contains("backspace") {
        // Destructive / clear: danger tone.
        p.danger
    } else {
        // Formatting & text transforms: teal.
        if dark {
            egui::Color32::from_rgb(45, 212, 191)
        } else {
            egui::Color32::from_rgb(13, 148, 136)
        }
    }
}

/// WCAG's for a glyph that carries meaning, and for text.
const ICON_CONTRAST: f32 = 3.0;
const TEXT_CONTRAST: f32 = 4.5;

/// `color`, moved toward `text` only as far as `ratio` needs on `ground`: a
/// tile lies on the desktop's own colours when the user asks for them.
fn readable_on(
    color: egui::Color32,
    ground: egui::Color32,
    text: egui::Color32,
    ratio: f32,
) -> egui::Color32 {
    (0..=20u8)
        .map(|step| color.lerp_to_gamma(text, f32::from(step) / 20.0))
        .find(|c| contrast(*c, ground) >= ratio)
        .unwrap_or(text)
}

/// WCAG 2.x contrast.
fn contrast(a: egui::Color32, b: egui::Color32) -> f32 {
    let light = |color: egui::Color32| {
        let [r, g, b, _] = egui::Rgba::from(color).to_array();
        0.2126 * r + 0.7152 * g + 0.0722 * b
    };
    let (a, b) = (light(a), light(b));
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}

fn draw_popup_button(
    ui: &mut egui::Ui,
    spec: &PopupButtonSpec,
    icon_size: f32,
    text_labels: bool,
    color_tiles: bool,
    selected: bool,
    p: &theme::Palette,
) -> bool {
    let glyph = crate::state::map_action_glyph(&spec.icon);
    let pad = egui::vec2(7.0, 5.0);
    let label_gap = 6.0;
    let label_galley = if text_labels {
        Some(ui.painter().layout_no_wrap(
            spec.label.clone(),
            egui::FontId::proportional(12.5),
            p.text,
        ))
    } else {
        None
    };
    let desired = if let Some(ref galley) = label_galley {
        egui::vec2(
            pad.x + icon_size + label_gap + galley.size().x.ceil() + pad.x,
            icon_size + pad.y * 2.0,
        )
    } else {
        egui::vec2(icon_size + pad.x * 2.0, icon_size + pad.y * 2.0)
    };
    let (rect, resp) = ui.allocate_exact_size(desired, egui::Sense::click());
    let enabled = ui.is_enabled();
    let dark = ui.ctx().theme() == egui::Theme::Dark;
    let accent = tile_accent_for(&spec.icon, dark, p);
    let tile_fill = if color_tiles {
        let alpha = if dark { 42 } else { 28 };
        egui::Color32::from_rgba_unmultiplied(accent.r(), accent.g(), accent.b(), alpha)
    } else {
        egui::Color32::TRANSPARENT
    };
    let bg = if enabled && resp.is_pointer_button_down_on() {
        p.pressed
    } else if enabled && (resp.hovered() || selected) {
        if color_tiles {
            let alpha = if dark { 72 } else { 48 };
            egui::Color32::from_rgba_unmultiplied(accent.r(), accent.g(), accent.b(), alpha)
        } else {
            p.tint
        }
    } else {
        tile_fill
    };
    let bg = if enabled { bg } else { bg.gamma_multiply(0.5) };
    let radius = if enabled && resp.is_pointer_button_down_on() {
        theme::shape::SMALL
    } else {
        theme::shape::MEDIUM
    };
    if bg != egui::Color32::TRANSPARENT {
        ui.painter().rect_filled(rect, radius, bg);
    }
    if selected && enabled {
        ui.painter().rect_stroke(
            rect,
            radius,
            egui::Stroke::new(1.5, p.accent),
            egui::StrokeKind::Inside,
        );
    } else if color_tiles {
        let stroke_alpha = if dark { 70 } else { 55 };
        let stroke_color =
            egui::Color32::from_rgba_unmultiplied(accent.r(), accent.g(), accent.b(), stroke_alpha);
        ui.painter().rect_stroke(
            rect,
            radius,
            egui::Stroke::new(
                1.0,
                if enabled {
                    stroke_color
                } else {
                    stroke_color.gamma_multiply(0.5)
                },
            ),
            egui::StrokeKind::Inside,
        );
    }
    if resp.has_focus() {
        ui.painter().rect_stroke(
            rect,
            radius,
            egui::Stroke::new(2.0, p.accent),
            egui::StrokeKind::Outside,
        );
    }
    let icon_rect = egui::Rect::from_center_size(
        egui::pos2(
            if text_labels {
                rect.left() + pad.x + icon_size * 0.5
            } else {
                rect.center().x
            },
            rect.center().y,
        ),
        egui::vec2(icon_size, icon_size),
    );
    let ground = p.surface.blend(bg);
    let readable = |ratio| {
        let color = if color_tiles {
            readable_on(accent, ground, p.text, ratio)
        } else {
            p.text
        };
        if enabled {
            color
        } else {
            color.gamma_multiply(0.5)
        }
    };
    match glyph {
        crate::state::ActionGlyph::Icon(icon) => {
            icons::paint(ui.painter(), icon_rect, icon, readable(ICON_CONTRAST));
        }
        crate::state::ActionGlyph::Badge(code) => {
            let font_size = if code.len() >= 3 {
                (icon_size * 0.42).max(9.0)
            } else {
                (icon_size * 0.54).max(10.5)
            };
            ui.painter().text(
                icon_rect.center(),
                egui::Align2::CENTER_CENTER,
                code,
                egui::FontId::new(font_size, theme::semibold()),
                readable(TEXT_CONTRAST),
            );
        }
    }
    if let Some(galley) = label_galley {
        let pos = egui::pos2(
            icon_rect.right() + label_gap,
            rect.center().y - galley.size().y * 0.5,
        );
        let text_color = if enabled {
            p.text
        } else {
            p.text.gamma_multiply(0.5)
        };
        ui.painter().galley(pos, galley, text_color);
    }
    let tip = if spec.tooltip.is_empty() {
        spec.label.as_str()
    } else {
        spec.tooltip.as_str()
    };
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, enabled, tip));
    enabled && resp.on_hover_text(tip).clicked()
}

impl eframe::App for PopupApp {
    fn clear_color(&self, _visuals: &egui::Visuals) -> [f32; 4] {
        [0.0, 0.0, 0.0, 0.0]
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        self.show(ui);
    }
}

/// The bar's frame padding (plus its 1 px stroke on each side).
const POPUP_PAD_X: f32 = 8.0;
const POPUP_PAD_Y: f32 = 6.0;
/// The gap kept to the screen edge, as `_EDGE_MARGIN` in `ui/popup.py`.
const EDGE_MARGIN: f32 = 8.0;

pub fn run(serve: bool) -> ExitCode {
    let store = SettingsStore::load();
    let theme_pref = store.theme_pref();

    // Decided before any thread starts: falling back to XWayland means
    // clearing WAYLAND_DISPLAY, which winit reads to pick its backend.
    let layer = if std::env::var_os("WAYLAND_DISPLAY").is_some() {
        match crate::layer_popup::Backend::connect() {
            Ok(backend) => Some(backend),
            Err(why) => {
                eprintln!("[vinopop-gui] popup on XWayland: {why}");
                if std::env::var_os("DISPLAY").is_some() {
                    // SAFETY: single-threaded so far; nothing else reads the environment.
                    unsafe { std::env::remove_var("WAYLAND_DISPLAY") };
                }
                None
            }
        }
    } else {
        None
    };
    let waker = layer.as_ref().map(crate::layer_popup::Backend::waker);
    let state = Arc::new(Mutex::new(PopupState::default()));

    if !serve {
        let mut line = String::new();
        if io::stdin().read_line(&mut line).is_ok()
            && let Ok(cmd) = serde_json::from_str::<PopupCommand>(line.trim())
            && let Ok(mut st) = state.lock()
        {
            st.apply_command(cmd);
        }
    } else {
        let reader_state = Arc::clone(&state);
        let waker = waker.clone();
        std::thread::spawn(move || {
            let stdin = io::stdin();
            for line in stdin.lock().lines().map_while(Result::ok) {
                let trimmed = line.trim();
                if trimmed.is_empty() {
                    continue;
                }
                if let Ok(cmd) = serde_json::from_str::<PopupCommand>(trimmed)
                    && let Ok(mut st) = reader_state.lock()
                {
                    let quit = matches!(cmd, PopupCommand::Quit);
                    st.apply_command(cmd);
                    let ctx = st.egui_ctx.clone();
                    drop(st);
                    if let Some(w) = &waker {
                        w.wake();
                    }
                    if let Some(c) = ctx {
                        c.request_repaint();
                    }
                    if quit {
                        break;
                    }
                }
            }
            let ctx = if let Ok(mut st) = reader_state.lock() {
                st.should_quit = true;
                st.egui_ctx.clone()
            } else {
                None
            };
            if let Some(w) = &waker {
                w.wake();
            }
            if let Some(c) = ctx {
                c.request_repaint();
            }
        });
    }

    if let Some(backend) = layer {
        return backend.run(PopupApp::new(state, serve), &theme_pref);
    }

    let (init_size, init_pos, init_visible) = {
        let st = state.lock().unwrap_or_else(|e| e.into_inner());
        (st.estimated_size(), Some(st.pos), st.visible)
    };
    let mut options = floating_options(APP_ID, init_size, init_pos, false);
    options.viewport = options.viewport.with_visible(init_visible);

    let app_state = Arc::clone(&state);
    match eframe::run_native(
        "vinoPop",
        options,
        Box::new(move |cc| {
            install_theme(&cc.egui_ctx, &theme_pref);
            if let Ok(mut st) = app_state.lock() {
                st.egui_ctx = Some(cc.egui_ctx.clone());
            }
            let mut app = PopupApp::new(app_state, serve);
            app.on_x11 = std::env::var_os("WAYLAND_DISPLAY").is_none();
            Ok(Box::new(app))
        }),
    ) {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            eprintln!("[vinopop-gui] popup failed: {err}");
            ExitCode::FAILURE
        }
    }
}
