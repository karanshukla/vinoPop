//! Clipboard history & Snippets picker (`clipboard`) built with VinoUI.
//!
//! Reads a JSON snapshot of history + snippets on stdin and emits the chosen
//! action JSON on stdout (`paste_history`, `paste_snippet`, `pin`, `delete_history`,
//! `save_snippet`, `delete_snippet`, `cancel`).

use std::io::{self, Read, Write};
use std::process::ExitCode;

use serde::{Deserialize, Serialize};
use vino_ui::a11y;
use vino_ui::eframe::{self, egui};
use vino_ui::icons::Icon;
use vino_ui::widgets::{self, Button, Dialog, Row, TextField};
use vino_ui::{logo, theme, window};

use crate::state::{APP_ID, SettingsStore};
use crate::window_chrome::{ChromeState, install_theme, standard_options};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HistoryItem {
    pub id: String,
    #[serde(default)]
    pub kind: String,
    #[serde(default)]
    pub text: String,
    #[serde(default)]
    pub preview: String,
    #[serde(default)]
    pub timestamp: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SnippetItem {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub body: String,
    #[serde(default)]
    pub trigger: String,
    #[serde(default)]
    pub category: String,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct ClipboardPayload {
    #[serde(default)]
    pub history: Vec<HistoryItem>,
    #[serde(default)]
    pub snippets: Vec<SnippetItem>,
    #[serde(default)]
    pub initial_tab: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(tag = "action", rename_all = "snake_case")]
pub enum ClipboardAction {
    PasteHistory {
        id: String,
    },
    PasteSnippet {
        id: String,
    },
    PinHistory {
        id: String,
    },
    DeleteHistory {
        id: String,
    },
    SaveSnippet {
        id: Option<String>,
        name: String,
        body: String,
        trigger: String,
        category: String,
    },
    DeleteSnippet {
        id: String,
    },
    Cancel,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ClipboardTab {
    Recent,
    Snippets,
}

struct SnippetEditor {
    id: Option<String>,
    name: String,
    trigger: String,
    category: String,
    body: String,
}

pub struct ClipboardWindow {
    pub tab: ClipboardTab,
    pub history: Vec<HistoryItem>,
    pub snippets: Vec<SnippetItem>,
    pub search: String,
    pub selected_idx: usize,
    pub result: Option<ClipboardAction>,
    chrome: ChromeState,
    editor: Option<SnippetEditor>,
    show_guide: bool,
    confirm_delete_history: Option<String>,
    confirm_delete_snippet: Option<String>,
}

impl ClipboardWindow {
    pub fn new(payload: ClipboardPayload, _theme_pref: &str) -> Self {
        let tab = if payload
            .initial_tab
            .as_deref()
            .is_some_and(|t| t.eq_ignore_ascii_case("snippets"))
        {
            ClipboardTab::Snippets
        } else {
            ClipboardTab::Recent
        };
        Self {
            tab,
            history: payload.history,
            snippets: payload.snippets,
            search: String::new(),
            selected_idx: 0,
            result: None,
            chrome: ChromeState::new(),
            editor: None,
            show_guide: false,
            confirm_delete_history: None,
            confirm_delete_snippet: None,
        }
    }

    fn finish(&mut self, ctx: &egui::Context, action: ClipboardAction) {
        if let Ok(line) = serde_json::to_string(&action) {
            let mut out = io::stdout().lock();
            let _ = writeln!(out, "{line}");
            let _ = out.flush();
        }
        self.result = Some(action);
        ctx.send_viewport_cmd(egui::ViewportCommand::Close);
    }

    pub fn show(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        self.chrome.sync_on_focus(&ctx);
        let p = theme::palette(&ctx);

        let (esc, ctrl_tab, up_key, down_key, enter_key) = ctx.input(|i| {
            (
                i.key_pressed(egui::Key::Escape),
                i.key_pressed(egui::Key::Tab) && i.modifiers.ctrl,
                i.key_pressed(egui::Key::ArrowUp),
                i.key_pressed(egui::Key::ArrowDown),
                i.key_pressed(egui::Key::Enter),
            )
        });

        if esc {
            if self.editor.is_some() {
                self.editor = None;
                return;
            }
            if self.show_guide {
                self.show_guide = false;
                return;
            }
            if self.confirm_delete_history.is_some() || self.confirm_delete_snippet.is_some() {
                self.confirm_delete_history = None;
                self.confirm_delete_snippet = None;
                return;
            }
            if !self.search.is_empty() {
                self.search.clear();
                self.selected_idx = 0;
                return;
            }
            self.finish(&ctx, ClipboardAction::Cancel);
            return;
        }
        let modal_open = self.editor.is_some() || self.show_guide;
        let mut list_keys_active = !modal_open && ctx.memory(|m| m.focused().is_none());
        if ctrl_tab && !modal_open {
            self.tab = match self.tab {
                ClipboardTab::Recent => ClipboardTab::Snippets,
                ClipboardTab::Snippets => ClipboardTab::Recent,
            };
            self.selected_idx = 0;
            self.confirm_delete_history = None;
            self.confirm_delete_snippet = None;
        }

        let hdr = self.chrome.header_colors(&ctx);
        egui::Panel::top("clipboard_header")
            .frame(widgets::header_frame(hdr, p))
            .show(ui, |ui| {
                if self.chrome.app_title_bar {
                    window::drag(ui, ui.clip_rect(), "header");
                }
                ui.horizontal(|ui| {
                    logo::pop(ui, 20.0);
                    ui.add_space(6.0);
                    widgets::window_title(ui, "Clipboard & Snippets", hdr.text);
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if self.chrome.app_title_bar {
                            ui.allocate_ui_with_layout(
                                egui::vec2(window::controls_width(), window::BUTTON),
                                egui::Layout::right_to_left(egui::Align::Center),
                                window::controls,
                            );
                            ui.add_space(6.0);
                        }
                        if ui.add(Button::ghost("Guide").small()).clicked() {
                            self.show_guide = !self.show_guide;
                        }
                        if ui
                            .add(Button::tonal("New snippet").icon(Icon::Plus).small())
                            .clicked()
                        {
                            self.editor = Some(SnippetEditor {
                                id: None,
                                name: String::new(),
                                trigger: String::new(),
                                category: String::new(),
                                body: String::new(),
                            });
                        }
                    });
                });
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    ui.horizontal(|ui| {
                        a11y::tab_list(ui, "Clipboard tabs");
                        if widgets::tab(ui, "Recent", self.tab == ClipboardTab::Recent, true, hdr)
                            .clicked()
                        {
                            self.tab = ClipboardTab::Recent;
                            self.selected_idx = 0;
                            self.confirm_delete_history = None;
                            self.confirm_delete_snippet = None;
                        }
                        if widgets::tab(
                            ui,
                            "Snippets",
                            self.tab == ClipboardTab::Snippets,
                            true,
                            hdr,
                        )
                        .clicked()
                        {
                            self.tab = ClipboardTab::Snippets;
                            self.selected_idx = 0;
                            self.confirm_delete_history = None;
                            self.confirm_delete_snippet = None;
                        }
                    });
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let search = widgets::search_field(
                            ui,
                            &mut self.search,
                            "Filter…",
                            "Filter clipboard",
                            220.0,
                        );
                        if search.changed() {
                            self.selected_idx = 0;
                        }
                        // Enter leaves the field: it pastes the top match.
                        list_keys_active |= !modal_open && search.lost_focus();
                    });
                });
            });

        let q = self.search.trim().to_ascii_lowercase();
        let mut action_to_emit: Option<ClipboardAction> = None;

        egui::CentralPanel::default()
            .frame(
                egui::Frame::NONE
                    .fill(p.bg)
                    .inner_margin(egui::Margin::same(16)),
            )
            .show(ui, |ui| {
                egui::ScrollArea::vertical().show(ui, |ui| match self.tab {
                    ClipboardTab::Recent => {
                        let filtered: Vec<HistoryItem> = self
                            .history
                            .iter()
                            .filter(|item| {
                                q.is_empty()
                                    || item.preview.to_ascii_lowercase().contains(&q)
                                    || item.text.to_ascii_lowercase().contains(&q)
                            })
                            .cloned()
                            .collect();
                        if filtered.is_empty() {
                            let msg = if q.is_empty() {
                                "No recent clipboard items.".to_owned()
                            } else {
                                format!("No matches for \"{}\".", self.search.trim())
                            };
                            widgets::empty_state(ui, &msg, |_| {});
                            return;
                        }
                        self.selected_idx = self.selected_idx.min(filtered.len() - 1);
                        if !modal_open {
                            if down_key {
                                self.selected_idx = (self.selected_idx + 1).min(filtered.len() - 1);
                            }
                            if up_key && self.selected_idx > 0 {
                                self.selected_idx -= 1;
                            }
                            if enter_key
                                && list_keys_active
                                && let Some(item) = filtered.get(self.selected_idx)
                            {
                                action_to_emit = Some(ClipboardAction::PasteHistory {
                                    id: item.id.clone(),
                                });
                            }
                        }

                        let mut confirm_history = self.confirm_delete_history.clone();
                        widgets::group(ui, |ui| {
                            for (i, item) in filtered.iter().enumerate() {
                                let label = if item.preview.is_empty() {
                                    &item.text
                                } else {
                                    &item.preview
                                };
                                let title = truncate_one_line(label, 68);
                                let selected = i == self.selected_idx;
                                let confirming = self.confirm_delete_history.as_deref()
                                    == Some(item.id.as_str());
                                let row = if confirming {
                                    Row::new(&title)
                                        .help("This clipboard entry will be permanently removed.")
                                        .tint(p.error_tint)
                                        .tone(vino_ui::Tone::Error)
                                } else {
                                    Row::new(&title).help(&item.timestamp)
                                };
                                row.show(ui, |ui, _| {
                                    crate::controls::in_order(ui, |ui| {
                                        if confirming {
                                            if a11y::for_what(
                                                ui.add(Button::destructive("Delete").small()),
                                                &title,
                                            )
                                            .clicked()
                                            {
                                                action_to_emit =
                                                    Some(ClipboardAction::DeleteHistory {
                                                        id: item.id.clone(),
                                                    });
                                                confirm_history = None;
                                            }
                                            if ui.add(Button::ghost("Cancel").small()).clicked() {
                                                confirm_history = None;
                                            }
                                            return;
                                        }
                                        let paste_btn = if selected {
                                            Button::primary("Paste").small()
                                        } else {
                                            Button::secondary("Paste").small()
                                        };
                                        if a11y::for_what(ui.add(paste_btn), &title).clicked() {
                                            action_to_emit = Some(ClipboardAction::PasteHistory {
                                                id: item.id.clone(),
                                            });
                                        }
                                        if a11y::for_what(
                                            widgets::icon_button(
                                                ui,
                                                vino_ui::ButtonKind::Ghost,
                                                Icon::Pin,
                                                "Pin as snippet",
                                            ),
                                            &title,
                                        )
                                        .clicked()
                                        {
                                            action_to_emit = Some(ClipboardAction::PinHistory {
                                                id: item.id.clone(),
                                            });
                                        }
                                        if a11y::for_what(
                                            widgets::icon_button(
                                                ui,
                                                vino_ui::ButtonKind::Ghost,
                                                Icon::Trash,
                                                "Delete",
                                            ),
                                            &title,
                                        )
                                        .clicked()
                                        {
                                            confirm_history = Some(item.id.clone());
                                        }
                                    });
                                });
                            }
                        });
                        self.confirm_delete_history = confirm_history;
                    }
                    ClipboardTab::Snippets => {
                        let filtered: Vec<SnippetItem> = self
                            .snippets
                            .iter()
                            .filter(|s| {
                                q.is_empty()
                                    || s.name.to_ascii_lowercase().contains(&q)
                                    || s.body.to_ascii_lowercase().contains(&q)
                                    || s.trigger.to_ascii_lowercase().contains(&q)
                                    || s.category.to_ascii_lowercase().contains(&q)
                            })
                            .cloned()
                            .collect();
                        if filtered.is_empty() {
                            let msg = if q.is_empty() {
                                "No snippets yet. Pin a clipboard item or click New snippet."
                                    .to_owned()
                            } else {
                                format!("No matches for \"{}\".", self.search.trim())
                            };
                            widgets::empty_state(ui, &msg, |_| {});
                            return;
                        }
                        self.selected_idx = self.selected_idx.min(filtered.len() - 1);
                        if !modal_open {
                            if down_key {
                                self.selected_idx = (self.selected_idx + 1).min(filtered.len() - 1);
                            }
                            if up_key && self.selected_idx > 0 {
                                self.selected_idx -= 1;
                            }
                            if enter_key
                                && list_keys_active
                                && let Some(item) = filtered.get(self.selected_idx)
                            {
                                action_to_emit = Some(ClipboardAction::PasteSnippet {
                                    id: item.id.clone(),
                                });
                            }
                        }

                        let mut confirm_snippet = self.confirm_delete_snippet.clone();
                        widgets::group(ui, |ui| {
                            for (i, snip) in filtered.iter().enumerate() {
                                let help = truncate_one_line(&snip.body, 72);
                                let selected = i == self.selected_idx;
                                let confirming = self.confirm_delete_snippet.as_deref()
                                    == Some(snip.id.as_str());
                                let row = if confirming {
                                    Row::new(&snip.name)
                                        .help("This snippet will be permanently deleted.")
                                        .tint(p.error_tint)
                                        .tone(vino_ui::Tone::Error)
                                } else {
                                    Row::new(&snip.name).help(&help)
                                };
                                row.show(ui, |ui, _| {
                                    crate::controls::in_order(ui, |ui| {
                                        if confirming {
                                            if a11y::for_what(
                                                ui.add(Button::destructive("Delete").small()),
                                                &snip.name,
                                            )
                                            .clicked()
                                            {
                                                action_to_emit =
                                                    Some(ClipboardAction::DeleteSnippet {
                                                        id: snip.id.clone(),
                                                    });
                                                confirm_snippet = None;
                                            }
                                            if ui.add(Button::ghost("Cancel").small()).clicked() {
                                                confirm_snippet = None;
                                            }
                                            return;
                                        }
                                        if !snip.trigger.is_empty() {
                                            widgets::tag(ui, vino_ui::Tone::Neutral, &snip.trigger);
                                        }
                                        let paste_btn = if selected {
                                            Button::primary("Paste").small()
                                        } else {
                                            Button::secondary("Paste").small()
                                        };
                                        if a11y::for_what(ui.add(paste_btn), &snip.name).clicked() {
                                            action_to_emit = Some(ClipboardAction::PasteSnippet {
                                                id: snip.id.clone(),
                                            });
                                        }
                                        if a11y::for_what(
                                            widgets::icon_button(
                                                ui,
                                                vino_ui::ButtonKind::Ghost,
                                                Icon::Edit,
                                                "Edit snippet",
                                            ),
                                            &snip.name,
                                        )
                                        .clicked()
                                        {
                                            self.editor = Some(SnippetEditor {
                                                id: Some(snip.id.clone()),
                                                name: snip.name.clone(),
                                                trigger: snip.trigger.clone(),
                                                category: snip.category.clone(),
                                                body: snip.body.clone(),
                                            });
                                        }
                                        if a11y::for_what(
                                            widgets::icon_button(
                                                ui,
                                                vino_ui::ButtonKind::Ghost,
                                                Icon::Trash,
                                                "Delete snippet",
                                            ),
                                            &snip.name,
                                        )
                                        .clicked()
                                        {
                                            confirm_snippet = Some(snip.id.clone());
                                        }
                                    });
                                });
                            }
                        });
                        self.confirm_delete_snippet = confirm_snippet;
                    }
                });
            });

        self.show_editor_modal(&ctx, &mut action_to_emit);
        self.show_guide_modal(&ctx);

        if let Some(action) = action_to_emit {
            self.finish(&ctx, action);
        }

        if self.chrome.app_title_bar {
            window::edges(ui);
        }
    }

    fn show_editor_modal(&mut self, ctx: &egui::Context, action_out: &mut Option<ClipboardAction>) {
        let Some(ed) = self.editor.as_mut() else {
            return;
        };
        let title = if ed.id.is_some() {
            "Edit snippet"
        } else {
            "New snippet"
        };
        let shown = Dialog::new(title)
            .width(480.0)
            .holds_work()
            .show(ctx, |ui| {
                widgets::group(ui, |ui| {
                    Row::new("Name").show(ui, |ui, named| {
                        named(ui.add(widgets::field(&mut ed.name, "Email sign-off", 240.0)));
                    });
                    Row::new("Trigger").show(ui, |ui, named| {
                        named(ui.add(widgets::field(&mut ed.trigger, ";sig", 160.0)));
                    });
                    Row::new("Category").show(ui, |ui, named| {
                        named(ui.add(widgets::field(&mut ed.category, "Work", 160.0)));
                    });
                });
                widgets::small(ui, "Body");
                TextField::new(&mut ed.body)
                    .name("Body")
                    .mono()
                    .rows(7)
                    .show(ui);
                ui.horizontal_wrapped(|ui| {
                    for ph in ["{date}", "{time}", "{clipboard}", "{cursor}", "{ask:Name}"] {
                        if ui.add(Button::secondary(ph).small()).clicked() {
                            ed.body.push_str(ph);
                        }
                    }
                });
                let can_save = !ed.name.trim().is_empty() || !ed.body.trim().is_empty();
                widgets::dialog_actions(ui, |ui| {
                    let save = ui.add_enabled(can_save, Button::primary("Save")).clicked();
                    (save, ui.add(Button::ghost("Cancel")).clicked())
                })
            });
        let (save, cancel) = shown.inner;

        if save {
            if let Some(e) = self.editor.take() {
                *action_out = Some(ClipboardAction::SaveSnippet {
                    id: e.id,
                    name: e.name,
                    body: e.body,
                    trigger: e.trigger,
                    category: e.category,
                });
            }
        } else if cancel || shown.closed {
            self.editor = None;
        }
    }

    fn show_guide_modal(&mut self, ctx: &egui::Context) {
        if !self.show_guide {
            return;
        }
        let shown = Dialog::new("Snippet placeholders")
            .width(460.0)
            .show(ctx, |ui| {
                let items = [
                    ("{date}", "Current date (YYYY-MM-DD)"),
                    ("{time}", "Current time (HH:MM)"),
                    ("{clipboard}", "Current clipboard contents"),
                    ("{cursor}", "Place the cursor here after pasting"),
                    ("{var:name}", "Expand a custom snippet variable"),
                    ("{ask:Label}", "Prompt for a value when pasting"),
                    (
                        "{shell:cmd}",
                        "Run a shell command (if enabled in Settings)",
                    ),
                ];
                widgets::group(ui, |ui| {
                    for (token, desc) in items {
                        Row::new(token).help(desc).show(ui, |_ui, _| {});
                    }
                });
                widgets::dialog_actions(ui, |ui| ui.add(Button::secondary("Close")).clicked())
            });
        self.show_guide = !(shown.inner || shown.closed);
    }
}

