//! 3CS Audit: the 3CS Browser's site audit as a standalone native app (Rust + GPUI).
//! On macOS pages are measured in a private offscreen WebKit view with the browser's own
//! audit script; on Windows a lightweight fetch engine reads the HTML directly. Either way
//! a port of the browser's evaluator scores it, shown in a GPU-rendered dashboard.

// Without a console window on Windows.
#![cfg_attr(windows, windows_subsystem = "windows")]

#[macro_use]
mod i18n;
mod app;
mod engine;
mod evaluator;
mod fetch;
mod history;
mod input;
mod jsonld;
mod lighthouse;
mod schema_vocab;
mod sites;
mod menubar;
mod net;
mod theme;
mod updater;
#[cfg(target_os = "macos")]
mod webkit;

use std::{fs, path::PathBuf};

use gpui::{
    Action, App, AppContext, Bounds, Global, KeyBinding, Menu, MenuItem, SystemMenuType, TitlebarOptions, WindowBounds,
    WindowOptions, actions, point, TaskExt as _, px, size,
};
use serde_json::{Value, json};

use crate::{
    app::{AuditApp, View},
    history::{Limits, Recent},
};

actions!(
    audit,
    [
        Quit,
        About,
        Hide,
        HideOthers,
        ShowAll,
        NewAudit,
        RunAudit,
        Rerun,
        RunLighthouse,
        StopAudit,
        CopyReport,
        CopyTips,
        SaveAudit,
        OpenAudit,
        ExportReport,
        CloseWindow,
        Minimize,
        Zoom,
        ToggleFullScreen,
        Back,
        Forward,
        FocusAddress,
        OpenPage,
        ScoringGuide,
        PasteAndRun,
        ClearRecent,
        ToggleAllRecent,
        CheckForUpdates,
        ToggleAutoUpdate,
        ToggleOnlineSuggestions,
        UseSystemLanguage,
        UseEnglish,
        UseFrench,
        UseSystemAppearance,
        UseLightAppearance,
        UseDarkAppearance,
        WhatsNew,
    ]
);

#[derive(Clone, PartialEq, Action)]
#[action(namespace = audit, no_json)]
pub struct ShowView {
    pub view: View,
}

#[derive(Clone, PartialEq, Action)]
#[action(namespace = audit, no_json)]
pub struct OpenRecent {
    pub index: usize,
}

/// Takes one audit off the Recent list (and deletes its saved copy).
#[derive(Clone, PartialEq, Action)]
#[action(namespace = audit, no_json)]
pub struct RemoveRecent {
    pub index: usize,
}

/// Opens the right-click menu of a Recent audits row at `position` in the window.
#[derive(Clone, PartialEq, Action)]
#[action(namespace = audit, no_json)]
pub struct ShowRecentMenu {
    pub index: usize,
    pub position: gpui::Point<gpui::Pixels>,
}

/// Clears saved audits older than `days` by themselves (`None`: never).
#[derive(Clone, PartialEq, Action)]
#[action(namespace = audit, no_json)]
pub struct KeepDays {
    pub days: Option<u64>,
}

/// Clears the oldest saved audits once all of them take more than `megabytes` (`None`: never).
#[derive(Clone, PartialEq, Action)]
#[action(namespace = audit, no_json)]
pub struct KeepMegabytes {
    pub megabytes: Option<u64>,
}

/// Puts `text` on the clipboard and confirms with `toast`.
#[derive(Clone, PartialEq, Action)]
#[action(namespace = audit, no_json)]
pub struct CopyText {
    pub text: String,
    pub toast: String,
}

/// App-wide state the menus read: current view and recent audits.
pub struct Prefs {
    pub view: View,
    /// Newest first.
    pub recent: Vec<Recent>,
    /// When saved audits are cleared by themselves.
    pub limits: Limits,
    /// Off by default: the app contacts nothing but audited sites unless asked to.
    pub auto_update: bool,
    /// On by default: while typing an address, the name typed is sent to Clearbit's
    /// autocomplete to suggest sites (see `sites::look_up`). Off keeps the app local.
    pub online_suggestions: bool,
    /// Unix seconds of the last update check.
    pub last_update_check: u64,
    /// The chosen interface language; `None` follows the system.
    pub lang: Option<i18n::Lang>,
    /// Light or dark; `None` follows the system.
    pub appearance: Option<theme::Appearance>,
    /// The version that last ran, to notice updates.
    pub last_version: Option<String>,
    /// Show this version's changes on the start screen (once after an update, or on request).
    pub whats_new: bool,
}

