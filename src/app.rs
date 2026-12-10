//! The audit window: address bar, sidebar navigation and the dashboard views.

use std::time::{Duration, Instant};

use gpui::{
    AnyElement, App, ClipboardItem, Context, Div, Entity, FocusHandle, Focusable, FontWeight, Hsla, InteractiveElement,
    IntoElement, ParentElement, PathBuilder, Render, SharedString, StatefulInteractiveElement, Styled, Task, Window,
    canvas, div, point, prelude::FluentBuilder, px, relative,
};
use serde_json::Value;

use crate::{
    evaluator::{self, CATEGORY_HELP, CATEGORY_ORDER, Evaluation, b, dbl, i, int, is_true, obj, s},
    input::{Submitted, TextInput},
    theme::Theme,
    engine::{self, Worker},
    menubar::{self, MenuBar},
    updater,
    *,
};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum View {
    Overview,
    Issues,
    Performance,
    Crawl,
    Accessibility,
    Content,
    Links,
    Privacy,
    Passed,
    Guide,
}

impl View {
    pub const ALL: [View; 10] = [
        View::Overview,
        View::Issues,
        View::Performance,
        View::Crawl,
        View::Accessibility,
        View::Content,
        View::Links,
        View::Privacy,
        View::Passed,
        View::Guide,
    ];

    pub fn title(self) -> &'static str {
        match self {
            View::Overview => "Overview",
            View::Issues => "Issues & Fixes",
            View::Performance => "Performance",
            View::Crawl => "Crawlability",
            View::Accessibility => "Accessibility",
            View::Content => "Content & Keywords",
            View::Links => "Links",
            View::Privacy => "Privacy & Trackers",
            View::Passed => "Passed Checks",
            View::Guide => "Scoring Guide",
        }
    }
}

pub struct AuditResult {
    pub audit: Value,
    pub eval: Evaluation,
    pub at: chrono_lite::Stamp,
    /// Set when the audit was opened from a saved file rather than measured just now.
    pub opened_from: Option<std::path::PathBuf>,
    /// Decoded `a11yShots`, by issue `shot` index.
    pub shots: Vec<Option<std::sync::Arc<gpui::Image>>>,
}

/// `a11yShots` holds JPEG/PNG data URLs (the browser's format too); empty where none.
fn decode_shots(audit: &Value) -> Vec<Option<std::sync::Arc<gpui::Image>>> {
    use base64::Engine as _;
    audit
        .get("a11yShots")
        .and_then(Value::as_array)
        .map(|list| {
            list.iter()
                .map(|v| {
                    let url = v.as_str()?;
                    let (head, data) = url.split_once(";base64,")?;
                    let format = if head.ends_with("png") { gpui::ImageFormat::Png } else { gpui::ImageFormat::Jpeg };
                    let bytes = base64::engine::general_purpose::STANDARD.decode(data).ok()?;
                    Some(std::sync::Arc::new(gpui::Image::from_bytes(format, bytes)))
                })
                .collect()
        })
        .unwrap_or_default()
}

/// macOS: screenshots each element the audit flagged, as the browser does, into
/// `a11yShots`. Each issue gets `shotBox` (the element, in the shot's CSS px) and
/// `shotSize` so the view can outline it.
#[cfg(target_os = "macos")]
async fn capture_shots(this: &gpui::WeakEntity<AuditApp>, cx: &mut gpui::AsyncWindowContext, json: String) -> String {
    use base64::Engine as _;
    let Ok(mut audit) = serde_json::from_str::<Value>(&json) else { return json };
    let count = audit.get("a11yIssues").and_then(Value::as_array).map_or(0, Vec::len);
    if count == 0 {
        return json;
    }
    let mut shots = Vec::with_capacity(count);
    for idx in 0..count {
        let Ok(Some(rx)) = this.update(cx, |this, _| this.worker.as_ref().and_then(Worker::web).map(|w| w.issue_box(idx))) else { break };
        let found: Option<Vec<f64>> = rx.await.ok().and_then(Result::ok).and_then(|s| serde_json::from_str(&s).ok());
        let Some(b) = found.filter(|b| b.len() == 6 && b[2] > 0.0 && b[3] > 0.0) else {
            shots.push(Value::String(String::new()));
            continue;
        };
        // Give WebKit a frame to paint the scrolled position.
        cx.background_executor().timer(Duration::from_millis(120)).await;
        let pad = 36.0;
        let (x0, y0) = ((b[0] - pad).max(0.0), (b[1] - pad).max(0.0));
        let w = ((b[0] + b[2] + pad).min(b[4]) - x0).min(960.0);
        let h = ((b[1] + b[3] + pad).min(b[5]) - y0).min(420.0);
        if w <= 0.0 || h <= 0.0 {
            shots.push(Value::String(String::new()));
            continue;
        }
        let Ok(Some(rx)) = this.update(cx, |this, _| this.worker.as_ref().and_then(Worker::web).map(|wk| wk.snapshot_jpeg([x0, y0, w, h]))) else { break };
        match rx.await.ok().flatten() {
            Some(bytes) => {
                shots.push(Value::String(format!("data:image/jpeg;base64,{}", base64::engine::general_purpose::STANDARD.encode(bytes))));
                audit["a11yIssues"][idx]["shotBox"] = serde_json::json!([b[0] - x0, b[1] - y0, b[2], b[3]]);
                audit["a11yIssues"][idx]["shotSize"] = serde_json::json!([w, h]);
            }
            None => shots.push(Value::String(String::new())),
        }
    }
    audit["a11yShots"] = Value::Array(shots);
    serde_json::to_string(&audit).unwrap_or(json)
}

/// File format for saved audits: the raw measurements, re-scored on open so a saved
/// audit always reflects the current evaluator.
const AUDIT_FORMAT: &str = "3cs-audit";

fn audit_file_json(audit: &Value, at: &chrono_lite::Stamp) -> String {
    let doc = serde_json::json!({ "format": AUDIT_FORMAT, "version": 1, "savedAt": at.unix(), "audit": audit });
    serde_json::to_string_pretty(&doc).unwrap_or_default()
}

fn file_stem_for(url: &str) -> String {
    let stem: String = short_url(url).chars().map(|c| if c.is_ascii_alphanumeric() || c == '.' || c == '-' { c } else { '-' }).collect();
    stem.trim_matches('-').chars().take(80).collect()
}

enum Status {
    Idle,
    Loading { url: String, progress: f64, started: Instant },
    Measuring { url: String },
    Failed(String),
}

pub struct AuditApp {
    focus: FocusHandle,
    input: Entity<TextInput>,
    status: Status,
    history: Vec<AuditResult>,
    position: usize,
    worker: Option<Worker>,
    task: Option<Task<()>>,
    toast: Option<SharedString>,
    toast_task: Option<Task<()>>,
    /// In-window menus where the OS has no menu bar (Windows).
    menu_bar: Option<Entity<MenuBar>>,
    /// Accessibility view filter: all, contrast, name, label or alt.
    a11y_filter: &'static str,
    update_task: Option<Task<()>>,
}

/// The window's look: always the browser audit dashboard's.
pub fn theme_for(_window: &Window, _cx: &App) -> Theme {
    Theme::get()
}

/// The app mark (from logo.png), when the build has it.
fn logo() -> Option<std::sync::Arc<gpui::Image>> {
    #[cfg(has_icon)]
    {
        static LOGO: std::sync::LazyLock<std::sync::Arc<gpui::Image>> = std::sync::LazyLock::new(|| {
            std::sync::Arc::new(gpui::Image::from_bytes(gpui::ImageFormat::Png, include_bytes!("../assets/icon-128.png").to_vec()))
        });
        Some(LOGO.clone())
    }
    #[cfg(not(has_icon))]
    None
}

/// `https://www.example.com/a/` → `example.com/a`
pub fn short_url(url: &str) -> String {
    let rest = url.split_once("://").map(|(_, r)| r).unwrap_or(url);
    let rest = rest.strip_prefix("www.").unwrap_or(rest);
    rest.trim_end_matches('/').to_string()
}

fn num(n: i64) -> String {
    let s = n.abs().to_string();
    let mut out = String::new();
    for (idx, ch) in s.chars().enumerate() {
        if idx > 0 && (s.len() - idx) % 3 == 0 {
            out.push(',');
        }
        out.push(ch);
    }
    if n < 0 { format!("-{out}") } else { out }
}

fn grade(v: i64) -> &'static str {
    if v >= 90 { "Good" } else if v >= 60 { "Needs work" } else { "Poor" }
}

impl AuditApp {
    pub fn new(initial: Option<String>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let accent = Theme::get().accent;
        let input = cx.new(|cx| TextInput::new("Enter a site to audit — example.com", accent, cx));
        cx.subscribe_in(&input, window, |this, _, _: &Submitted, window, cx| this.start(window, cx)).detach();
        window.focus(&input.focus_handle(cx), cx);
        let mut this = Self {
            focus: cx.focus_handle(),
            input,
            status: Status::Idle,
            history: Vec::new(),
            position: 0,
            worker: None,
            task: None,
            toast: None,
            toast_task: None,
            menu_bar: menubar::enabled().then(|| cx.new(|_| MenuBar::default())),
            a11y_filter: "all",
            update_task: None,
        };
        if cx.global::<Prefs>().auto_update_due() {
            this.check_for_updates(false, window, cx);
        }
        if let Some(target) = initial {
            let path = std::path::PathBuf::from(&target);
            if path.is_file() {
                this.load_file(&path, window, cx);
            } else {
                this.input.update(cx, |i, cx| i.set_text(target, cx));
                this.start(window, cx);
            }
        }
        this
    }

    fn current(&self) -> Option<&AuditResult> {
        self.history.get(self.position)
    }

    fn is_busy(&self) -> bool {
        matches!(self.status, Status::Loading { .. } | Status::Measuring { .. })
    }

