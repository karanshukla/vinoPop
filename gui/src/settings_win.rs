//! Settings window for vinoPop, built with VinoUI (`vino-user-interface`).
//!
//! Reads and writes `~/.config/vinopop/settings.json` directly, applies changes
//! immediately (signaling the running daemon via `vinopop --trigger reload-settings`),
//! and includes the shared VinoUI About + Updates page.

use std::collections::BTreeMap;
use std::fs;
use std::process::{Command, ExitCode};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use vino_ui::a11y;
use vino_ui::eframe::{self, egui};
use vino_ui::icons::Icon;
use vino_ui::widgets::{
    self, Button, ChipKind, Column, Dialog, Edge, Row, Slider, TextField, Tone,
};
use vino_ui::{App as VinoApp, logo, theme, update, window};

use crate::state::{
    self, APP_ID, SettingsStore, autostart_exec, autostart_file_path, data_dir, dir_size_bytes,
    format_bytes, launcher_argv, log_file_path, open_with_xdg, trigger_daemon,
};
use crate::window_chrome::{
    ChromeState, apply_theme_pref, combo_list, install_theme, standard_options,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SettingsPage {
    Activation,
    Clipboard,
    Filters,
    Plugins,
    SearchTerminal,
    Advanced,
    Debug,
    Appearance,
    About,
}

impl SettingsPage {
    pub const ALL: [SettingsPage; 9] = [
        SettingsPage::Activation,
        SettingsPage::Clipboard,
        SettingsPage::Filters,
        SettingsPage::Plugins,
        SettingsPage::SearchTerminal,
        SettingsPage::Advanced,
        SettingsPage::Debug,
        SettingsPage::Appearance,
        SettingsPage::About,
    ];

    const MAIN: [SettingsPage; 7] = [
        SettingsPage::Activation,
        SettingsPage::Clipboard,
        SettingsPage::Filters,
        SettingsPage::Plugins,
        SettingsPage::SearchTerminal,
        SettingsPage::Advanced,
        SettingsPage::Debug,
    ];

    const FOOTER: [SettingsPage; 2] = [SettingsPage::Appearance, SettingsPage::About];

    pub fn parse(name: &str) -> Option<Self> {
        match name.trim().to_ascii_lowercase().as_str() {
            "activation" | "general" | "hotkeys" => Some(Self::Activation),
            "appearance" | "look" | "theme" => Some(Self::Appearance),
            "clipboard" | "snippets" => Some(Self::Clipboard),
            "filters" | "blocklist" => Some(Self::Filters),
            "plugins" => Some(Self::Plugins),
            "search" | "terminal" | "search-terminal" => Some(Self::SearchTerminal),
            "advanced" | "ai" => Some(Self::Advanced),
            "debug" | "diagnostics" => Some(Self::Debug),
            "about" => Some(Self::About),
            _ => None,
        }
    }

    pub fn title(self) -> &'static str {
        match self {
            Self::Activation => "Activation",
            Self::Appearance => "Appearance",
            Self::Clipboard => "Clipboard & Snippets",
            Self::Filters => "Filters",
            Self::Plugins => "Plugins",
            Self::SearchTerminal => "Search & Terminal",
            Self::Advanced => "Advanced",
            Self::Debug => "Debug",
            Self::About => vino_ui::about::TITLE,
        }
    }

    pub fn icon(self) -> Icon {
        match self {
            Self::Activation => Icon::Keyboard,
            Self::Appearance => Icon::Palette,
            Self::Clipboard => Icon::Clipboard,
            Self::Filters => Icon::Filter,
            Self::Plugins => Icon::Integration,
            Self::SearchTerminal => Icon::Terminal,
            Self::Advanced => Icon::Sparkles,
            Self::Debug => Icon::Flask,
            Self::About => Icon::Info,
        }
    }

    fn max_width(self) -> f32 {
        match self {
            Self::About | Self::Plugins | Self::Filters => widgets::CONTENT_MAX,
            _ => widgets::WIDE_MAX,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum TextModalKind {
    Blocklist,
    TriggerBlocklist,
    SnippetVariables,
}

struct TextModal {
    kind: TextModalKind,
    title: &'static str,
    help: &'static str,
    buffer: String,
}

pub struct SettingsWindow {
    pub page: SettingsPage,
    pub store: SettingsStore,
    chrome: ChromeState,
    updater: update::Updater,
    autostart: bool,
    recording_key: Option<&'static str>,
    editing_hotkey: Option<(&'static str, String)>,
    confirm_reset: bool,
    confirm_delete_models: bool,
    models_size_label: String,
    modal: Option<TextModal>,
    doctor_output: Arc<Mutex<Option<String>>>,
    doctor_loading: Arc<Mutex<bool>>,
    status_toast: Option<(Tone, String)>,
    /// When to tell the daemon about saved changes: each signal starts a
    /// process, and a dragged slider saves on every frame.
    notify_at: Option<Instant>,
}

const NOTIFY_DELAY: Duration = Duration::from_millis(250);

fn make_updater() -> update::Updater {
    let updater = update::Updater::new(VinoApp::Pop, state::app_version());
    if let Some(home) = std::env::var_os("HOME") {
        let upgrade = std::path::PathBuf::from(home).join(".local/bin/vinopop-upgrade");
        if upgrade.is_file() {
            return updater.with_command([upgrade.to_string_lossy().into_owned()]);
        }
    }
    updater
}

impl SettingsWindow {
    pub fn new(page: Option<SettingsPage>, store: SettingsStore) -> Self {
        let autostart = autostart_file_path().is_file();
        let models_bytes = dir_size_bytes(&data_dir().join("models"));
        let models_size_label = if models_bytes == 0 {
            "No offline AI models downloaded.".to_owned()
        } else {
            format!("{} downloaded in local cache.", format_bytes(models_bytes))
        };
        Self {
            page: page.unwrap_or(SettingsPage::Activation),
            store,
            chrome: ChromeState::new(),
            updater: make_updater(),
            autostart,
            recording_key: None,
            editing_hotkey: None,
            confirm_reset: false,
            confirm_delete_models: false,
            models_size_label,
            modal: None,
            doctor_output: Arc::new(Mutex::new(None)),
            doctor_loading: Arc::new(Mutex::new(false)),
            status_toast: None,
            notify_at: None,
        }
    }

    fn save_and_notify(&mut self) {
        match self.store.save() {
            Ok(()) => self.notify_at = Some(Instant::now() + NOTIFY_DELAY),
            Err(err) => {
                self.status_toast = Some((Tone::Error, format!("Could not save settings: {err}")));
            }
        }
    }

    fn notify_daemon_when_due(&mut self, ctx: &egui::Context) {
        let Some(at) = self.notify_at else {
            return;
        };
        let wait = at.saturating_duration_since(Instant::now());
        if wait.is_zero() {
            self.notify_at = None;
            trigger_daemon("reload-settings");
        } else {
            ctx.request_repaint_after(wait);
        }
    }

    fn launch_plugins(&self, tab: &str) {
        if let Ok(exe) = std::env::current_exe() {
            let tab = tab.to_owned();
            std::thread::spawn(move || {
                let _ = Command::new(exe).args(["plugins", "--tab", &tab]).status();
            });
        }
    }

    fn launch_onboarding(&self) {
        if let Ok(exe) = std::env::current_exe() {
            std::thread::spawn(move || {
                let _ = Command::new(exe).arg("onboarding").status();
            });
        }
    }

    fn refresh_doctor(&mut self, ctx: egui::Context) {
        if let Ok(mut loading) = self.doctor_loading.lock() {
            if *loading {
                return;
            }
            *loading = true;
        }
        let out = Arc::clone(&self.doctor_output);
        let loading = Arc::clone(&self.doctor_loading);
        let argv = launcher_argv();
        std::thread::spawn(move || {
            let doctor = Command::new(&argv[0])
                .args(&argv[1..])
                .args(["doctor", "--json"])
                .output();
            let text = match doctor {
                Ok(res) => {
                    let stdout = String::from_utf8_lossy(&res.stdout).trim().to_owned();
                    let stderr = String::from_utf8_lossy(&res.stderr).trim().to_owned();
                    if !stdout.is_empty() {
                        stdout
                    } else if !stderr.is_empty() {
                        stderr
                    } else {
                        "No diagnostic output returned.".to_owned()
                    }
                }
                Err(err) => format!("Failed to run vinopop doctor: {err}"),
            };
            if let Ok(mut slot) = out.lock() {
                *slot = Some(text);
            }
            if let Ok(mut flag) = loading.lock() {
                *flag = false;
            }
            ctx.request_repaint();
        });
    }

    fn capture_hotkey_if_recording(&mut self, ctx: &egui::Context) {
        let Some(key_name) = self.recording_key else {
            return;
        };
        let captured = ctx.input(|i| {
            let super_held = i.key_down(egui::Key::SuperLeft) || i.key_down(egui::Key::SuperRight);
            i.events.iter().find_map(|ev| match ev {
                egui::Event::Key {
                    key: egui::Key::Escape,
                    pressed: true,
                    ..
                } => Some(None),
                egui::Event::Key {
                    key,
                    pressed: true,
                    modifiers,
                    ..
                } => recorded_hotkey(*key, *modifiers, super_held).map(Some),
                _ => None,
            })
        });

        if let Some(result) = captured {
            self.recording_key = None;
            if let Some(combo) = result {
                self.store.set_str(key_name, combo);
                self.save_and_notify();
            }
        }
    }

    pub fn show(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        self.chrome.sync_on_focus(&ctx);
        self.capture_hotkey_if_recording(&ctx);

        let p = theme::palette(&ctx);
        let hdr = self.chrome.header_colors(&ctx);
        let win_w = ctx.content_rect().width();
        let wide = win_w >= widgets::SIDEBAR_FROM;

        let app_title_bar = self.chrome.app_title_bar;
        if wide {
            egui::Panel::left("settings_sidebar")
                .exact_size(widgets::sidebar_width(win_w))
                .resizable(false)
                .show_separator_line(false)
                .frame(widgets::sidebar_frame(p))
                .show(ui, |ui| {
                    egui::Panel::bottom("sidebar-foot")
                        .show_separator_line(false)
                        .frame(egui::Frame::NONE.inner_margin(egui::Margin {
                            top: 8,
                            ..egui::Margin::ZERO
                        }))
                        .show(ui, |ui| {
                            let rect = ui.available_rect_before_wrap();
                            ui.painter().hline(
                                rect.x_range(),
                                ui.cursor().top(),
                                egui::Stroke::new(1.0, p.rule),
                            );
                            ui.add_space(6.0);
                            ui.vertical(|ui| {
                                a11y::tab_list(ui, "App");
                                for page in SettingsPage::FOOTER {
                                    if widgets::nav_item(
                                        ui,
                                        page.icon(),
                                        page.title(),
                                        page.title(),
                                        self.page == page,
                                        if page == SettingsPage::About {
                                            self.updater.available()
                                        } else {
                                            None
                                        },
                                    )
                                    .clicked()
                                    {
                                        self.page = page;
                                    }
                                }
                            });
                        });

                    let brand = ui
                        .scope(|ui| {
                            widgets::sidebar_brand(
                                ui,
                                Some(logo::pop),
                                "vinoPop",
                                "Actions for selected text",
                            );
                        })
                        .response
                        .rect;
                    if app_title_bar {
                        let clip = ui.clip_rect();
                        window::drag(
                            ui,
                            egui::Rect::from_x_y_ranges(
                                clip.x_range(),
                                clip.top()..=brand.bottom(),
                            ),
                            "brand",
                        );
                    }
                    ui.add_space(4.0);
                    egui::ScrollArea::vertical()
                        .id_salt("sidebar-nav")
                        .auto_shrink([false, true])
                        .show(ui, |ui| {
                            ui.vertical(|ui| {
                                a11y::tab_list(ui, "Settings sections");
                                for page in SettingsPage::MAIN {
                                    if widgets::nav_item(
                                        ui,
                                        page.icon(),
                                        page.title(),
                                        page.title(),
                                        self.page == page,
                                        None,
                                    )
                                    .clicked()
                                    {
                                        self.page = page;
                                    }
                                }
                            });
                        });
                    widgets::panel_rule(ui, Edge::Left);
                });
        } else {
            egui::Panel::top("settings_header")
                .frame(widgets::header_frame(hdr, p))
                .show(ui, |ui| {
                    if self.chrome.app_title_bar {
                        window::drag(ui, ui.clip_rect(), "header");
                    }
                    ui.horizontal(|ui| {
                        logo::pop(ui, 22.0);
                        ui.add_space(6.0);
                        widgets::window_title(ui, "vinoPop Settings", hdr.text);
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if self.chrome.app_title_bar {
                                window::controls(ui);
                            }
                        });
                    });
                    ui.add_space(6.0);
                    egui::ScrollArea::horizontal()
                        .id_salt("settings_tabs_scroll")
                        .show(ui, |ui| {
                            ui.horizontal(|ui| {
                                a11y::tab_list(ui, "Settings sections");
                                for page in SettingsPage::ALL {
                                    if widgets::tab(ui, page.title(), self.page == page, true, hdr)
                                        .clicked()
                                    {
                                        self.page = page;
                                    }
                                }
                            });
                        });
                });
        }

        let bar = wide && app_title_bar;
        if bar {
            let title = self.page.title();
            window::bar(
                ui,
                widgets::page_inset(win_w),
                |ui| {
                    widgets::title(ui, title);
                },
                |_ui| {},
            );
        }

        let inset = if wide {
            widgets::page_inset(win_w)
        } else {
            widgets::content_inset(win_w)
        };
        egui::CentralPanel::default()
            .frame(egui::Frame::NONE.fill(p.bg).inner_margin(egui::Margin {
                left: inset as i8,
                top: if bar {
                    2
                } else if wide {
                    20
                } else {
                    12
                },
                right: 0,
                bottom: 0,
            }))
            .show(ui, |ui| {
                widgets::page_scroll(ui, self.page.title(), self.page.max_width(), |ui| {
                    if !bar {
                        widgets::title(ui, self.page.title());
                    }
                    match self.page {
                        SettingsPage::Activation => self.show_activation(ui),
                        SettingsPage::Appearance => self.show_appearance(ui),
                        SettingsPage::Clipboard => self.show_clipboard(ui),
                        SettingsPage::Filters => self.show_filters(ui),
                        SettingsPage::Plugins => self.show_plugins_page(ui),
                        SettingsPage::SearchTerminal => self.show_search_terminal(ui),
                        SettingsPage::Advanced => self.show_advanced(ui),
                        SettingsPage::Debug => self.show_debug(ui),
                        SettingsPage::About => {
                            vino_ui::about::page_with_updates(ui, &mut self.updater);
                        }
                    }
                });
            });

        // The daemon installs: it knows when nothing is in use.
        let reminders = self.store.get_bool("update_reminders", false);
        vino_ui::about::remind(&ctx, &mut self.updater, reminders, false);
        self.show_text_modal(&ctx);
        self.notify_daemon_when_due(&ctx);
        if let Some((tone, ref msg)) = self.status_toast
            && widgets::toast(&ctx, tone, msg)
        {
            self.status_toast = None;
        }
        if self.chrome.app_title_bar {
            window::edges(ui);
        }
    }

    fn show_hotkey_row(&mut self, ui: &mut egui::Ui, title: &str, help: &str, key: &'static str) {
        let current = self.store.get_str(key, "");
        let recording = self.recording_key == Some(key);
        let editing = self.editing_hotkey.as_ref().is_some_and(|(k, _)| *k == key);
        let mut save_edit: Option<String> = None;
        let mut cancel_edit = false;
        let mut start_edit = false;

        Row::new(title).help(help).show(ui, |ui, named| {
            crate::controls::in_order(ui, |ui| {
                if editing {
                    if let Some((_, ref mut buf)) = self.editing_hotkey {
                        let resp = named(ui.add(widgets::field(buf, "super+shift+o", 150.0)));
                        if resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                            save_edit = Some(buf.trim().to_ascii_lowercase());
                        }
                        if a11y::for_what(ui.add(Button::primary("Save").small()), title).clicked()
                        {
                            save_edit = Some(buf.trim().to_ascii_lowercase());
                        }
                        if a11y::for_what(ui.add(Button::ghost("Cancel").small()), title).clicked()
                        {
                            cancel_edit = true;
                        }
                    }
                } else {
                    if recording {
                        widgets::chip(ui, ChipKind::Warn, "Press keys… (Esc cancels)");
                    } else if current.is_empty() {
                        widgets::chip(ui, ChipKind::Neutral, "Disabled");
                    } else {
                        widgets::keys(ui, &current);
                    }
                    let btn_label = if recording { "Cancel" } else { "Record" };
                    if a11y::for_what(ui.add(Button::secondary(btn_label).small()), title).clicked()
                    {
                        self.recording_key = if recording { None } else { Some(key) };
                        self.editing_hotkey = None;
                    }
                    if !recording
                        && a11y::for_what(ui.add(Button::ghost("Edit").small()), title).clicked()
                    {
                        start_edit = true;
                    }
                    if !current.is_empty()
                        && !recording
                        && a11y::for_what(ui.add(Button::ghost("Clear").small()), title).clicked()
                    {
                        self.store.set_str(key, "");
                        self.save_and_notify();
                    }
                }
            });
        });

        if start_edit {
            self.recording_key = None;
            self.editing_hotkey = Some((key, current));
        } else if cancel_edit {
            self.editing_hotkey = None;
        } else if let Some(new_combo) = save_edit {
            self.editing_hotkey = None;
            self.store.set_str(key, new_combo);
            self.save_and_notify();
        }
    }

    fn show_activation(&mut self, ui: &mut egui::Ui) {
        widgets::columns(ui, |ui, col| match col {
            Column::Left => {
                widgets::group_label(ui, "Shortcuts");
                widgets::group(ui, |ui| {
                    self.show_hotkey_row(
                        ui,
                        "Popup hotkey",
                        "Show or close the action popup for the current selection.",
                        "hotkey",
                    );
                    self.show_hotkey_row(
                        ui,
                        "Screen OCR hotkey",
                        "Capture a screen region and copy recognized text.",
                        "ocr_hotkey",
                    );
                });

                widgets::group_label(ui, "Triggers");
                widgets::group(ui, |ui| {
                    let mut auto_popup = self.store.get_bool("show_on_selection", true);
                    Row::new("Auto-popup on selection")
                        .help("Show the action bar automatically when you highlight text.")
                        .show(ui, |ui, _| {
                            if widgets::switch(ui, &mut auto_popup, "Auto-popup on selection")
                                .changed()
                            {
                                self.store.set_bool("show_on_selection", auto_popup);
                                self.save_and_notify();
                            }
                        });

                    let mut dbl = self.store.get_bool("double_click_popup_enabled", false);
                    Row::new("Double-click edit menu")
                        .help("Show paste and edit actions on double-click in an editable field.")
                        .show(ui, |ui, _| {
                            if widgets::switch(ui, &mut dbl, "Double-click edit menu").changed() {
                                self.store.set_bool("double_click_popup_enabled", dbl);
                                self.save_and_notify();
                            }
                        });

                    let mods = [
                        ("ctrl", "Ctrl"),
                        ("alt", "Alt"),
                        ("shift", "Shift"),
                        ("super", "Super"),
                    ];
                    let cur_mod = self.store.get_str("double_click_modifier", "ctrl");
                    let mut idx = mods.iter().position(|(k, _)| *k == cur_mod).unwrap_or(0);
                    Row::new("Double-click modifier")
                        .help("Modifier held while double-clicking to open the edit menu.")
                        .show(ui, |ui, named| {
                            let labels: Vec<&str> = mods.iter().map(|(_, l)| *l).collect();
                            if named(combo_list(ui, "dbl_mod", &mut idx, &labels, 140.0)).changed()
                            {
                                self.store.set_str("double_click_modifier", mods[idx].0);
                                self.save_and_notify();
                            }
                        });

                    let mut anchor = self.store.get_bool("popup_anchor_to_selection", true);
                    Row::new("Anchor to selection")
                        .help("Place the popup above the selected text when available.")
                        .show(ui, |ui, _| {
                            if widgets::switch(ui, &mut anchor, "Anchor to selection").changed() {
                                self.store.set_bool("popup_anchor_to_selection", anchor);
                                self.save_and_notify();
                            }
                        });

                    let mut atspi = self
                        .store
                        .get_bool("editable_atspi_listener_enabled", false);
                    Row::new("AT-SPI selection & field detection")
                        .help("Use accessibility events to detect editable fields and exact selection bounds.")
                        .show(ui, |ui, _| {
                            if widgets::switch(
                                ui,
                                &mut atspi,
                                "AT-SPI selection & field detection",
                            )
                            .changed()
                            {
                                self.store.set_bool("editable_atspi_listener_enabled", atspi);
                                self.save_and_notify();
                            }
                        });

                    let mut start_login = self.autostart;
                    Row::new("Start at login")
                        .help("Launch vinoPop automatically when you sign in.")
                        .show(ui, |ui, _| {
                            if widgets::switch(ui, &mut start_login, "Start at login").changed() {
                                self.autostart = start_login;
                                self.toggle_autostart(start_login);
                            }
                        });
                });
            }
            Column::Right => {
                widgets::group_label(ui, "Timing");
                widgets::group(ui, |ui| {
                    let mut initial_s =
                        (self.store.get_i64("auto_hide_initial_ms", 6500) as f32) / 1000.0;
                    Row::new("Initial auto-hide")
                        .help("Hide the popup if the pointer never enters it.")
                        .show(ui, |ui, named| {
                            if widgets::slider(ui, named, &mut initial_s, 1.0..=30.0, " s")
                                .changed()
                            {
                                self.store.set_i64(
                                    "auto_hide_initial_ms",
                                    (initial_s * 1000.0).round() as i64,
                                );
                                self.save_and_notify();
                            }
                        });

                    let mut leave_s =
                        (self.store.get_i64("auto_hide_leave_ms", 4000) as f32) / 1000.0;
                    Row::new("Auto-hide after leave")
                        .help("Hide the popup after the pointer moves away.")
                        .show(ui, |ui, named| {
                            if widgets::slider(ui, named, &mut leave_s, 0.5..=20.0, " s").changed()
                            {
                                self.store.set_i64(
                                    "auto_hide_leave_ms",
                                    (leave_s * 1000.0).round() as i64,
                                );
                                self.save_and_notify();
                            }
                        });

                    let mut debounce_ms = self.store.get_i64("selection_debounce_ms", 150);
                    Row::new("Selection debounce")
                        .help("Wait after a selection settles before showing the popup.")
                        .show(ui, |ui, named| {
                            if Slider::new(&mut debounce_ms, 50..=1000)
                                .step(10.0)
                                .suffix(" ms")
                                .show(ui, named)
                                .changed()
                            {
                                self.store.set_i64("selection_debounce_ms", debounce_ms);
                                self.save_and_notify();
                            }
                        });
                });
            }
        });
    }

    fn toggle_autostart(&mut self, enable: bool) {
        let path = autostart_file_path();
        if enable {
            if let Some(parent) = path.parent() {
                let _ = fs::create_dir_all(parent);
            }
            let exec = autostart_exec();
            let desktop = format!(
                "[Desktop Entry]\nType=Application\nName=vinoPop\nExec={exec}\nIcon={APP_ID}\nTerminal=false\nStartupNotify=false\nX-GNOME-Autostart-enabled=true\n"
            );
            if let Err(err) = fs::write(&path, desktop) {
                self.status_toast =
                    Some((Tone::Error, format!("Could not enable autostart: {err}")));
            }
        } else {
            let _ = fs::remove_file(&path);
            if let Some(parent) = path.parent() {
                let _ = fs::remove_file(parent.join("linuxpop.desktop"));
            }
        }
    }

    fn show_appearance(&mut self, ui: &mut egui::Ui) {
        widgets::columns(ui, |ui, col| match col {
            Column::Left => {
                let mut mode = theme::ThemeMode::parse(&self.store.get_str("theme", "system"));
                let mut title_bar = self.store.system_title_bar();
                let mut system_colors = self.store.system_colors();
                if window::appearance_group(
                    ui,
                    &mut mode,
                    &mut title_bar,
                    &mut self.chrome.app_title_bar,
                    &mut system_colors,
                ) {
                    self.store.set_theme(mode.as_str());
                    self.store.set_bool("system_title_bar", title_bar);
                    self.store.set_system_colors(system_colors);
                    self.save_and_notify();
                }

                widgets::group_label(ui, "Popup icons");
                widgets::group(ui, |ui| {
                    let styles = ["color", "glyph"];
                    let cur_style = self.store.get_str("icon_style", "color");
                    let mut style_idx = styles.iter().position(|s| *s == cur_style).unwrap_or(0);
                    Row::new("Plugin icon style")
                        .help("Choose accented icon tiles or monochrome stroke glyphs.")
                        .show(ui, |ui, _| {
                            if widgets::segmented(
                                ui,
                                "Plugin icon style",
                                &mut style_idx,
                                &[(0, "Color tiles"), (1, "Symbolic glyphs")],
                            ) {
                                self.store.set_str("icon_style", styles[style_idx]);
                                self.save_and_notify();
                            }
                        });

                    let mut text_labels = self.store.get_bool("popup_text_labels", false);
                    Row::new("Show text labels")
                        .help("Display action titles next to icons in the popup bar.")
                        .show(ui, |ui, _| {
                            if widgets::switch(ui, &mut text_labels, "Show text labels").changed() {
                                self.store.set_bool("popup_text_labels", text_labels);
                                self.save_and_notify();
                            }
                        });

                    let mut btn_size = self.store.get_i64("popup_button_size", 22);
                    Row::new("Popup button size")
                        .help("Icon size inside the floating action bar (16–32 px).")
                        .show(ui, |ui, named| {
                            if widgets::slider(ui, named, &mut btn_size, 16..=32, " px").changed() {
                                self.store.set_i64("popup_button_size", btn_size);
                                self.save_and_notify();
                            }
                        });
                });
            }
            Column::Right => {
                widgets::group_label(ui, "Popup layout & tray");
                widgets::group(ui, |ui| {
                    let mut max_btns = self.store.get_i64("max_popup_buttons", 24);
                    Row::new("Max popup buttons")
                        .help("Maximum actions shown on the first row before overflow.")
                        .show(ui, |ui, named| {
                            if widgets::slider(ui, named, &mut max_btns, 4..=40, "").changed() {
                                self.store.set_i64("max_popup_buttons", max_btns);
                                self.save_and_notify();
                            }
                        });

                    let modes = ["expand", "wrap", "cap"];
                    let cur_mode = self.store.get_str("popup_overflow_mode", "expand");
                    let mut mode_idx = modes.iter().position(|m| *m == cur_mode).unwrap_or(0);
                    Row::new("Overflow mode")
                        .help("How extra actions behave past the row limit.")
                        .show(ui, |ui, _| {
                            if widgets::segmented(
                                ui,
                                "Overflow mode",
                                &mut mode_idx,
                                &[(0, "Expand"), (1, "Wrap"), (2, "Cap")],
                            ) {
                                self.store.set_str("popup_overflow_mode", modes[mode_idx]);
                                self.save_and_notify();
                            }
                        });

                    let tray_styles = ["color", "light", "dark"];
                    let cur_tray = self.store.get_str("tray_icon_style", "color");
                    let mut tray_idx = tray_styles.iter().position(|t| *t == cur_tray).unwrap_or(0);
                    Row::new("Tray icon style")
                        .help("Icon style shown in the system tray.")
                        .show(ui, |ui, _| {
                            if widgets::segmented(
                                ui,
                                "Tray icon style",
                                &mut tray_idx,
                                &[(0, "Color"), (1, "Light"), (2, "Dark")],
                            ) {
                                self.store.set_str("tray_icon_style", tray_styles[tray_idx]);
                                self.save_and_notify();
                            }
                        });

                    let mut idle_min = self.store.get_i64("tray_idle_minutes", 0);
                    Row::new("Hide tray after idle")
                        .help("0 keeps the tray icon visible at all times.")
                        .show(ui, |ui, named| {
                            if widgets::slider(ui, named, &mut idle_min, 0..=60, " min").changed() {
                                self.store.set_i64("tray_idle_minutes", idle_min);
                                self.save_and_notify();
                            }
                        });
                });
            }
        });
    }

    fn show_clipboard(&mut self, ui: &mut egui::Ui) {
        widgets::columns(ui, |ui, col| match col {
            Column::Left => {
                widgets::group_label(ui, "Clipboard history");
                widgets::group(ui, |ui| {
                    let mut enabled = self.store.get_bool("clipboard_history_enabled", true);
                    Row::new("Enable clipboard history")
                        .help("Keep recent text and image copies accessible via shortcut.")
                        .show(ui, |ui, _| {
                            if widgets::switch(ui, &mut enabled, "Enable clipboard history")
                                .changed()
                            {
                                self.store.set_bool("clipboard_history_enabled", enabled);
                                self.save_and_notify();
                            }
                        });

                    self.show_hotkey_row(
                        ui,
                        "Clipboard shortcut",
                        "Open the clipboard history and snippets picker.",
                        "clipboard_hotkey",
                    );

                    let mut hist_size = self.store.get_i64("clipboard_history_size", 25);
                    Row::new("History size")
                        .help("Maximum recent clipboard items retained.")
                        .show(ui, |ui, named| {
                            if widgets::slider(ui, named, &mut hist_size, 5..=200, "").changed() {
                                self.store.set_i64("clipboard_history_size", hist_size);
                                self.save_and_notify();
                            }
                        });
                });
            }
            Column::Right => {
                widgets::group_label(ui, "Snippets");
                widgets::group(ui, |ui| {
                    let mut triggers = self.store.get_bool("snippet_triggers_enabled", false);
                    Row::new("Snippet trigger expansion")
                        .help("Automatically expand typed trigger keywords into snippets.")
                        .show(ui, |ui, _| {
                            if widgets::switch(ui, &mut triggers, "Snippet trigger expansion")
                                .changed()
                            {
                                self.store.set_bool("snippet_triggers_enabled", triggers);
                                self.save_and_notify();
                            }
                        });

                    let mut shell = self.store.get_bool("snippet_shell_enabled", false);
                    Row::new("Allow shell placeholders")
                        .help("Evaluate {shell:...} commands inside snippets.")
                        .show(ui, |ui, _| {
                            if widgets::switch(ui, &mut shell, "Allow shell placeholders").changed()
                            {
                                self.store.set_bool("snippet_shell_enabled", shell);
                                self.save_and_notify();
                            }
                        });

                    Row::new("Trigger blocklist")
                        .help("Window classes or titles where trigger expansion is paused.")
                        .show(ui, |ui, _| {
                            if a11y::for_what(
                                ui.add(Button::secondary("Edit…").small()),
                                "Trigger blocklist",
                            )
                            .clicked()
                            {
                                let lines =
                                    self.store.get_string_list("trigger_blocklist_patterns");
                                self.modal = Some(TextModal {
                                    kind: TextModalKind::TriggerBlocklist,
                                    title: "Trigger blocklist",
                                    help: "One window title or class substring per line.",
                                    buffer: lines.join("\n"),
                                });
                            }
                        });

                    Row::new("Snippet variables")
                        .help("Reusable key=value variables referenced as {var:key}.")
                        .show(ui, |ui, _| {
                            if a11y::for_what(
                                ui.add(Button::secondary("Edit…").small()),
                                "Snippet variables",
                            )
                            .clicked()
                            {
                                let vars = self.store.get_string_map("snippet_variables");
                                let text = vars
                                    .iter()
                                    .map(|(k, v)| format!("{k}={v}"))
                                    .collect::<Vec<_>>()
                                    .join("\n");
                                self.modal = Some(TextModal {
                                    kind: TextModalKind::SnippetVariables,
                                    title: "Snippet variables",
                                    help: "One key=value pair per line.",
                                    buffer: text,
                                });
                            }
                        });
                });
            }
        });
    }

    fn show_filters(&mut self, ui: &mut egui::Ui) {
        widgets::group_label(ui, "Selection filter");
        widgets::group(ui, |ui| {
            let mut min_en = self.store.get_bool("min_selection_length_enabled", false);
            Row::new("Ignore short selections")
                .help("Skip automatic popups for selections shorter than the minimum.")
                .show(ui, |ui, _| {
                    if widgets::switch(ui, &mut min_en, "Ignore short selections").changed() {
                        self.store.set_bool("min_selection_length_enabled", min_en);
                        self.save_and_notify();
                    }
                });

            let mut min_len = self.store.get_i64("min_selection_length", 2);
            Row::new("Minimum characters")
                .help("Shortest selection that triggers the automatic popup.")
                .show(ui, |ui, named| {
                    if widgets::slider(ui, named, &mut min_len, 1..=20, "").changed() {
                        self.store.set_i64("min_selection_length", min_len);
                        self.save_and_notify();
                    }
                });

            let mut ignore_ws = self.store.get_bool("ignore_whitespace_only", true);
            Row::new("Ignore whitespace-only")
                .help("Do not show the popup when only spaces or newlines are selected.")
                .show(ui, |ui, _| {
                    if widgets::switch(ui, &mut ignore_ws, "Ignore whitespace-only").changed() {
                        self.store.set_bool("ignore_whitespace_only", ignore_ws);
                        self.save_and_notify();
                    }
                });
        });

        widgets::group_label(ui, "Blocked apps and sites");
        widgets::group(ui, |ui| {
            let count = self.store.get_string_list("blocklist_patterns").len();
            let help = if count == 0 {
                "No blocked windows configured.".to_owned()
            } else {
                format!("{count} pattern(s) active.")
            };
            Row::new("Blocklist").help(&help).show(ui, |ui, _| {
                if a11y::for_what(ui.add(Button::secondary("Edit…").small()), "Blocklist").clicked()
                {
                    let lines = self.store.get_string_list("blocklist_patterns");
                    self.modal = Some(TextModal {
                        kind: TextModalKind::Blocklist,
                        title: "Blocked apps and sites",
                        help: "One window title or app class substring per line.",
                        buffer: lines.join("\n"),
                    });
                }
            });
        });
    }

    fn show_plugins_page(&mut self, ui: &mut egui::Ui) {
        widgets::group_label(ui, "Plugin Manager");
        widgets::group(ui, |ui| {
            let links = [
                (
                    "Available plugins",
                    "Browse and install bundled actions.",
                    "available",
                ),
                (
                    "Installed plugins",
                    "Enable, disable, update, or remove plugins.",
                    "installed",
                ),
                (
                    "Custom actions",
                    "Create and edit JSON recipe buttons.",
                    "custom",
                ),
                (
                    "Popup button order",
                    "Reorder how actions appear in the popup bar.",
                    "order",
                ),
            ];
            for (title, help, tab) in links {
                Row::new(title).help(help).show(ui, |ui, _| {
                    if a11y::for_what(ui.add(Button::secondary("Open").small()), title).clicked() {
                        self.launch_plugins(tab);
                    }
                });
            }
        });
    }

    fn show_search_terminal(&mut self, ui: &mut egui::Ui) {
        widgets::columns(ui, |ui, col| match col {
            Column::Left => {
                widgets::group_label(ui, "Web search");
                widgets::group(ui, |ui| {
                    let engines = [
                        ("google", "Google"),
                        ("duckduckgo", "DuckDuckGo"),
                        ("brave", "Brave"),
                        ("kagi", "Kagi"),
                        ("startpage", "Startpage"),
                        ("bing", "Bing"),
                        ("ecosia", "Ecosia"),
                        ("qwant", "Qwant"),
                        ("yandex", "Yandex"),
                        ("custom", "Custom URL"),
                    ];
                    let cur = self.store.get_str("search_engine", "google");
                    let mut idx = engines.iter().position(|(k, _)| *k == cur).unwrap_or(0);
                    Row::new("Search engine")
                        .help("Used by the built-in web search action.")
                        .show(ui, |ui, named| {
                            let labels: Vec<&str> = engines.iter().map(|(_, l)| *l).collect();
                            if named(combo_list(ui, "search_eng", &mut idx, &labels, 160.0))
                                .changed()
                            {
                                self.store.set_str("search_engine", engines[idx].0);
                                self.save_and_notify();
                            }
                        });

                    if engines[idx].0 == "custom" {
                        let mut custom_url = self.store.get_str("search_engine_custom_url", "");
                        Row::new("Custom search URL")
                            .help("Include {q} where the selected text should go.")
                            .show(ui, |ui, named| {
                                if named(ui.add(widgets::field(
                                    &mut custom_url,
                                    "https://example.com/?q={q}",
                                    220.0,
                                )))
                                .changed()
                                {
                                    self.store.set_str("search_engine_custom_url", custom_url);
                                    self.save_and_notify();
                                }
                            });
                    }
                });
            }
            Column::Right => {
                widgets::group_label(ui, "Terminal");
                widgets::group(ui, |ui| {
                    let mut confirm = self.store.get_bool("terminal_confirm_run", true);
                    Row::new("Confirm before running commands")
                        .help("Review and optionally edit commands before opening a terminal.")
                        .show(ui, |ui, _| {
                            if widgets::switch(ui, &mut confirm, "Confirm before running commands")
                                .changed()
                            {
                                self.store.set_bool("terminal_confirm_run", confirm);
                                self.save_and_notify();
                            }
                        });

                    let mut keep_open = self.store.get_bool("terminal_keep_open", true);
                    Row::new("Keep terminal open")
                        .help("Wait for Enter after a command finishes.")
                        .show(ui, |ui, _| {
                            if widgets::switch(ui, &mut keep_open, "Keep terminal open").changed() {
                                self.store.set_bool("terminal_keep_open", keep_open);
                                self.save_and_notify();
                            }
                        });
                });
            }
        });
    }

    fn show_advanced(&mut self, ui: &mut egui::Ui) {
        const AI_DEVICES: [(&str, &str); 4] = [
            ("auto", "Auto"),
            ("NPU", "NPU"),
            ("GPU", "GPU"),
            ("CPU", "CPU"),
        ];
        widgets::columns(ui, |ui, col| match col {
            Column::Left => {
                let mut reminders = self.store.get_bool("update_reminders", false);
                let mut install = self.store.get_bool("auto_update", false);
                if vino_ui::about::updates_group(ui, &self.updater, &mut reminders, &mut install) {
                    self.store.set_bool("update_reminders", reminders);
                    self.store.set_bool("auto_update", install);
                    self.save_and_notify();
                }
                widgets::group_label(ui, "Offline AI");
                widgets::group(ui, |ui| {
                    let cur_dev = self.store.get_str("ai_device", "auto");
                    let mut picked = AI_DEVICES
                        .iter()
                        .find(|(k, _)| k.eq_ignore_ascii_case(cur_dev.trim()))
                        .map_or("auto", |(k, _)| *k);
                    Row::new("Device")
                        .help("Auto picks the best available hardware (NPU, then GPU, then CPU).")
                        .show(ui, |ui, _| {
                            if widgets::button_group(ui, "Device", &mut picked, &AI_DEVICES) {
                                self.store.set_str("ai_device", picked);
                                self.save_and_notify();
                            }
                        });

                    let mut prefetch = self.store.get_bool("ai_prefetch_model", false);
                    Row::new("Download AI model in background")
                        .help("Allow vinoPop to fetch the local OpenVINO model automatically.")
                        .show(ui, |ui, _| {
                            if widgets::switch(ui, &mut prefetch, "Download AI model in background")
                                .changed()
                            {
                                self.store.set_bool("ai_prefetch_model", prefetch);
                                self.store.set_bool("ai_prefetch_asked", true);
                                self.save_and_notify();
                            }
                        });

                    let mut describe = self.store.get_bool("ocr_describe_images", false);
                    Row::new("Describe images during OCR")
                        .help("Ask the offline AI to summarize visual captures without text.")
                        .show(ui, |ui, _| {
                            if widgets::switch(ui, &mut describe, "Describe images during OCR")
                                .changed()
                            {
                                self.store.set_bool("ocr_describe_images", describe);
                                self.save_and_notify();
                            }
                        });

                    let p = theme::palette(ui.ctx());
                    let size_help = self.models_size_label.clone();
                    let row = if self.confirm_delete_models {
                        Row::new("Downloaded models")
                            .help(
                                "Cached offline AI models will be deleted and re-downloaded if needed.",
                            )
                            .tint(p.error_tint)
                            .tone(Tone::Error)
                    } else {
                        Row::new("Downloaded models").help(&size_help)
                    };
                    row.show(ui, |ui, _| {
                        if self.confirm_delete_models {
                            crate::controls::in_order(ui, |ui| {
                                if ui
                                    .add(Button::destructive("Confirm delete").small())
                                    .clicked()
                                {
                                    let _ = fs::remove_dir_all(data_dir().join("models"));
                                    let _ = fs::remove_dir_all(
                                        crate::state::cache_dir().join("ov-cache/llm"),
                                    );
                                    self.confirm_delete_models = false;
                                    self.models_size_label =
                                        "No offline AI models downloaded.".to_owned();
                                    self.status_toast = Some((
                                        Tone::Info,
                                        "Deleted cached offline AI models.".to_owned(),
                                    ));
                                }
                                if ui.add(Button::ghost("Cancel").small()).clicked() {
                                    self.confirm_delete_models = false;
                                }
                            });
                        } else if ui.add(Button::secondary("Delete…").small()).clicked() {
                            self.confirm_delete_models = true;
                        }
                    });
                });
            }
            Column::Right => {
                widgets::group_label(ui, "System & reset");
                widgets::group(ui, |ui| {
                    let mut polling = self.store.get_bool("hotkey_use_polling", true);
                    Row::new("X11 hotkey polling")
                        .help("Use polling instead of passive grabs on X11.")
                        .show(ui, |ui, _| {
                            if widgets::switch(ui, &mut polling, "X11 hotkey polling").changed() {
                                self.store.set_bool("hotkey_use_polling", polling);
                                self.save_and_notify();
                            }
                        });

                    let p = theme::palette(ui.ctx());
                    let reset_row = if self.confirm_reset {
                        Row::new("Reset settings")
                            .help(
                                "All preferences will be restored to defaults. Installed plugins are kept.",
                            )
                            .tint(p.error_tint)
                            .tone(Tone::Error)
                    } else {
                        Row::new("Reset settings").help(
                            "Restore all preferences to defaults. Installed plugins are kept.",
                        )
                    };
                    reset_row.show(ui, |ui, _| {
                        if self.confirm_reset {
                            crate::controls::in_order(ui, |ui| {
                                if ui
                                    .add(Button::destructive("Confirm reset").small())
                                    .clicked()
                                {
                                    self.store.reset_to_defaults();
                                    apply_theme_pref(ui.ctx(), &self.store.theme_pref());
                                    window::follow_title_bar(
                                        ui.ctx(),
                                        &mut self.chrome.app_title_bar,
                                        self.store.system_title_bar(),
                                    );
                                    self.confirm_reset = false;
                                    self.save_and_notify();
                                    self.status_toast = Some((
                                        Tone::Info,
                                        "Settings reset to defaults.".to_owned(),
                                    ));
                                }
                                if ui.add(Button::ghost("Cancel").small()).clicked() {
                                    self.confirm_reset = false;
                                }
                            });
                        } else if ui.add(Button::secondary("Reset…").small()).clicked() {
                            self.confirm_reset = true;
                        }
                    });
                });
            }
        });
    }

    fn show_debug(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        widgets::group_label(ui, "Troubleshooting");
        widgets::group(ui, |ui| {
            Row::new("Restart vinoPop")
                .help("Restart the background daemon cleanly.")
                .show(ui, |ui, _| {
                    if ui.add(Button::secondary("Restart").small()).clicked() {
                        trigger_daemon("restart");
                    }
                });

            Row::new("First-run setup")
                .help("Re-open the initial setup window.")
                .show(ui, |ui, _| {
                    if a11y::for_what(ui.add(Button::secondary("Open").small()), "First-run setup")
                        .clicked()
                    {
                        self.launch_onboarding();
                    }
                });

            let log_path = log_file_path().display().to_string();
            Row::new("Log file").help(&log_path).show(ui, |ui, _| {
                if ui.add(Button::secondary("Open log").small()).clicked() {
                    open_with_xdg(&log_path);
                }
            });
        });

        widgets::group_label(ui, "Diagnostics");
        let loading = self.doctor_loading.lock().map(|g| *g).unwrap_or(false);
        let output = self.doctor_output.lock().ok().and_then(|g| g.clone());
        widgets::group(ui, |ui| {
            Row::new("System check")
                .help("Run `vinopop doctor --json` to inspect AI, display, and desktop state.")
                .show(ui, |ui, _| {
                    crate::controls::in_order(ui, |ui| {
                        if ui
                            .add(Button::secondary("Run check").small().busy(loading))
                            .clicked()
                        {
                            self.refresh_doctor(ctx.clone());
                        }
                        if let Some(ref text) = output {
                            widgets::copy_button(ui, text, "Copy");
                        }
                    });
                });
            if let Some(ref text) = output {
                widgets::group_section(ui, |ui| {
                    let mut preview = text.clone();
                    ui.add_enabled_ui(false, |ui| {
                        TextField::new(&mut preview)
                            .name("System check output")
                            .mono()
                            .rows(10)
                            .show(ui);
                    });
                });
            }
        });
    }

    fn show_text_modal(&mut self, ctx: &egui::Context) {
        let Some(modal) = self.modal.as_mut() else {
            return;
        };
        let shown = Dialog::new(modal.title)
            .text(modal.help)
            .width(520.0)
            .holds_work()
            .show(ctx, |ui| {
                TextField::new(&mut modal.buffer)
                    .name(modal.title)
                    .mono()
                    .rows(12)
                    .show(ui);
                widgets::dialog_actions(ui, |ui| {
                    let save = ui.add(Button::primary("Save")).clicked();
                    (save, ui.add(Button::ghost("Cancel")).clicked())
                })
            });
        let (save_clicked, cancel_clicked) = shown.inner;

        if save_clicked {
            if let Some(m) = self.modal.take() {
                match m.kind {
                    TextModalKind::Blocklist => {
                        let list: Vec<String> = m
                            .buffer
                            .lines()
                            .map(str::trim)
                            .filter(|s| !s.is_empty())
                            .map(ToOwned::to_owned)
                            .collect();
                        self.store.set_string_list("blocklist_patterns", &list);
                    }
                    TextModalKind::TriggerBlocklist => {
                        let list: Vec<String> = m
                            .buffer
                            .lines()
                            .map(str::trim)
                            .filter(|s| !s.is_empty())
                            .map(ToOwned::to_owned)
                            .collect();
                        self.store
                            .set_string_list("trigger_blocklist_patterns", &list);
                    }
                    TextModalKind::SnippetVariables => {
                        let mut map = BTreeMap::new();
                        for line in m.buffer.lines() {
                            if let Some((k, v)) = line.split_once('=') {
                                let k = k.trim();
                                if !k.is_empty() {
                                    map.insert(k.to_owned(), v.trim().to_owned());
                                }
                            }
                        }
                        self.store.set_string_map("snippet_variables", &map);
                    }
                }
                self.save_and_notify();
            }
        } else if cancel_clicked || shown.closed {
            self.modal = None;
        }
    }
}

impl Drop for SettingsWindow {
    fn drop(&mut self) {
        if self.notify_at.take().is_some() {
            trigger_daemon("reload-settings");
        }
    }
}

impl eframe::App for SettingsWindow {
    fn raw_input_hook(&mut self, _ctx: &egui::Context, raw_input: &mut egui::RawInput) {
        vino_ui::input::faster_touchpad(raw_input);
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        self.show(ui);
    }
}

pub fn run(page: Option<&str>) -> ExitCode {
    let store = SettingsStore::load();
    let theme_pref = store.theme_pref();
    let app_title_bar = window::app_title_bar_unless(store.system_title_bar());
    let parsed_page = page.and_then(SettingsPage::parse);
    let options = standard_options(APP_ID, [920.0, 660.0], [360.0, 340.0], app_title_bar);
    match eframe::run_native(
        "vinoPop Settings",
        options,
        Box::new(move |cc| {
            install_theme(&cc.egui_ctx, &theme_pref);
            let mut window = SettingsWindow::new(parsed_page, store);
            window.chrome.app_title_bar = app_title_bar;
            Ok(Box::new(window))
        }),
    ) {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            eprintln!("[vinopop-gui] settings window failed: {err}");
            ExitCode::FAILURE
        }
    }
}

