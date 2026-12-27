//! Shared XDG paths, settings JSON persistence, daemon signaling, and icon mapping
//! between the Python `vinoPop` daemon and the Rust `vinopop-gui` VinoUI windows.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::OnceLock;

use serde_json::{Map, Value};
use vino_ui::icons::Icon;

pub const APP_ID: &str = "io.github.karanshukla.vinoPop";
pub const SETTINGS_VERSION: i64 = 1;
pub const VERSION_KEY: &str = "_settings_version";

/// The version release CI stamps, or `dev`: a build from source is never
/// offered a release.
pub fn app_version() -> &'static str {
    option_env!("VINOPOP_VERSION").unwrap_or("dev")
}

pub fn config_dir() -> PathBuf {
    if let Some(xdg) = std::env::var_os("XDG_CONFIG_HOME").filter(|s| !s.is_empty()) {
        PathBuf::from(xdg).join("vinopop")
    } else if let Some(home) = std::env::var_os("HOME") {
        PathBuf::from(home).join(".config/vinopop")
    } else {
        PathBuf::from(".config/vinopop")
    }
}

pub fn cache_dir() -> PathBuf {
    if let Some(xdg) = std::env::var_os("XDG_CACHE_HOME").filter(|s| !s.is_empty()) {
        PathBuf::from(xdg).join("vinopop")
    } else if let Some(home) = std::env::var_os("HOME") {
        PathBuf::from(home).join(".cache/vinopop")
    } else {
        PathBuf::from(".cache/vinopop")
    }
}

pub fn data_dir() -> PathBuf {
    if let Some(xdg) = std::env::var_os("XDG_DATA_HOME").filter(|s| !s.is_empty()) {
        PathBuf::from(xdg).join("vinopop")
    } else if let Some(home) = std::env::var_os("HOME") {
        PathBuf::from(home).join(".local/share/vinopop")
    } else {
        PathBuf::from(".local/share/vinopop")
    }
}

pub fn settings_path() -> PathBuf {
    config_dir().join("settings.json")
}

pub fn user_plugins_dir() -> PathBuf {
    config_dir().join("plugins")
}

pub fn user_recipes_dir() -> PathBuf {
    config_dir().join("recipes")
}

pub fn log_file_path() -> PathBuf {
    cache_dir().join("vinopop.log")
}

pub fn autostart_file_path() -> PathBuf {
    if let Some(xdg) = std::env::var_os("XDG_CONFIG_HOME").filter(|s| !s.is_empty()) {
        PathBuf::from(xdg).join("autostart/vinopop.desktop")
    } else if let Some(home) = std::env::var_os("HOME") {
        PathBuf::from(home).join(".config/autostart/vinopop.desktop")
    } else {
        PathBuf::from(".config/autostart/vinopop.desktop")
    }
}

/// Find the `vinopop` CLI launcher so the GUI can signal the running daemon or run `doctor`.
pub fn vinopop_bin() -> String {
    if let Ok(p) = std::env::var("VINOPOP_BIN")
        && !p.trim().is_empty()
    {
        return p;
    }
    if let Some(home) = std::env::var_os("HOME") {
        let candidate = PathBuf::from(home).join(".local/bin/vinopop");
        if candidate.is_file() {
            return candidate.to_string_lossy().into_owned();
        }
    }
    "vinopop".to_owned()
}

/// The command that runs `vinopop`: the repo's Python script goes through
/// `VINOPOP_PYTHON`, the daemon's own interpreter, or a venv's packages
/// (offline AI, GLib) are missing from what it starts.
pub fn launcher_argv() -> Vec<String> {
    let python = std::env::var("VINOPOP_PYTHON")
        .ok()
        .filter(|s| !s.trim().is_empty());
    launcher_argv_for(vinopop_bin(), python)
}