    fn show_toast(&mut self, text: impl Into<SharedString>, cx: &mut Context<Self>) {
        self.toast = Some(text.into());
        self.toast_task = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(Duration::from_millis(2200)).await;
            let _ = this.update(cx, |this, cx| {
                this.toast = None;
                cx.notify();
            });
        }));
        cx.notify();
    }

    fn set_view(&mut self, view: View, cx: &mut Context<Self>) {
        cx.global_mut::<Prefs>().view = view;
        set_menus(cx);
        cx.notify();
    }

    // ---- running an audit ----

    pub fn start(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let raw = self.input.read(cx).text();
        let url = match engine::normalize_target(&raw) {
            Ok(url) => url,
            Err(e) => {
                self.status = Status::Failed(e);
                cx.notify();
                return;
            }
        };
        self.input.update(cx, |i, cx| i.set_text(url.clone(), cx));
        let worker = match Worker::load(&url) {
            Ok(w) => w,
            Err(e) => {
                self.status = Status::Failed(e);
                cx.notify();
                return;
            }
        };
        self.worker = Some(worker);
        self.status = Status::Loading { url: url.clone(), progress: 0.0, started: Instant::now() };
        window.set_window_title(&format!("Auditing {}…", short_url(&url)));
        cx.notify();

        self.task = Some(cx.spawn_in(window, async move |this, cx| {
            // Wait for the page to finish loading (or give up after 45 s).
            loop {
                cx.background_executor().timer(Duration::from_millis(150)).await;
                let Ok(done) = this.update(cx, |this, cx| {
                    let Some(worker) = &this.worker else { return true };
                    if let Status::Loading { progress, started, .. } = &mut this.status {
                        *progress = worker.progress();
                        cx.notify();
                        return !worker.is_loading() || started.elapsed() > Duration::from_secs(45);
                    }
                    true
                }) else {
                    return;
                };
                if done {
                    break;
                }
            }
            // Let late layout, fonts and vitals settle, then measure.
            let settle = this.update(cx, |this, _| this.worker.as_ref().map(Worker::settle_ms).unwrap_or(0)).unwrap_or(0);
            cx.background_executor().timer(Duration::from_millis(settle)).await;
            let Ok(Some(rx)) = this.update(cx, |this, cx| {
                this.status = Status::Measuring { url: url.clone() };
                cx.notify();
                this.worker.as_ref().map(Worker::run_audit)
            }) else {
                return;
            };
            let outcome = rx.await.unwrap_or_else(|_| Err("The audit was interrupted.".into()));
            #[cfg(target_os = "macos")]
            let outcome = match outcome {
                Ok(json) => Ok(capture_shots(&this, cx, json).await),
                failed => failed,
            };
            let _ = this.update_in(cx, |this, window, cx| this.finish(outcome, window, cx));
        }));
    }

    /// Puts the clipboard's address in the field and audits it straight away.
    fn paste_and_run(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let text = cx.read_from_clipboard().and_then(|c| c.text()).unwrap_or_default();
        // The first word: copied addresses often come with a trailing newline or text.
        let Some(target) = text.split_whitespace().next().map(str::to_string) else {
            self.show_toast("The clipboard has no address to audit", cx);
            return;
        };
        if self.is_busy() {
            self.stop(window, cx);
        }
        self.input.update(cx, |i, cx| i.set_text(target, cx));
        self.start(window, cx);
    }

    fn stop(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.is_busy() {
            self.task = None;
            self.worker = None;
            self.status = Status::Idle;
            window.set_window_title("3CS Audit");
            cx.notify();
        }
    }

    fn finish(&mut self, outcome: Result<String, String>, window: &mut Window, cx: &mut Context<Self>) {
        self.worker = None;
        self.task = None;
        let parsed = outcome.and_then(|json| serde_json::from_str::<Value>(&json).map_err(|e| format!("Unreadable audit results: {e}")));
        let audit = match parsed {
            Ok(a) if s(&a, "url").starts_with("http") || s(&a, "url").starts_with("file") => a,
            Ok(_) => {
                self.status = Status::Failed("The page didn't load. Check the address and your connection, then try again.".into());
                window.set_window_title("3CS Audit");
                cx.notify();
                return;
            }
            Err(e) => {
                self.status = Status::Failed(e);
                window.set_window_title("3CS Audit");
                cx.notify();
                return;
            }
        };
        let url = s(&audit, "url");
        let at = chrono_lite::Stamp::now();
        // Keep a local copy so File ▸ Open Recent reopens it offline.
        let dir = audits_dir();
        let copy = dir.join(format!("{}.3csaudit", file_stem_for(&url)));
        let saved = std::fs::create_dir_all(&dir).and_then(|_| std::fs::write(&copy, audit_file_json(&audit, &at))).is_ok();
        let eval = evaluator::evaluate(&audit);
        cx.global_mut::<Prefs>().remember(&url, eval.score, saved.then_some(copy));
        let shots = decode_shots(&audit);
        self.show(AuditResult { audit, eval, at, opened_from: None, shots }, window, cx);
    }

    /// Makes `result` the current audit (dropping forward history, like a browser).
    fn show(&mut self, result: AuditResult, window: &mut Window, cx: &mut Context<Self>) {
        let url = s(&result.audit, "url");
        window.set_window_title(&format!("{} — {} · 3CS Audit", short_url(&url), result.eval.score));
        self.input.update(cx, |i, cx| i.set_text(url, cx));
        if !self.history.is_empty() {
            self.history.truncate(self.position + 1);
        }
        self.history.push(result);
        self.position = self.history.len() - 1;
        self.status = Status::Idle;
        self.a11y_filter = "all";
        cx.global_mut::<Prefs>().view = View::Overview;
        set_menus(cx);
        cx.notify();
    }

    /// Opens a saved `.3csaudit` file (or a bare audit JSON) without touching the network.
    pub fn load_file(&mut self, path: &std::path::Path, window: &mut Window, cx: &mut Context<Self>) {
        let loaded = std::fs::read_to_string(path)
            .map_err(|e| format!("Couldn't read {}: {e}", path.display()))
            .and_then(|text| serde_json::from_str::<Value>(&text).map_err(|_| format!("{} isn't a 3CS audit file.", path.display())))
            .and_then(|doc| {
                let (audit, saved_at) = if doc.get("format").and_then(Value::as_str) == Some(AUDIT_FORMAT) {
                    (doc.get("audit").cloned().unwrap_or(Value::Null), doc.get("savedAt").and_then(Value::as_u64))
                } else {
                    (doc, None)
                };
                if s(&audit, "url").is_empty() {
                    Err(format!("{} isn't a 3CS audit file.", path.display()))
                } else {
                    Ok((audit, saved_at))
                }
            });
        match loaded {
            Ok((audit, saved_at)) => {
                self.task = None;
                self.worker = None;
                let eval = evaluator::evaluate(&audit);
                let at = saved_at.map(chrono_lite::Stamp::from_unix).unwrap_or_else(chrono_lite::Stamp::now);
                let shots = decode_shots(&audit);
                self.show(AuditResult { audit, eval, at, opened_from: Some(path.to_path_buf()), shots }, window, cx);
            }
            Err(e) => {
                self.status = Status::Failed(e);
                cx.notify();
            }
        }
    }

    fn open_audit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let rx = cx.prompt_for_paths(gpui::PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("Open Audit".into()),
        });
        cx.spawn_in(window, async move |this, cx| {
            if let Ok(Ok(Some(paths))) = rx.await
                && let Some(path) = paths.into_iter().next()
            {
                let _ = this.update_in(cx, |this, window, cx| this.load_file(&path, window, cx));
            }
        })
        .detach();
    }

    fn save_audit(&mut self, cx: &mut Context<Self>) {
        let Some(r) = self.current() else { return };
        let json = audit_file_json(&r.audit, &r.at);
        let name = format!("{}.3csaudit", file_stem_for(&s(&r.audit, "url")));
        self.write_with_prompt(name, json, cx);
    }

    fn write_with_prompt(&mut self, name: String, contents: String, cx: &mut Context<Self>) {
        let home = std::env::var_os("HOME").map(std::path::PathBuf::from).unwrap_or_default();
        let rx = cx.prompt_for_new_path(&home.join("Documents"), Some(&name));
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(Some(path))) = rx.await {
                let message = match std::fs::write(&path, contents) {
                    Ok(()) => format!("Saved {}", path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default()),
                    Err(e) => format!("Couldn't save: {e}"),
                };
                let _ = this.update(cx, |this, cx| this.show_toast(message, cx));
            }
        })
        .detach();
    }

    fn go(&mut self, delta: isize, window: &mut Window, cx: &mut Context<Self>) {
        let next = self.position as isize + delta;
        if next < 0 || next as usize >= self.history.len() {
            return;
        }
        self.position = next as usize;
        self.status = Status::Idle;
        let url = s(&self.history[self.position].audit, "url");
        let score = self.history[self.position].eval.score;
        self.input.update(cx, |i, cx| i.set_text(url.clone(), cx));
        window.set_window_title(&format!("{} — {score} · 3CS Audit", short_url(&url)));
        cx.notify();
    }

    fn copy(&mut self, tips: bool, cx: &mut Context<Self>) {
        let Some(r) = self.current() else { return };
        let text = if tips { evaluator::tips_markdown(&r.audit, &r.eval) } else { r.eval.report.clone() };
        cx.write_to_clipboard(ClipboardItem::new_string(text));
        self.show_toast(if tips { "Upgrade tips copied" } else { "Report copied" }, cx);
    }

    fn export_report(&mut self, cx: &mut Context<Self>) {
        let Some(r) = self.current() else { return };
        let report = r.eval.report.clone();
        let name = format!("3cs-audit-{}.txt", file_stem_for(&s(&r.audit, "url")));
        self.write_with_prompt(name, report, cx);
    }

    // ---- rendering ----

    fn theme(&self, window: &Window, cx: &App) -> Theme {
        theme_for(window, cx)
    }

    // ---- updates ----

    /// Asks GitHub for a newer release. `manual`: say so when already up to date or offline.
    pub fn check_for_updates(&mut self, manual: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.update_task.is_some() {
            return;
        }
        if manual {
            self.show_toast("Checking for updates…".to_string(), cx);
        }
        let check = cx.background_executor().spawn(async { updater::check() });
        self.update_task = Some(cx.spawn_in(window, async move |this, cx| {
            let outcome = check.await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.update_task = None;
                gpui::BorrowAppContext::update_global::<Prefs, _>(cx, |p, _| p.mark_update_check());
                match outcome {
                    Ok(Some(rel)) => this.offer_update(rel, window, cx),
                    Ok(None) if manual => this.show_toast(format!("3CS Audit {} is the latest version.", crate::net::VERSION), cx),
                    Err(e) if manual => this.show_toast(e, cx),
                    _ => {}
                }
            });
        }));
    }

    fn offer_update(&mut self, rel: updater::Release, window: &mut Window, cx: &mut Context<Self>) {
        let mut detail = format!("You have {}. ", crate::net::VERSION);
        detail.push_str(if rel.notes.is_empty() { "No release notes." } else { &rel.notes });
        if detail.chars().count() > 600 {
            detail = detail.chars().take(600).collect::<String>() + "…";
        }
        let can_install = updater::install_target().is_ok();
        let buttons: &[&str] = if can_install { &["Install and Restart", "Release Page", "Later"] } else { &["Release Page", "Later"] };
        let answer = window.prompt(gpui::PromptLevel::Info, &format!("3CS Audit {} is available", rel.version), Some(&detail), buttons, cx);
        self.update_task = Some(cx.spawn_in(window, async move |this, cx| {
            let Ok(choice) = answer.await else { return };
            let choice = if can_install { choice } else { choice + 1 };
            match choice {
                0 => {
                    let _ = this.update(cx, |this, cx| this.show_toast(format!("Downloading 3CS Audit {}…", rel.version), cx));
                    let install = cx.background_executor().spawn(async move { updater::install(&rel) });
                    let outcome = install.await;
                    let _ = this.update(cx, |this, cx| {
                        this.update_task = None;
                        match outcome {
                            Ok(target) => {
                                updater::relaunch(&target);
                                cx.quit();
                            }
                            Err(e) => this.show_toast(e, cx),
                        }
                    });
                }
                1 => {
                    let _ = this.update(cx, |this, cx| {
                        this.update_task = None;
                        cx.open_url(&rel.page);
                    });
                }
                _ => {
                    let _ = this.update(cx, |this, _| this.update_task = None);
                }
            }
        }));
    }

    /// The browser dashboard's pill buttons: filled accent, or `.ghost` (accent outline).
    fn button(&self, t: &Theme, id: &'static str, label: &str, primary: bool) -> gpui::Stateful<Div> {
        let el = div()
            .id(id)
            .flex()
            .items_center()
            .gap_2()
            .px_4()
            .py(px(9.))
            .rounded_full()
            .border_1()
            .border_color(t.accent)
            .font_weight(FontWeight::BOLD)
            .cursor_pointer()
            .child(label.to_string());
        let el = if primary { el.bg(t.accent).text_color(t.on_accent) } else { el.text_color(t.accent) };
        el.hover(|s| s.opacity(0.88)).active(|s| s.opacity(0.75))
    }

    fn sidebar(&self, t: &Theme, view: View, cx: &mut Context<Self>) -> Div {
        // macOS draws the traffic lights over the sidebar's top; elsewhere the OS titlebar sits above.
        let top = if cfg!(target_os = "macos") && self.menu_bar.is_none() { 52. } else { 16. };
        let mut side = div().w(px(248.)).flex_none().h_full().flex().flex_col().gap(px(18.)).pt(px(top)).px_4().pb_6();
        side = side.child(
            div()
                .flex()
                .items_center()
                .gap_2()
                // The mark is a light sketch, so it sits on a dark tile to show on the paper background.
                .when_some(logo(), |row, logo| {
                    row.child(div().flex_none().size(px(24.)).rounded(px(6.)).bg(t.ink).p(px(2.)).child(gpui::img(logo).size_full()))
                })
                .child(eyebrow(t, "3CS SITE AUDIT")),
        );
        if let Some(r) = self.current() {
            let score = r.eval.score;
            side = side.child(
                div()
                    .p(px(14.))
                    .rounded(px(18.))
                    .bg(t.card)
                    .border_1()
                    .border_color(t.line)
                    .flex()
                    .items_center()
                    .gap_3()
                    .child(ring(t, score, 64., 7., 20.))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .min_w_0()
                            .child(label(t, "OVERALL"))
                            .child(div().font_family(t.display).text_size(px(18.)).child(grade(score)))
                            .child(div().text_xs().text_color(t.muted).truncate().child(short_url(&s(&r.audit, "url"))))
                            .child(div().text_xs().text_color(t.muted).child(if r.opened_from.is_some() {
                                format!("Saved copy · {}", r.at.label())
                            } else {
                                r.at.label()
                            })),
                    ),
            );
        }
        let mut nav = div().flex().flex_col().gap(px(3.));
        for (idx, v) in View::ALL.iter().copied().enumerate() {
            let selected = v == view;
            let count = self.current().map(|r| match v {
                View::Issues => r.eval.critical.len() + r.eval.warnings.len(),
                View::Accessibility => r.audit.get("a11yIssues").and_then(Value::as_array).map_or(0, Vec::len),
                View::Passed => r.eval.passed.len(),
                _ => 0,
            });
            let critical = self.current().is_some_and(|r| match v {
                View::Issues => !r.eval.critical.is_empty(),
                View::Accessibility => a11y_items(&r.audit).iter().any(|i| a11y_fails(i)),
                _ => false,
            });
            let item = div()
                .id(("nav", idx))
                .px(px(11.))
                .py(px(9.))
                .rounded(px(12.))
                .flex()
                .items_center()
                .justify_between()
                .cursor_pointer()
                .font_weight(FontWeight::SEMIBOLD)
                .border_1()
                .when(selected, |el| el.bg(t.card).text_color(t.ink).border_color(t.line).shadow(vec![Theme::shadow(4., 14., 0.07)]))
                .when(!selected, |el| el.border_color(gpui::transparent_black()).text_color(t.muted).hover(|s| s.bg(t.soft).text_color(t.ink)))
                .child(v.title())
                .when_some(count.filter(|c| *c > 0), |el, c| {
                    el.child(
                        div()
                            .px_2()
                            .rounded_full()
                            .text_xs()
                            .font_weight(FontWeight::BOLD)
                            .bg(if critical { gpui::rgb(0xF6DEDD).into() } else { t.soft })
                            .text_color(if critical { t.bad } else { t.muted })
                            .child(c.to_string()),
                    )
                })
                .on_click(cx.listener(move |this, _, _, cx| this.set_view(v, cx)));
            nav = nav.child(item);
        }
        side = side.child(nav).child(div().flex_1());
        if self.current().is_some() {
            side = side.child(
                // Stacked full-width, as in the browser dashboard's narrow layout.
                div()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .child(self.button(t, "copy-report", "Copy report", true).w_full().flex().justify_center().on_click(cx.listener(|this, _, _, cx| this.copy(false, cx))))
                    .child(self.button(t, "copy-tips", "Copy tips", false).w_full().flex().justify_center().on_click(cx.listener(|this, _, _, cx| this.copy(true, cx)))),
            );
        }
        side
    }

    fn address_bar(&self, t: &Theme, cx: &mut Context<Self>) -> Div {
        let busy = self.is_busy();
        let field = t.control(div()).flex_1().min_w_0().px(px(15.)).py(px(9.)).child(self.input.clone());
        let paste = div()
            .id("paste-run")
            .flex_none()
            .size(px(38.))
            .rounded_full()
            .bg(t.card)
            .border_1()
            .border_color(t.line)
            .flex()
            .items_center()
            .justify_center()
            .cursor_pointer()
            .hover(|s| s.border_color(t.accent))
            .active(|s| s.opacity(0.75))
            .tooltip(|_, cx| cx.new(|_| Tip("Paste the copied address and run the audit")).into())
            .child(clipboard_icon(t))
            .on_click(cx.listener(|this, _, window, cx| this.paste_and_run(window, cx)));
        let action = if busy {
            self.button(t, "stop", "Stop", false).on_click(cx.listener(|this, _, window, cx| this.stop(window, cx)))
        } else {
            self.button(t, "run", "Run audit", true).on_click(cx.listener(|this, _, window, cx| this.start(window, cx)))
        };
        let mut bar = div().flex().items_center().gap_3().child(field).child(paste).child(action);
        if !self.history.is_empty() && !busy {
            bar = bar.child(self.button(t, "rerun", "Re-run", false).on_click(cx.listener(|this, _, window, cx| {
                if let Some(r) = this.current() {
                    let url = s(&r.audit, "url");
                    this.input.update(cx, |i, cx| i.set_text(url, cx));
                    this.start(window, cx);
                }
            })));
        }
        bar
    }

    /// The browser's Accessibility tab: element-level findings, each with a screenshot of
    /// the element outlined in red (macOS) and the fix.
    fn accessibility(&self, t: &Theme, r: &AuditResult, cx: &mut Context<Self>) -> AnyElement {
        let a = &r.audit;
        let items = a11y_items(a);
        let count = |k: &str| items.iter().filter(|i| s(i, "kind") == k).count();
        let contrast_measured = measured(a, "lowContrastText");
        let low = i(a, "lowContrastText");
        let pairs = count("contrast");
        let names = count("name") + count("label");
        let missing_alt = int(a, "missingAlt").unwrap_or(count("alt") as i64);
        let kpis = div()
            .flex()
            .flex_wrap()
            .gap(px(10.))
            .child(if contrast_measured {
                kpi(t, "Text checked", num(i(a, "contrastChecked")), None, Some("Visible text elements, up to 400".into()))
            } else {
                kpi(t, "Text checked", "n/a".into(), None, Some("needs a rendered page".into()))
            })
            .child(if contrast_measured {
                kpi(t, "Low contrast", num(low), Some(if low > 0 { t.bad } else { t.good }), Some(if pairs > 0 { format!("{pairs} colour pair{}", if pairs > 1 { "s" } else { "" }) } else { "WCAG AA".into() }))
            } else {
                kpi(t, "Low contrast", "n/a".into(), None, Some("needs a rendered page".into()))
            })
            .child(kpi(t, "Missing names / labels", num(names as i64), Some(if names > 0 { t.warn } else { t.good }), Some("Buttons, links, fields".into())))
            .child(kpi(t, "Images without alt", num(missing_alt), Some(if missing_alt > 0 { t.warn } else { t.good }), None));

        let mut body = card(t, "Accessibility").child(kpis);
        if !items.is_empty() {
            const KINDS: [(&str, &str); 5] = [("all", "All"), ("contrast", "Contrast"), ("name", "Names"), ("label", "Labels"), ("alt", "Images")];
            let mut seg = div().flex().p(px(3.)).rounded_full().bg(t.soft).border_1().border_color(t.line);
            for (k, title) in KINDS.into_iter().filter(|(k, _)| *k == "all" || count(k) > 0) {
                let n = if k == "all" { items.len() } else { count(k) };
                let on = self.a11y_filter == k;
                seg = seg.child(
                    div()
                        .id(k)
                        .px(px(13.))
                        .py(px(6.))
                        .rounded_full()
                        .text_size(px(12.5))
                        .font_weight(FontWeight::BOLD)
                        .cursor_pointer()
                        .when(on, |el| el.bg(t.card).text_color(t.ink).shadow(vec![Theme::shadow(2., 8., 0.08)]))
                        .when(!on, |el| el.text_color(t.muted).hover(|s| s.text_color(t.ink)))
                        .child(format!("{title} {n}"))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.a11y_filter = k;
                            cx.notify();
                        })),
                );
            }
            let note = if r.shots.iter().any(Option::is_some) {
                "Highlighted in red on each screenshot"
            } else if engine::uses_fetch() {
                "Screenshots need a rendered page (macOS app)"
            } else {
                ""
            };
            body = body.child(div().flex().flex_wrap().items_center().gap(px(10.)).child(seg).child(div().text_xs().text_color(t.faint).child(note)));
        }
        let shown: Vec<&Value> = items.iter().filter(|i| self.a11y_filter == "all" || s(i, "kind") == self.a11y_filter).collect();
        if shown.is_empty() {
            let checked = if contrast_measured { format!(" Contrast was checked on {} text elements.", num(i(a, "contrastChecked"))) } else { String::new() };
            body = body.child(empty(t, &format!("No element-level accessibility problems found.{checked}")));
        }
        for (idx, item) in shown.into_iter().enumerate() {
            let shot = int(item, "shot").and_then(|n| r.shots.get(n as usize).cloned().flatten());
            body = body.child(a11y_row(t, item, shot, idx == 0));
        }
        body.into_any_element()
    }

    fn status_line(&self, t: &Theme) -> Option<Div> {
        match &self.status {
            Status::Idle => None,
            Status::Loading { url, progress, .. } => Some(progress_card(t, &format!("Loading {}…", short_url(url)), "Opening the page privately (no cookies or history kept).", *progress)),
            Status::Measuring { url } => Some(progress_card(t, &format!("Measuring {}…", short_url(url)), "Running the 3CS audit: vitals, accessibility, robots.txt, sitemap, headers and internal links.", 1.0)),
            Status::Failed(e) => Some(
                t.surface(div())
                    .p_4()
                    .flex()
                    .gap_3()
                    .items_center()
                    .child(dot(t.bad))
                    .child(div().flex().flex_col().child(div().font_family(t.display).text_size(px(17.)).child("Audit unavailable")).child(div().text_sm().text_color(t.muted).child(e.clone()))),
            ),
        }
    }
}

