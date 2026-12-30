//! `vinopop-gui`: VinoUI (`vino-user-interface`) frontend for vinoPop.
//!
//! Replaces all GTK4/Libadwaita windows, popups, and overlays with a single
//! Rust/egui binary following the vinoPilot app conventions.

mod ai_bubble_win;
mod clipboard_win;
mod controls;
mod dialogs;
mod layer_popup;
mod onboarding_win;
mod outputs;
mod plugins_win;
mod popup_win;
mod settings_win;
mod state;
mod window_chrome;

use std::path::PathBuf;
use std::process::ExitCode;

const USAGE: &str = "\
vinopop-gui: VinoUI desktop interface for vinoPop

Usage:
  vinopop-gui settings [--page activation|appearance|clipboard|filters|plugins|search|advanced|debug|about]
  vinopop-gui plugins [--tab available|installed|custom|order]
  vinopop-gui popup [--serve]
  vinopop-gui ai-bubble
  vinopop-gui clipboard
  vinopop-gui onboarding
  vinopop-gui about
  vinopop-gui confirm-run
  vinopop-gui pin-snippet
  vinopop-gui ask-placeholders
  vinopop-gui large-type [TEXT]
  vinopop-gui ocr-select --image <PATH> [--output <PATH>] [--pointer <X,Y> [--physical-pointer]]
  vinopop-gui --version
";