fn launcher_argv_for(bin: String, python: Option<String>) -> Vec<String> {
    let is_py_script = fs::read(&bin).ok().is_some_and(|b| {
        b.starts_with(b"#!") && b[..b.len().min(64)].windows(6).any(|w| w == b"python")
    });
    match python {
        Some(python) if is_py_script => vec![python, bin],
        _ => vec![bin],
    }
}

/// Send a `--trigger <action>` signal to the running `vinoPop` daemon. The
/// process starts before this returns, so a window closing right after still
/// gets its signal out.
pub fn trigger_daemon(action: &str) {
    let argv = launcher_argv();
    if let Ok(mut child) = Command::new(&argv[0])
        .args(&argv[1..])
        .args(["--trigger", action])
        .spawn()
    {
        std::thread::spawn(move || child.wait());
    }
}

/// One argument of a Desktop Entry `Exec=` line, as `_exec_quote` in
/// `core/autostart.py` writes it.
fn exec_quote(arg: &str) -> String {
    let arg = arg.replace('%', "%%");
    let special = " \t\n\"'\\><~|&;$*?#()`%";
    if !arg.is_empty() && !arg.contains(|c| special.contains(c)) {
        return arg;
    }
    let mut quoted = String::new();
    for c in arg.chars() {
        if matches!(c, '\\' | '"' | '`' | '$') {
            quoted.push('\\');
        }
        quoted.push(c);
    }
    format!("\"{}\"", quoted.replace('\\', "\\\\"))
}

/// The `Exec=` value that starts vinoPop at login.
pub fn autostart_exec() -> String {
    launcher_argv()
        .iter()
        .map(|arg| exec_quote(arg))
        .collect::<Vec<_>>()
        .join(" ")
}

/// Open a path or URL with `xdg-open` in the background.
pub fn open_with_xdg(target: &str) {
    let target = target.to_owned();
    std::thread::spawn(move || {
        let _ = Command::new("xdg-open").arg(target).status();
    });
}

/// [`SettingsStore::theme_pref`] for the System theme in the desktop's
/// colours. `ui/popup.py` sends the same word.
pub const SYSTEM_COLORS: &str = "system-colors";

/// JSON-backed settings matching `core/settings.py`, preserving unknown keys on save.
#[derive(Debug, Clone)]
pub struct SettingsStore {
    pub path: PathBuf,
    pub data: Map<String, Value>,
    /// Keys set here since the last save: all that save() writes, so what the
    /// daemon or another window saved meanwhile survives.
    changed: BTreeSet<String>,
    reset: bool,
}

/// What a reset leaves alone (`RESET_KEEPS` in `core/settings.py`).
const RESET_KEEPS: [&str; 2] = ["disabled_plugins", "plugin_order"];

fn read_settings(path: &Path) -> Option<Map<String, Value>> {
    let text = fs::read_to_string(path).ok()?;
    match serde_json::from_str(&text).ok()? {
        Value::Object(map) => Some(map),
        _ => None,
    }
}

/// `core/settings.py`'s `DEFAULTS`, exported to `data/settings-defaults.json`
/// (`tests/test_settings_defaults_json.py` fails when the two drift).
fn python_defaults() -> &'static Map<String, Value> {
    static DEFAULTS: OnceLock<Map<String, Value>> = OnceLock::new();
    DEFAULTS.get_or_init(|| {
        serde_json::from_str(include_str!("../../data/settings-defaults.json"))
            .expect("data/settings-defaults.json is a JSON object")
    })
}

impl SettingsStore {
    /// The stored value, else the daemon's default: `settings.json` only holds
    /// keys the user changed.
    fn lookup(&self, key: &str) -> Option<&Value> {
        self.data.get(key).or_else(|| python_defaults().get(key))
    }

    pub fn load() -> Self {
        Self::load_from(settings_path())
    }

    pub fn load_from(path: PathBuf) -> Self {
        let data = read_settings(&path).unwrap_or_default();
        Self {
            path,
            data,
            changed: BTreeSet::new(),
            reset: false,
        }
    }