/// This version's entries from the bundled changelog, in the interface language.
pub fn release_notes() -> Vec<String> {
    let text = if i18n::fr() { include_str!("../CHANGELOG.fr.md") } else { include_str!("../CHANGELOG.md") };
    let heading = format!("## {}", env!("CARGO_PKG_VERSION"));
    text.lines()
        .skip_while(|l| l.trim() != heading)
        .skip(1)
        .take_while(|l| !l.starts_with("## "))
        .filter_map(|l| l.trim().strip_prefix("- ").map(String::from))
        .collect()
}

impl Global for Prefs {}

fn support_dir() -> PathBuf {
    #[cfg(windows)]
    {
        let base = std::env::var_os("APPDATA").map(PathBuf::from).unwrap_or_default();
        base.join("3CS Audit")
    }
    #[cfg(not(windows))]
    {
        let home = std::env::var_os("HOME").map(PathBuf::from).unwrap_or_default();
        home.join("Library/Application Support/3CS Audit")
    }
}

fn now_secs() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

fn prefs_path() -> PathBuf {
    support_dir().join("settings.json")
}

/// Where finished audits are kept for offline reopening (one file per address, latest wins).
pub fn audits_dir() -> PathBuf {
    support_dir().join("audits")
}

impl Prefs {
    fn load() -> Self {
        let v: Value = history::read_settings(&prefs_path());
        let recent = v
            .get("recent")
            .and_then(Value::as_array)
            .map(|a| {
                a.iter()
                    .filter_map(|r| {
                        let file = r.get("file").and_then(Value::as_str).map(PathBuf::from);
                        Some(Recent {
                            url: r.get("url")?.as_str()?.to_string(),
                            score: r.get("score")?.as_i64()?,
                            bytes: file.as_deref().map_or(0, history::size_of),
                            file,
                            at: r.get("at").and_then(Value::as_u64).unwrap_or(0),
                            critical: r.get("critical").and_then(Value::as_u64).unwrap_or(0) as usize,
                            warnings: r.get("warnings").and_then(Value::as_u64).unwrap_or(0) as usize,
                            load_ms: r.get("loadMS").and_then(Value::as_i64),
                            scored_by: r.get("scoredBy").and_then(Value::as_str).map(String::from),
                            outdated: r.get("outdated").and_then(Value::as_bool).unwrap_or(false),
                        })
                    })
                    .collect()
            })
            .unwrap_or_default();
        Self {
            view: View::Overview,
            recent,
            limits: Limits::from_settings(&v),
            auto_update: v.get("autoUpdate").and_then(Value::as_bool).unwrap_or(false),
            online_suggestions: v.get("onlineSuggestions").and_then(Value::as_bool).unwrap_or(true),
            last_update_check: v.get("lastUpdateCheck").and_then(Value::as_u64).unwrap_or(0),
            lang: v.get("lang").and_then(Value::as_str).and_then(i18n::Lang::from_code),
            appearance: v.get("appearance").and_then(Value::as_str).and_then(theme::Appearance::from_code),
            last_version: v.get("lastVersion").and_then(Value::as_str).map(String::from),
            // A settings file from an older version means this launch follows an update;
            // a fresh install has none and starts without the card.
            whats_new: !v.is_null() && v.get("lastVersion").and_then(Value::as_str) != Some(env!("CARGO_PKG_VERSION")),
        }
    }

    /// Automatic checks are opt-in and happen at most once a day.
    pub fn auto_update_due(&self) -> bool {
        self.auto_update && now_secs().saturating_sub(self.last_update_check) > 24 * 3600
    }

    pub fn mark_update_check(&mut self) {
        self.last_update_check = now_secs();
        self.save();
    }

    pub fn save(&self) {
        let v = json!({
            "recent": self.recent.iter().map(|r| json!({
                "url": r.url, "score": r.score, "file": r.file,
                "at": r.at, "critical": r.critical, "warnings": r.warnings, "loadMS": r.load_ms,
                "scoredBy": r.scored_by, "outdated": r.outdated,
            })).collect::<Vec<_>>(),
            "historyDays": self.limits.days,
            "historyMB": self.limits.megabytes,
            "autoUpdate": self.auto_update,
            "onlineSuggestions": self.online_suggestions,
            "lastUpdateCheck": self.last_update_check,
            "lang": self.lang.map(i18n::Lang::code),
            "appearance": self.appearance.map(theme::Appearance::code),
            "lastVersion": self.last_version,
        });
        let path = prefs_path();
        if let Some(dir) = path.parent() {
            let _ = fs::create_dir_all(dir);
        }
        let _ = history::write_atomic(&path, serde_json::to_string_pretty(&v).unwrap_or_default().as_bytes());
    }