impl Focusable for AuditApp {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for AuditApp {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = self.theme(window, cx);
        let view = cx.global::<Prefs>().view;
        self.input.update(cx, |i, _| i.accent = t.accent);

        let mut main = div().flex_1().min_w_0().h_full().flex().flex_col().gap_4().pt(px(22.)).px(px(30.));
        main = main.child(self.address_bar(&t, cx));
        if let Some(status) = self.status_line(&t) {
            main = main.child(status);
        }
        let body: AnyElement = match (self.current(), view) {
            (_, View::Guide) => guide(&t).into_any_element(),
            (None, _) => welcome(&t, cx.global::<Prefs>()).into_any_element(),
            (Some(r), v) => {
                div()
                    .flex()
                    .flex_col()
                    .gap_4()
                    .child(
                        div()
                            .flex()
                            .justify_between()
                            .items_end()
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .min_w_0()
                                    .child(eyebrow(&t, &v.title().to_uppercase()))
                                    .child(
                                        div()
                                            .mt_1()
                                            .font_family(t.display)
                                            .text_size(px(32.))
                                            .truncate()
                                            .child(nonempty(&s(&r.audit, "title"), "Untitled page")),
                                    ),
                            )
                            .child(div().text_xs().text_color(t.muted).child(short_url(&s(&r.audit, "url")))),
                    )
                    .child(match v {
                        View::Overview => overview(&t, r),
                        View::Issues => issues(&t, r),
                        View::Performance => performance(&t, r),
                        View::Crawl => crawl(&t, r),
                        View::Accessibility => self.accessibility(&t, r, cx),
                        View::Content => content(&t, r),
                        View::Links => links(&t, r),
                        View::Privacy => privacy(&t, r),
                        View::Passed => passed(&t, r),
                        View::Guide => unreachable!(),
                    })
                    .into_any_element()
            }
        };
        main = main.child(div().id("scroll").flex_1().min_h_0().overflow_y_scroll().pb_6().child(body));