fn truncate_one_line(s: &str, max_chars: usize) -> String {
    let clean: String = s.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut chars = clean.chars();
    let head: String = chars.by_ref().take(max_chars).collect();
    if chars.next().is_some() {
        format!("{head}…")
    } else {
        head
    }
}

impl eframe::App for ClipboardWindow {
    fn raw_input_hook(&mut self, _ctx: &egui::Context, raw_input: &mut egui::RawInput) {
        vino_ui::input::faster_touchpad(raw_input);
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        self.show(ui);
    }
}

pub fn run() -> ExitCode {
    let store = SettingsStore::load();
    let theme_pref = store.theme_pref();
    let mut buf = String::new();
    let _ = io::stdin().read_to_string(&mut buf);
    let payload: ClipboardPayload = serde_json::from_str(&buf).unwrap_or_default();
    let app_title_bar = window::app_title_bar_unless(store.system_title_bar());
    let options = standard_options(APP_ID, [600.0, 540.0], [360.0, 320.0], app_title_bar);
    match eframe::run_native(
        "vinoPop Clipboard",
        options,
        Box::new(move |cc| {
            install_theme(&cc.egui_ctx, &theme_pref);
            let mut window = ClipboardWindow::new(payload, &theme_pref);
            window.chrome.app_title_bar = app_title_bar;
            Ok(Box::new(window))
        }),
    ) {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            eprintln!("[vinopop-gui] clipboard picker failed: {err}");
            ExitCode::FAILURE
        }
    }
}