/// The hotkey a key press records, or None while it isn't one yet: a modifier
/// on its own, or a key that would be grabbed from normal typing. egui's
/// `Modifiers` has no Super, so the caller says whether it's held.
fn recorded_hotkey(key: egui::Key, modifiers: egui::Modifiers, super_held: bool) -> Option<String> {
    use egui::Key;
    if matches!(
        key,
        Key::ShiftLeft
            | Key::ShiftRight
            | Key::ControlLeft
            | Key::ControlRight
            | Key::AltLeft
            | Key::AltRight
            | Key::SuperLeft
            | Key::SuperRight
    ) {
        return None;
    }
    let name = egui_key_to_hotkey_name(key);
    let is_fn_key = name
        .strip_prefix('f')
        .is_some_and(|n| !n.is_empty() && n.chars().all(|c| c.is_ascii_digit()));
    if !(modifiers.ctrl || modifiers.alt || super_held || is_fn_key) {
        return None;
    }
    let mut parts: Vec<&str> = [
        (super_held, "super"),
        (modifiers.ctrl, "ctrl"),
        (modifiers.alt, "alt"),
        (modifiers.shift, "shift"),
    ]
    .into_iter()
    .filter_map(|(held, part)| held.then_some(part))
    .collect();
    parts.push(&name);
    Some(parts.join("+"))
}