    /// Puts a new audit first, in place of the same address's previous one.
    pub fn remember(&mut self, recent: Recent) {
        let previous: Vec<Recent> = self.recent.extract_if(.., |r| r.url == recent.url).collect();
        self.recent.insert(0, recent);
        for old in previous {
            history::delete_copy(&old, &self.recent, &audits_dir());
        }
        self.clear_expired();
        self.save();
    }

    /// The saved copy in `file` was just scored again: list its current score.
    pub fn refresh(&mut self, file: &std::path::Path, now: Recent) {
        if let Some(row) = self.recent.iter_mut().find(|r| r.file.as_deref() == Some(file) && r.url == now.url)
            && *row != now
        {
            *row = now;
            self.save();
        }
    }

    /// Deletes the audits over the limits (the caller saves).
    pub fn clear_expired(&mut self) {
        for old in self.limits.expire(&mut self.recent, now_secs()) {
            history::delete_copy(&old, &self.recent, &audits_dir());
        }
    }
}

/// Checks the saved audits in the background, then clears those over the limits.
fn tidy_history(cx: &mut App) {
    let before = cx.global::<Prefs>().recent.clone();
    let rows = before.clone();
    let tidied = cx.background_executor().spawn(async move { history::tidy(rows, &audits_dir()) });
    cx.spawn(async move |cx| {
        let tidied = tidied.await;
        let _ = cx.update(|cx| {
            let prefs = cx.global_mut::<Prefs>();
            history::merge(&mut prefs.recent, &before, tidied);
            prefs.clear_expired();
            prefs.save();
            set_menus(cx);
            cx.refresh_windows();
        });
    })
    .detach();
}

/// Installs the menus: the system menu bar on macOS, the in-window bar elsewhere.
pub fn set_menus(cx: &mut App) {
    cx.set_menus(build_menus(cx));
    #[cfg(target_os = "macos")]
    register_window_menu();
    if menubar::enabled() {
        let menus = build_menus(cx);
        cx.set_global(menubar::InAppMenus(menus));
        cx.refresh_windows();
    }
}

/// Switches the interface language; open windows rebuild their text on the next frame.
fn set_language(lang: Option<i18n::Lang>, cx: &mut App) {
    let prefs = cx.global_mut::<Prefs>();
    prefs.lang = lang;
    prefs.save();
    i18n::set(lang.unwrap_or_else(i18n::Lang::system));
    set_menus(cx);
    cx.refresh_windows();
}

/// Switches between light, dark and the system's look.
fn set_appearance(appearance: Option<theme::Appearance>, cx: &mut App) {
    let prefs = cx.global_mut::<Prefs>();
    prefs.appearance = appearance;
    prefs.save();
    apply_appearance(appearance);
    set_menus(cx);
    cx.refresh_windows();
}

/// macOS: the titlebar, menus, scroll bars and dialogs follow the chosen look too
/// (no appearance = the system's).
fn apply_appearance(appearance: Option<theme::Appearance>) {
    #[cfg(target_os = "macos")]
    {
        use objc2_app_kit::{NSAppearance, NSAppearanceNameAqua, NSAppearanceNameDarkAqua, NSApplication};
        use objc2_foundation::MainThreadMarker;
        let Some(mtm) = MainThreadMarker::new() else { return };
        let named = appearance.and_then(|a| {
            let name = unsafe {
                match a {
                    theme::Appearance::Light => NSAppearanceNameAqua,
                    theme::Appearance::Dark => NSAppearanceNameDarkAqua,
                }
            };
            NSAppearance::appearanceNamed(name)
        });
        NSApplication::sharedApplication(mtm).setAppearance(named.as_deref());
    }
    #[cfg(not(target_os = "macos"))]
    let _ = appearance;
}