        let mut root = t
            .page(div())
            .key_context("AuditApp")
            .track_focus(&self.focus)
            .size_full()
            .relative()
            .flex()
            .flex_col()
            .text_size(px(14.))
            .on_action(cx.listener(|this, _: &RunAudit, window, cx| this.start(window, cx)))
            .on_action(cx.listener(|this, _: &PasteAndRun, window, cx| this.paste_and_run(window, cx)))
            .on_action(cx.listener(|this, _: &NewAudit, window, cx| {
                this.input.update(cx, |i, cx| i.set_text("", cx));
                window.focus(&this.input.focus_handle(cx), cx);
            }))
            .on_action(cx.listener(|this, _: &FocusAddress, window, cx| window.focus(&this.input.focus_handle(cx), cx)))
            .on_action(cx.listener(|this, _: &StopAudit, window, cx| this.stop(window, cx)))
            .on_action(cx.listener(|this, _: &CopyReport, _, cx| this.copy(false, cx)))
            .on_action(cx.listener(|this, _: &CopyTips, _, cx| this.copy(true, cx)))
            .on_action(cx.listener(|this, _: &OpenAudit, window, cx| this.open_audit(window, cx)))
            .on_action(cx.listener(|this, _: &Back, window, cx| this.go(-1, window, cx)))
            .on_action(cx.listener(|this, _: &Forward, window, cx| this.go(1, window, cx)))
            .on_action(cx.listener(|this, a: &ShowView, _, cx| this.set_view(a.view, cx)))
            .on_action(cx.listener(|this, _: &ScoringGuide, _, cx| this.set_view(View::Guide, cx)))
            .on_action(cx.listener(|this, _: &CheckForUpdates, window, cx| this.check_for_updates(true, window, cx)))
            .on_action(cx.listener(|this, _: &About, _, cx| this.show_toast(format!("3CS Audit {}", env!("CARGO_PKG_VERSION")), cx)))
            .on_action(cx.listener(|this, a: &OpenRecent, window, cx| {
                // The saved copy opens instantly and offline; Re-run fetches a fresh one.
                if let Some(r) = cx.global::<Prefs>().recent.get(a.index).cloned() {
                    match r.file.filter(|f| f.is_file()) {
                        Some(file) => this.load_file(&file, window, cx),
                        None => {
                            this.input.update(cx, |i, cx| i.set_text(r.url, cx));
                            this.start(window, cx);
                        }
                    }
                }
            }))
            .on_action(|_: &CloseWindow, window, _| window.remove_window())
            .on_action(|_: &Minimize, window, _| window.minimize_window())
            .on_action(|_: &Zoom, window, _| window.zoom_window())
            .on_action(|_: &ToggleFullScreen, window, _| window.toggle_fullscreen());
        if self.current().is_some() {
            root = root
                .on_action(cx.listener(|this, _: &SaveAudit, _, cx| this.save_audit(cx)))
                .on_action(cx.listener(|this, _: &ExportReport, _, cx| this.export_report(cx)))
                .on_action(cx.listener(|this, _: &Rerun, window, cx| {
                    if let Some(r) = this.current() {
                        let url = s(&r.audit, "url");
                        this.input.update(cx, |i, cx| i.set_text(url, cx));
                        this.start(window, cx);
                    }
                }))
                .on_action(cx.listener(|this, _: &OpenPage, _, cx| {
                    if let Some(r) = this.current() {
                        cx.open_url(&s(&r.audit, "url"));
                    }
                }));
        }
        let sidebar = self.sidebar(&t, view, cx).border_r_1().border_color(t.line).bg(t.card.opacity(0.55));
        if let Some(bar) = &self.menu_bar {
            root = root.child(bar.clone());
        }
        root = root.child(div().flex().flex_1().min_h_0().child(sidebar).child(main));
        if let Some(toast) = &self.toast {
            root = root.child(
                div().absolute().bottom(px(20.)).left_0().right_0().flex().justify_center().child(
                    div().px_4().py(px(11.)).rounded_full().bg(t.ink).text_color(t.on_accent).font_weight(FontWeight::BOLD).child(toast.clone()),
                ),
            );
        }
        root
    }
}

// ---- widgets -------------------------------------------------------------------------

fn nonempty(v: &str, fallback: &str) -> String {
    if v.trim().is_empty() { fallback.to_string() } else { v.to_string() }
}

/// `.eyebrow`: small accent capitals.
fn eyebrow(t: &Theme, text: &str) -> Div {
    div().text_size(px(11.)).font_weight(FontWeight::BOLD).text_color(t.accent).child(text.to_string())
}

/// `.lbl`: small muted capitals.
fn label(t: &Theme, text: &str) -> Div {
    div().text_size(px(10.5)).font_weight(FontWeight::BOLD).text_color(t.muted).child(text.to_string())
}

/// A clipboard drawn with boxes (no icon font needed): a board with a clip on top.
fn clipboard_icon(t: &Theme) -> Div {
    div()
        .relative()
        .w(px(14.))
        .h(px(17.))
        .child(div().absolute().top(px(2.)).left_0().w(px(14.)).h(px(15.)).rounded(px(3.)).border_2().border_color(t.accent))
        .child(div().absolute().top_0().left(px(4.)).w(px(6.)).h(px(4.)).rounded(px(1.5)).bg(t.accent))
        .child(div().absolute().top(px(8.)).left(px(4.)).w(px(6.)).h(px(1.5)).bg(t.accent))
        .child(div().absolute().top(px(11.)).left(px(4.)).w(px(6.)).h(px(1.5)).bg(t.accent))
}

/// A plain text tooltip.
struct Tip(&'static str);

impl Render for Tip {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let t = Theme::get();
        div().px_3().py_2().rounded(px(12.)).bg(t.ink).text_color(t.on_accent).text_xs().font_weight(FontWeight::MEDIUM).font_family(t.font).child(self.0)
    }
}

fn dot(color: Hsla) -> Div {
    div().flex_none().size(px(9.)).rounded_full().bg(color)
}