    pub fn save(&mut self) -> Result<(), String> {
        if let Some(parent) = self.path.parent() {
            fs::create_dir_all(parent).map_err(|e| format!("create settings dir: {e}"))?;
        }
        let mut merged = read_settings(&self.path).unwrap_or_else(|| self.data.clone());
        if self.reset {
            merged.retain(|key, _| RESET_KEEPS.contains(&key.as_str()));
        }
        for key in &self.changed {
            if let Some(value) = self.data.get(key) {
                merged.insert(key.clone(), value.clone());
            }
        }
        if merged
            .get(VERSION_KEY)
            .and_then(Value::as_i64)
            .is_none_or(|v| v < SETTINGS_VERSION)
        {
            merged.insert(VERSION_KEY.to_owned(), Value::from(SETTINGS_VERSION));
        }
        let bytes = serde_json::to_string_pretty(&merged)
            .map_err(|e| format!("serialize settings: {e}"))?;
        let tmp = self.path.with_extension("json.tmp");
        fs::write(&tmp, format!("{bytes}\n")).map_err(|e| format!("write temp settings: {e}"))?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = fs::set_permissions(&tmp, fs::Permissions::from_mode(0o600));
        }
        fs::rename(&tmp, &self.path).map_err(|e| format!("rename settings: {e}"))?;
        self.data = merged;
        self.changed.clear();
        self.reset = false;
        Ok(())
    }

    pub fn get_bool(&self, key: &str, default: bool) -> bool {
        self.lookup(key).and_then(Value::as_bool).unwrap_or(default)
    }

    /// Whether the windows use the desktop's title bar instead of their own.
    pub fn system_title_bar(&self) -> bool {
        self.get_bool("system_title_bar", false)
    }

    /// The theme as `window_chrome::apply_theme_pref` takes it: `dark`,
    /// `light`, `system`, or [`SYSTEM_COLORS`] for the desktop's colours too.
    pub fn theme_pref(&self) -> String {
        let theme = self.get_str("theme", "dark");
        if theme == "system" && self.get_bool("system_colors", false) {
            SYSTEM_COLORS.to_owned()
        } else {
            theme
        }
    }

    /// Turns the desktop's colours on or off. They come with its light or
    /// dark, so they bring the System theme with them.
    pub fn set_system_colors(&mut self, on: bool) {
        self.set_bool("system_colors", on);
        if on {
            self.set_str("theme", "system");
        }
    }

    /// Picks a theme. A pinned one turns the desktop's colours off.
    pub fn set_theme(&mut self, theme: &str) {
        self.set_str("theme", theme);
        if theme != "system" {
            self.set_bool("system_colors", false);
        }
    }

    pub fn get_i64(&self, key: &str, default: i64) -> i64 {
        self.lookup(key)
            .and_then(|v| v.as_i64().or_else(|| v.as_f64().map(|f| f as i64)))
            .unwrap_or(default)
    }

    pub fn get_str(&self, key: &str, default: &str) -> String {
        self.lookup(key)
            .and_then(Value::as_str)
            .unwrap_or(default)
            .to_owned()
    }

    pub fn get_string_list(&self, key: &str) -> Vec<String> {
        self.lookup(key)
            .and_then(Value::as_array)
            .map(|arr| {
                arr.iter()
                    .filter_map(Value::as_str)
                    .map(ToOwned::to_owned)
                    .collect()
            })
            .unwrap_or_default()
    }

    pub fn get_string_map(&self, key: &str) -> BTreeMap<String, String> {
        self.lookup(key)
            .and_then(Value::as_object)
            .map(|obj| {
                obj.iter()
                    .filter_map(|(k, v)| v.as_str().map(|s| (k.clone(), s.to_owned())))
                    .collect()
            })
            .unwrap_or_default()
    }

    fn set(&mut self, key: &str, val: Value) {
        self.data.insert(key.to_owned(), val);
        self.changed.insert(key.to_owned());
    }

    pub fn set_bool(&mut self, key: &str, val: bool) {
        self.set(key, Value::from(val));
    }

    pub fn set_i64(&mut self, key: &str, val: i64) {
        self.set(key, Value::from(val));
    }

    pub fn set_str(&mut self, key: &str, val: impl Into<String>) {
        self.set(key, Value::from(val.into()));
    }

    pub fn set_string_list(&mut self, key: &str, vals: &[String]) {
        let arr = vals.iter().map(|s| Value::from(s.as_str())).collect();
        self.set(key, Value::Array(arr));
    }

    pub fn set_string_map(&mut self, key: &str, map: &BTreeMap<String, String>) {
        let obj = map
            .iter()
            .map(|(k, v)| (k.clone(), Value::from(v.as_str())))
            .collect();
        self.set(key, Value::Object(obj));
    }

    /// Reset preferences to defaults while preserving `disabled_plugins` and `plugin_order`.
    pub fn reset_to_defaults(&mut self) {
        self.data
            .retain(|key, _| RESET_KEEPS.contains(&key.as_str()));
        self.changed.clear();
        self.reset = true;
    }
}