/// GPUI only hands AppKit the window list menu when it is titled exactly "Window", so the
/// French "Fenêtre" menu is registered here (AppKit then lists open windows in it).
#[cfg(target_os = "macos")]
fn register_window_menu() {
    use objc2_app_kit::NSApplication;
    use objc2_foundation::{MainThreadMarker, NSString};
    let Some(mtm) = MainThreadMarker::new() else { return };
    let app = NSApplication::sharedApplication(mtm);
    let menu = app.mainMenu().and_then(|bar| bar.itemWithTitle(&NSString::from_str(WINDOW_MENU()))).and_then(|item| item.submenu());
    if let Some(menu) = menu {
        app.setWindowsMenu(Some(&menu));
    }
}

#[allow(non_snake_case)]
fn WINDOW_MENU() -> &'static str {
    t!("Window", "Fenêtre")
}

/// File · Edit · View · Window · Help (after the app menu).
fn build_menus(cx: &App) -> Vec<Menu> {
    let prefs = cx.global::<Prefs>();
    let view = prefs.view;

    let view_items: Vec<MenuItem> = View::ALL
        .iter()
        .map(|v| MenuItem::action(v.title(), ShowView { view: *v }).checked(view == *v))
        .collect();
    let mut recent_items: Vec<MenuItem> = prefs
        .recent
        .iter()
        .take(12)
        .enumerate()
        .map(|(i, r)| {
            let outdated = if r.outdated { t!(" (outdated)", " (obsolète)") } else { "" };
            MenuItem::action(format!("{}  ·  {}{outdated}", app::short_url(&r.url), r.score), OpenRecent { index: i })
        })
        .collect();
    if recent_items.is_empty() {
        recent_items.push(MenuItem::action(t!("No Recent Audits", "Aucun audit récent"), gpui::NoAction).disabled(true));
    } else {
        recent_items.push(MenuItem::separator());
        recent_items.push(MenuItem::action(t!("Clear Recent", "Effacer les récents"), ClearRecent));
    }

    let mut saved_items = vec![
        MenuItem::action(history::summary(&prefs.recent), gpui::NoAction).disabled(true),
        MenuItem::separator(),
        MenuItem::action(t!("Clear Automatically After", "Effacer automatiquement après"), gpui::NoAction).disabled(true),
    ];
    saved_items.extend(Limits::DAYS.map(|days| {
        let name = match days {
            Some(365) => t!("1 Year", "1 an").to_string(),
            Some(n) => tf!("{n} Days", "{n} jours"),
            None => t!("Never", "Jamais").to_string(),
        };
        MenuItem::action(name, KeepDays { days }).checked(prefs.limits.days == days)
    }));
    saved_items.push(MenuItem::separator());
    saved_items.push(MenuItem::action(t!("Maximum Size (Oldest Cleared First)", "Taille maximale (les plus anciens d'abord)"), gpui::NoAction).disabled(true));
    saved_items.extend(Limits::MEGABYTES.map(|megabytes| {
        let name = match megabytes {
            Some(n) if n >= 1000 => tf!("{} GB", "{} Go", n / 1000),
            Some(n) => tf!("{n} MB", "{n} Mo"),
            None => t!("No Limit", "Sans limite").to_string(),
        };
        MenuItem::action(name, KeepMegabytes { megabytes }).checked(prefs.limits.megabytes == megabytes)
    }));

    let mut app_items = vec![
        MenuItem::action(t!("About 3CS Audit", "À propos de 3CS Audit"), About),
        MenuItem::action(t!("Check for Updates…", "Rechercher des mises à jour…"), CheckForUpdates),
        MenuItem::action(t!("Check for Updates Automatically", "Rechercher les mises à jour automatiquement"), ToggleAutoUpdate).checked(prefs.auto_update),
        MenuItem::action(t!("Suggest Sites Online", "Suggérer des sites en ligne"), ToggleOnlineSuggestions).checked(prefs.online_suggestions),
        MenuItem::separator(),
    ];
    if cfg!(target_os = "macos") {
        app_items.extend([
            MenuItem::os_submenu("Services", SystemMenuType::Services),
            MenuItem::separator(),
            MenuItem::action(t!("Hide 3CS Audit", "Masquer 3CS Audit"), Hide),
            MenuItem::action(t!("Hide Others", "Masquer les autres"), HideOthers),
            MenuItem::action(t!("Show All", "Tout afficher"), ShowAll),
            MenuItem::separator(),
        ]);
    }
    app_items.push(MenuItem::action(if cfg!(target_os = "macos") { t!("Quit 3CS Audit", "Quitter 3CS Audit") } else { t!("Exit", "Quitter") }, Quit));

    vec![
        Menu::new("3CS Audit").items(app_items),
        Menu::new(t!("File", "Fichier")).items([
            MenuItem::action(t!("New Audit", "Nouvel audit"), NewAudit),
            MenuItem::action(t!("Open Audit…", "Ouvrir un audit…"), OpenAudit),
            MenuItem::submenu(Menu::new(t!("Open Recent", "Ouvrir un audit récent")).items(recent_items)),
            MenuItem::submenu(Menu::new(t!("Saved Audits", "Audits enregistrés")).items(saved_items)),
            MenuItem::separator(),
            MenuItem::action(t!("Run Audit", "Lancer l'audit"), RunAudit),
            MenuItem::action(t!("Paste and Run Audit", "Coller et lancer l'audit"), PasteAndRun),
            MenuItem::action(t!("Re-run Audit", "Relancer l'audit"), Rerun),
            MenuItem::action(t!("Compare with Lighthouse", "Comparer avec Lighthouse"), RunLighthouse),
            MenuItem::action(t!("Stop", "Arrêter"), StopAudit),
            MenuItem::separator(),
            MenuItem::action(t!("Save Audit…", "Enregistrer l'audit…"), SaveAudit),
            MenuItem::action(t!("Export Report…", "Exporter le rapport…"), ExportReport),
            MenuItem::action(t!("Copy Report", "Copier le rapport"), CopyReport),
            MenuItem::action(t!("Copy Upgrade Tips", "Copier les conseils"), CopyTips),
            MenuItem::separator(),
            MenuItem::action(t!("Open Audited Page in Browser", "Ouvrir la page auditée dans le navigateur"), OpenPage),
            MenuItem::separator(),
            MenuItem::action(t!("Close Window", "Fermer la fenêtre"), CloseWindow),
        ]),
        Menu::new(t!("Edit", "Édition")).items(vec![
            MenuItem::action(t!("Cut", "Couper"), input::Cut),
            MenuItem::action(t!("Copy", "Copier"), input::Copy),
            MenuItem::action(t!("Paste", "Coller"), input::Paste),
            MenuItem::action(t!("Select All", "Tout sélectionner"), input::SelectAll),
        ]
        .into_iter()
        .chain(cfg!(target_os = "macos").then(|| [MenuItem::separator(), MenuItem::action(t!("Emoji & Symbols", "Emoji et symboles"), input::ShowCharacterPalette)]).into_iter().flatten())),
        Menu::new(t!("View", "Présentation")).items(
            view_items.into_iter().chain([
                MenuItem::separator(),
                MenuItem::submenu(Menu::new(t!("Language", "Langue")).items([
                    MenuItem::action(t!("Same as System", "Comme le système"), UseSystemLanguage).checked(prefs.lang.is_none()),
                    MenuItem::separator(),
                    MenuItem::action("English", UseEnglish).checked(prefs.lang == Some(i18n::Lang::English)),
                    MenuItem::action("Français", UseFrench).checked(prefs.lang == Some(i18n::Lang::French)),
                ])),
                MenuItem::submenu(Menu::new(t!("Appearance", "Apparence")).items([
                    MenuItem::action(t!("Same as System", "Comme le système"), UseSystemAppearance).checked(prefs.appearance.is_none()),
                    MenuItem::separator(),
                    MenuItem::action(t!("Light", "Clair"), UseLightAppearance).checked(prefs.appearance == Some(theme::Appearance::Light)),
                    MenuItem::action(t!("Dark", "Sombre"), UseDarkAppearance).checked(prefs.appearance == Some(theme::Appearance::Dark)),
                ])),
                MenuItem::separator(),
                MenuItem::action(t!("Enter Full Screen", "Passer en plein écran"), ToggleFullScreen),
            ]),
        ),
        Menu::new(WINDOW_MENU()).items([
            MenuItem::action(t!("Minimize", "Placer dans le Dock"), Minimize),
            MenuItem::action(t!("Zoom", "Réduire/agrandir"), Zoom),
        ]),
        Menu::new(t!("Help", "Aide")).items([
            MenuItem::action(t!("What's New in 3CS Audit", "Nouveautés de 3CS Audit"), WhatsNew),
            MenuItem::action(t!("Scoring Guide", "Guide de notation"), ScoringGuide),
        ]),
    ]
}

