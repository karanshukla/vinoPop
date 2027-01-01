//! Plugin Manager window (Available, Installed, Custom + Recipe Wizard + Icon Picker, Order)
//! built with VinoUI (`vino-user-interface`).

use std::collections::HashSet;
use std::fs;
use std::path::PathBuf;
use std::process::ExitCode;

use serde::{Deserialize, Serialize};
use vino_ui::a11y;
use vino_ui::eframe::{self, egui};
use vino_ui::icons::{self, Icon};
use vino_ui::widgets::{self, Button, ChipKind, Dialog, Row, TextField, Tone};
use vino_ui::{logo, theme, window};

use crate::state::{
    APP_ID, PICKER_ICONS, SettingsStore, map_icon_name, repo_root, trigger_daemon,
    user_plugins_dir, user_recipes_dir,
};
use crate::window_chrome::{ChromeState, install_theme, standard_options};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PluginTab {
    Available,
    Installed,
    Custom,
    Order,
}

impl PluginTab {
    pub const ALL: [Self; 4] = [Self::Available, Self::Installed, Self::Custom, Self::Order];

    pub fn parse(s: &str) -> Option<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "available" | "browse" => Some(Self::Available),
            "installed" => Some(Self::Installed),
            "custom" | "recipes" => Some(Self::Custom),
            "order" => Some(Self::Order),
            _ => None,
        }
    }

    pub fn title(self) -> &'static str {
        match self {
            Self::Available => "Available",
            Self::Installed => "Installed",
            Self::Custom => "Custom",
            Self::Order => "Order",
        }
    }

    pub fn icon(self) -> Icon {
        match self {
            Self::Available => Icon::Download,
            Self::Installed => Icon::Integration,
            Self::Custom => Icon::Edit,
            Self::Order => Icon::Sliders,
        }
    }
}

#[derive(Debug, Clone, Deserialize)]
pub struct ManifestEntry {
    #[serde(default)]
    pub kind: String,
    #[serde(default)]
    pub file: String,
    #[serde(default)]
    pub recipe: String,
    #[serde(default)]
    pub version: u32,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub category: String,
}

impl ManifestEntry {
    pub(crate) fn is_recipe(&self) -> bool {
        self.kind == "recipe" || !self.recipe.is_empty()
    }