fn flag_value(args: &[String], flag: &str) -> Option<String> {
    args.windows(2)
        .find(|w| w[0] == flag)
        .map(|w| w[1].clone())
        .or_else(|| {
            let prefix = format!("{flag}=");
            args.iter()
                .find_map(|a| a.strip_prefix(&prefix).map(ToOwned::to_owned))
        })
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.is_empty() {
        return settings_win::run(None);
    }
    match args[0].as_str() {
        "-h" | "--help" | "help" => {
            print!("{USAGE}");
            ExitCode::SUCCESS
        }
        "-V" | "--version" | "version" => {
            println!("vinopop-gui {}", state::app_version());
            ExitCode::SUCCESS
        }
        "settings" => {
            let page = flag_value(&args[1..], "--page");
            settings_win::run(page.as_deref())
        }
        "about" => settings_win::run(Some("about")),
        "plugins" => {
            let tab = flag_value(&args[1..], "--tab");
            plugins_win::run(tab.as_deref())
        }
        "popup" => {
            let serve = args[1..].iter().any(|a| a == "--serve");
            popup_win::run(serve)
        }
        "ai-bubble" => ai_bubble_win::run(),
        "clipboard" => clipboard_win::run(),
        "onboarding" => onboarding_win::run(),
        "confirm-run" => dialogs::run_confirm_run(),
        "pin-snippet" => dialogs::run_pin_snippet(),
        "ask-placeholders" => dialogs::run_ask_placeholders(),
        "large-type" => {
            let text = if args.len() > 1 {
                Some(args[1..].join(" "))
            } else {
                None
            };
            dialogs::run_large_type(text)
        }
        "ocr-select" => {
            let Some(img) = flag_value(&args[1..], "--image") else {
                eprintln!("vinopop-gui ocr-select requires --image <PATH>");
                return ExitCode::from(2);
            };
            let out = flag_value(&args[1..], "--output").map(PathBuf::from);
            let logical = !args.iter().any(|a| a == "--physical-pointer");
            let pointer = flag_value(&args[1..], "--pointer")
                .and_then(|coords| outputs::Pointer::parse(&coords, logical));
            dialogs::run_ocr_select(PathBuf::from(img), out, pointer)
        }
        other => {
            eprintln!("vinopop-gui: unknown subcommand '{other}'\n\n{USAGE}");
            ExitCode::from(2)
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};

    use vino_ui::egui_kittest::Harness;
    use vino_ui::theme;

    use crate::ai_bubble_win::{AiBubbleApp, BubbleCommand, BubbleState};
    use crate::clipboard_win::{ClipboardPayload, ClipboardWindow, HistoryItem, SnippetItem};
    use crate::dialogs::{ConfirmRunApp, LargeTypeApp, PinSnippetApp};
    use crate::onboarding_win::OnboardingWindow;
    use crate::plugins_win::{PluginManagerWindow, PluginTab};
    use crate::popup_win::{PopupApp, PopupButtonSpec, PopupCommand, PopupState};
    use crate::settings_win::{SettingsPage, SettingsWindow};
    use crate::state::SettingsStore;

    fn temp_store() -> (tempfile::TempDir, SettingsStore) {
        let dir = tempfile::tempdir().unwrap();
        let store = SettingsStore::load_from(dir.path().join("settings.json"));
        (dir, store)
    }

    #[test]
    fn settings_window_renders_all_pages_wide_and_narrow() {
        let (_dir, store) = temp_store();
        for &size in &[[920.0, 660.0], [500.0, 600.0]] {
            let mut win = SettingsWindow::new(Some(SettingsPage::Activation), store.clone());
            let mut harness = Harness::builder().with_size(size).build_ui(move |ui| {
                theme::install(ui.ctx());
                win.show(ui);
            });
            harness.run_steps(2);
        }

        for page in SettingsPage::ALL {
            let mut win = SettingsWindow::new(Some(page), store.clone());
            let mut harness = Harness::builder()
                .with_size([920.0, 660.0])
                .build_ui(move |ui| {
                    theme::install(ui.ctx());
                    win.show(ui);
                });
            harness.run_steps(2);
        }
    }

    #[test]
    fn advanced_device_control_picks_auto_npu_gpu_cpu() {
        use vino_ui::eframe::egui::accesskit;
        use vino_ui::egui_kittest::kittest::{NodeT, Queryable};

        let (_dir, store) = temp_store();
        let win = std::rc::Rc::new(std::cell::RefCell::new(SettingsWindow::new(
            Some(SettingsPage::Advanced),
            store,
        )));
        let shown = std::rc::Rc::clone(&win);
        let mut harness = Harness::builder()
            .with_size([920.0, 660.0])
            .build_ui(move |ui| {
                theme::install(ui.ctx());
                shown.borrow_mut().show(ui);
            });
        harness.run_steps(2);

        let auto = harness.get_by_role_and_label(accesskit::Role::RadioButton, "Auto");
        assert_eq!(
            auto.accesskit_node().toggled(),
            Some(accesskit::Toggled::True)
        );
        for (label, expected) in [
            ("NPU", "NPU"),
            ("GPU", "GPU"),
            ("CPU", "CPU"),
            ("Auto", "auto"),
        ] {
            harness
                .get_by_role_and_label(accesskit::Role::RadioButton, label)
                .click();
            harness.run_steps(2);
            assert_eq!(win.borrow().store.get_str("ai_device", ""), expected);
        }
    }

    #[test]
    fn the_system_title_bar_is_off_until_chosen_and_kept() {
        let (_dir, mut store) = temp_store();
        assert!(!store.system_title_bar());
        store.set_bool("system_title_bar", true);
        store.save().unwrap();
        assert!(SettingsStore::load_from(store.path.clone()).system_title_bar());
    }

    #[test]
    fn system_colors_and_theme_mode_are_independent() {
        let (_dir, mut store) = temp_store();
        assert_eq!(store.theme_pref(), "system");
        store.set_system_colors(true);
        assert_eq!(store.get_str("theme", ""), "system");
        assert_eq!(store.theme_pref(), "system+colors");
        store.set_theme("light");
        assert!(store.system_colors());
        assert_eq!(store.theme_pref(), "light+colors");
        store.set_theme("dark");
        assert!(store.system_colors());
        assert_eq!(store.theme_pref(), "dark+colors");
        store.set_system_colors(false);
        assert_eq!(store.get_str("theme", ""), "dark");
        assert_eq!(store.theme_pref(), "dark");

        use crate::window_chrome::parse_theme_pref;
        assert_eq!(
            parse_theme_pref("system"),
            (theme::ThemeMode::System, false)
        );
        assert_eq!(
            parse_theme_pref("system+colors"),
            (theme::ThemeMode::System, true)
        );
        assert_eq!(
            parse_theme_pref("system-colors"),
            (theme::ThemeMode::System, true)
        );
        assert_eq!(
            parse_theme_pref("light+colors"),
            (theme::ThemeMode::Light, true)
        );
        assert_eq!(
            parse_theme_pref("dark+colors"),
            (theme::ThemeMode::Dark, true)
        );
    }

    #[test]
    fn plugins_window_renders_all_tabs() {
        let (_dir, store) = temp_store();
        for tab in PluginTab::ALL {
            let mut win = PluginManagerWindow::new(Some(tab), store.clone());
            let mut harness = Harness::builder()
                .with_size([860.0, 620.0])
                .build_ui(move |ui| {
                    theme::install(ui.ctx());
                    win.show(ui);
                });
            harness.run_steps(2);
        }
    }

    #[test]
    fn popup_bar_renders_buttons_and_overflow() {
        let state = Arc::new(Mutex::new(PopupState::default()));
        state.lock().unwrap().apply_command(PopupCommand::Show {
            buttons: vec![
                PopupButtonSpec {
                    id: "copy".into(),
                    label: "Copy".into(),
                    icon: "edit-copy-symbolic".into(),
                    tooltip: "Copy".into(),
                },
                PopupButtonSpec {
                    id: "search".into(),
                    label: "Search".into(),
                    icon: "system-search-symbolic".into(),
                    tooltip: "Search web".into(),
                },
                PopupButtonSpec {
                    id: "translate".into(),
                    label: "Translate".into(),
                    icon: "vinopop-translate-symbolic".into(),
                    tooltip: "Translate".into(),
                },
            ],
            x: 200.0,
            y: 200.0,
            via_hotkey: true,
            button_size: Some(22.0),
            text_labels: Some(true),
            max_buttons: Some(2),
            overflow_mode: Some("expand".into()),
            icon_style: Some("color".into()),
            initial_grace_ms: Some(0),
            leave_grace_ms: Some(0),
            theme: Some("dark".into()),
        });
        let mut app = PopupApp::new(state, true);
        let mut harness = Harness::builder()
            .with_size([400.0, 80.0])
            .build_ui(move |ui| {
                theme::install(ui.ctx());
                app.show(ui);
            });
        harness.run_steps(2);
    }

    #[test]
    fn ai_bubble_renders_streamed_tokens_and_languages() {
        let state = Arc::new(Mutex::new(BubbleState::default()));
        {
            let mut st = state.lock().unwrap();
            st.apply(BubbleCommand::Init {
                title: "Translate to".into(),
                x: Some(120.0),
                y: Some(120.0),
                can_replace: true,
                languages: vec![
                    ("en".into(), "English".into()),
                    ("fr".into(), "French".into()),
                ],
                selected_lang: Some("fr".into()),
            });
            st.apply(BubbleCommand::Token {
                text: "Bonjour le monde".into(),
            });
            st.apply(BubbleCommand::Done {
                text: None,
                error: None,
            });
        }
        let mut app = AiBubbleApp::new(state);
        let mut harness = Harness::builder()
            .with_size([460.0, 260.0])
            .build_ui(move |ui| {
                theme::install(ui.ctx());
                app.show(ui);
            });
        harness.run_steps(2);
    }

    #[test]
    fn clipboard_picker_renders_recent_and_snippets() {
        let payload = ClipboardPayload {
            history: vec![HistoryItem {
                id: "h1".into(),
                kind: "text".into(),
                text: "hello world".into(),
                preview: "hello world".into(),
                timestamp: "just now".into(),
            }],
            snippets: vec![SnippetItem {
                id: "s1".into(),
                name: "Sign off".into(),
                body: "Best,\nKaran".into(),
                trigger: ";sig".into(),
                category: "Work".into(),
            }],
            initial_tab: Some("recent".into()),
        };
        let mut win = ClipboardWindow::new(payload, "dark");
        let mut harness = Harness::builder()
            .with_size([600.0, 540.0])
            .build_ui(move |ui| {
                theme::install(ui.ctx());
                win.show(ui);
            });
        harness.run_steps(2);
    }

    #[test]
    fn onboarding_and_dialogs_render_cleanly() {
        let (_dir, store) = temp_store();
        let mut onboarding = OnboardingWindow::new(store);
        let mut h1 = Harness::builder()
            .with_size([640.0, 480.0])
            .build_ui(move |ui| {
                theme::install(ui.ctx());
                onboarding.show(ui);
            });
        h1.run_steps(2);

        let mut confirm = ConfirmRunApp::new("echo hello".into(), "dark");
        let mut h2 = Harness::builder()
            .with_size([560.0, 260.0])
            .build_ui(move |ui| {
                theme::install(ui.ctx());
                confirm.show(ui);
            });
        h2.run_steps(2);

        let mut pin = PinSnippetApp::new("Sample text".into(), "Sample".into(), "dark");
        let mut h3 = Harness::builder()
            .with_size([480.0, 320.0])
            .build_ui(move |ui| {
                theme::install(ui.ctx());
                pin.show(ui);
            });
        h3.run_steps(2);

        let mut large = LargeTypeApp::new("Hello!".into());
        let mut h4 = Harness::builder()
            .with_size([800.0, 400.0])
            .build_ui(move |ui| {
                theme::install(ui.ctx());
                large.show(ui);
            });
        h4.run_steps(2);
    }

    #[test]
    fn settings_store_round_trip_and_reset_preserves_plugin_keys() {
        let (_dir, mut store) = temp_store();
        store.set_str("theme", "light");
        store.set_string_list("plugin_order", &["copy".into(), "search".into()]);
        store.set_string_list("disabled_plugins", &["qr_code".into()]);
        store.save().unwrap();

        let mut reloaded = SettingsStore::load_from(store.path.clone());
        assert_eq!(reloaded.get_str("theme", "system"), "light");
        reloaded.reset_to_defaults();
        assert_eq!(reloaded.get_str("theme", "system"), "system");
        assert_eq!(
            reloaded.get_string_list("plugin_order"),
            vec!["copy".to_owned(), "search".to_owned()]
        );
        assert_eq!(
            reloaded.get_string_list("disabled_plugins"),
            vec!["qr_code".to_owned()]
        );
    }

    #[test]
    fn every_vinopop_action_has_a_unique_glyph() {
        use crate::state::{ActionGlyph, map_action_glyph};
        use std::collections::HashMap;

        let actions = [
            ("copy", "edit-copy-symbolic"),
            ("cut", "edit-cut-symbolic"),
            ("paste", "edit-paste-symbolic"),
            ("paste-and-enter", "go-jump-symbolic"),
            ("select-all", "edit-select-all-symbolic"),
            ("backspace", "edit-clear-symbolic"),
            ("clipboard-history", "vinopop-clipboard-symbolic"),
            ("format-bold", "format-text-bold-symbolic"),
            ("format-italic", "format-text-italic-symbolic"),
            ("format-underline", "format-text-underline-symbolic"),
            ("remove-diacritics", "format-text-strikethrough-symbolic"),
            ("trim-lines", "format-justify-left-symbolic"),
            ("ai-summarize", "view-list-symbolic"),
            ("ai-rewrite", "document-edit-symbolic"),
            ("ai-explain", "dialog-question-symbolic"),
            ("translate", "preferences-desktop-locale-symbolic"),
            ("speak", "vinopop-vinospeak-symbolic"),
            ("pin-snippet", "non-starred-symbolic"),
            ("run-terminal", "utilities-terminal-symbolic"),
            ("open-url", "web-browser-symbolic"),
            ("compose-email", "mail-send-symbolic"),
            ("open-path", "folder-open-symbolic"),
            ("web-search", "system-search-symbolic"),
            ("large-type", "zoom-in-symbolic"),
            ("qr-code", "vinopop-qr-symbolic"),
            ("calculator", "vinopop-calculator-symbolic"),
            ("json-format", "vinopop-json-symbolic"),
            ("wordcount", "vinopop-wordcount-symbolic"),
            ("color-convert", "color-select-symbolic"),
            ("timestamp-convert", "alarm-symbolic"),
            ("sort-lines", "view-sort-ascending-symbolic"),
            ("reverse-text", "object-flip-horizontal-symbolic"),
            ("swap-case", "object-flip-vertical-symbolic"),
            ("dedupe-lines", "edit-clear-all-symbolic"),
            ("strip-html", "text-html-symbolic"),
            ("google-maps", "mark-location-symbolic"),
            ("mdn-docs", "accessories-dictionary-symbolic"),
            ("npm-lookup", "vinopop-npm"),
            ("pypi-lookup", "vinopop-pypi"),
            ("google-search", "vinopop-google"),
            ("wikipedia", "vinopop-wikipedia"),
            ("youtube", "vinopop-youtube"),
            ("github-search", "applications-development-symbolic"),
            ("stack-overflow", "help-faq-symbolic"),
            ("upper-case", "vinopop-case-upper-symbolic"),
            ("lower-case", "vinopop-case-lower-symbolic"),
            ("title-case", "vinopop-case-title-symbolic"),
            ("slugify", "vinopop-slugify-symbolic"),
            ("base64-encode", "vinopop-base64-encode-symbolic"),
            ("base64-decode", "vinopop-base64-decode-symbolic"),
            ("url-encode", "vinopop-url-encode-symbolic"),
            ("url-decode", "vinopop-url-decode-symbolic"),
            ("html-encode", "vinopop-html-encode-symbolic"),
            ("html-decode", "vinopop-html-decode-symbolic"),
            ("ascii-only", "font-x-generic-symbolic"),
            ("jwt-decode", "dialog-password-symbolic"),
            ("md5", "security-medium-symbolic"),
            ("sha256", "security-high-symbolic"),
        ];

        let mut seen: HashMap<ActionGlyph, &str> = HashMap::new();
        for (action, icon_name) in actions {
            let glyph = map_action_glyph(icon_name);
            if let Some(prev) = seen.insert(glyph, action) {
                panic!("duplicate glyph {glyph:?} shared by '{prev}' and '{action}' ({icon_name})");
            }
        }
    }

    #[test]
    fn every_picker_icon_is_unique() {
        use crate::state::{PICKER_ICONS, map_icon_name};
        use std::collections::HashMap;
        use vino_ui::icons::Icon;

        let mut seen: HashMap<Icon, &str> = HashMap::new();
        for (icon_name, label) in PICKER_ICONS {
            let icon = map_icon_name(icon_name);
            if let Some(prev) = seen.insert(icon, label) {
                panic!(
                    "duplicate picker icon {icon:?} shared by '{prev}' and '{label}' ({icon_name})"
                );
            }
        }
    }

    #[test]
    fn manifest_and_bundled_recipes_parse_cleanly() {
        use crate::plugins_win::{ManifestEntry, RecipeData, plugin_ids_in_source};
        use std::path::Path;

        let repo = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
        let manifest_text =
            std::fs::read_to_string(repo.join("plugins_repo/manifest.json")).unwrap();
        let entries: Vec<ManifestEntry> = serde_json::from_str(&manifest_text).unwrap();
        assert!(!entries.is_empty());

        let mut recipe_count = 0usize;
        for entry in &entries {
            let filename = entry.filename();
            assert!(!filename.is_empty(), "empty filename for {}", entry.title);
            if entry.is_recipe() {
                recipe_count += 1;
                let path = repo.join("plugins_repo/recipes").join(filename);
                assert!(path.is_file(), "missing bundled recipe {}", path.display());
                let raw = std::fs::read_to_string(&path).unwrap();
                let recipe: RecipeData = serde_json::from_str(&raw)
                    .unwrap_or_else(|e| panic!("failed to parse {}: {e}", path.display()));
                assert!(!recipe.name.is_empty());
                assert!(!recipe.action.kind.is_empty());
                assert!(!recipe.action.template.is_empty());
            } else {
                let path = repo.join("plugins_repo").join(filename);
                assert!(path.is_file(), "missing bundled plugin {}", path.display());
            }
        }
        assert!(recipe_count >= 5, "expected bundled recipes in manifest");

        let editing =
            std::fs::read_to_string(repo.join("plugins_repo/editing_actions.py")).unwrap();
        let ids = plugin_ids_in_source(&editing, "editing_actions.py");
        assert!(ids.contains(&"cut".to_owned()));
        assert!(ids.contains(&"backspace".to_owned()));
    }

    #[test]
    fn ocr_select_crops_and_writes_png() {
        use crate::dialogs::OcrSelectApp;
        use image::{DynamicImage, RgbaImage};
        use vino_ui::eframe::egui;

        let dir = tempfile::tempdir().unwrap();
        let shot = dir.path().join("shot.png");
        let crop = dir.path().join("crop.png");
        DynamicImage::ImageRgba8(RgbaImage::new(64, 48))
            .save(&shot)
            .unwrap();

        let mut app = OcrSelectApp::new(shot, Some(crop.clone()));
        let mut harness = Harness::builder()
            .with_size(egui::vec2(640.0, 480.0))
            .build_ui(move |ui| {
                theme::install(ui.ctx());
                app.show(ui);
            });
        harness.run();
        harness.key_press(egui::Key::Enter);
        harness.run();

        let saved = image::open(&crop).expect("cropped png should be written");
        assert_eq!(saved.width(), 64);
        assert_eq!(saved.height(), 48);
    }

    #[test]
    fn ask_placeholders_submits_values() {
        use crate::dialogs::AskPlaceholdersApp;
        use vino_ui::eframe::egui;
        use vino_ui::egui_kittest::kittest::Queryable;

        let fields = serde_json::from_str(
            r#"[{"label":"Name"},{"label":"Status","options":["Open","Closed"]}]"#,
        )
        .unwrap();
        let app = std::rc::Rc::new(std::cell::RefCell::new(AskPlaceholdersApp::new(
            fields, "dark",
        )));
        let shown = std::rc::Rc::clone(&app);
        let mut harness = Harness::builder()
            .with_size(egui::vec2(460.0, 240.0))
            .build_ui(move |ui| {
                theme::install(ui.ctx());
                shown.borrow_mut().show(ui);
            });
        harness.run();
        harness.get_by_label("Name").focus();
        harness.run();
        harness.key_press(egui::Key::Enter);
        harness.run();
        assert_eq!(
            app.borrow().submitted,
            None,
            "Enter on first field must not submit prematurely"
        );
        harness.key_press_modifiers(egui::Modifiers::CTRL, egui::Key::Enter);
        harness.run();
        assert_eq!(app.borrow().submitted, Some(true));
        assert_eq!(app.borrow().values()["Status"], "Open");
    }

    #[test]
    fn popup_overflow_button_is_keyboard_reachable() {
        use std::sync::{Arc, Mutex};
        use vino_ui::eframe::egui;

        let state = Arc::new(Mutex::new(PopupState::default()));
        {
            let mut st = state.lock().unwrap();
            let buttons: Vec<PopupButtonSpec> = (0..10)
                .map(|i| PopupButtonSpec {
                    id: format!("act_{i}"),
                    icon: "edit-copy".into(),
                    label: format!("Action {i}"),
                    tooltip: format!("Action {i}"),
                })
                .collect();
            st.apply_command(PopupCommand::Show {
                buttons,
                x: 0.0,
                y: 0.0,
                via_hotkey: false,
                max_buttons: Some(4),
                overflow_mode: Some("expand".into()),
                button_size: Some(36.0),
                icon_style: Some("glyph".into()),
                text_labels: Some(false),
                initial_grace_ms: None,
                leave_grace_ms: None,
                theme: None,
            });
        }
        let mut app = PopupApp::new(Arc::clone(&state), true);
        let mut harness = Harness::builder()
            .with_size(egui::vec2(320.0, 120.0))
            .build_ui(move |ui| {
                theme::install(ui.ctx());
                app.show(ui);
            });
        harness.run();
        // 4 row-1 buttons (indices 0..4) + overflow button (index 4).
        for _ in 0..5 {
            harness.key_press(egui::Key::ArrowRight);
            harness.run();
        }
        assert_eq!(state.lock().unwrap().selected, Some(4));
        assert!(!state.lock().unwrap().expanded);
        harness.key_press(egui::Key::Enter);
        harness.run();
        assert!(state.lock().unwrap().expanded);
    }

    #[test]
    fn onboarding_esc_does_not_save_preferences() {
        use vino_ui::eframe::egui;

        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        let store = SettingsStore::load_from(path.clone());
        let mut onboarding = OnboardingWindow::new(store);
        let mut harness = Harness::builder()
            .with_size(egui::vec2(640.0, 480.0))
            .build_ui(move |ui| {
                theme::install(ui.ctx());
                onboarding.show(ui);
            });
        harness.run();
        harness.key_press(egui::Key::Escape);
        harness.run();
        assert!(
            !path.exists(),
            "Esc should dismiss onboarding without writing settings"
        );
    }

    #[test]
    fn a_long_command_keeps_the_run_button_in_view() {
        use vino_ui::egui_kittest::kittest::Queryable;

        let mut app = ConfirmRunApp::new("echo line\n".repeat(60), "dark");
        let mut harness = Harness::builder()
            .with_size([560.0, 260.0])
            .build_ui(move |ui| {
                theme::install(ui.ctx());
                app.show(ui);
            });
        harness.run_steps(3);
        let run = harness.get_by_label("Run").rect();
        assert!(run.max.y <= 260.0, "Run button at {run:?}");
    }

    #[test]
    fn enter_in_the_clipboard_filter_pastes_the_top_match() {
        use crate::clipboard_win::ClipboardAction;
        use vino_ui::eframe::egui;
        use vino_ui::egui_kittest::kittest::Queryable;

        let item = |id: &str, text: &str| HistoryItem {
            id: id.into(),
            kind: "text".into(),
            text: text.into(),
            preview: text.into(),
            timestamp: String::new(),
        };
        let payload = ClipboardPayload {
            history: vec![item("a", "apple"), item("b", "banana")],
            ..Default::default()
        };
        let win = std::rc::Rc::new(std::cell::RefCell::new(ClipboardWindow::new(
            payload, "dark",
        )));
        let shown = std::rc::Rc::clone(&win);
        let mut harness = Harness::builder()
            .with_size([600.0, 540.0])
            .build_ui(move |ui| {
                theme::install(ui.ctx());
                shown.borrow_mut().show(ui);
            });
        harness.run_steps(2);
        harness.get_by_label("Filter clipboard").focus();
        harness.run_steps(2);
        harness.get_by_label("Filter clipboard").type_text("ban");
        harness.run_steps(2);
        harness.key_press(egui::Key::Enter);
        harness.run_steps(2);
        assert!(matches!(
            &win.borrow().result,
            Some(ClipboardAction::PasteHistory { id }) if id == "b"
        ));
    }

    #[test]
    fn editing_a_recipe_keeps_the_keys_the_wizard_does_not_show() {
        use crate::plugins_win::RecipeData;

        let raw = r#"{"name":"x","enabled":false,"note":"mine",
            "action":{"type":"notify","template":"{text}","timeout_ms":5}}"#;
        let recipe: RecipeData = serde_json::from_str(raw).unwrap();
        assert_eq!(recipe.priority, 200);
        let saved = serde_json::to_value(&recipe).unwrap();
        assert_eq!(saved["enabled"], false);
        assert_eq!(saved["note"], "mine");
        assert_eq!(saved["action"]["timeout_ms"], 5);
    }
}