/// Visual glyph painted on a popup action button: either a VinoUI stroke [`Icon`]
/// or a compact text monogram (for paired codecs, case transforms, hashes, and brands).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ActionGlyph {
    Icon(Icon),
    Badge(&'static str),
}

/// Map a freedesktop/vinoPop icon name to a distinct [`ActionGlyph`] with zero
/// collisions across all built-in actions, plugins, and bundled recipes.
pub fn map_action_glyph(name: &str) -> ActionGlyph {
    let n = name.trim().to_ascii_lowercase();
    let n = n.strip_suffix("-symbolic").unwrap_or(&n);
    match n {
        // Core & editing actions (every action has a unique icon)
        "edit-copy" | "copy" => ActionGlyph::Icon(Icon::Copy),
        "edit-cut" | "cut" => ActionGlyph::Icon(Icon::Scissors),
        "edit-paste" | "paste" => ActionGlyph::Icon(Icon::Paste),
        "go-jump" => ActionGlyph::Icon(Icon::ReturnKey),
        "edit-select-all" => ActionGlyph::Icon(Icon::SelectAll),
        "edit-clear" => ActionGlyph::Icon(Icon::Backspace),
        "edit-delete" | "user-trash" | "trash" => ActionGlyph::Icon(Icon::Trash),
        "vinopop-clipboard" | "clipboard" => ActionGlyph::Icon(Icon::Clipboard),

        // Rich-text formatting
        "format-text-bold" => ActionGlyph::Icon(Icon::Bold),
        "format-text-italic" => ActionGlyph::Icon(Icon::Italic),
        "format-text-underline" => ActionGlyph::Icon(Icon::Underline),
        "format-text-strikethrough" => ActionGlyph::Icon(Icon::Strikethrough),
        "format-justify-left" => ActionGlyph::Icon(Icon::AlignLeft),

        // Offline AI & speech
        "view-list" => ActionGlyph::Icon(Icon::List),
        "document-edit" | "edit" => ActionGlyph::Icon(Icon::Edit),
        "dialog-question" => ActionGlyph::Icon(Icon::Help),
        "preferences-desktop-locale" | "vinopop-translate" | "translate" => {
            ActionGlyph::Icon(Icon::Translate)
        }
        "vinopop-vinospeak" | "audio-volume-high" | "audio-speakers" | "speaker" => {
            ActionGlyph::Icon(Icon::Speaker)
        }

        // Core desktop & system actions
        "pin" | "view-pin" | "bookmark-new" | "starred" | "non-starred" => {
            ActionGlyph::Icon(Icon::Pin)
        }
        "utilities-terminal" | "terminal" => ActionGlyph::Icon(Icon::Terminal),
        "web-browser" | "emblem-web" | "globe" => ActionGlyph::Icon(Icon::Globe),
        "mail-unread" | "mail-send" | "mail-message-new" => ActionGlyph::Icon(Icon::Mail),
        "folder" | "folder-open" | "system-file-manager" => ActionGlyph::Icon(Icon::Folder),
        "edit-find" | "system-search" | "search" => ActionGlyph::Icon(Icon::Search),
        "zoom-in" | "preferences-desktop-font" => ActionGlyph::Icon(Icon::ZoomIn),

        // Utility plugins
        "vinopop-qr" => ActionGlyph::Icon(Icon::QrCode),
        "accessories-calculator" | "vinopop-calculator" => ActionGlyph::Icon(Icon::Calculator),
        "vinopop-json" => ActionGlyph::Icon(Icon::Braces),
        "vinopop-wordcount" => ActionGlyph::Icon(Icon::Hash),
        "color-select" => ActionGlyph::Icon(Icon::Palette),
        "alarm" => ActionGlyph::Icon(Icon::Clock),
        "view-sort-ascending" => ActionGlyph::Icon(Icon::SortAsc),
        "object-flip-horizontal" => ActionGlyph::Icon(Icon::FlipH),
        "object-flip-vertical" => ActionGlyph::Icon(Icon::FlipV),
        "edit-clear-all" => ActionGlyph::Icon(Icon::Filter),
        "text-html" => ActionGlyph::Icon(Icon::Code),

        // Bundled recipes
        "mark-location" | "vinopop-maps" => ActionGlyph::Icon(Icon::MapPin),
        "accessories-dictionary" => ActionGlyph::Icon(Icon::Book),
        "package-x-generic" | "vinopop-package" => ActionGlyph::Icon(Icon::Package),
        "vinopop-npm" => ActionGlyph::Badge("npm"),
        "vinopop-pypi" => ActionGlyph::Badge("Py"),
        "vinopop-google" => ActionGlyph::Badge("G"),
        "vinopop-wikipedia" => ActionGlyph::Badge("W"),
        "vinopop-youtube" => ActionGlyph::Badge("YT"),
        "applications-development" | "vinopop-github" => ActionGlyph::Badge("GH"),
        "help-faq" | "vinopop-stackoverflow" => ActionGlyph::Badge("SO"),

        // Case conversion, codecs, and hashes (distinct monograms)
        "vinopop-case-upper" => ActionGlyph::Badge("AA"),
        "vinopop-case-lower" => ActionGlyph::Badge("aa"),
        "vinopop-case-title" => ActionGlyph::Badge("Aa"),
        "vinopop-slugify" => ActionGlyph::Badge("a-b"),
        "vinopop-base64-encode" => ActionGlyph::Badge("64+"),
        "vinopop-base64-decode" => ActionGlyph::Badge("64-"),
        "vinopop-url-encode" => ActionGlyph::Badge("%+"),
        "vinopop-url-decode" => ActionGlyph::Badge("%-"),
        "vinopop-html-encode" => ActionGlyph::Badge("&+"),
        "vinopop-html-decode" => ActionGlyph::Badge("&-"),
        "font-x-generic" => ActionGlyph::Badge("ABC"),
        "dialog-password" => ActionGlyph::Badge("JWT"),
        "security-medium" => ActionGlyph::Badge("MD5"),
        "security-high" => ActionGlyph::Badge("256"),

        // Generic / custom recipe icons
        "text-x-generic" | "document-new" => ActionGlyph::Icon(Icon::FileText),
        "image-x-generic" | "camera-photo" => ActionGlyph::Icon(Icon::Image),
        "dialog-information" | "help-about" => ActionGlyph::Icon(Icon::Info),
        "dialog-warning" => ActionGlyph::Icon(Icon::Warning),
        "preferences-system" | "emblem-system" => ActionGlyph::Icon(Icon::Settings),
        "application-x-executable" | "media-playback-start" => ActionGlyph::Icon(Icon::Play),
        "pan-down" | "go-down" => ActionGlyph::Icon(Icon::ChevronDown),
        "go-up" => ActionGlyph::Icon(Icon::ArrowUp),
        "list-add" | "add" => ActionGlyph::Icon(Icon::Plus),
        "window-close" | "process-stop" => ActionGlyph::Icon(Icon::Close),
        "channel-secure" => ActionGlyph::Icon(Icon::Lock),
        "input-keyboard" => ActionGlyph::Icon(Icon::Keyboard),
        "filter" => ActionGlyph::Icon(Icon::Filter),
        "link" => ActionGlyph::Icon(Icon::Link),
        "sparkles" | "ai" => ActionGlyph::Icon(Icon::Sparkles),
        _ if n.contains("search") || n.contains("find") => ActionGlyph::Icon(Icon::Search),
        _ if n.contains("copy") => ActionGlyph::Icon(Icon::Copy),
        _ if n.contains("cut") => ActionGlyph::Icon(Icon::Scissors),
        _ if n.contains("paste") => ActionGlyph::Icon(Icon::Paste),
        _ if n.contains("clip") => ActionGlyph::Icon(Icon::Clipboard),
        _ if n.contains("trash") || n.contains("delete") => ActionGlyph::Icon(Icon::Trash),
        _ if n.contains("term") || n.contains("shell") => ActionGlyph::Icon(Icon::Terminal),
        _ if n.contains("speak") || n.contains("audio") || n.contains("sound") => {
            ActionGlyph::Icon(Icon::Speaker)
        }
        _ if n.contains("web") || n.contains("url") || n.contains("globe") => {
            ActionGlyph::Icon(Icon::Globe)
        }
        _ if n.contains("edit") || n.contains("text") => ActionGlyph::Icon(Icon::Edit),
        _ if n.contains("folder") || n.contains("dir") => ActionGlyph::Icon(Icon::Folder),
        _ if n.contains("pin") || n.contains("star") || n.contains("book") => {
            ActionGlyph::Icon(Icon::Pin)
        }
        _ => ActionGlyph::Icon(Icon::Sparkles),
    }
}