/// Circular score gauge drawn with GPU paths.
fn ring(t: &Theme, value: i64, size: f32, stroke: f32, font: f32) -> Div {
    let track = t.track;
    let color = t.tone(value);
    let frac = (value.clamp(0, 100) as f32) / 100.0;
    div()
        .relative()
        .flex_none()
        .size(px(size))
        .child(
            canvas(
                |_, _, _| (),
                move |bounds, _, window, _| {
                    let c = bounds.center();
                    let r = (size - stroke) / 2.0;
                    let at = |a: f32| point(c.x + px(r * a.sin()), c.y - px(r * a.cos()));
                    let radii = point(px(r), px(r));
                    let circle = |from: f32, to: f32, color: Hsla, window: &mut Window| {
                        if to - from <= 0.001 {
                            return;
                        }
                        let mut pb = PathBuilder::stroke(px(stroke));
                        pb.move_to(at(from));
                        let mut start = from;
                        // Split into arcs under half a turn so every segment is unambiguous.
                        while start < to {
                            let end = (start + std::f32::consts::PI * 0.9).min(to);
                            pb.arc_to(radii, px(0.), false, true, at(end));
                            start = end;
                        }
                        if let Ok(path) = pb.build() {
                            window.paint_path(path, color);
                        }
                    };
                    let tau = std::f32::consts::TAU;
                    circle(0.0, tau, track, window);
                    circle(0.0, tau * frac, color, window);
                },
            )
            .absolute()
            .size_full(),
        )
        .child(
            div()
                .absolute()
                .size_full()
                .flex()
                .items_center()
                .justify_center()
                .font_family(t.display)
                .text_size(px(font))
                .child(value.to_string()),
        )
}

fn progress_card(t: &Theme, title: &str, note: &str, progress: f64) -> Div {
    t.surface(div())
        .p_4()
        .flex()
        .flex_col()
        .gap_2()
        .child(div().font_family(t.display).text_size(px(19.)).child(title.to_string()))
        .child(div().text_color(t.muted).child(note.to_string()))
        .child(bar(t, progress.clamp(0.05, 1.0) as f32, t.accent))
}

fn bar(t: &Theme, frac: f32, color: Hsla) -> Div {
    div()
        .h(px(8.))
        .w_full()
        .rounded_full()
        .bg(t.track)
        .overflow_hidden()
        .child(div().h_full().w(relative(frac.clamp(0.0, 1.0))).rounded_full().bg(color))
}

fn card(t: &Theme, title: &str) -> Div {
    t.surface(div())
        .px_5()
        .py(px(18.))
        .flex()
        .flex_col()
        .gap_3()
        .min_w_0()
        .child(div().font_family(t.display).text_size(px(19.)).child(title.to_string()))
}

/// `.kpi`: a soft tile whose thick left edge shows the state (green / amber / red).
fn kpi(t: &Theme, label: &str, value: String, state: Option<Hsla>, note: Option<String>) -> Div {
    // GPUI has one border colour per box, so the coloured edge is the outer box showing
    // through a 4px gap on the left of the tile.
    div()
        .flex_1()
        .min_w(px(110.))
        .flex()
        .rounded(px(14.))
        .bg(state.unwrap_or(t.line))
        .pl(px(4.))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .px(px(13.))
                .py(px(11.))
                .rounded_r(px(14.))
                .rounded_l(px(10.))
                .bg(t.soft)
                .border_1()
                .border_l_0()
                .border_color(t.line)
                .flex()
                .flex_col()
                .child(div().text_size(px(10.5)).font_weight(FontWeight::BOLD).text_color(t.muted).child(label.to_uppercase()))
                .child(div().mt(px(3.)).font_family(t.display).text_size(px(22.)).child(value))
                .when_some(note, |el, n| el.child(div().text_size(px(11.5)).text_color(t.faint).child(n))),
        )
}

fn row(t: &Theme, color: Hsla, label: impl Into<SharedString>, detail: Option<String>, value: Option<String>) -> Div {
    div()
        .flex()
        .gap_3()
        .items_start()
        .py(px(9.))
        .border_t_1()
        .border_color(t.line)
        .child(div().pt(px(5.)).child(dot(color)))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .child(div().font_weight(FontWeight::SEMIBOLD).child(label.into()))
                .when_some(detail, |el, d| el.child(div().mt(px(1.)).text_color(t.muted).child(d))),
        )
        .when_some(value, |el, v| el.child(div().flex_none().max_w(relative(0.45)).text_size(px(12.5)).text_color(t.muted).text_right().child(v)))
}

fn check_row(t: &Theme, ok: Option<bool>, label: &str, detail: Option<String>) -> Div {
    let color = match ok {
        Some(true) => t.good,
        Some(false) => t.bad,
        None => t.faint,
    };
    row(t, color, label.to_string(), detail, Some(match ok { Some(true) => "✓".into(), Some(false) => "✗".into(), None => "n/a".into() }))
}

fn empty(t: &Theme, text: &str) -> Div {
    div().py_2().text_sm().text_color(t.muted).child(text.to_string())
}

fn grid(cols: usize) -> Div {
    let _ = cols;
    div().flex().flex_wrap().gap_4()
}

fn col(el: Div, basis: f32) -> Div {
    el.flex_1().min_w(px(basis))
}

/// Good / needs-work / poor bands with a marker, like the browser dashboard's gauges.
fn gauge(t: &Theme, label: &str, value: Option<f64>, unit: &str, good: f64, poor: f64, max: f64) -> Div {
    let head = div().flex().justify_between().items_baseline().child(div().font_weight(FontWeight::BOLD).child(label.to_string()));
    let Some(v) = value else {
        return col(div(), 180.)
            .flex()
            .flex_col()
            .gap_2()
            .child(head.child(div().font_family(t.display).text_size(px(22.)).child("n/a")))
            .child(div().h(px(8.)).rounded_full().bg(t.track))
            .child(div().text_xs().text_color(t.faint).child(if engine::uses_fetch() { "Needs a rendered page" } else { "Not exposed by WebKit for this page" }));
    };
    let state = if v <= good { t.good } else if v <= poor { t.warn } else { t.bad };
    let shown = if unit == "ms" { format!("{} ms", num(v.round() as i64)) } else { evaluator::fmt_f(v) };
    let pos = (v / max).clamp(0.01, 0.99) as f32;
    let goal = if unit == "ms" { format!("Good ≤ {} ms · Poor > {} ms", num(good as i64), num(poor as i64)) } else { format!("Good ≤ {good} · Poor > {poor}") };
    col(div(), 180.)
        .flex()
        .flex_col()
        .gap_2()
        .child(head.child(div().flex().items_center().gap_2().child(dot(state)).child(div().font_family(t.display).text_size(px(22.)).child(shown))))
        .child(
            div()
                .relative()
                .h(px(8.))
                .flex()
                .gap(px(2.))
                .child(div().h_full().w(relative((good / max) as f32)).rounded_full().bg(t.good.opacity(0.55)))
                .child(div().h_full().w(relative(((poor - good) / max) as f32)).rounded_full().bg(t.warn.opacity(0.55)))
                .child(div().h_full().flex_1().rounded_full().bg(t.bad.opacity(0.55)))
                .child(div().absolute().top(px(-4.)).left(relative(pos)).w(px(4.)).h(px(16.)).rounded(px(3.)).bg(t.ink)),
        )
        .child(div().text_xs().text_color(t.faint).child(goal))
}

// ---- views ---------------------------------------------------------------------------

fn welcome(t: &Theme, prefs: &Prefs) -> Div {
    let mut recent = card(t, "Recent audits");
    if prefs.recent.is_empty() {
        recent = recent.child(empty(t, "Audits you run show up here and under File ▸ Open Recent."));
    } else {
        for r in prefs.recent.iter().take(8) {
            recent = recent.child(row(t, t.tone(r.score), short_url(&r.url), None, Some(r.score.to_string())));
        }
    }
    div()
        .flex()
        .flex_col()
        .gap_4()
        .pt_6()
        .child(
            div()
                .flex()
                .flex_col()
                .gap_2()
                .child(eyebrow(t, "3CS BUILT-IN AUDIT"))
                .child(div().font_family(t.display).text_size(px(38.)).child("Audit a website"))
                .child(div().text_color(t.muted).max_w(px(620.)).child(
                    format!("Type an address above and press Return, or copy one and press the clipboard button to paste and run it at once. {}", engine::description()),
                )),
        )
        .child(
            grid(3)
                .child(col(card(t, "Private").child(div().text_sm().text_color(t.muted).child("Nothing is stored: no cookies, cache or history survive the audit.")), 220.))
                .child(col(card(t, "Local").child(div().text_sm().text_color(t.muted).child("No third-party service: only the audited site is contacted (page, robots.txt, sitemap, internal links). Update checks reach GitHub only when you ask, or if you turn on automatic checks.")), 220.))
                .child(col(card(t, "Offline").child(div().text_sm().text_color(t.muted).child("Every audit is kept on this computer. Reopen it from Recent audits or File ▸ Open Recent without going online, or save it as a .3csaudit file.")), 220.)),
        )
        .child(recent)
}

fn overview(t: &Theme, r: &AuditResult) -> AnyElement {
    let a = &r.audit;
    let e = &r.eval;
    let mut cats = grid(5);
    for (name, score) in &e.category_scores {
        cats = cats.child(
            col(t.surface(div()), 150.)
                .px_2()
                .py(px(14.))
                .flex()
                .flex_col()
                .items_center()
                .gap_2()
                .child(ring(t, *score, 84., 8., 25.))
                .child(div().mt_1().font_weight(FontWeight::BOLD).text_center().child(name.to_string()))
                .child(div().text_xs().text_color(t.muted).child(grade(*score))),
        );
    }
    let trackers = {
        let mut names: Vec<_> = e.trackers.iter().map(|t| t.name.clone()).collect();
        names.sort();
        names.dedup();
        names.len() as i64
    };
    let load = i(a, "loadMS");
    let kb = i(a, "transferKB");
    let kpis = div()
        .flex()
        .flex_wrap()
        .gap_3()
        .child(if measured(a, "loadMS") {
            kpi(t, "Load", format!("{} ms", num(load)), Some(if load <= 2500 { t.good } else { t.warn }), None)
        } else {
            kpi(t, "Load", "n/a".into(), None, Some("needs a rendered page".into()))
        })
        .child(if measured(a, "transferKB") {
            kpi(t, "Transfer", format!("{} KB", num(kb)), Some(if kb <= 2048 { t.good } else { t.warn }), None)
        } else {
            kpi(t, "HTML", format!("{} KB", num(kb)), None, Some("page only, not its files".into()))
        })
        .child(kpi(t, "Requests", num(i(a, "resources")), Some(if i(a, "resources") <= 100 { t.good } else { t.warn }), None))
        .child(kpi(t, "DOM nodes", num(i(a, "domNodes")), Some(if i(a, "domNodes") <= 1500 { t.good } else { t.warn }), None))
        .child(kpi(t, "Words", num(i(a, "wordCount")), None, None))
        .child(kpi(t, "Trackers", trackers.to_string(), Some(if trackers == 0 { t.good } else { t.bad }), None));

    let mut top = card(t, "Fix first");
    if e.critical.is_empty() && e.warnings.is_empty() {
        top = top.child(empty(t, "Nothing to fix — every check passed."));
    }
    for issue in e.critical.iter().take(5) {
        top = top.child(row(t, t.bad, issue.clone(), tip_for(e, issue), None));
    }
    for issue in e.warnings.iter().take(6usize.saturating_sub(e.critical.len().min(5))) {
        top = top.child(row(t, t.warn, issue.clone(), tip_for(e, issue), None));
    }
    let summary = card(t, "Summary")
        .child(row(t, t.bad, format!("{} critical", e.critical.len()), None, None))
        .child(row(t, t.warn, format!("{} warnings", e.warnings.len()), None, None))
        .child(row(t, t.good, format!("{} passed", e.passed.len()), None, None))
        .child(row(t, t.accent, format!("{} upgrade tips", e.upgrade_tips.len()), None, None));

    div()
        .flex()
        .flex_col()
        .gap_4()
        .child(cats)
        .child(card(t, "At a glance").child(kpis))
        .child(grid(2).child(col(top, 420.)).child(col(summary, 240.)))
        .into_any_element()
}