    pub(crate) fn filename(&self) -> &str {
        if !self.file.is_empty() {
            &self.file
        } else {
            &self.recipe
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RecipeAction {
    #[serde(rename = "type", default = "default_recipe_action")]
    pub kind: String,
    #[serde(default)]
    pub template: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub steps: Vec<serde_json::Value>,
    /// Keys the wizard has no field for, written back as they were.
    #[serde(flatten)]
    pub extra: serde_json::Map<String, serde_json::Value>,
}

impl Default for RecipeAction {
    fn default() -> Self {
        Self {
            kind: default_recipe_action(),
            template: "https://example.com/?q={text_url}".to_owned(),
            title: None,
            steps: Vec::new(),
            extra: serde_json::Map::new(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RecipeData {
    pub name: String,
    #[serde(default = "default_recipe_version")]
    pub version: u32,
    #[serde(default)]
    pub tooltip: String,
    #[serde(default = "default_recipe_icon")]
    pub icon: String,
    #[serde(default)]
    pub content_types: Vec<String>,
    #[serde(default = "unset_recipe_priority")]
    pub priority: i32,
    #[serde(default)]
    pub action: RecipeAction,
    #[serde(default = "enabled_by_default", skip_serializing_if = "is_true")]
    pub enabled: bool,
    /// Keys the wizard has no field for, written back as they were.
    #[serde(flatten)]
    pub extra: serde_json::Map<String, serde_json::Value>,
}

impl RecipeData {
    fn display_label(&self) -> &str {
        if !self.tooltip.trim().is_empty() {
            self.tooltip.trim()
        } else {
            &self.name
        }
    }
}

fn default_recipe_version() -> u32 {
    1
}

/// A new recipe's priority.
fn default_recipe_priority() -> i32 {
    50
}

/// What `recipe_loader.load_recipes` gives a recipe that doesn't say.
fn unset_recipe_priority() -> i32 {
    200
}

fn enabled_by_default() -> bool {
    true
}

fn is_true(value: &bool) -> bool {
    *value
}

fn default_recipe_icon() -> String {
    "web-browser-symbolic".to_owned()
}

fn default_recipe_action() -> String {
    "open_url".to_owned()
}

impl Default for RecipeData {
    fn default() -> Self {
        Self {
            name: String::new(),
            version: default_recipe_version(),
            tooltip: String::new(),
            icon: default_recipe_icon(),
            content_types: Vec::new(),
            priority: default_recipe_priority(),
            action: RecipeAction::default(),
            enabled: true,
            extra: serde_json::Map::new(),
        }
    }
}

#[derive(Debug, Clone)]
struct RecipeWizardState {
    step: usize,
    editing_file: Option<PathBuf>,
    recipe: RecipeData,
    icon_search: String,
    show_icon_picker: bool,
    all_content_types: bool,
    error: Option<String>,
}

impl RecipeWizardState {
    fn new_recipe() -> Self {
        Self {
            step: 0,
            editing_file: None,
            recipe: RecipeData::default(),
            icon_search: String::new(),
            show_icon_picker: false,
            all_content_types: true,
            error: None,
        }
    }

    fn edit(path: PathBuf, recipe: RecipeData) -> Self {
        let all_content_types = recipe.content_types.is_empty();
        Self {
            step: 1,
            editing_file: Some(path),
            recipe,
            icon_search: String::new(),
            show_icon_picker: false,
            all_content_types,
            error: None,
        }
    }
}

pub struct PluginManagerWindow {
    pub tab: PluginTab,
    pub store: SettingsStore,
    chrome: ChromeState,
    manifest: Vec<ManifestEntry>,
    installed_files: Vec<(String, Vec<String>)>,
    recipes: Vec<(PathBuf, RecipeData)>,
    order_items: Vec<String>,
    wizard: Option<RecipeWizardState>,
    /// The custom action whose Delete waits for a second click.
    confirm_delete: Option<PathBuf>,
    /// The available plugin filename whose Remove waits for confirmation.
    confirm_remove_available: Option<String>,
    /// The installed plugin filename whose Remove waits for confirmation.
    confirm_remove_installed: Option<String>,
    search: String,
    toast: Option<(Tone, String)>,
}

impl PluginManagerWindow {
    pub fn new(tab: Option<PluginTab>, store: SettingsStore) -> Self {
        let mut win = Self {
            tab: tab.unwrap_or(PluginTab::Available),
            store,
            chrome: ChromeState::new(),
            manifest: Vec::new(),
            installed_files: Vec::new(),
            recipes: Vec::new(),
            order_items: Vec::new(),
            wizard: None,
            confirm_delete: None,
            confirm_remove_available: None,
            confirm_remove_installed: None,
            search: String::new(),
            toast: None,
        };
        win.refresh_all();
        win
    }

    pub fn refresh_all(&mut self) {
        self.manifest = load_manifest();
        self.installed_files = list_installed_py();
        self.recipes = list_user_recipes();
        self.rebuild_order_list();
    }

    fn rebuild_order_list(&mut self) {
        let saved = self.store.get_string_list("plugin_order");
        let mut known: Vec<String> = vec![
            "copy".to_owned(),
            "pin-as-snippet".to_owned(),
            "open-url".to_owned(),
            "compose-email".to_owned(),
            "open-path".to_owned(),
            "run-terminal".to_owned(),
            "search-web".to_owned(),
        ];
        for (_, ids) in &self.installed_files {
            for id in ids {
                known.push(id.clone());
            }
        }
        for (_, r) in &self.recipes {
            if !r.name.is_empty() {
                known.push(r.name.clone());
            }
        }
        let mut ordered: Vec<String> = Vec::new();
        let mut seen: HashSet<String> = HashSet::new();
        for id in saved {
            if seen.insert(id.clone()) {
                ordered.push(id);
            }
        }
        for id in known {
            if seen.insert(id.clone()) {
                ordered.push(id);
            }
        }
        self.order_items = ordered;
    }

    fn save_and_reload(&mut self) {
        if let Err(err) = self.store.save() {
            self.toast = Some((Tone::Error, format!("Could not save settings: {err}")));
            return;
        }
        trigger_daemon("reload-plugins");
    }

    fn is_entry_installed(&self, entry: &ManifestEntry) -> bool {
        let filename = entry.filename();
        if filename.is_empty() {
            return false;
        }
        if entry.is_recipe() {
            user_recipes_dir().join(filename).is_file()
        } else {
            user_plugins_dir().join(filename).is_file()
        }
    }

    fn is_entry_outdated(&self, entry: &ManifestEntry) -> bool {
        if entry.version == 0 {
            return false;
        }
        let filename = entry.filename();
        if filename.is_empty() {
            return false;
        }
        let dst = if entry.is_recipe() {
            user_recipes_dir().join(filename)
        } else {
            user_plugins_dir().join(filename)
        };
        let Ok(text) = fs::read_to_string(&dst) else {
            return false;
        };
        let installed_ver = if entry.is_recipe() {
            serde_json::from_str::<serde_json::Value>(&text)
                .ok()
                .and_then(|v| v.get("version").and_then(|n| n.as_u64()))
                .unwrap_or(0) as u32
        } else {
            text.lines()
                .next()
                .and_then(|line| line.strip_prefix("# vinopop-plugin-version:"))
                .and_then(|v| v.trim().parse::<u32>().ok())
                .unwrap_or(0)
        };
        installed_ver < entry.version
    }

    fn install_entry(&mut self, entry: &ManifestEntry, is_update: bool) {
        let Some(root) = repo_root() else {
            self.toast = Some((
                Tone::Error,
                "Could not locate bundled plugins directory.".to_owned(),
            ));
            return;
        };
        let filename = entry.filename();
        let (src, dst_dir) = if entry.is_recipe() {
            (
                root.join("plugins_repo/recipes").join(filename),
                user_recipes_dir(),
            )
        } else {
            (root.join("plugins_repo").join(filename), user_plugins_dir())
        };
        if let Err(err) = fs::create_dir_all(&dst_dir) {
            self.toast = Some((Tone::Error, format!("Create dir failed: {err}")));
            return;
        }
        let dst = dst_dir.join(filename);
        let res = if entry.is_recipe() && is_update && dst.is_file() {
            let prev_enabled = fs::read_to_string(&dst)
                .ok()
                .and_then(|s| serde_json::from_str::<serde_json::Value>(&s).ok())
                .and_then(|v| v.get("enabled").and_then(|b| b.as_bool()));
            match fs::read_to_string(&src)
                .map_err(|e| e.to_string())
                .and_then(|s| {
                    serde_json::from_str::<serde_json::Value>(&s).map_err(|e| e.to_string())
                }) {
                Ok(mut val) => {
                    if let (Some(enabled), Some(obj)) = (prev_enabled, val.as_object_mut()) {
                        obj.insert("enabled".to_owned(), serde_json::Value::Bool(enabled));
                    }
                    serde_json::to_string_pretty(&val)
                        .map_err(|e| e.to_string())
                        .and_then(|out| fs::write(&dst, out).map_err(|e| e.to_string()))
                }
                Err(e) => Err(e),
            }
        } else {
            fs::copy(&src, &dst).map(|_| ()).map_err(|e| e.to_string())
        };
        match res {
            Ok(()) => {
                let verb = if is_update { "Updated" } else { "Installed" };
                self.toast = Some((Tone::Info, format!("{verb} {}.", entry.title)));
                self.refresh_all();
                trigger_daemon("reload-plugins");
            }
            Err(err) => {
                let verb = if is_update { "Update" } else { "Install" };
                self.toast = Some((Tone::Error, format!("{verb} failed: {err}")));
            }
        }
    }

    fn remove_entry(&mut self, entry: &ManifestEntry) {
        let filename = entry.filename();
        let target = if entry.is_recipe() {
            user_recipes_dir().join(filename)
        } else {
            user_plugins_dir().join(filename)
        };
        if let Err(err) = fs::remove_file(&target) {
            self.toast = Some((Tone::Error, format!("Remove failed: {err}")));
            return;
        }
        self.toast = Some((Tone::Info, format!("Removed {}.", entry.title)));
        self.refresh_all();
        trigger_daemon("reload-plugins");
    }

    pub fn show(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        self.chrome.sync_on_focus(&ctx);
        let p = theme::palette(&ctx);
        let win_w = ctx.content_rect().width();
        let wide = win_w >= widgets::SIDEBAR_FROM;

        let hdr = self.chrome.header_colors(&ctx);
        let app_title_bar = self.chrome.app_title_bar;
        if wide {
            egui::Panel::left("plugins_sidebar")
                .exact_size(widgets::sidebar_width(win_w))
                .resizable(false)
                .frame(widgets::sidebar_frame(p))
                .show(ui, |ui| {
                    widgets::sidebar_brand(ui, Some(logo::pop), "Plugins", "Actions & recipes");
                    if app_title_bar {
                        let clip = ui.clip_rect();
                        let brand_bottom = ui.min_rect().bottom();
                        window::drag(
                            ui,
                            egui::Rect::from_x_y_ranges(clip.x_range(), clip.top()..=brand_bottom),
                            "brand",
                        );
                    }
                    ui.add_space(4.0);
                    ui.vertical(|ui| {
                        a11y::tab_list(ui, "Plugin sections");
                        for tab in PluginTab::ALL {
                            if widgets::nav_item(
                                ui,
                                tab.icon(),
                                tab.title(),
                                tab.title(),
                                self.tab == tab,
                                None,
                            )
                            .clicked()
                            {
                                self.tab = tab;
                            }
                        }
                    });
                });
        } else {
            egui::Panel::top("plugins_header")
                .frame(widgets::header_frame(hdr, p))
                .show(ui, |ui| {
                    if self.chrome.app_title_bar {
                        window::drag(ui, ui.clip_rect(), "header");
                    }
                    ui.horizontal(|ui| {
                        logo::pop(ui, 22.0);
                        ui.add_space(6.0);
                        widgets::window_title(ui, "vinoPop Plugins", hdr.text);
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if self.chrome.app_title_bar {
                                window::controls(ui);
                            }
                        });
                    });
                    ui.add_space(6.0);
                    ui.horizontal(|ui| {
                        a11y::tab_list(ui, "Plugin sections");
                        for tab in PluginTab::ALL {
                            if widgets::tab(ui, tab.title(), self.tab == tab, true, hdr).clicked() {
                                self.tab = tab;
                            }
                        }
                    });
                });
        }

        let bar = wide && app_title_bar;
        if bar {
            let title = self.tab.title();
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
                widgets::page_scroll(ui, self.tab.title(), widgets::CONTENT_MAX, |ui| {
                    if !bar {
                        widgets::title(ui, self.tab.title());
                    }
                    match self.tab {
                        PluginTab::Available => self.show_available(ui),
                        PluginTab::Installed => self.show_installed(ui),
                        PluginTab::Custom => self.show_custom(ui),
                        PluginTab::Order => self.show_order(ui),
                    }
                });
            });

        self.show_wizard_modal(&ctx);
        if let Some((tone, ref msg)) = self.toast
            && widgets::toast(&ctx, tone, msg)
        {
            self.toast = None;
        }
        if self.chrome.app_title_bar {
            window::edges(ui);
        }
    }

    fn show_available(&mut self, ui: &mut egui::Ui) {
        widgets::search_field(
            ui,
            &mut self.search,
            "Filter plugins…",
            "Filter plugins",
            280.0,
        );
        ui.add_space(8.0);
        let q = self.search.trim().to_ascii_lowercase();
        let entries: Vec<ManifestEntry> = self
            .manifest
            .iter()
            .filter(|e| {
                q.is_empty()
                    || e.title.to_ascii_lowercase().contains(&q)
                    || e.description.to_ascii_lowercase().contains(&q)
                    || e.category.to_ascii_lowercase().contains(&q)
            })
            .cloned()
            .collect();

        if entries.is_empty() {
            widgets::empty_state(ui, "No matching plugins found.", |_| {});
            return;
        }

        let p = theme::palette(ui.ctx());
        let mut install_target: Option<ManifestEntry> = None;
        let mut update_target: Option<ManifestEntry> = None;
        let mut remove_target: Option<ManifestEntry> = None;
        let mut confirm_remove = self.confirm_remove_available.clone();
        widgets::group(ui, |ui| {
            for entry in &entries {
                let installed = self.is_entry_installed(entry);
                let outdated = installed && self.is_entry_outdated(entry);
                let filename = entry.filename();
                let title = if entry.title.is_empty() {
                    filename
                } else {
                    &entry.title
                };
                let desc = entry.description.replace('→', "->").replace('↔', "<->");
                let confirming =
                    installed && self.confirm_remove_available.as_deref() == Some(filename);
                let row = if confirming {
                    Row::new(title)
                        .help("This plugin will be removed from your plugins folder.")
                        .tint(p.error_tint)
                        .tone(Tone::Error)
                } else {
                    Row::new(title).help(&desc)
                };
                row.show(ui, |ui, _| {
                    crate::controls::in_order(ui, |ui| {
                        if confirming {
                            if a11y::for_what(ui.add(Button::destructive("Remove").small()), title)
                                .clicked()
                            {
                                remove_target = Some(entry.clone());
                                confirm_remove = None;
                            }
                            if ui.add(Button::ghost("Cancel").small()).clicked() {
                                confirm_remove = None;
                            }
                            return;
                        }
                        if !entry.category.is_empty() {
                            widgets::tag(ui, Tone::Neutral, &entry.category);
                        }
                        if installed {
                            if outdated
                                && a11y::for_what(ui.add(Button::tonal("Update").small()), title)
                                    .clicked()
                            {
                                update_target = Some(entry.clone());
                            }
                            if a11y::for_what(ui.add(Button::secondary("Remove").small()), title)
                                .clicked()
                            {
                                confirm_remove = Some(filename.to_owned());
                            }
                        } else if a11y::for_what(ui.add(Button::tonal("Install").small()), title)
                            .clicked()
                        {
                            install_target = Some(entry.clone());
                        }
                    });
                });
            }
        });
        self.confirm_remove_available = confirm_remove;

        if let Some(e) = install_target {
            self.install_entry(&e, false);
        }
        if let Some(e) = update_target {
            self.install_entry(&e, true);
        }
        if let Some(e) = remove_target {
            self.remove_entry(&e);
        }
    }

    fn show_installed(&mut self, ui: &mut egui::Ui) {
        if self.installed_files.is_empty() {
            widgets::empty_state(
                ui,
                "No Python plugins installed in ~/.config/vinopop/plugins.",
                |_| {},
            );
            return;
        }
        let p = theme::palette(ui.ctx());
        let mut disabled: HashSet<String> = self
            .store
            .get_string_list("disabled_plugins")
            .into_iter()
            .collect();
        let mut confirm_remove = self.confirm_remove_installed.clone();
        let mut remove_file: Option<String> = None;
        let mut changed = false;

        widgets::group(ui, |ui| {
            for (file, ids) in &self.installed_files {
                let mut enabled = ids.iter().any(|id| !disabled.contains(id));
                let help = ids.join(", ");
                let confirming = self.confirm_remove_installed.as_deref() == Some(file.as_str());
                let row = if confirming {
                    Row::new(file)
                        .help("This plugin file will be permanently deleted.")
                        .tint(p.error_tint)
                        .tone(Tone::Error)
                } else {
                    Row::new(file).help(&help)
                };
                row.show(ui, |ui, _| {
                    if confirming {
                        crate::controls::in_order(ui, |ui| {
                            if a11y::for_what(ui.add(Button::destructive("Remove").small()), file)
                                .clicked()
                            {
                                remove_file = Some(file.clone());
                                confirm_remove = None;
                            }
                            if ui.add(Button::ghost("Cancel").small()).clicked() {
                                confirm_remove = None;
                            }
                        });
                        return;
                    }
                    ui.horizontal(|ui| {
                        if widgets::switch(ui, &mut enabled, file).changed() {
                            for id in ids {
                                if enabled {
                                    disabled.remove(id);
                                } else {
                                    disabled.insert(id.clone());
                                }
                            }
                            changed = true;
                        }
                        if a11y::for_what(ui.add(Button::secondary("Remove").small()), file)
                            .clicked()
                        {
                            confirm_remove = Some(file.clone());
                        }
                    });
                });
            }
        });
        self.confirm_remove_installed = confirm_remove;

        if changed {
            let mut list: Vec<String> = disabled.into_iter().collect();
            list.sort();
            self.store.set_string_list("disabled_plugins", &list);
            self.save_and_reload();
        }
        if let Some(file) = remove_file {
            let _ = fs::remove_file(user_plugins_dir().join(&file));
            self.refresh_all();
            trigger_daemon("reload-plugins");
        }
    }

    fn show_custom(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            if ui.add(Button::primary("New action…")).clicked() {
                self.wizard = Some(RecipeWizardState::new_recipe());
            }
        });
        ui.add_space(10.0);

        if self.recipes.is_empty() {
            widgets::empty_state(
                ui,
                "No custom actions yet. Create one to open URLs, run commands, or transform text.",
                |_| {},
            );
            return;
        }

        let p = theme::palette(ui.ctx());
        let mut disabled: HashSet<String> = self
            .store
            .get_string_list("disabled_plugins")
            .into_iter()
            .collect();
        let mut edit_req: Option<(PathBuf, RecipeData)> = None;
        let mut confirm_req = self.confirm_delete.clone();
        let mut delete_req: Option<PathBuf> = None;
        let mut disabled_changed = false;
        let mut switch_on: Option<(PathBuf, RecipeData)> = None;

        widgets::group(ui, |ui| {
            for (path, recipe) in &self.recipes {
                let mut enabled = recipe.enabled && !disabled.contains(&recipe.name);
                let label = recipe.display_label();
                let help = format!("{} · {}", recipe.name, recipe.action.kind);
                let confirming = self.confirm_delete.as_ref() == Some(path);
                let row = if confirming {
                    Row::new(label)
                        .help("This custom action will be permanently deleted.")
                        .tint(p.error_tint)
                        .tone(Tone::Error)
                } else {
                    Row::new(label).help(&help)
                };
                row.show(ui, |ui, _| {
                    if confirming {
                        crate::controls::in_order(ui, |ui| {
                            if a11y::for_what(
                                ui.add(Button::destructive("Confirm delete").small()),
                                label,
                            )
                            .clicked()
                            {
                                delete_req = Some(path.clone());
                                confirm_req = None;
                            }
                            if ui.add(Button::ghost("Cancel").small()).clicked() {
                                confirm_req = None;
                            }
                        });
                        return;
                    }
                    ui.horizontal(|ui| {
                        if widgets::switch(ui, &mut enabled, &recipe.name).changed() {
                            if enabled {
                                disabled.remove(&recipe.name);
                                if !recipe.enabled {
                                    switch_on = Some((path.clone(), recipe.clone()));
                                }
                            } else {
                                disabled.insert(recipe.name.clone());
                            }
                            disabled_changed = true;
                        }
                        if a11y::for_what(ui.add(Button::secondary("Edit").small()), label)
                            .clicked()
                        {
                            edit_req = Some((path.clone(), recipe.clone()));
                        }
                        if a11y::for_what(ui.add(Button::ghost("Delete…").small()), label).clicked()
                        {
                            confirm_req = Some(path.clone());
                        }
                    });
                });
            }
        });

        self.confirm_delete = confirm_req;

        if let Some((path, mut recipe)) = switch_on {
            recipe.enabled = true;
            if let Err(err) = write_recipe(&path, &recipe) {
                self.toast = Some((Tone::Error, err));
                return;
            }
            self.refresh_all();
        }
        if disabled_changed {
            let mut list: Vec<String> = disabled.into_iter().collect();
            list.sort();
            self.store.set_string_list("disabled_plugins", &list);
            self.save_and_reload();
        }
        if let Some((path, recipe)) = edit_req {
            self.wizard = Some(RecipeWizardState::edit(path, recipe));
        }
        if let Some(path) = delete_req {
            if let Err(err) = fs::remove_file(&path) {
                self.toast = Some((Tone::Error, format!("Could not delete the action: {err}")));
                return;
            }
            self.refresh_all();
            trigger_daemon("reload-plugins");
        }
    }

    fn show_order(&mut self, ui: &mut egui::Ui) {
        if self.order_items.is_empty() {
            widgets::empty_state(ui, "No plugins available to reorder.", |_| {});
            return;
        }
        let mut swap: Option<(usize, usize)> = None;
        let len = self.order_items.len();
        widgets::group(ui, |ui| {
            for (idx, item) in self.order_items.iter().enumerate() {
                Row::new(item).show(ui, |ui, _| {
                    crate::controls::in_order(ui, |ui| {
                        if a11y::for_what(
                            ui.add_enabled(
                                idx > 0,
                                Button::secondary("Up").icon(Icon::ArrowUp).small(),
                            ),
                            item,
                        )
                        .clicked()
                        {
                            swap = Some((idx, idx - 1));
                        }
                        if a11y::for_what(
                            ui.add_enabled(
                                idx + 1 < len,
                                Button::secondary("Down").icon(Icon::ArrowDown).small(),
                            ),
                            item,
                        )
                        .clicked()
                        {
                            swap = Some((idx, idx + 1));
                        }
                    });
                });
            }
        });
        if let Some((a, b)) = swap {
            self.order_items.swap(a, b);
            self.store
                .set_string_list("plugin_order", &self.order_items);
            self.save_and_reload();
        }
    }

    fn show_wizard_modal(&mut self, ctx: &egui::Context) {
        let Some(wiz) = self.wizard.as_mut() else {
            return;
        };
        let p = theme::palette(ctx);
        let mut close_wizard = false;
        let mut save_recipe: Option<(Option<PathBuf>, RecipeData)> = None;

        let shown = Dialog::new("Custom action wizard").width(600.0).holds_work().show(ctx, |ui| {
                let steps = ["Intro", "Action", "Label & Icon", "Details", "Filter", "Confirm"];
                ui.horizontal_wrapped(|ui| {
                    for (i, label) in steps.iter().enumerate() {
                        let kind = if i == wiz.step {
                            ChipKind::Ok
                        } else {
                            ChipKind::Neutral
                        };
                        widgets::chip(ui, kind, label);
                    }
                });
                ui.add_space(10.0);

                if let Some(ref err) = wiz.error {
                    widgets::banner(ui, Tone::Error, err, |_| {});
                    ui.add_space(6.0);
                }

                match wiz.step {
                    0 => {
                        ui.label("Create a custom button for the vinoPop action bar.");
                        ui.add_space(6.0);
                        widgets::small(
                            ui,
                            "1. Select text anywhere  ->  2. Click your button  ->  3. Open a URL, run a command, copy a template, or notify.",
                        );
                    }
                    1 => {
                        ui.label("Choose what this button does:");
                        ui.add_space(6.0);
                        let actions = [
                            ("open_url", "Open URL", "Open a website with {text_url} or {text}."),
                            ("run_command", "Run command", "Run a shell command with the selection."),
                            ("copy_transformed", "Copy transformed", "Format and copy text to clipboard."),
                            ("notify", "Show notification", "Display a desktop notification."),
                        ];
                        widgets::group(ui, |ui| {
                            for (key, title, help) in actions {
                                let selected = wiz.recipe.action.kind == key;
                                Row::new(title).help(help).show(ui, |ui, _| {
                                    let btn = if selected {
                                        Button::tonal("Selected").small()
                                    } else {
                                        Button::secondary("Choose").small()
                                    };
                                    if a11y::for_what(ui.add(btn), title).clicked() {
                                        wiz.recipe.action.kind = key.to_owned();
                                        if wiz.recipe.action.template.is_empty()
                                            || wiz.recipe.action.template
                                                == "https://example.com/?q={text_url}"
                                        {
                                            wiz.recipe.action.template = match key {
                                                "open_url" => {
                                                    "https://example.com/?q={text_url}".to_owned()
                                                }
                                                "run_command" => "echo {text}".to_owned(),
                                                _ => "{text}".to_owned(),
                                            };
                                        }
                                    }
                                });
                            }
                        });
                    }
                    2 => {
                        widgets::group(ui, |ui| {
                            Row::new("Button label")
                                .help("Shown in the popup tooltip and Plugin Manager.")
                                .show(ui, |ui, named| {
                                    named(ui.add(widgets::field(
                                        &mut wiz.recipe.tooltip,
                                        "Search MDN",
                                        240.0,
                                    )));
                                });
                            Row::new("Slug ID")
                                .help("Alphanumeric, '-' or '_' only. Auto-filled from label if blank.")
                                .show(ui, |ui, named| {
                                    named(ui.add(widgets::field(
                                        &mut wiz.recipe.name,
                                        "search-mdn",
                                        240.0,
                                    )));
                                });
                            Row::new("Icon").show(ui, |ui, _| {
                                crate::controls::in_order(ui, |ui| {
                                    icons::icon(ui, map_icon_name(&wiz.recipe.icon), 18.0, p.text);
                                    widgets::mono(ui, &wiz.recipe.icon);
                                    if ui
                                        .add(Button::secondary("Browse icons…").small())
                                        .clicked()
                                    {
                                        wiz.show_icon_picker = !wiz.show_icon_picker;
                                    }
                                });
                            });
                        });

                        if wiz.show_icon_picker {
                            ui.add_space(8.0);
                            widgets::search_field(
                                ui,
                                &mut wiz.icon_search,
                                "Filter icons…",
                                "Filter icons",
                                220.0,
                            );
                            ui.add_space(4.0);
                            let q = wiz.icon_search.trim().to_ascii_lowercase();
                            egui::ScrollArea::vertical().max_height(150.0).show(ui, |ui| {
                                ui.horizontal_wrapped(|ui| {
                                    for (icon_name, label) in PICKER_ICONS {
                                        if !q.is_empty()
                                            && !icon_name.contains(&q)
                                            && !label.to_ascii_lowercase().contains(&q)
                                        {
                                            continue;
                                        }
                                        if ui
                                            .add(
                                                Button::secondary(*label)
                                                    .icon(map_icon_name(icon_name))
                                                    .small(),
                                            )
                                            .clicked()
                                        {
                                            wiz.recipe.icon = (*icon_name).to_owned();
                                            wiz.show_icon_picker = false;
                                        }
                                    }
                                });
                            });
                        }
                    }
                    3 => {
                        let label = match wiz.recipe.action.kind.as_str() {
                            "open_url" => "URL template (use {text_url} for URL-encoded text):",
                            "run_command" => "Command template (use {text} for selection):",
                            "notify" => "Notification message template:",
                            _ => "Output template:",
                        };
                        ui.label(label);
                        TextField::new(&mut wiz.recipe.action.template)
                            .name(label)
                            .mono()
                            .rows(5)
                            .show(ui);
                        ui.horizontal_wrapped(|ui| {
                            for ph in ["{text}", "{text_url}", "{text_upper}", "{text_lower}", "{text_strip}"] {
                                if ui.add(Button::secondary(ph).small()).clicked() {
                                    wiz.recipe.action.template.push_str(ph);
                                }
                            }
                        });
                    }
                    4 => {
                        widgets::group(ui, |ui| {
                            Row::new("Show for all text")
                                .help("Turn off to limit this button to specific content types.")
                                .show(ui, |ui, _| {
                                    widgets::switch(ui, &mut wiz.all_content_types, "Show for all text");
                                });
                        });
                        if !wiz.all_content_types {
                            ui.add_space(6.0);
                            let types = [
                                ("url", "URL"),
                                ("email", "Email address"),
                                ("path", "File path"),
                                ("command", "Shell command"),
                                ("plain_text", "Plain text"),
                            ];
                            widgets::group(ui, |ui| {
                                widgets::group_section(ui, |ui| {
                                    for (ct, label) in types {
                                        let mut on = wiz.recipe.content_types.iter().any(|c| c == ct);
                                        if widgets::checkbox(ui, &mut on, label).changed() {
                                            if on {
                                                wiz.recipe.content_types.push(ct.to_owned());
                                            } else {
                                                wiz.recipe.content_types.retain(|c| c != ct);
                                            }
                                        }
                                    }
                                });
                            });
                        }
                    }
                    _ => {
                        widgets::group(ui, |ui| {
                            Row::new("Label").show(ui, |ui, _| {
                                ui.label(wiz.recipe.display_label());
                            });
                            Row::new("Slug ID").show(ui, |ui, _| {
                                let preview_id = if wiz.recipe.name.trim().is_empty() {
                                    slugify(&wiz.recipe.tooltip)
                                } else {
                                    slugify(&wiz.recipe.name)
                                };
                                widgets::mono(ui, &preview_id);
                            });
                            Row::new("Action").show(ui, |ui, _| {
                                widgets::tag(ui, Tone::Neutral, &wiz.recipe.action.kind);
                            });
                            Row::new("Icon").show(ui, |ui, _| {
                                widgets::mono(ui, &wiz.recipe.icon);
                            });
                        });
                    }
                }

                widgets::dialog_actions(ui, |ui| {
                    if wiz.step + 1 < steps.len() {
                        if ui.add(Button::primary("Next")).clicked() {
                            wiz.step += 1;
                            wiz.error = None;
                        }
                    } else if ui.add(Button::primary("Save action")).clicked() {
                        let label_empty = wiz.recipe.tooltip.trim().is_empty();
                        let name_empty = wiz.recipe.name.trim().is_empty();
                        if label_empty && name_empty {
                            wiz.error = Some("Give this button a label or ID first.".to_owned());
                        } else if wiz.recipe.action.kind != "chain"
                            && wiz.recipe.action.template.trim().is_empty()
                        {
                            wiz.error = Some("Enter a template for this action first.".to_owned());
                        } else {
                            let mut r = wiz.recipe.clone();
                            let raw_id = if r.name.trim().is_empty() {
                                r.tooltip.clone()
                            } else {
                                r.name.clone()
                            };
                            r.name = slugify(&raw_id);
                            if r.tooltip.trim().is_empty() {
                                r.tooltip = r.name.clone();
                            }
                            if wiz.all_content_types {
                                r.content_types.clear();
                            }
                            save_recipe = Some((wiz.editing_file.clone(), r));
                        }
                    }
                    if wiz.step > 0 && ui.add(Button::secondary("Back")).clicked() {
                        wiz.step -= 1;
                        wiz.error = None;
                    }
                    if ui.add(Button::ghost("Cancel")).clicked() {
                        close_wizard = true;
                    }
                });
            });

        if close_wizard || shown.closed {
            self.wizard = None;
        } else if let Some((existing, recipe)) = save_recipe {
            let dir = user_recipes_dir();
            let _ = fs::create_dir_all(&dir);
            let target = match existing {
                Some(path) => path,
                None => unique_recipe_path(&dir, &recipe.name),
            };
            match write_recipe(&target, &recipe) {
                Ok(()) => {
                    self.wizard = None;
                    self.toast = Some((Tone::Info, format!("Saved {}.", recipe.display_label())));
                    self.refresh_all();
                    trigger_daemon("reload-plugins");
                }
                Err(err) => self.toast = Some((Tone::Error, err)),
            }
        }
    }
}

impl eframe::App for PluginManagerWindow {
    fn raw_input_hook(&mut self, _ctx: &egui::Context, raw_input: &mut egui::RawInput) {
        vino_ui::input::faster_touchpad(raw_input);
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        self.show(ui);
    }
}

fn load_manifest() -> Vec<ManifestEntry> {
    let Some(root) = repo_root() else {
        return Vec::new();
    };
    let path = root.join("plugins_repo/manifest.json");
    fs::read_to_string(path)
        .ok()
        .and_then(|s| serde_json::from_str::<Vec<ManifestEntry>>(&s).ok())
        .unwrap_or_default()
}

/// Extract `Plugin(name="...")` IDs declared in a Python plugin file, falling back
/// to the file stem if no `Plugin(` declarations are found.
pub(crate) fn plugin_ids_in_source(source: &str, filename: &str) -> Vec<String> {
    let mut ids = Vec::new();
    let mut rest = source;
    while let Some(pos) = rest.find("Plugin(") {
        rest = &rest[pos + "Plugin(".len()..];
        let limit = rest.floor_char_boundary(rest.len().min(256));
        let window = &rest[..limit];
        for pat in ["name=\"", "name='"] {
            if let Some(n_pos) = window.find(pat) {
                let quote = pat.as_bytes()[pat.len() - 1] as char;
                let after = &window[n_pos + pat.len()..];
                if let Some(end) = after.find(quote) {
                    let id = after[..end].trim();
                    if !id.is_empty() && !ids.iter().any(|existing| existing == id) {
                        ids.push(id.to_owned());
                    }
                }
                break;
            }
        }
    }
    if ids.is_empty() {
        ids.push(filename.trim_end_matches(".py").to_owned());
    }
    ids
}

fn list_installed_py() -> Vec<(String, Vec<String>)> {
    let dir = user_plugins_dir();
    let Ok(entries) = fs::read_dir(&dir) else {
        return Vec::new();
    };
    let mut files: Vec<(String, Vec<String>)> = entries
        .flatten()
        .filter_map(|e| {
            let name = e.file_name().to_string_lossy().into_owned();
            if name.ends_with(".py") && !name.starts_with('_') {
                let source = fs::read_to_string(e.path()).unwrap_or_default();
                let ids = plugin_ids_in_source(&source, &name);
                Some((name, ids))
            } else {
                None
            }
        })
        .collect();
    files.sort_by(|a, b| a.0.cmp(&b.0));
    files
}

fn write_recipe(path: &std::path::Path, recipe: &RecipeData) -> Result<(), String> {
    let json = serde_json::to_string_pretty(recipe)
        .map_err(|err| format!("Serialize recipe failed: {err}"))?;
    fs::write(path, format!("{json}\n")).map_err(|err| format!("Save recipe failed: {err}"))
}

fn unique_recipe_path(dir: &std::path::Path, slug: &str) -> PathBuf {
    let base = dir.join(format!("{slug}.json"));
    if !base.exists() {
        return base;
    }
    for i in 2..1000 {
        let candidate = dir.join(format!("{slug}-{i}.json"));
        if !candidate.exists() {
            return candidate;
        }
    }
    base
}

fn list_user_recipes() -> Vec<(PathBuf, RecipeData)> {
    let dir = user_recipes_dir();
    let Ok(entries) = fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for entry in entries.flatten() {
        let p = entry.path();
        if p.extension().and_then(|e| e.to_str()) == Some("json")
            && let Ok(text) = fs::read_to_string(&p)
            && let Ok(mut data) = serde_json::from_str::<RecipeData>(&text)
        {
            if data.name.is_empty() {
                data.name = p
                    .file_stem()
                    .and_then(|s| s.to_str())
                    .unwrap_or("recipe")
                    .to_owned();
            }
            out.push((p, data));
        }
    }
    out.sort_by(|a, b| a.1.display_label().cmp(b.1.display_label()));
    out
}

fn slugify(s: &str) -> String {
    let slug: String = s
        .to_ascii_lowercase()
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
        .collect();
    let trimmed = slug.trim_matches('-');
    if trimmed.is_empty() {
        "custom-action".to_owned()
    } else {
        trimmed.to_owned()
    }
}

pub fn run(tab: Option<&str>) -> ExitCode {
    let store = SettingsStore::load();
    let theme_pref = store.theme_pref();
    let app_title_bar = window::app_title_bar_unless(store.system_title_bar());
    let parsed_tab = tab.and_then(PluginTab::parse);
    let options = standard_options(APP_ID, [860.0, 640.0], [360.0, 340.0], app_title_bar);
    match eframe::run_native(
        "vinoPop Plugins",
        options,
        Box::new(move |cc| {
            install_theme(&cc.egui_ctx, &theme_pref);
            let mut window = PluginManagerWindow::new(parsed_tab, store);
            window.chrome.app_title_bar = app_title_bar;
            Ok(Box::new(window))
        }),
    ) {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            eprintln!("[vinopop-gui] plugins window failed: {err}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use vino_ui::egui_kittest::Harness;
    use vino_ui::egui_kittest::kittest::Queryable;
    use vino_ui::theme;

    use super::*;

    #[test]
    fn deleting_a_custom_action_asks_first() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("mine.json");
        let raw = r#"{"name":"mine","action":{"type":"open_url","template":"https://x"}}"#;
        fs::write(&path, raw).unwrap();
        let store = SettingsStore::load_from(dir.path().join("settings.json"));
        let mut win = PluginManagerWindow::new(Some(PluginTab::Custom), store);
        win.recipes = vec![(path.clone(), serde_json::from_str(raw).unwrap())];
        let mut harness = Harness::builder().with_size([860.0, 620.0]).build_ui_state(
            |ui, win: &mut PluginManagerWindow| {
                theme::install(ui.ctx());
                win.show(ui);
            },
            win,
        );
        harness.run_steps(2);

        harness.get_by_label("Delete… mine").click();
        harness.run_steps(3);
        assert!(path.is_file());
        harness.get_by_label("Confirm delete mine");

        harness.get_by_label("Cancel").click();
        harness.run_steps(3);
        assert!(path.is_file());
        assert!(harness.query_by_label("Confirm delete mine").is_none());
        harness.get_by_label("Delete… mine");
    }
}