/// Map a freedesktop/vinoPop icon name to a VinoUI stroke [`Icon`] (for picker buttons).
pub fn map_icon_name(name: &str) -> Icon {
    match map_action_glyph(name) {
        ActionGlyph::Icon(icon) => icon,
        ActionGlyph::Badge(_) => Icon::Sparkles,
    }
}

/// Curated icon choices for the Recipe Wizard and Icon Picker.
pub const PICKER_ICONS: &[(&str, &str)] = &[
    ("web-browser-symbolic", "Web / URL"),
    ("system-search-symbolic", "Search"),
    ("utilities-terminal-symbolic", "Terminal"),
    ("edit-copy-symbolic", "Copy"),
    ("vinopop-clipboard-symbolic", "Clipboard"),
    ("document-edit-symbolic", "Edit / Transform"),
    ("preferences-desktop-locale-symbolic", "Translate / Globe"),
    ("vinopop-vinospeak-symbolic", "Speak / Audio"),
    ("folder-symbolic", "Folder"),
    ("text-x-generic-symbolic", "Document"),
    ("image-x-generic-symbolic", "Image / QR"),
    ("accessories-calculator-symbolic", "Calculator / Code"),
    ("view-pin-symbolic", "Pin / Bookmark"),
    ("dialog-information-symbolic", "Notify / Info"),
    ("sparkles", "AI / Smart"),
    ("input-keyboard-symbolic", "Keyboard"),
    ("channel-secure-symbolic", "Lock / Security"),
    ("preferences-system-symbolic", "Settings"),
    ("media-playback-start-symbolic", "Run / Play"),
    ("filter", "Filter"),
];

