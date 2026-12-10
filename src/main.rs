//! 3CS Audit: the 3CS Browser's site audit as a standalone native app (Rust + GPUI).
//! On macOS pages are measured in a private offscreen WebKit view with the browser's own
//! audit script; on Windows a lightweight fetch engine reads the HTML directly. Either way
//! a port of the browser's evaluator scores it, shown in a GPU-rendered dashboard.

// Without a console window on Windows.
#![cfg_attr(windows, windows_subsystem = "windows")]

mod app;
mod engine;
mod evaluator;
mod fetch;
mod input;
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
        CheckForUpdates,
        ToggleAutoUpdate,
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

/// A past audit, kept for File ▸ Open Recent.
#[derive(Clone)]
pub struct Recent {
    pub url: String,
    pub score: i64,
    /// Local copy of the audit, so it reopens offline.
    pub file: Option<PathBuf>,
}

/// App-wide state the menus read: current view and recent audits.
pub struct Prefs {
    pub view: View,
    pub recent: Vec<Recent>,
    /// Off by default: the app contacts nothing but audited sites unless asked to.
    pub auto_update: bool,
    /// Unix seconds of the last update check.
    pub last_update_check: u64,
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

/// Where finished audits are kept for offline reopening (one file per URL, latest wins).
pub fn audits_dir() -> PathBuf {
    support_dir().join("audits")
}

impl Prefs {
    fn load() -> Self {
        let v: Value = fs::read_to_string(prefs_path()).ok().and_then(|s| serde_json::from_str(&s).ok()).unwrap_or(Value::Null);
        let recent = v
            .get("recent")
            .and_then(Value::as_array)
            .map(|a| {
                a.iter()
                    .filter_map(|r| {
                        Some(Recent {
                            url: r.get("url")?.as_str()?.to_string(),
                            score: r.get("score")?.as_i64()?,
                            file: r.get("file").and_then(Value::as_str).map(PathBuf::from),
                        })
                    })
                    .collect()
            })
            .unwrap_or_default();
        Self {
            view: View::Overview,
            recent,
            auto_update: v.get("autoUpdate").and_then(Value::as_bool).unwrap_or(false),
            last_update_check: v.get("lastUpdateCheck").and_then(Value::as_u64).unwrap_or(0),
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
            "recent": self.recent.iter().map(|r| json!({ "url": r.url, "score": r.score, "file": r.file })).collect::<Vec<_>>(),
            "autoUpdate": self.auto_update,
            "lastUpdateCheck": self.last_update_check,
        });
        let path = prefs_path();
        if let Some(dir) = path.parent() {
            let _ = fs::create_dir_all(dir);
        }
        let _ = fs::write(path, serde_json::to_string_pretty(&v).unwrap_or_default());
    }

    pub fn remember(&mut self, url: &str, score: i64, file: Option<PathBuf>) {
        self.recent.retain(|r| r.url != url);
        self.recent.insert(0, Recent { url: url.to_string(), score, file });
        self.recent.truncate(12);
        self.save();
    }
}

/// Installs the menus: the system menu bar on macOS, the in-window bar elsewhere.
pub fn set_menus(cx: &mut App) {
    cx.set_menus(build_menus(cx));
    if menubar::enabled() {
        let menus = build_menus(cx);
        cx.set_global(menubar::InAppMenus(menus));
        cx.refresh_windows();
    }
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
        .enumerate()
        .map(|(i, r)| MenuItem::action(format!("{}  ·  {}", app::short_url(&r.url), r.score), OpenRecent { index: i }))
        .collect();
    if recent_items.is_empty() {
        recent_items.push(MenuItem::action("No Recent Audits", gpui::NoAction).disabled(true));
    } else {
        recent_items.push(MenuItem::separator());
        recent_items.push(MenuItem::action("Clear Recent", ClearRecent));
    }

    let mut app_items = vec![
        MenuItem::action("About 3CS Audit", About),
        MenuItem::action("Check for Updates…", CheckForUpdates),
        MenuItem::action("Check for Updates Automatically", ToggleAutoUpdate).checked(prefs.auto_update),
        MenuItem::separator(),
    ];
    if cfg!(target_os = "macos") {
        app_items.extend([
            MenuItem::os_submenu("Services", SystemMenuType::Services),
            MenuItem::separator(),
            MenuItem::action("Hide 3CS Audit", Hide),
            MenuItem::action("Hide Others", HideOthers),
            MenuItem::action("Show All", ShowAll),
            MenuItem::separator(),
        ]);
    }
    app_items.push(MenuItem::action(if cfg!(target_os = "macos") { "Quit 3CS Audit" } else { "Exit" }, Quit));

    vec![
        Menu::new("3CS Audit").items(app_items),
        Menu::new("File").items([
            MenuItem::action("New Audit", NewAudit),
            MenuItem::action("Open Audit…", OpenAudit),
            MenuItem::submenu(Menu::new("Open Recent").items(recent_items)),
            MenuItem::separator(),
            MenuItem::action("Run Audit", RunAudit),
            MenuItem::action("Paste and Run Audit", PasteAndRun),
            MenuItem::action("Re-run Audit", Rerun),
            MenuItem::action("Stop", StopAudit),
            MenuItem::separator(),
            MenuItem::action("Save Audit…", SaveAudit),
            MenuItem::action("Export Report…", ExportReport),
            MenuItem::action("Copy Report", CopyReport),
            MenuItem::action("Copy Upgrade Tips", CopyTips),
            MenuItem::separator(),
            MenuItem::action("Open Audited Page in Browser", OpenPage),
            MenuItem::separator(),
            MenuItem::action("Close Window", CloseWindow),
        ]),
        Menu::new("Edit").items(vec![
            MenuItem::action("Cut", input::Cut),
            MenuItem::action("Copy", input::Copy),
            MenuItem::action("Paste", input::Paste),
            MenuItem::action("Select All", input::SelectAll),
        ]
        .into_iter()
        .chain(cfg!(target_os = "macos").then(|| [MenuItem::separator(), MenuItem::action("Emoji & Symbols", input::ShowCharacterPalette)]).into_iter().flatten())),
        Menu::new("View").items(
            view_items
                .into_iter()
                .chain([MenuItem::separator(), MenuItem::action("Enter Full Screen", ToggleFullScreen)]),
        ),
        Menu::new("Window").items([
            MenuItem::action("Minimize", Minimize),
            MenuItem::action("Zoom", Zoom),
        ]),
        Menu::new("Help").items([MenuItem::action("Scoring Guide", ScoringGuide)]),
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
        cx.on_action(|_: &ClearRecent, cx| {
            let prefs = cx.global_mut::<Prefs>();
            prefs.recent.clear();
            prefs.save();
            let _ = fs::remove_dir_all(audits_dir());
            set_menus(cx);
        });
        set_menus(cx);
        open_window(cx, initial.clone());
        cx.activate(true);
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