fn egui_key_to_hotkey_name(key: egui::Key) -> String {
    match key {
        egui::Key::Num0 => "0".to_owned(),
        egui::Key::Num1 => "1".to_owned(),
        egui::Key::Num2 => "2".to_owned(),
        egui::Key::Num3 => "3".to_owned(),
        egui::Key::Num4 => "4".to_owned(),
        egui::Key::Num5 => "5".to_owned(),
        egui::Key::Num6 => "6".to_owned(),
        egui::Key::Num7 => "7".to_owned(),
        egui::Key::Num8 => "8".to_owned(),
        egui::Key::Num9 => "9".to_owned(),
        egui::Key::ArrowUp => "up".to_owned(),
        egui::Key::ArrowDown => "down".to_owned(),
        egui::Key::ArrowLeft => "left".to_owned(),
        egui::Key::ArrowRight => "right".to_owned(),
        egui::Key::Enter => "return".to_owned(),
        egui::Key::OpenBracket => "bracketleft".to_owned(),
        egui::Key::CloseBracket => "bracketright".to_owned(),
        egui::Key::OpenCurlyBracket => "braceleft".to_owned(),
        egui::Key::CloseCurlyBracket => "braceright".to_owned(),
        egui::Key::Backtick => "grave".to_owned(),
        egui::Key::Quote => "apostrophe".to_owned(),
        egui::Key::Equals => "equal".to_owned(),
        egui::Key::Pipe => "bar".to_owned(),
        egui::Key::Questionmark => "question".to_owned(),
        egui::Key::Exclamationmark => "exclam".to_owned(),
        _ => format!("{key:?}").to_ascii_lowercase(),
    }
}

#[cfg(test)]
mod tests {
    use super::recorded_hotkey;
    use vino_ui::eframe::egui::{Key, Modifiers};

    #[test]
    fn recording_waits_for_a_real_key_and_keeps_super() {
        let shift = Modifiers::SHIFT;
        let ctrl_shift = Modifiers::CTRL | Modifiers::SHIFT;
        assert_eq!(recorded_hotkey(Key::ShiftLeft, ctrl_shift, false), None);
        assert_eq!(recorded_hotkey(Key::SuperLeft, shift, true), None);
        assert_eq!(
            recorded_hotkey(Key::Y, shift, true).as_deref(),
            Some("super+shift+y")
        );
        assert_eq!(
            recorded_hotkey(Key::O, ctrl_shift, false).as_deref(),
            Some("ctrl+shift+o")
        );
        assert_eq!(
            recorded_hotkey(Key::F9, Modifiers::NONE, false).as_deref(),
            Some("f9")
        );
    }

    #[test]
    fn shift_and_a_letter_is_typing_not_a_hotkey() {
        assert_eq!(recorded_hotkey(Key::O, Modifiers::SHIFT, false), None);
    }
}
