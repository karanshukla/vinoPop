//! First-run setup window (`onboarding`) following VinoUI DESIGN.md principles:
//! concise, concrete choices (offline AI model download, open plugins, don't show again).

use std::io::{self, Write};
use std::process::{Command, ExitCode};

use serde::Serialize;
use vino_ui::eframe::{self, egui};
use vino_ui::icons::Icon;
use vino_ui::widgets::{self, Button, Row};
use vino_ui::{logo, theme, window};

use crate::state::{APP_ID, SettingsStore, trigger_daemon};
use crate::window_chrome::{ChromeState, install_theme, standard_options};

#[derive(Debug, Clone, Serialize)]
struct OnboardingOutcome {
    download_model: bool,
    open_plugins: bool,
}

pub struct OnboardingWindow {
    pub store: SettingsStore,
    pub download_ai: bool,
    pub dont_show_again: bool,
    chrome: ChromeState,
    open_plugins_requested: bool,
}

impl OnboardingWindow {
    pub fn new(store: SettingsStore) -> Self {
        let theme_pref = store.get_str("theme", "dark");
        let download_ai = store.get_bool("ai_prefetch_model", false);
        Self {
            store,
            download_ai,
            dont_show_again: true,
            chrome: ChromeState::new(&theme_pref),
            open_plugins_requested: false,
        }
    }

    pub fn show(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        self.chrome.sync_on_focus(&ctx);
        let p = theme::palette(&ctx);

        if self.chrome.app_title_bar {
            window::bar(
                ui,
                widgets::content_inset(ctx.content_rect().width()),
                |ui| {
                    widgets::window_title(ui, "Welcome to vinoPop", p.text);
                },
                |_ui| {},
            );
        }

        let mut finish = false;
        let esc = ctx.input(|i| i.key_pressed(egui::Key::Escape));

        egui::CentralPanel::default()
            .frame(egui::Frame::NONE.fill(p.bg).inner_margin(egui::Margin::same(28)))
            .show(ui, |ui| {
                widgets::page_scroll(ui, "Welcome to vinoPop", widgets::CONTENT_MAX, |ui| {
                    ui.horizontal(|ui| {
                        logo::pop(ui, 36.0);
                        ui.add_space(10.0);
                        ui.vertical(|ui| {
                            widgets::title(ui, "Welcome to vinoPop");
                            widgets::small(
                                ui,
                                "Select text anywhere to run quick actions, snippets, and offline AI.",
                            );
                        });
                    });
                    ui.add_space(16.0);

                    widgets::group_label(ui, "Quick start");
                    widgets::group(ui, |ui| {
                        let hotkey = self.store.get_str("hotkey", "super+shift+y");
                        Row::new("Popup shortcut")
                            .help("Highlight text, or press your shortcut anytime.")
                            .show(ui, |ui, _| {
                                if !hotkey.is_empty() {
                                    widgets::keys(ui, &hotkey);
                                }
                            });
                        let clip_hk = self.store.get_str("clipboard_hotkey", "super+shift+v");
                        Row::new("Clipboard & Snippets")
                            .help("Open recent copies and reusable text snippets.")
                            .show(ui, |ui, _| {
                                if !clip_hk.is_empty() {
                                    widgets::keys(ui, &clip_hk);
                                }
                            });
                        Row::new("Offline AI model")
                            .help("Download the local OpenVINO model in the background for Summarize, Rewrite, and Translate.")
                            .show(ui, |ui, _| {
                                widgets::switch(ui, &mut self.download_ai, "Offline AI model");
                            });
                        Row::new("Plugins & custom buttons")
                            .help("Install bundled actions or build custom buttons.")
                            .show(ui, |ui, _| {
                                if ui
                                    .add(Button::secondary("Open Plugins").icon(Icon::Integration).small())
                                    .clicked()
                                {
                                    self.open_plugins_requested = true;
                                    if let Ok(exe) = std::env::current_exe() {
                                        std::thread::spawn(move || {
                                            let _ = Command::new(exe).arg("plugins").status();
                                        });
                                    }
                                }
                            });
                    });

                    ui.add_space(14.0);
                    ui.horizontal(|ui| {
                        widgets::switch(ui, &mut self.dont_show_again, "Don't show this again");
                        ui.label("Don't show this again");
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if ui.add(Button::primary("Get started")).clicked() {
                                finish = true;
                            }
                        });
                    });
                });
            });

        if finish || esc {
            self.store.set_bool("ai_prefetch_model", self.download_ai);
            self.store.set_bool("ai_prefetch_asked", true);
            self.store
                .set_bool("show_welcome_dialog", !self.dont_show_again);
            let _ = self.store.save();
            trigger_daemon("reload-settings");
            let outcome = OnboardingOutcome {
                download_model: self.download_ai,
                open_plugins: self.open_plugins_requested,
            };
            if let Ok(line) = serde_json::to_string(&outcome) {
                let mut out = io::stdout().lock();
                let _ = writeln!(out, "{line}");
                let _ = out.flush();
            }
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }

        if self.chrome.app_title_bar {
            window::edges(ui);
        }
    }
}

impl eframe::App for OnboardingWindow {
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
    let app_title_bar = window::app_title_bar();
    let options = standard_options(APP_ID, [640.0, 480.0], [360.0, 320.0], app_title_bar);
    match eframe::run_native(
        "Welcome to vinoPop",
        options,
        Box::new(move |cc| {
            install_theme(&cc.egui_ctx, &theme_pref);
            Ok(Box::new(OnboardingWindow::new(store)))
        }),
    ) {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            eprintln!("[vinopop-gui] onboarding failed: {err}");
            ExitCode::FAILURE
        }
    }
}