/// `secondary-x` → `cmd-x` on macOS, `ctrl-x` elsewhere (`KeyBinding::new` can't resolve it).
/// Bindings are made once at launch, so the few leaked strings are fine.
pub fn platform_key(key: &str) -> &'static str {
    let resolved = key.replace("secondary-", if cfg!(target_os = "macos") { "cmd-" } else { "ctrl-" });
    Box::leak(resolved.into_boxed_str())
}

fn bind_keys(cx: &mut App) {
    input::bind_keys(cx);
    // `secondary` is ⌘ on macOS and Ctrl on Windows.
    const FULL_SCREEN_KEY: &str = if cfg!(target_os = "macos") { "ctrl-cmd-f" } else { "f11" };
    let mut keys = vec![
        KeyBinding::new(crate::platform_key("secondary-q"), Quit, None),
        KeyBinding::new(crate::platform_key("secondary-n"), NewAudit, None),
        KeyBinding::new(crate::platform_key("secondary-r"), Rerun, None),
        KeyBinding::new(crate::platform_key("secondary-."), StopAudit, None),
        KeyBinding::new(crate::platform_key("secondary-s"), SaveAudit, None),
        KeyBinding::new(crate::platform_key("secondary-shift-s"), ExportReport, None),
        KeyBinding::new(crate::platform_key("secondary-o"), OpenAudit, None),
        KeyBinding::new(crate::platform_key("secondary-shift-c"), CopyReport, None),
        KeyBinding::new(crate::platform_key("secondary-alt-c"), CopyTips, None),
        KeyBinding::new(crate::platform_key("secondary-w"), CloseWindow, None),
        KeyBinding::new(crate::platform_key("secondary-m"), Minimize, None),
        KeyBinding::new(FULL_SCREEN_KEY, ToggleFullScreen, None),
        KeyBinding::new(crate::platform_key("secondary-["), Back, None),
        KeyBinding::new(crate::platform_key("secondary-]"), Forward, None),
        KeyBinding::new(crate::platform_key("secondary-l"), FocusAddress, None),
        KeyBinding::new(crate::platform_key("secondary-shift-o"), OpenPage, None),
        KeyBinding::new(crate::platform_key("secondary-shift-v"), PasteAndRun, None),
        KeyBinding::new(crate::platform_key("secondary-?"), ScoringGuide, None),
    ];
    const VIEW_KEYS: [&str; 9] = ["secondary-1", "secondary-2", "secondary-3", "secondary-4", "secondary-5", "secondary-6", "secondary-7", "secondary-8", "secondary-9"];
    for (key, v) in VIEW_KEYS.iter().zip(View::ALL) {
        keys.push(KeyBinding::new(platform_key(key), ShowView { view: v }, None));
    }
    if cfg!(target_os = "macos") {
        keys.push(KeyBinding::new("cmd-h", Hide, None));
        keys.push(KeyBinding::new("alt-cmd-h", HideOthers, None));
    }
    cx.bind_keys(keys);
}

