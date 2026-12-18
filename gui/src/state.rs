//! Shared XDG paths, settings JSON persistence, daemon signaling, and icon mapping
//! between the Python `vinoPop` daemon and the Rust `vinopop-gui` VinoUI windows.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use serde_json::{Map, Value};
use vino_ui::icons::Icon;

pub const APP_ID: &str = "io.github.karanshukla.vinoPop";
pub const SETTINGS_VERSION: i64 = 1;
pub const VERSION_KEY: &str = "_settings_version";

/// Version string stamped at release build time, or the crate version.
pub fn app_version() -> &'static str {
    option_env!("VINOPOP_VERSION").unwrap_or(env!("CARGO_PKG_VERSION"))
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

/// Find the `vinopop` CLI launcher so the GUI can signal the running daemon or run `--doctor`.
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

/// Send a `--trigger <action>` signal to the running `vinoPop` daemon in the background.
pub fn trigger_daemon(action: &str) {
    let bin = vinopop_bin();
    let action = action.to_owned();
    std::thread::spawn(move || {
        let _ = Command::new(bin).args(["--trigger", &action]).status();
    });
}

/// Open a path or URL with `xdg-open` in the background.
pub fn open_with_xdg(target: &str) {
    let target = target.to_owned();
    std::thread::spawn(move || {
        let _ = Command::new("xdg-open").arg(target).status();
    });
}

/// JSON-backed settings matching `core/settings.py`, preserving unknown keys on save.
#[derive(Debug, Clone)]
pub struct SettingsStore {
    pub path: PathBuf,
    pub data: Map<String, Value>,
}

impl SettingsStore {
    pub fn load() -> Self {
        Self::load_from(settings_path())
    }

    pub fn load_from(path: PathBuf) -> Self {
        let data = fs::read_to_string(&path)
            .ok()
            .and_then(|s| serde_json::from_str::<Value>(&s).ok())
            .and_then(|v| v.as_object().cloned())
            .unwrap_or_default();
        Self { path, data }
    }

    pub fn save(&self) -> Result<(), String> {
        if let Some(parent) = self.path.parent() {
            fs::create_dir_all(parent).map_err(|e| format!("create settings dir: {e}"))?;
        }
        let mut merged = self.data.clone();
        if merged
            .get(VERSION_KEY)
            .and_then(Value::as_i64)
            .is_none_or(|v| v < SETTINGS_VERSION)
        {
            merged.insert(VERSION_KEY.to_owned(), Value::from(SETTINGS_VERSION));
        }
        let bytes = serde_json::to_string_pretty(&Value::Object(merged))
            .map_err(|e| format!("serialize settings: {e}"))?;
        let tmp = self.path.with_extension("json.tmp");
        fs::write(&tmp, format!("{bytes}\n")).map_err(|e| format!("write temp settings: {e}"))?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = fs::set_permissions(&tmp, fs::Permissions::from_mode(0o600));
        }
        fs::rename(&tmp, &self.path).map_err(|e| format!("rename settings: {e}"))?;
        Ok(())
    }

    pub fn get_bool(&self, key: &str, default: bool) -> bool {
        self.data
            .get(key)
            .and_then(Value::as_bool)
            .unwrap_or(default)
    }

    pub fn get_i64(&self, key: &str, default: i64) -> i64 {
        self.data
            .get(key)
            .and_then(|v| v.as_i64().or_else(|| v.as_f64().map(|f| f as i64)))
            .unwrap_or(default)
    }

    pub fn get_str(&self, key: &str, default: &str) -> String {
        self.data
            .get(key)
            .and_then(Value::as_str)
            .unwrap_or(default)
            .to_owned()
    }

    pub fn get_string_list(&self, key: &str) -> Vec<String> {
        self.data
            .get(key)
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
        self.data
            .get(key)
            .and_then(Value::as_object)
            .map(|obj| {
                obj.iter()
                    .filter_map(|(k, v)| v.as_str().map(|s| (k.clone(), s.to_owned())))
                    .collect()
            })
            .unwrap_or_default()
    }

    pub fn set_bool(&mut self, key: &str, val: bool) {
        self.data.insert(key.to_owned(), Value::from(val));
    }

    pub fn set_i64(&mut self, key: &str, val: i64) {
        self.data.insert(key.to_owned(), Value::from(val));
    }

    pub fn set_str(&mut self, key: &str, val: impl Into<String>) {
        self.data.insert(key.to_owned(), Value::from(val.into()));
    }

    pub fn set_string_list(&mut self, key: &str, vals: &[String]) {
        let arr = vals.iter().map(|s| Value::from(s.as_str())).collect();
        self.data.insert(key.to_owned(), Value::Array(arr));
    }

    pub fn set_string_map(&mut self, key: &str, map: &BTreeMap<String, String>) {
        let obj = map
            .iter()
            .map(|(k, v)| (k.clone(), Value::from(v.as_str())))
            .collect();
        self.data.insert(key.to_owned(), Value::Object(obj));
    }

    /// Reset preferences to defaults while preserving `disabled_plugins` and `plugin_order`.
    pub fn reset_to_defaults(&mut self) {
        let disabled = self.data.get("disabled_plugins").cloned();
        let order = self.data.get("plugin_order").cloned();
        self.data.clear();
        self.data
            .insert(VERSION_KEY.to_owned(), Value::from(SETTINGS_VERSION));
        if let Some(v) = disabled {
            self.data.insert("disabled_plugins".to_owned(), v);
        }
        if let Some(v) = order {
            self.data.insert("plugin_order".to_owned(), v);
        }
    }
}

