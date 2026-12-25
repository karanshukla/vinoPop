//! AI Result Window (`ai-bubble`) built with VinoUI.
//!
//! Behaves as a regular VinoUI desktop window (draggable, minimizable, closeable)
//! with fixed dimensions. Reads JSON-lines updates on stdin
//! (`init`, `status`, `token`, `done`, `warn`, `reset`, `close`) and emits
//! JSON-lines events on stdout (`copy`, `replace`, `lang_changed`, `closed`).

use std::io::{self, BufRead, Write};
use std::process::ExitCode;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use vino_ui::eframe::{self, egui};
use vino_ui::icons::Icon;
use vino_ui::widgets::{self, Button, Tone};
use vino_ui::{logo, theme, window};

use crate::state::{APP_ID, SettingsStore};
use crate::window_chrome::{
    ChromeState, fixed_controls, fixed_drag, fixed_window_options, install_theme, window_outline,
};

#[derive(Debug, Clone, Deserialize)]
#[serde(tag = "cmd", rename_all = "snake_case")]
pub enum BubbleCommand {
    Init {
        title: String,
        #[serde(default)]
        x: Option<f32>,
        #[serde(default)]
        y: Option<f32>,
        #[serde(default)]
        can_replace: bool,
        #[serde(default)]
        languages: Vec<(String, String)>,
        #[serde(default)]
        selected_lang: Option<String>,
    },
    Status {
        text: String,
    },
    Token {
        text: String,
    },
    Warn {
        text: String,
    },
    Done {
        #[serde(default)]
        text: Option<String>,
        #[serde(default)]
        error: Option<String>,
    },
    Reset {
        #[serde(default)]
        status: Option<String>,
    },
    Close,
}

#[derive(Debug, Clone, Serialize)]
#[serde(tag = "event", rename_all = "snake_case")]
pub enum BubbleEvent {
    Copy { text: String },
    Replace { text: String },
    LangChanged { code: String },
    Closed,
}

pub struct BubbleState {
    pub title: String,
    pub status: String,
    pub body: String,
    pub warning: Option<String>,
    pub busy: bool,
    pub can_replace: bool,
    pub languages: Vec<(String, String)>,
    pub selected_lang_idx: usize,
    pub pos: Option<[f32; 2]>,
    pub should_close: bool,
    pub egui_ctx: Option<egui::Context>,
}

impl Default for BubbleState {
    fn default() -> Self {
        Self {
            title: "vinoPop AI".to_owned(),
            status: "Thinking…".to_owned(),
            body: String::new(),
            warning: None,
            busy: true,
            can_replace: false,
            languages: Vec::new(),
            selected_lang_idx: 0,
            pos: None,
            should_close: false,
            egui_ctx: None,
        }
    }
}

impl BubbleState {
    pub fn apply(&mut self, cmd: BubbleCommand) {
        match cmd {
            BubbleCommand::Init {
                title,
                x,
                y,
                can_replace,
                languages,
                selected_lang,
            } => {
                self.title = title;
                self.can_replace = can_replace;
                if let (Some(px), Some(py)) = (x, y) {
                    self.pos = Some([px, py]);
                }
                self.languages = languages;
                if let Some(code) = selected_lang {
                    self.selected_lang_idx = self
                        .languages
                        .iter()
                        .position(|(c, _)| c == &code)
                        .unwrap_or(0);
                }
            }
            BubbleCommand::Status { text } => {
                self.status = text;
                self.busy = true;
            }
            BubbleCommand::Token { text } => {
                self.body.push_str(&text);
                self.status.clear();
                self.busy = true;
            }
            BubbleCommand::Warn { text } => {
                if text.is_empty() {
                    self.warning = None;
                } else {
                    self.warning = Some(text);
                    self.can_replace = false;
                }
            }
            BubbleCommand::Done { text, error } => {
                self.busy = false;
                if self.body.is_empty()
                    && let Some(final_text) = text
                    && !final_text.is_empty()
                {
                    self.body = final_text;
                }
                if let Some(err) = error {
                    self.warning = Some(err);
                    self.can_replace = false;
                }
            }
            BubbleCommand::Reset { status } => {
                self.body.clear();
                self.warning = None;
                self.busy = true;
                self.status = status.unwrap_or_else(|| "Thinking…".to_owned());
            }
            BubbleCommand::Close => {
                self.should_close = true;
            }
        }
    }
}

pub struct AiBubbleApp {
    pub state: Arc<Mutex<BubbleState>>,
    pub emitted: Vec<BubbleEvent>,
    copied_feedback: bool,
    closed_emitted: bool,
    chrome: ChromeState,
}

impl AiBubbleApp {
    #[cfg(test)]
    pub fn new(state: Arc<Mutex<BubbleState>>) -> Self {
        Self::with_theme(state, "dark")
    }