/// Repo root directory (best-effort, for finding `plugins_repo/manifest.json` in a checkout).
pub fn repo_root() -> Option<PathBuf> {
    if let Ok(p) = std::env::var("VINOPOP_REPO_DIR") {
        let path = PathBuf::from(p);
        if path.join("plugins_repo/manifest.json").is_file() {
            return Some(path);
        }
    }
    if let Ok(exe) = std::env::current_exe() {
        for ancestor in exe.ancestors() {
            if ancestor.join("plugins_repo/manifest.json").is_file() {
                return Some(ancestor.to_path_buf());
            }
        }
    }
    let data = data_dir();
    for candidate in [data.join("app"), data] {
        if candidate.join("plugins_repo/manifest.json").is_file() {
            return Some(candidate);
        }
    }
    let cwd = std::env::current_dir().ok()?;
    if cwd.join("plugins_repo/manifest.json").is_file() {
        return Some(cwd);
    }
    None
}

/// Helper to compute total size of a directory in bytes (for Downloaded AI models display).
pub fn dir_size_bytes(path: &Path) -> u64 {
    let Ok(entries) = fs::read_dir(path) else {
        return 0;
    };
    let mut total = 0u64;
    for entry in entries.flatten() {
        let p = entry.path();
        if p.is_dir() {
            total += dir_size_bytes(&p);
        } else if let Ok(meta) = entry.metadata() {
            total += meta.len();
        }
    }
    total
}