fn tip_for(e: &Evaluation, issue: &str) -> Option<String> {
    e.upgrade_tips.iter().find(|(i, _)| i == issue).map(|(_, tip)| format!("→ {tip}"))
}

fn issues(t: &Theme, r: &AuditResult) -> AnyElement {
    let e = &r.eval;
    let mut critical = card(t, &format!("Critical ({})", e.critical.len()));
    if e.critical.is_empty() {
        critical = critical.child(empty(t, "No critical issues."));
    }
    for issue in &e.critical {
        critical = critical.child(row(t, t.bad, issue.clone(), tip_for(e, issue), None));
    }
    let mut warnings = card(t, &format!("Warnings ({})", e.warnings.len()));
    if e.warnings.is_empty() {
        warnings = warnings.child(empty(t, "No warnings."));
    }
    for issue in &e.warnings {
        warnings = warnings.child(row(t, t.warn, issue.clone(), tip_for(e, issue), None));
    }
    let flagged: Vec<&String> = e.critical.iter().chain(&e.warnings).collect();
    let extra: Vec<_> = e.upgrade_tips.iter().filter(|(i, _)| !flagged.contains(&i)).collect();
    let mut more = card(t, "Other upgrade points");
    if extra.is_empty() {
        more = more.child(empty(t, "None."));
    }
    for (issue, tip) in extra {
        more = more.child(row(t, t.accent, issue.clone(), Some(format!("→ {tip}")), None));
    }
    div().flex().flex_col().gap_4().child(critical).child(warnings).child(more).into_any_element()
}

fn performance(t: &Theme, r: &AuditResult) -> AnyElement {
    let a = &r.audit;
    let x = Value::Object(obj(a, "extras").clone());
    let v = Value::Object(obj(&x, "vitals").clone());
    let h = Value::Object(obj(&x, "hints").clone());
    let vitals = grid(4)
        .child(gauge(t, "LCP", int(&v, "lcp").map(|n| n as f64), "ms", 2500., 4000., 6000.))
        .child(gauge(t, "FCP", int(&v, "fcp").map(|n| n as f64), "ms", 1800., 3000., 4500.))
        .child(gauge(t, "TTFB", int(&v, "ttfb").map(|n| n as f64), "ms", 800., 1800., 3000.))
        .child(gauge(t, "CLS", dbl(&v, "cls"), "", 0.1, 0.25, 0.5));

    let mut weight = card(t, "Page weight by type");
    let breakdown = obj(a, "resourceBreakdown");
    let mut items: Vec<(String, i64, f64)> = breakdown
        .iter()
        .map(|(k, v)| (k.clone(), i(v, "n"), dbl(v, "kb").unwrap_or(0.0)))
        .collect();
    items.sort_by(|x, y| y.2.partial_cmp(&x.2).unwrap_or(std::cmp::Ordering::Equal).then(y.1.cmp(&x.1)));
    let max = items.iter().map(|i| i.2).fold(0.0, f64::max).max(1.0);
    if items.is_empty() {
        weight = weight.child(empty(t, "No resource timing data."));
    }
    for (k, n, kb) in items {
        weight = weight.child(
            div()
                .flex()
                .items_center()
                .gap_3()
                .child(div().w(px(80.)).text_sm().child(k))
                .child(div().flex_1().child(bar(t, (kb / max) as f32, t.accent)))
                .child(div().w(px(130.)).text_xs().text_color(t.muted).text_right().child(format!("{n} files · {} KB", evaluator::fmt_f((kb * 10.0).round() / 10.0)))),
        );
    }

    let mut blocking = card(t, "Render-blocking in <head>");
    let scripts = h.get("blockingScripts").and_then(Value::as_array).cloned().unwrap_or_default();
    let css = h.get("blockingCSS").and_then(Value::as_array).cloned().unwrap_or_default();
    if scripts.is_empty() && css.is_empty() {
        blocking = blocking.child(empty(t, "Nothing blocks the first render."));
    }
    for sitem in scripts.iter().take(10) {
        blocking = blocking.child(row(t, t.warn, s(sitem, "u"), Some("script".into()), dbl(sitem, "kb").map(|k| format!("{} KB", evaluator::fmt_f(k)))));
    }
    for c in css.iter().take(10) {
        blocking = blocking.child(row(t, t.warn, s(c, "u"), Some("stylesheet".into()), dbl(c, "kb").map(|k| format!("{} KB", evaluator::fmt_f(k)))));
    }

    let lazy = card(t, "Loading hints")
        .child(row(t, if i(&h, "belowEager") == 0 { t.good } else { t.warn }, "Below-the-fold images loaded eagerly", None, Some(i(&h, "belowEager").to_string())))
        .child(row(t, if i(&h, "aboveLazy") == 0 { t.good } else { t.warn }, "Above-the-fold images lazy-loaded", None, Some(i(&h, "aboveLazy").to_string())))
        .child(row(t, if i(&h, "iframesEager") + i(&h, "videosEager") == 0 { t.good } else { t.warn }, "Eager iframes / videos below the fold", None, Some((i(&h, "iframesEager") + i(&h, "videosEager")).to_string())))
        .child(row(t, t.accent, "Lazy images", None, Some(i(&h, "lazyTotal").to_string())))
        .child(row(t, match b(&h, "compressed") { Some(true) => t.good, Some(false) => t.bad, None => t.faint }, "HTML compression", dbl(&h, "htmlKB").map(|k| format!("{} KB of HTML", evaluator::fmt_f(k))), Some(match b(&h, "compressed") { Some(true) => "on".into(), Some(false) => "off".into(), None => "n/a".into() })));

    div()
        .flex()
        .flex_col()
        .gap_4()
        .child(card(t, "Core Web Vitals").child(vitals))
        .child(grid(2).child(col(weight, 360.)).child(col(lazy, 300.)))
        .child(blocking)
        .into_any_element()
}

fn crawl(t: &Theme, r: &AuditResult) -> AnyElement {
    let x = Value::Object(obj(&r.audit, "extras").clone());
    if !is_true(&x, "net") {
        let note = if is_true(&x, "timedOut") { "Network checks timed out after 25 s." } else { "Network checks are only available for http(s) pages." };
        return card(t, "Crawlability").child(empty(t, note)).into_any_element();
    }
    let robots = Value::Object(obj(&x, "robots").clone());
    let sitemap = Value::Object(obj(&x, "sitemap").clone());
    let headers = x.get("headers").cloned().unwrap_or(Value::Null);
    let broken = Value::Object(obj(&x, "broken").clone());

    let state = s(&robots, "state");
    let blocked = s(&robots, "blockedBy");
    let mut rob = card(t, "robots.txt")
        .child(check_row(t, Some(state == "ok"), "robots.txt found", Some(if state.is_empty() { "unknown".into() } else { state.clone() })))
        .child(check_row(t, if state == "ok" { Some(blocked.is_empty()) } else { None }, "Allows this page", (!blocked.is_empty()).then(|| format!("Disallow: {blocked}"))));
    let sitemaps = robots.get("sitemaps").and_then(Value::as_array).cloned().unwrap_or_default();
    rob = rob.child(check_row(t, if state == "ok" { Some(!sitemaps.is_empty()) } else { None }, "Declares a sitemap", sitemaps.first().and_then(|v| v.as_str()).map(String::from)));
    let ai = robots.get("ai").and_then(Value::as_array).cloned().unwrap_or_default();
    for bot in ai {
        rob = rob.child(row(t, if is_true(&bot, "blocked") { t.warn } else { t.good }, format!("AI crawler: {}", s(&bot, "b")), None, Some(if is_true(&bot, "blocked") { "blocked".into() } else { "allowed".into() })));
    }

    let sm = card(t, "Sitemap")
        .child(check_row(t, Some(is_true(&sitemap, "found")), "Sitemap found", is_true(&sitemap, "found").then(|| format!("{} · {} URLs{}", s(&sitemap, "url"), num(i(&sitemap, "count")), if is_true(&sitemap, "index") { " (index)" } else { "" }))))
        .child(check_row(t, b(&sitemap, "includesPage"), "Lists this page", None));

    let hd = if headers.is_null() {
        card(t, "Security headers").child(empty(t, "The headers request failed."))
    } else {
        card(t, "Security headers")
            .child(check_row(t, Some(is_true(&headers, "hsts")), "Strict-Transport-Security", None))
            .child(check_row(t, Some(is_true(&headers, "csp")), "Content-Security-Policy", None))
            .child(check_row(t, Some(is_true(&headers, "nosniff")), "X-Content-Type-Options: nosniff", None))
            .child(check_row(t, Some(is_true(&headers, "frame")), "Clickjacking protection", None))
            .child(check_row(t, Some(is_true(&headers, "referrer")), "Referrer-Policy", None))
            .child(check_row(t, Some(!is_true(&headers, "noindexHeader")), "No noindex in X-Robots-Tag", None))
            .child(row(t, t.accent, "Server", None, Some(nonempty(&s(&headers, "server"), "—"))))
            .child(row(t, t.accent, "Encoding", None, Some(nonempty(&s(&headers, "encoding"), "none"))))
    };

    let mut br = card(t, "Internal links")
        .child(
            div()
                .flex()
                .flex_wrap()
                .gap_3()
                .child(kpi(t, "Checked", format!("{} / {}", i(&broken, "checked"), i(&broken, "total")), None, None))
                .child(kpi(t, "Broken", i(&broken, "brokenCount").to_string(), Some(if i(&broken, "brokenCount") == 0 { t.good } else { t.bad }), None))
                .child(kpi(t, "No response", i(&broken, "unreachableCount").to_string(), Some(if i(&broken, "unreachableCount") == 0 { t.good } else { t.warn }), None))
                .child(kpi(t, "Redirects", i(&broken, "redirectCount").to_string(), Some(if i(&broken, "redirectCount") == 0 { t.good } else { t.warn }), None)),
        );
    for l in broken.get("broken").and_then(Value::as_array).cloned().unwrap_or_default() {
        br = br.child(row(t, t.bad, s(&l, "u"), None, Some(i(&l, "s").to_string())));
    }
    for l in broken.get("unreachable").and_then(Value::as_array).cloned().unwrap_or_default() {
        br = br.child(row(t, t.warn, s(&l, "u"), Some("no response".into()), None));
    }
    for l in broken.get("redirects").and_then(Value::as_array).cloned().unwrap_or_default() {
        br = br.child(row(t, t.warn, s(&l, "u"), Some(format!("→ {}", s(&l, "to"))), None));
    }

    div()
        .flex()
        .flex_col()
        .gap_4()
        .child(grid(2).child(col(rob, 320.)).child(col(div().flex().flex_col().gap_4().child(sm).child(hd), 320.)))
        .child(br)
        .into_any_element()
}