    pub fn with_theme(state: Arc<Mutex<BubbleState>>, theme_pref: &str) -> Self {
        Self {
            state,
            emitted: Vec::new(),
            copied_feedback: false,
            closed_emitted: false,
            chrome: ChromeState::new(theme_pref),
        }
    }

    fn emit(&mut self, ev: BubbleEvent) {
        if matches!(ev, BubbleEvent::Closed) {
            if self.closed_emitted {
                return;
            }
            self.closed_emitted = true;
        }
        if let Ok(line) = serde_json::to_string(&ev) {
            let mut out = io::stdout().lock();
            let _ = writeln!(out, "{line}");
            let _ = out.flush();
        }
        self.emitted.push(ev);
    }

    pub fn show(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        self.chrome.sync_on_focus(&ctx);
        let p = theme::palette(&ctx);

        let (esc, close_requested) = ctx.input(|i| {
            (
                i.key_pressed(egui::Key::Escape),
                i.viewport().close_requested(),
            )
        });
        let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());

        if st.should_close || esc || close_requested {
            drop(st);
            self.emit(BubbleEvent::Closed);
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            return;
        }

        let mut do_copy = false;
        let mut do_replace = false;
        let mut new_lang: Option<String> = None;

        let copied_feedback = self.copied_feedback;
        let title_text = st.title.clone();
        let busy_now = st.busy;
        let can_replace = st.can_replace;
        let has_body = !st.body.is_empty();
        let languages = st.languages.clone();
        let mut lang_idx = st.selected_lang_idx;
        let mut lang_changed = false;

        egui::Panel::top("ai_bubble_titlebar")
            .show_separator_line(false)
            .frame(egui::Frame::NONE.fill(p.bg).inner_margin(egui::Margin {
                left: 16,
                right: 10,
                top: 10,
                bottom: 8,
            }))
            .show(ui, |ui| {
                if self.chrome.app_title_bar {
                    fixed_drag(ui, ui.clip_rect(), "ai-bubble");
                }
                ui.style_mut().interaction.selectable_labels = false;
                ui.horizontal(|ui| {
                    logo::pop(ui, 20.0);
                    ui.add_space(6.0);
                    widgets::window_title(ui, &title_text, p.text);
                    if busy_now {
                        ui.add_space(6.0);
                        widgets::spinner(ui);
                    }
                    if self.chrome.app_title_bar {
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            fixed_controls(ui);
                        });
                    }
                });
            });

        if !languages.is_empty() || has_body {
            egui::Panel::bottom("ai_bubble_footer")
                .show_separator_line(false)
                .frame(egui::Frame::NONE.fill(p.bg).inner_margin(egui::Margin {
                    left: 16,
                    right: 16,
                    top: 6,
                    bottom: 14,
                }))
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        if !languages.is_empty() {
                            let labels: Vec<&str> =
                                languages.iter().map(|(_, name)| name.as_str()).collect();
                            let combo_resp = crate::window_chrome::combo_list(
                                ui,
                                "translate_lang",
                                &mut lang_idx,
                                &labels,
                                160.0,
                            );
                            ui.ctx().accesskit_node_builder(combo_resp.id, |b| {
                                b.set_label("Target language");
                            });
                            if combo_resp.changed() {
                                lang_changed = true;
                            }
                        }
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if can_replace
                                && has_body
                                && !busy_now
                                && ui.add(Button::primary("Replace")).clicked()
                            {
                                do_replace = true;
                            }
                            if has_body {
                                let label = if copied_feedback { "Copied" } else { "Copy" };
                                if ui.add(Button::secondary(label).icon(Icon::Copy)).clicked() {
                                    do_copy = true;
                                }
                            }
                        });
                    });
                });
        }

        if lang_changed {
            self.copied_feedback = false;
            st.selected_lang_idx = lang_idx;
            if let Some((code, _)) = st.languages.get(lang_idx) {
                new_lang = Some(code.clone());
                st.body.clear();
                st.warning = None;
                st.busy = true;
                st.status = "Translating…".to_owned();
            }
        }
        if do_copy {
            self.copied_feedback = true;
        }

        egui::CentralPanel::default()
            .frame(egui::Frame::NONE.fill(p.bg).inner_margin(egui::Margin {
                left: 16,
                right: 16,
                top: 4,
                bottom: 8,
            }))
            .show(ui, |ui| {
                if let Some(ref warn) = st.warning {
                    widgets::banner(ui, Tone::Warn, warn, |_| {});
                    ui.add_space(8.0);
                }

                egui::Frame::NONE
                    .fill(p.surface)
                    .stroke(egui::Stroke::new(1.0, p.rule))
                    .corner_radius(theme::shape::LARGE)
                    .inner_margin(egui::Margin::same(14))
                    .show(ui, |ui| {
                        egui::ScrollArea::vertical()
                            .auto_shrink([false, false])
                            .show(ui, |ui| {
                                if st.busy && !st.status.is_empty() {
                                    widgets::small(ui, &st.status);
                                    if !st.body.is_empty() {
                                        ui.add_space(4.0);
                                    }
                                }
                                if !st.body.is_empty() {
                                    let mut text = st.body.clone();
                                    let resp = ui.add(
                                        egui::TextEdit::multiline(&mut text)
                                            .frame(egui::Frame::NONE)
                                            .desired_width(f32::INFINITY)
                                            .interactive(false),
                                    );
                                    ui.ctx().accesskit_node_builder(resp.id, |b| {
                                        b.set_label("AI response");
                                    });
                                } else if !st.busy && st.warning.is_none() {
                                    widgets::small(ui, "No output returned.");
                                }
                            });
                    });
            });

        if self.chrome.app_title_bar {
            window_outline(ui);
        }

        let body_snapshot = st.body.clone();
        let busy = st.busy;
        drop(st);

        if let Some(code) = new_lang {
            self.copied_feedback = false;
            self.emit(BubbleEvent::LangChanged { code });
            ctx.request_repaint_after(Duration::from_millis(80));
        }
        if do_copy {
            ctx.copy_text(body_snapshot.clone());
            self.emit(BubbleEvent::Copy {
                text: body_snapshot.clone(),
            });
        }
        if do_replace {
            self.emit(BubbleEvent::Replace {
                text: body_snapshot,
            });
            self.emit(BubbleEvent::Closed);
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        } else if busy {
            ctx.request_repaint_after(Duration::from_millis(80));
        }
    }
}

