//! Floating AI Result Bubble (`ai-bubble`) built with VinoUI.
//!
//! Reads JSON-lines updates on stdin (`init`, `status`, `token`, `done`, `warn`, `close`)
//! and emits JSON-lines events on stdout (`copy`, `replace`, `lang_changed`, `closed`).

use std::io::{self, BufRead, Write};
use std::process::ExitCode;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use vino_ui::eframe::{self, egui};
use vino_ui::icons::Icon;
use vino_ui::theme;
use vino_ui::widgets::{self, Button, Tone};

use crate::state::{APP_ID, SettingsStore};
use crate::window_chrome::{floating_options, install_theme};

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
    pub finished_at: Option<Instant>,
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
            finished_at: None,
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
                self.finished_at = Some(Instant::now());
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
                self.finished_at = None;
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
}

impl AiBubbleApp {
    pub fn new(state: Arc<Mutex<BubbleState>>) -> Self {
        Self {
            state,
            emitted: Vec::new(),
            copied_feedback: false,
        }
    }

    fn emit(&mut self, ev: BubbleEvent) {
        if let Ok(line) = serde_json::to_string(&ev) {
            let mut out = io::stdout().lock();
            let _ = writeln!(out, "{line}");
            let _ = out.flush();
        }
        self.emitted.push(ev);
    }

    pub fn show(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        let p = theme::palette(&ctx);

        let esc = ctx.input(|i| i.key_pressed(egui::Key::Escape));
        let mut st = self.state.lock().unwrap();

        if st.should_close || esc {
            drop(st);
            self.emit(BubbleEvent::Closed);
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            return;
        }

        // Idle auto-dismiss 45s after completion if pointer is not over bubble.
        if let Some(done_at) = st.finished_at
            && done_at.elapsed() >= Duration::from_secs(45)
            && !ctx.input(|i| i.pointer.has_pointer())
        {
            drop(st);
            self.emit(BubbleEvent::Closed);
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            return;
        }

        let mut do_copy = false;
        let mut do_replace = false;
        let mut do_close = false;
        let mut new_lang: Option<String> = None;

        egui::CentralPanel::default()
            .frame(
                egui::Frame::NONE
                    .fill(p.surface)
                    .stroke(egui::Stroke::new(1.0, p.rule_strong))
                    .corner_radius(10.0)
                    .inner_margin(egui::Margin::same(12)),
            )
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    widgets::window_title(ui, &st.title, p.text);
                    if st.busy {
                        ui.add_space(4.0);
                        widgets::spinner(ui);
                    }
                    if !st.languages.is_empty() {
                        ui.add_space(6.0);
                        let labels: Vec<&str> =
                            st.languages.iter().map(|(_, name)| name.as_str()).collect();
                        let mut idx = st.selected_lang_idx;
                        let combo_resp = crate::window_chrome::combo_list(
                            ui,
                            "translate_lang",
                            &mut idx,
                            &labels,
                            130.0,
                        );
                        ui.ctx().accesskit_node_builder(combo_resp.id, |b| {
                            b.set_label("Target language");
                        });
                        if combo_resp.changed() {
                            st.selected_lang_idx = idx;
                            if let Some((code, _)) = st.languages.get(idx) {
                                new_lang = Some(code.clone());
                            }
                        }
                    }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if widgets::icon_button(
                            ui,
                            vino_ui::ButtonKind::Ghost,
                            Icon::Close,
                            "Close",
                        )
                        .clicked()
                        {
                            do_close = true;
                        }
                        if st.can_replace
                            && !st.body.is_empty()
                            && ui.add(Button::primary("Replace").small()).clicked()
                        {
                            do_replace = true;
                        }
                        if !st.body.is_empty() {
                            let label = if self.copied_feedback {
                                "Copied"
                            } else {
                                "Copy"
                            };
                            if ui
                                .add(Button::secondary(label).icon(Icon::Copy).small())
                                .clicked()
                            {
                                do_copy = true;
                                self.copied_feedback = true;
                            }
                        }
                    });
                });

                ui.add_space(8.0);
                if let Some(ref warn) = st.warning {
                    widgets::banner(ui, Tone::Warn, warn, |_| {});
                    ui.add_space(6.0);
                }

                egui::ScrollArea::vertical()
                    .max_height(360.0)
                    .show(ui, |ui| {
                        if st.busy && !st.status.is_empty() {
                            widgets::small(ui, &st.status);
                            if !st.body.is_empty() {
                                ui.add_space(4.0);
                            }
                        }
                        if !st.body.is_empty() {
                            let mut text = st.body.clone();
                            ui.add(
                                egui::TextEdit::multiline(&mut text)
                                    .frame(egui::Frame::NONE)
                                    .desired_width(f32::INFINITY)
                                    .interactive(false),
                            );
                        }
                    });
            });

        let body_snapshot = st.body.clone();
        let busy = st.busy;
        let remaining_idle = st
            .finished_at
            .map(|t| Duration::from_secs(45).saturating_sub(t.elapsed()));
        drop(st);

        if let Some(code) = new_lang {
            self.copied_feedback = false;
            self.emit(BubbleEvent::LangChanged { code });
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
        } else if do_close {
            self.emit(BubbleEvent::Closed);
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        } else if busy {
            ctx.request_repaint_after(Duration::from_millis(80));
        } else if let Some(wait) = remaining_idle {
            ctx.request_repaint_after(wait.max(Duration::from_millis(250)));
        }
    }
}

impl eframe::App for AiBubbleApp {
    fn clear_color(&self, _visuals: &egui::Visuals) -> [f32; 4] {
        [0.0, 0.0, 0.0, 0.0]
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        self.show(ui);
    }
}

pub fn run() -> ExitCode {
    let store = SettingsStore::load();
    let theme_pref = store.get_str("theme", "dark");
    let state = Arc::new(Mutex::new(BubbleState::default()));

    // Read the first init line synchronously if available so we know initial position.
    let mut first_line = String::new();
    if io::stdin().read_line(&mut first_line).is_ok()
        && let Ok(cmd) = serde_json::from_str::<BubbleCommand>(first_line.trim())
        && let Ok(mut st) = state.lock()
    {
        st.apply(cmd);
    }

    let reader_state = Arc::clone(&state);
    std::thread::spawn(move || {
        let stdin = io::stdin();
        for line in stdin.lock().lines().map_while(Result::ok) {
            let trimmed = line.trim();
            if trimmed.is_empty() {
                continue;
            }
            if let Ok(cmd) = serde_json::from_str::<BubbleCommand>(trimmed)
                && let Ok(mut st) = reader_state.lock()
            {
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
        if let Ok(mut st) = reader_state.lock() {
            st.should_close = true;
            let ctx = st.egui_ctx.clone();
            drop(st);
            if let Some(c) = ctx {
                c.request_repaint();
            }
        }
    });

    let init_pos = state.lock().ok().and_then(|s| s.pos);
    let options = floating_options(APP_ID, [460.0, 260.0], init_pos, false);
    match eframe::run_native(
        "vinoPop AI",
        options,
        Box::new(move |cc| {
            install_theme(&cc.egui_ctx, &theme_pref);
            if let Ok(mut st) = state.lock() {
                st.egui_ctx = Some(cc.egui_ctx.clone());
            }
            Ok(Box::new(AiBubbleApp::new(state)))
        }),
    ) {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            eprintln!("[vinopop-gui] ai-bubble failed: {err}");
            ExitCode::FAILURE
        }
    }
}