fn content(t: &Theme, r: &AuditResult) -> AnyElement {
    let a = &r.audit;
    let ki = Value::Object(obj(a, "keywordIntel").clone());
    let primary = s(&ki, "primary");
    let place = |label: &str, key: &str| {
        let ok = is_true(&ki, key);
        t.control(div())
            .px_3()
            .py_1()
            .text_sm()
            .when(ok, |el| el.bg(t.good.opacity(0.18)))
            .child(format!("{} {label}", if ok { "✓" } else { "✗" }))
    };
    let keywords = card(t, "Main keyword")
        .child(div().font_family(t.display).text_size(px(22.)).child(nonempty(&primary, "—")))
        .child(
            div()
                .flex()
                .flex_wrap()
                .gap_2()
                .child(place("Title", "inTitle"))
                .child(place("H1", "inH1"))
                .child(place("Description", "inDescription"))
                .child(place("URL", "inUrl"))
                .child(place("First 100 words", "inFirst100")),
        )
        .when(is_true(&ki, "stuffed"), |el| el.child(row(t, t.bad, "Possible keyword stuffing", Some("The main keyword is over 4.5% of the words.".into()), None)));

    let list = |title: &str, key: &str| {
        let mut c = card(t, title);
        let items = ki.get(key).and_then(Value::as_array).cloned().unwrap_or_default();
        let max = items.iter().filter_map(|x| dbl(x, "p")).fold(0.0, f64::max).max(0.1);
        if items.is_empty() {
            c = c.child(empty(t, "—"));
        }
        for x in items {
            c = c.child(
                div()
                    .flex()
                    .items_center()
                    .gap_3()
                    .child(div().w(px(150.)).text_sm().truncate().child(s(&x, "k")))
                    .child(div().flex_1().child(bar(t, (dbl(&x, "p").unwrap_or(0.0) / max) as f32, t.accent)))
                    .child(div().w(px(90.)).text_xs().text_color(t.muted).text_right().child(format!("×{} · {}%", i(&x, "n"), evaluator::fmt_f(dbl(&x, "p").unwrap_or(0.0))))),
            );
        }
        c
    };

    let meta = card(t, "Page basics")
        .child(row(t, if s(a, "title").is_empty() { t.bad } else { t.good }, "Title", Some(nonempty(&s(a, "title"), "missing")), Some(s(a, "title").chars().count().to_string())))
        .child(row(t, if s(a, "description").is_empty() { t.bad } else { t.good }, "Meta description", Some(nonempty(&s(a, "description"), "missing")), Some(s(a, "description").chars().count().to_string())))
        .child(row(t, if s(a, "canonical").is_empty() { t.warn } else { t.good }, "Canonical", Some(nonempty(&s(a, "canonical"), "missing")), None))
        .child(row(t, if s(a, "lang").is_empty() { t.warn } else { t.good }, "Language", Some(nonempty(&s(a, "lang"), "missing")), None))
        .child(row(t, t.accent, "Words", None, Some(num(i(&ki, "totalWords").max(i(a, "wordCount"))))))
        .child(row(t, t.accent, "Structured data (JSON-LD)", None, Some(i(a, "structuredData").to_string())))
        .child(row(t, if s(&ki, "metaKeywords").is_empty() { t.faint } else { t.accent }, "Meta keywords", Some(nonempty(&s(&ki, "metaKeywords"), "none")), None));

    let mut outline = card(t, &format!("Heading outline ({})", i(a, "outlineTotal")));
    let heads = a.get("outline").and_then(Value::as_array).cloned().unwrap_or_default();
    if heads.is_empty() {
        outline = outline.child(empty(t, "No headings."));
    }
    for hd in heads {
        let level = i(&hd, "l").clamp(1, 6);
        outline = outline.child(
            div()
                .pl(px((level - 1) as f32 * 18.))
                .flex()
                .gap_2()
                .text_sm()
                .child(div().flex_none().px(px(6.)).py(px(1.)).rounded(px(6.)).bg(t.accent_light).text_size(px(10.5)).text_color(t.accent).font_weight(FontWeight::BOLD).child(format!("H{level}")))
                .child(div().min_w_0().child(s(&hd, "t"))),
        );
    }

    div()
        .flex()
        .flex_col()
        .gap_4()
        .child(grid(2).child(col(keywords, 320.)).child(col(meta, 320.)))
        .child(grid(2).child(col(list("Top words", "topWords"), 320.)).child(col(list("Top phrases", "topPhrases"), 320.)))
        .child(outline)
        .into_any_element()
}

fn links(t: &Theme, r: &AuditResult) -> AnyElement {
    let li = Value::Object(obj(&r.audit, "linkIntel").clone());
    let regions = Value::Object(obj(&li, "regions").clone());
    let internal = card(t, "Internal linking")
        .child(
            div()
                .flex()
                .flex_wrap()
                .gap_3()
                .child(kpi(t, "Internal", num(i(&li, "internalTotal")), Some(if i(&li, "internalUnique") >= 3 { t.good } else { t.warn }), Some(format!("{} distinct", i(&li, "internalUnique")))))
                .child(kpi(t, "In content", num(i(&regions, "content")), None, None))
                .child(kpi(t, "Nav", num(i(&regions, "nav")), None, None))
                .child(kpi(t, "Footer", num(i(&regions, "footer")), None, None)),
        )
        .child(row(t, if is_true(&li, "breadcrumb") { t.good } else { t.faint }, "Breadcrumb", None, Some(if is_true(&li, "breadcrumb") { "yes".into() } else { "no".into() })))
        .child(row(t, if is_true(&li, "linksHome") { t.good } else { t.warn }, "Links to home", None, Some(if is_true(&li, "linksHome") { "yes".into() } else { "no".into() })))
        .child(row(t, t.accent, "Average path depth", None, Some(evaluator::fmt_f(dbl(&li, "internalAvgDepth").unwrap_or(0.0)))))
        .child(row(t, if i(&li, "internalNofollow") == 0 { t.good } else { t.warn }, "Internal nofollow", None, Some(i(&li, "internalNofollow").to_string())));
    let top = |title: &str, key: &str| {
        let mut c = card(t, title);
        let items = li.get(key).and_then(Value::as_array).cloned().unwrap_or_default();
        if items.is_empty() {
            c = c.child(empty(t, "—"));
        }
        for x in items.iter().take(12) {
            c = c.child(row(t, t.accent, s(x, "k"), None, Some(format!("×{}", i(x, "n")))));
        }
        c
    };
    let outbound = card(t, "Outbound links")
        .child(
            div()
                .flex()
                .flex_wrap()
                .gap_3()
                .child(kpi(t, "Outbound", num(i(&li, "externalTotal")), None, Some(format!("{} domains", i(&li, "externalDomains")))))
                .child(kpi(t, "Followed", num(i(&li, "externalFollowed")), None, None))
                .child(kpi(t, "Nofollow", num(i(&li, "externalNofollow")), None, None))
                .child(kpi(t, "Sponsored / UGC", format!("{} / {}", i(&li, "externalSponsored"), i(&li, "externalUgc")), None, None)),
        );
    div()
        .flex()
        .flex_col()
        .gap_4()
        .child(grid(2).child(col(internal, 340.)).child(col(outbound, 340.)))
        .child(grid(2).child(col(top("Most linked pages", "topTargets"), 320.)).child(col(top("Top outbound domains", "topDomains"), 320.)))
        .into_any_element()
}

fn privacy(t: &Theme, r: &AuditResult) -> AnyElement {
    let a = &r.audit;
    let e = &r.eval;
    let mut names: Vec<String> = e.trackers.iter().map(|t| t.name.clone()).collect();
    names.sort();
    names.dedup();
    let mut trackers = card(t, &format!("Trackers ({})", names.len()));
    if names.is_empty() {
        trackers = trackers.child(empty(t, "No known trackers detected."));
    }
    for name in &names {
        let hits: Vec<_> = e.trackers.iter().filter(|t| &t.name == name).collect();
        let kinds = hits.iter().map(|h| h.kind.clone()).collect::<Vec<_>>().join(", ");
        trackers = trackers.child(row(t, t.bad, name.clone(), hits.first().map(|h| h.purpose.clone()).filter(|p| !p.is_empty()), Some(kinds)));
    }
    let mut hosts = card(t, &format!("Third-party hosts ({})", i(a, "thirdPartyDomains")));
    let list = a.get("thirdPartyHosts").and_then(Value::as_array).cloned().unwrap_or_default();
    if list.is_empty() {
        hosts = hosts.child(empty(t, "None."));
    }
    for hst in list {
        let color = match s(&hst, "t").as_str() {
            "tracker" => t.bad,
            "service" => t.accent,
            "first-party" => t.good,
            _ => t.faint,
        };
        let vendor = s(&hst, "v");
        let purpose = s(&hst, "p");
        let detail = if vendor.is_empty() { "Unrecognised host (purpose unknown)".to_string() } else if purpose.is_empty() { vendor } else { format!("{vendor}: {purpose}") };
        hosts = hosts.child(row(t, color, s(&hst, "h"), Some(detail), Some(format!("×{}", i(&hst, "n")))));
    }
    let storage = div()
        .flex()
        .flex_wrap()
        .gap_3()
        .child(kpi(t, "Cookies", num(i(a, "cookieCount")), None, None))
        .child(kpi(t, "localStorage keys", num(i(a, "localStorageKeys").max(0)), None, None))
        .child(kpi(t, "Tracking requests", num(i(a, "trackingResources")), Some(if i(a, "trackingResources") == 0 { t.good } else { t.bad }), None))
        .child(kpi(t, "Third parties", num(i(a, "thirdPartyDomains")), Some(if i(a, "thirdPartyDomains") <= 12 { t.good } else { t.warn }), None));
    div()
        .flex()
        .flex_col()
        .gap_4()
        .child(card(t, "Storage & requests").child(storage))
        .child(trackers)
        .child(hosts)
        .into_any_element()
}