impl Drop for AiBubbleApp {
    fn drop(&mut self) {
        self.emit(BubbleEvent::Closed);
    }
}

impl eframe::App for AiBubbleApp {
    fn raw_input_hook(&mut self, _ctx: &egui::Context, raw_input: &mut egui::RawInput) {
        vino_ui::input::faster_touchpad(raw_input);
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        self.show(ui);
    }
}

pub fn run() -> ExitCode {
    let store = SettingsStore::load();
    let theme_pref = store.get_str("theme", "dark");
    let state = Arc::new(Mutex::new(BubbleState::default()));

    // Read the first init line synchronously if available so we know initial position & title.
    let mut first_line = String::new();
    if io::stdin().read_line(&mut first_line).is_ok() {
        let trimmed = first_line.trim();
        if !trimmed.is_empty() {
            match serde_json::from_str::<BubbleCommand>(trimmed) {
                Ok(cmd) => {
                    if let Ok(mut st) = state.lock() {
                        st.apply(cmd);
                    }
                }
                Err(err) => eprintln!("[vinopop-gui] ai-bubble bad init command: {err}"),
            }
        }
    }

    let reader_state = Arc::clone(&state);
    std::thread::spawn(move || {
        let stdin = io::stdin();
        for line in stdin.lock().lines().map_while(Result::ok) {
            let trimmed = line.trim();
            if trimmed.is_empty() {
                continue;
            }
            match serde_json::from_str::<BubbleCommand>(trimmed) {
                Ok(cmd) => {
                    if let Ok(mut st) = reader_state.lock() {
                        let close = matches!(cmd, BubbleCommand::Close);
                        st.apply(cmd);
                        let ctx = st.egui_ctx.clone();
                        drop(st);
                        if let Some(c) = ctx {
                            c.request_repaint();
                        }
                        if close {
                            return;
                        }
                    }
                }
                Err(err) => eprintln!("[vinopop-gui] ai-bubble bad command: {err}"),
            }
        }
        if let Ok(mut st) = reader_state.lock() {
            st.should_close = true;
            let ctx = st.egui_ctx.clone();
            drop(st);
            if let Some(c) = ctx {
                c.request_repaint();
            }
        }
    });

    let (init_pos, win_title) = state
        .lock()
        .ok()
        .map(|s| (s.pos, s.title.clone()))
        .unwrap_or((None, "vinoPop AI".to_owned()));
    let app_title_bar = window::app_title_bar_unless(store.system_title_bar());
    let options = fixed_window_options(APP_ID, [520.0, 340.0], init_pos, app_title_bar);
    match eframe::run_native(
        &win_title,
        options,
        Box::new(move |cc| {
            install_theme(&cc.egui_ctx, &theme_pref);
            if let Ok(mut st) = state.lock() {
                st.egui_ctx = Some(cc.egui_ctx.clone());
            }
            let mut window = AiBubbleApp::with_theme(state, &theme_pref);
            window.chrome.app_title_bar = app_title_bar;
            Ok(Box::new(window))
        }),
    ) {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            eprintln!("[vinopop-gui] ai-bubble failed: {err}");
            ExitCode::FAILURE
        }
    }
}