/// Map a freedesktop/vinoPop icon name to the closest VinoUI stroke [`Icon`].
pub fn map_icon_name(name: &str) -> Icon {
    let n = name.trim().to_ascii_lowercase();
    let n = n.strip_suffix("-symbolic").unwrap_or(&n);
    match n {
        "edit-copy" | "copy" => Icon::Copy,
        "edit-paste" | "vinopop-clipboard" | "clipboard" => Icon::Clipboard,
        "edit-cut" | "edit-clear" | "edit-delete" | "user-trash" | "trash" => Icon::Trash,
        "edit-select-all" | "view-list" => Icon::Sessions,
        "edit-find"
        | "system-search"
        | "vinopop-google"
        | "vinopop-wikipedia"
        | "vinopop-stackoverflow"
        | "vinopop-github"
        | "vinopop-youtube"
        | "search" => Icon::Search,
        "preferences-desktop-locale"
        | "vinopop-translate"
        | "web-browser"
        | "emblem-web"
        | "vinopop-maps"
        | "vinopop-url-encode"
        | "vinopop-url-decode"
        | "globe" => Icon::Globe,
        "vinopop-vinospeak" | "audio-volume-high" | "audio-speakers" | "speaker" => Icon::Speaker,
        "utilities-terminal" | "terminal" => Icon::Terminal,
        "document-edit"
        | "format-text-bold"
        | "format-text-italic"
        | "format-text-underline"
        | "vinopop-case-upper"
        | "vinopop-case-lower"
        | "vinopop-case-title"
        | "vinopop-slugify"
        | "edit" => Icon::Edit,
        "pin" | "view-pin" | "bookmark-new" | "starred" => Icon::Pin,
        "folder" | "folder-open" | "system-file-manager" => Icon::Folder,
        "text-x-generic" | "document-new" | "vinopop-json" | "vinopop-wordcount" => Icon::FileText,
        "image-x-generic" | "camera-photo" | "vinopop-qr" => Icon::Image,
        "accessories-calculator"
        | "vinopop-calculator"
        | "vinopop-base64-encode"
        | "vinopop-base64-decode"
        | "vinopop-html-encode"
        | "vinopop-html-decode"
        | "vinopop-package" => Icon::Sliders,
        "mail-unread" | "mail-send" | "mail-message-new" => Icon::FileText,
        "zoom-in" | "preferences-desktop-font" => Icon::Captions,
        "dialog-information" | "help-about" => Icon::Info,
        "dialog-warning" => Icon::Warning,
        "preferences-system" | "emblem-system" => Icon::Settings,
        "application-x-executable" | "media-playback-start" | "go-jump" => Icon::Play,
        "pan-down" | "go-down" => Icon::ChevronDown,
        "go-up" => Icon::ArrowUp,
        "list-add" | "add" => Icon::Plus,
        "window-close" | "process-stop" => Icon::Close,
        "security-high" | "channel-secure" => Icon::Lock,
        "input-keyboard" => Icon::Keyboard,
        "filter" => Icon::Filter,
        "sparkles" | "ai" => Icon::Sparkles,
        _ if n.contains("search") || n.contains("find") => Icon::Search,
        _ if n.contains("copy") => Icon::Copy,
        _ if n.contains("paste") || n.contains("clip") => Icon::Clipboard,
        _ if n.contains("trash") || n.contains("delete") => Icon::Trash,
        _ if n.contains("term") || n.contains("shell") => Icon::Terminal,
        _ if n.contains("speak") || n.contains("audio") || n.contains("sound") => Icon::Speaker,
        _ if n.contains("web")
            || n.contains("url")
            || n.contains("globe")
            || n.contains("lang") =>
        {
            Icon::Globe
        }
        _ if n.contains("edit") || n.contains("text") => Icon::Edit,
        _ if n.contains("folder") || n.contains("dir") => Icon::Folder,
        _ if n.contains("pin") || n.contains("star") || n.contains("book") => Icon::Pin,
        _ if n.contains("ai") || n.contains("spark") || n.contains("magic") => Icon::Sparkles,
        _ => Icon::Sparkles,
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
    ("security-high-symbolic", "Lock / Security"),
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
    if data.join("plugins_repo/manifest.json").is_file() {
        return Some(data);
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