/// False for fields the engine listed as `unmeasured` (the Windows fetch engine).
fn a11y_items(a: &Value) -> Vec<Value> {
    a.get("a11yIssues").and_then(Value::as_array).cloned().unwrap_or_default()
}

/// Contrast, names and labels fail WCAG outright; a missing alt is a warning.
fn a11y_fails(item: &Value) -> bool {
    matches!(s(item, "kind").as_str(), "contrast" | "name" | "label")
}

fn hex_color(v: &str) -> Option<Hsla> {
    let h = v.trim().strip_prefix('#')?;
    (h.len() == 6).then(|| u32::from_str_radix(h, 16).ok()).flatten().map(|c| gpui::rgb(c).into())
}

const MONO: &str = if cfg!(target_os = "macos") { "Menlo" } else { "Consolas" };

/// `.a11y`: the element's screenshot (outlined in red), then what fails and how to fix it.
fn a11y_row(t: &Theme, item: &Value, shot: Option<std::sync::Arc<gpui::Image>>, first: bool) -> Div {
    const SHOT_W: f32 = 320.;
    let size = item.get("shotSize").and_then(Value::as_array).map(|a| a.iter().filter_map(Value::as_f64).collect::<Vec<_>>());
    let boxed = item.get("shotBox").and_then(Value::as_array).map(|a| a.iter().filter_map(Value::as_f64).collect::<Vec<_>>());
    let picture = match (shot, size.filter(|s| s.len() == 2 && s[0] > 0.0)) {
        (Some(img), Some(size)) => {
            // Actual size (CSS px), shrunk only when wider than the column, never blown up.
            let scale = (SHOT_W / size[0] as f32).min(1.0);
            let shot = div()
                .relative()
                .flex_none()
                .w(px(size[0] as f32 * scale))
                .h(px(size[1] as f32 * scale))
                .child(gpui::img(img).size_full())
                .when_some(boxed.filter(|b| b.len() == 4), |el, b| {
                    let f = |v: f64| px(v as f32 * scale);
                    el.child(
                        div()
                            .absolute()
                            .left(f(b[0]) - px(3.))
                            .top(f(b[1]) - px(3.))
                            .w(f(b[2]) + px(6.))
                            .h(f(b[3]) + px(6.))
                            .rounded(px(4.))
                            .border(px(2.5))
                            .border_color(gpui::rgb(0xDB333D)),
                    )
                });
            div()
                .flex_none()
                .w(px(SHOT_W))
                .rounded(px(12.))
                .border_1()
                .border_color(t.line)
                .bg(t.soft)
                .overflow_hidden()
                .flex()
                .justify_center()
                .child(shot)
        }
        _ => div()
            .flex_none()
            .w(px(SHOT_W))
            .min_h(px(90.))
            .p_4()
            .rounded(px(12.))
            .border_1()
            .border_color(t.line)
            .bg(t.soft)
            .flex()
            .items_center()
            .justify_center()
            .text_xs()
            .text_center()
            .text_color(t.faint)
            .child(if engine::uses_fetch() { "Screenshot needs a rendered page" } else { "Element could not be captured (off-screen, in a frame or hidden)" }),
    };
    let fails = a11y_fails(item);
    let sev = div()
        .flex_none()
        .px_2()
        .py(px(2.))
        .rounded_full()
        .text_size(px(10.5))
        .font_weight(FontWeight::BOLD)
        .bg(gpui::rgb(if fails { 0xF6DEDD } else { 0xF7E9D3 }))
        .text_color(if fails { t.bad } else { gpui::rgb(0xA8701F).into() })
        .child(if fails { "FAILS" } else { "WARNING" });
    let mut text = div()
        .flex_1()
        .min_w_0()
        .flex()
        .flex_col()
        .gap_2()
        .child(div().flex().flex_wrap().items_center().gap_2().child(sev).child(div().text_size(px(15.)).font_weight(FontWeight::BOLD).child(s(item, "label"))))
        .child(div().px(px(6.)).py(px(2.)).rounded(px(6.)).bg(t.soft).font_family(MONO).text_size(px(11.5)).text_color(t.muted).child(s(item, "sel")));
    let quote = s(item, "text");
    if !quote.is_empty() {
        text = text.child(div().italic().child(format!("“{quote}”")));
    }
    if s(item, "kind") == "contrast" {
        let (fg, bg) = (s(item, "fg"), s(item, "bg"));
        let swatch = |c: &str, what: &str| {
            div()
                .flex()
                .items_center()
                .gap(px(6.))
                .font_family(MONO)
                .text_xs()
                .child(div().size(px(18.)).rounded(px(5.)).border_1().border_color(t.ink.opacity(0.13)).bg(hex_color(c).unwrap_or(t.soft)))
                .child(format!("{what} {c}"))
        };
        text = text.child(
            div()
                .flex()
                .flex_wrap()
                .items_center()
                .gap(px(10.))
                .child(
                    div()
                        .px_3()
                        .py(px(6.))
                        .rounded(px(8.))
                        .border_1()
                        .border_color(t.line)
                        .bg(hex_color(&bg).unwrap_or(t.card))
                        .text_color(hex_color(&fg).unwrap_or(t.ink))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_size(px((dbl(item, "size").unwrap_or(14.0) as f32).min(22.)))
                        .child("Sample Aa"),
                )
                .child(swatch(&fg, "text"))
                .child(swatch(&bg, "background"))
                .child(
                    div()
                        .flex()
                        .items_baseline()
                        .gap_1()
                        .child(div().font_family(t.display).text_size(px(20.)).text_color(t.bad).child(format!("{}:1", evaluator::fmt_f(dbl(item, "ratio").unwrap_or(0.0)))))
                        .child(div().text_xs().text_color(t.muted).child(format!("needs {}:1", evaluator::fmt_f(dbl(item, "need").unwrap_or(4.5))))),
                ),
        );
        let more = i(item, "count") - 1;
        if more > 0 {
            text = text.child(div().text_xs().text_color(t.faint).child(format!("Same colours on {more} more element{}.", if more > 1 { "s" } else { "" })));
        }
    }
    text = text.child(div().text_color(t.muted).child(s(item, "detail")));
    div()
        .flex()
        .gap(px(18.))
        .items_start()
        .py_4()
        .when(!first, |el| el.border_t_1().border_color(t.line))
        .child(picture)
        .child(text)
}

fn measured(a: &Value, key: &str) -> bool {
    !a.get("unmeasured").and_then(Value::as_array).is_some_and(|u| u.iter().any(|v| v.as_str() == Some(key)))
}

fn passed(t: &Theme, r: &AuditResult) -> AnyElement {
    let mut c = card(t, &format!("Passed checks ({})", r.eval.passed.len()));
    for p in &r.eval.passed {
        c = c.child(row(t, t.good, p.clone(), None, None));
    }
    let mut col = div().flex().flex_col().gap_4().child(c);
    if !r.eval.unmeasured.is_empty() {
        let mut n = card(t, &format!("Not measured ({})", r.eval.unmeasured.len())).child(
            div().text_sm().text_color(t.muted).child("The quick engine reads the page without rendering it, so these are left out of the score: neither passed nor failed."),
        );
        for u in &r.eval.unmeasured {
            n = n.child(row(t, t.muted, u.clone(), None, None));
        }
        col = col.child(n);
    }
    col.into_any_element()
}

fn guide(t: &Theme) -> Div {
    let mut c = card(t, "How the score works").child(div().text_sm().text_color(t.muted).child(
        "The overall score is the average of five weighted categories. Critical groundwork weighs about 3×, cosmetic polish 1×, and near-misses earn half credit. Anything WebKit can't measure for a page never costs points.",
    ));
    for (name, help) in CATEGORY_ORDER.iter().zip(CATEGORY_HELP) {
        c = c.child(row(t, t.accent, name.to_string(), Some(help.to_string()), None));
    }
    let themes = card(t, "Themes").child(div().text_sm().text_color(t.muted).child(
        "Styles, palettes and appearance live in the Themes menu. Each style suggests a palette; pick any palette to override it, or choose “Style's suggestion” to follow the style again. Theme set by 3CatSpam (© @3CatSpam).",
    ));
    div().flex().flex_col().gap_4().child(c).child(themes)
}

/// Tiny local-time stamp without pulling in a date crate.
pub mod chrono_lite {
    use std::time::{SystemTime, UNIX_EPOCH};

    pub struct Stamp(SystemTime);

    impl Stamp {
        pub fn now() -> Self {
            Stamp(SystemTime::now())
        }

        pub fn from_unix(secs: u64) -> Self {
            Stamp(UNIX_EPOCH + std::time::Duration::from_secs(secs))
        }

        pub fn unix(&self) -> u64 {
            self.0.duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
        }

        /// Relative age: "Audited 5 min ago", "Audited 3 days ago".
        pub fn label(&self) -> String {
            let secs = SystemTime::now().duration_since(self.0).map(|d| d.as_secs()).unwrap_or(0);
            match secs {
                0..=59 => "Audited just now".into(),
                60..=3599 => format!("Audited {} min ago", secs / 60),
                3600..=86_399 => format!("Audited {} h ago", secs / 3600),
                86_400..=172_799 => "Audited yesterday".into(),
                _ => format!("Audited {} days ago", secs / 86_400),
            }
        }
    }
}