fn open_window(cx: &mut App, initial: Option<String>) {
    let bounds = Bounds::centered(None, size(px(1240.), px(820.)), cx);
    cx.open_window(
        WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            // macOS: content under a transparent titlebar, traffic lights over the sidebar.
            // Elsewhere: the standard titlebar, with the menus drawn inside the window.
            titlebar: Some(TitlebarOptions {
                title: Some("3CS Audit".into()),
                appears_transparent: cfg!(target_os = "macos") && !menubar::enabled(),
                traffic_light_position: Some(point(px(16.), px(18.))),
            }),
            window_min_size: Some(size(px(860.), px(560.))),
            // The app moves the window itself from its titlebar strips (see `title_drag_area`).
            app_owns_titlebar_drag: cfg!(target_os = "macos") && !menubar::enabled(),
            ..Default::default()
        },
        |window, cx| cx.new(|cx| AuditApp::new(initial, window, cx)),
    )
    .detach_and_log_err(cx);
}

/// Shows a saved audit in the existing window, or a new one if none is open.
fn open_file(cx: &mut App, path: PathBuf) {
    let existing = cx.windows().into_iter().find_map(|w| w.downcast::<AuditApp>());
    match existing {
        Some(handle) => {
            let _ = handle.update(cx, |view, window, cx| {
                view.load_file(&path, window, cx);
                window.activate_window();
            });
        }
        None => open_window(cx, Some(path.to_string_lossy().to_string())),
    }
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.iter().any(|a| a == "--print-script") {
        print!("{}", engine::AUDIT_SCRIPT);
        return;
    }
    // Runs the lightweight (Windows) engine from the command line and prints its report.
    if let Some(i) = args.iter().position(|a| a == "--fetch-audit") {
        match args.get(i + 1).map(|u| engine::normalize_target(u)).unwrap_or_else(|| Err("usage: --fetch-audit <url>".into())) {
            Ok(url) => match fetch::audit_blocking(&url) {
                Ok(json) => println!("{json}"),
                Err(e) => eprintln!("{e}"),
            },
            Err(e) => eprintln!("{e}"),
        }
        return;
    }
    updater::clean_up();
    let initial = args.into_iter().find(|a| !a.starts_with('-'));

    // Double-clicked / dropped `.3csaudit` files arrive here, possibly before launch finishes.
    let (opened_tx, mut opened_rx) = futures::channel::mpsc::unbounded::<String>();
    let application = gpui_platform::application();
    application.on_open_urls(move |urls| {
        for url in urls {
            let _ = opened_tx.unbounded_send(url);
        }
    });
    application.run(move |cx: &mut App| {
        cx.set_global(Prefs::load());
        i18n::set(cx.global::<Prefs>().lang.unwrap_or_else(i18n::Lang::system));
        apply_appearance(cx.global::<Prefs>().appearance);
        {
            let prefs = cx.global_mut::<Prefs>();
            prefs.whats_new &= !release_notes().is_empty();
            if prefs.last_version.as_deref() != Some(env!("CARGO_PKG_VERSION")) {
                prefs.last_version = Some(env!("CARGO_PKG_VERSION").to_string());
                prefs.save();
            }
        }
        bind_keys(cx);
        cx.on_action(|_: &Quit, cx| cx.quit());
        cx.on_action(|_: &Hide, cx| cx.hide());
        cx.on_action(|_: &HideOthers, cx| cx.hide_other_apps());
        cx.on_action(|_: &ShowAll, cx| cx.unhide_other_apps());
        cx.on_action(|_: &ToggleAutoUpdate, cx| {
            let prefs = cx.global_mut::<Prefs>();
            prefs.auto_update = !prefs.auto_update;
            prefs.save();
            set_menus(cx);
        });
        cx.on_action(|_: &ToggleOnlineSuggestions, cx| {
            let prefs = cx.global_mut::<Prefs>();
            prefs.online_suggestions = !prefs.online_suggestions;
            prefs.save();
            set_menus(cx);
        });
        cx.on_action(|_: &UseSystemLanguage, cx| set_language(None, cx));
        cx.on_action(|_: &UseEnglish, cx| set_language(Some(i18n::Lang::English), cx));
        cx.on_action(|_: &UseFrench, cx| set_language(Some(i18n::Lang::French), cx));
        cx.on_action(|_: &UseSystemAppearance, cx| set_appearance(None, cx));
        cx.on_action(|_: &UseLightAppearance, cx| set_appearance(Some(theme::Appearance::Light), cx));
        cx.on_action(|_: &UseDarkAppearance, cx| set_appearance(Some(theme::Appearance::Dark), cx));
        cx.on_action(|_: &ClearRecent, cx| {
            let prefs = cx.global_mut::<Prefs>();
            prefs.recent.clear();
            prefs.save();
            let _ = fs::remove_dir_all(audits_dir());
            set_menus(cx);
            cx.refresh_windows();
        });
        cx.on_action(|a: &RemoveRecent, cx| {
            let prefs = cx.global_mut::<Prefs>();
            if a.index < prefs.recent.len() {
                let r = prefs.recent.remove(a.index);
                history::delete_copy(&r, &prefs.recent, &audits_dir());
                prefs.save();
                set_menus(cx);
                cx.refresh_windows();
            }
        });
        set_menus(cx);
        open_window(cx, initial.clone());
        cx.activate(true);
        tidy_history(cx);
        cx.spawn(async move |cx| {
            use futures::StreamExt as _;
            while let Some(url) = opened_rx.next().await {
                let Some(path) = url::Url::parse(&url).ok().and_then(|u| u.to_file_path().ok()) else { continue };
                let _ = cx.update(|cx| open_file(cx, path));
            }
        })
        .detach();
    });
}