pub fn format_bytes(bytes: u64) -> String {
    const KB: f64 = 1024.0;
    const MB: f64 = KB * 1024.0;
    const GB: f64 = MB * 1024.0;
    let b = bytes as f64;
    if b >= GB {
        format!("{:.1} GB", b / GB)
    } else if b >= MB {
        format!("{:.0} MB", b / MB)
    } else if b >= KB {
        format!("{:.0} KB", b / KB)
    } else {
        format!("{bytes} B")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn save_keeps_what_another_process_wrote() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        let mut window = SettingsStore::load_from(path.clone());
        let mut other = SettingsStore::load_from(path.clone());
        other.set_string_list("plugin_order", &["copy".into()]);
        other.save().unwrap();
        window.set_str("theme", "light");
        window.save().unwrap();
        let saved = SettingsStore::load_from(path);
        assert_eq!(saved.get_string_list("plugin_order"), ["copy"]);
        assert_eq!(saved.get_str("theme", ""), "light");
    }

    #[test]
    fn reset_drops_saved_preferences_and_keeps_plugin_choices() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        let mut store = SettingsStore::load_from(path.clone());
        store.set_str("theme", "light");
        store.set_string_list("disabled_plugins", &["qr".into()]);
        store.save().unwrap();
        store.reset_to_defaults();
        store.save().unwrap();
        let saved = SettingsStore::load_from(path);
        assert!(!saved.data.contains_key("theme"));
        assert_eq!(saved.get_string_list("disabled_plugins"), ["qr"]);
    }

    #[test]
    fn the_python_launcher_runs_on_the_daemons_interpreter() {
        let dir = tempfile::tempdir().unwrap();
        let script = dir.path().join("vinopop");
        fs::write(&script, "#!/usr/bin/env python3\n").unwrap();
        let bin = script.to_string_lossy().into_owned();
        let python = Some("/venv/bin/python".to_owned());
        assert_eq!(
            launcher_argv_for(bin.clone(), python.clone()),
            ["/venv/bin/python", &bin]
        );
        fs::write(&script, "#!/bin/bash\n").unwrap();
        assert_eq!(launcher_argv_for(bin.clone(), python), [bin]);
    }

    #[test]
    fn exec_arguments_are_quoted_like_core_autostart() {
        assert_eq!(exec_quote("/usr/bin/python3"), "/usr/bin/python3");
        assert_eq!(exec_quote("/My Code/vinopop"), "\"/My Code/vinopop\"");
        assert_eq!(exec_quote("/a%b"), "\"/a%%b\"");
        assert_eq!(exec_quote("/a$b"), "\"/a\\\\$b\"");
    }
}
