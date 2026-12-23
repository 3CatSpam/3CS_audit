//! The audit window: address bar, sidebar navigation and the dashboard views.

use std::time::{Duration, Instant};

use gpui::{
    AnyElement, App, ClipboardItem, Context, Div, Entity, FocusHandle, Focusable, FontWeight, Hsla, InteractiveElement,
    IntoElement, ParentElement, PathBuilder, Render, SharedString, StatefulInteractiveElement, Styled, Task, Window,
    canvas, div, point, prelude::FluentBuilder, px, relative,
};
use serde_json::Value;

use crate::{
    evaluator::{self, CATEGORY_ORDER, Evaluation, b, dbl, i, int, is_true, obj, s},
    input::{NeedsCompletion, Submitted, TextInput},
    theme::Theme,
    engine::{self, Worker},
    lighthouse::{self, Match, Verdict},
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
    StructuredData,
    Links,
    Privacy,
    Passed,
    Lighthouse,
    Guide,
}

impl View {
    pub const ALL: [View; 12] = [
        View::Overview,
        View::Issues,
        View::Performance,
        View::Crawl,
        View::Accessibility,
        View::Content,
        View::StructuredData,
        View::Links,
        View::Privacy,
        View::Passed,
        View::Lighthouse,
        View::Guide,
    ];

    pub fn title(self) -> &'static str {
        match self {
            View::Overview => t!("Overview", "Vue d'ensemble"),
            View::Issues => t!("Issues & Fixes", "Problèmes et correctifs"),
            View::Performance => "Performance",
            View::Crawl => t!("Crawlability", "Exploration"),
            View::Accessibility => t!("Accessibility", "Accessibilité"),
            View::Content => t!("Content & Keywords", "Contenu et mots-clés"),
            View::StructuredData => t!("Structured Data", "Données structurées"),
            View::Links => t!("Links", "Liens"),
            View::Privacy => t!("Privacy & Trackers", "Confidentialité et traceurs"),
            View::Passed => t!("Passed Checks", "Contrôles réussis"),
            View::Lighthouse => t!("Lighthouse Comparison", "Comparaison Lighthouse"),
            View::Guide => t!("Scoring Guide", "Guide de notation"),
        }
    }
}

pub struct AuditResult {
    pub audit: Value,
    pub eval: Evaluation,
    /// The JSON-LD analysis (Structured Data view).
    pub ld: crate::jsonld::Report,
    pub at: chrono_lite::Stamp,
    /// Set when the audit was opened from a saved file rather than measured just now.
    pub opened_from: Option<std::path::PathBuf>,
    /// Decoded `a11yShots`, by issue `shot` index.
    pub shots: Vec<Option<std::sync::Arc<gpui::Image>>>,
}

impl AuditResult {
    fn key(&self) -> AuditKey {
        (s(&self.audit, "url"), self.at.unix())
    }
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

/// Timings that vary from one load to the next.
#[cfg(target_os = "macos")]
const TIMINGS: [&str; 4] = ["fcp", "ttfb", "lcp", "cls"];

/// Runs the page two more times in fresh private views and writes the median of the load
/// timings and web vitals into `first`'s audit, so one slow or lucky load doesn't set the score.
/// `perfRuns` records how many loads fed the median.
#[cfg(target_os = "macos")]
async fn median_timings(cx: &mut gpui::AsyncWindowContext, url: &str, first: String) -> String {
    let Ok(mut audit) = serde_json::from_str::<Value>(&first) else { return first };
    let mut runs = vec![audit.clone()];
    for _ in 0..2 {
        let Ok(worker) = Worker::load(url) else { break };
        let started = Instant::now();
        while worker.is_loading() && started.elapsed() < Duration::from_secs(45) {
            cx.background_executor().timer(Duration::from_millis(150)).await;
        }
        cx.background_executor().timer(Duration::from_millis(worker.settle_ms())).await;
        if let Some(run) = worker.run_audit().await.ok().and_then(Result::ok).and_then(|j| serde_json::from_str::<Value>(&j).ok()) {
            // A load that failed (no URL back) must not drag the median.
            if run.get("url").and_then(Value::as_str).is_some_and(|u| u.starts_with("http") || u.starts_with("file")) {
                runs.push(run);
            }
        }
    }
    if runs.len() < 2 {
        return first;
    }
    let median = |values: Vec<f64>| -> Option<f64> {
        let mut v = values;
        v.sort_by(|a, b| a.total_cmp(b));
        (!v.is_empty()).then(|| if v.len() % 2 == 1 { v[v.len() / 2] } else { (v[v.len() / 2 - 1] + v[v.len() / 2]) / 2.0 })
    };
    for key in TIMINGS {
        let values: Vec<f64> = runs.iter().filter_map(|r| r.pointer(&format!("/extras/vitals/{key}")).and_then(Value::as_f64)).collect();
        if let (Some(m), Some(slot)) = (median(values), audit.pointer_mut(&format!("/extras/vitals/{key}"))) {
            *slot = if key == "cls" { serde_json::json!((m * 1000.0).round() / 1000.0) } else { serde_json::json!(m.round() as i64) };
        }
    }
    if let Some(m) = median(runs.iter().filter_map(|r| r.get("loadMS").and_then(Value::as_f64)).collect()) {
        audit["loadMS"] = serde_json::json!(m.round() as i64);
    }
    audit["perfRuns"] = serde_json::json!(runs.len());
    audit.to_string()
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
    /// The open right-click menu of a Recent audits row: its index and where it was clicked.
    recent_menu: Option<(usize, gpui::Point<gpui::Pixels>)>,
    /// The start screen lists every saved audit, not just the latest.
    all_recent: bool,
    /// `i18n::epoch()` the results' text was built in.
    lang_epoch: u32,
    /// The pending online site lookup for the address field (replaced on each keystroke).
    suggest_task: Option<Task<()>>,
    /// Online lookups already made this session, by what was typed (lowercase).
    suggest_cache: std::collections::HashMap<String, Vec<String>>,
    lighthouse: Option<LighthouseRun>,
    /// Why the last Lighthouse run failed, and for which audit.
    lighthouse_error: Option<(AuditKey, String)>,
    /// How Lighthouse can run here (looked up when its view opens).
    lighthouse_tool: lighthouse::Tool,
}

/// Which audit a Lighthouse run belongs to: its address and time.
type AuditKey = (String, u64);

struct LighthouseRun {
    key: AuditKey,
    /// Stops Lighthouse when dropped.
    _run: lighthouse::Run,
    _task: Task<()>,
}

/// What the address field completes to: Recent audits, then well-known sites.
fn completions(prefs: &Prefs) -> Vec<SharedString> {
    prefs
        .recent
        .iter()
        .map(|r| SharedString::from(r.url.clone()))
        .chain(crate::sites::POPULAR.iter().map(|s| SharedString::new_static(s)))
        .collect()
}

/// The window's look: the browser audit dashboard's, light or dark as chosen in
/// View ▸ Appearance (or as the system is).
pub fn theme_for(window: &Window, cx: &App) -> Theme {
    use gpui::WindowAppearance::{Dark, VibrantDark};
    let dark = match cx.try_global::<crate::Prefs>().and_then(|p| p.appearance) {
        Some(a) => a == crate::theme::Appearance::Dark,
        None => matches!(window.appearance(), Dark | VibrantDark),
    };
    crate::theme::set_dark(dark);
    if dark { Theme::dark() } else { Theme::light() }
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
    if v >= 90 { t!("Good", "Bon") } else if v >= 60 { t!("Needs work", "À améliorer") } else { t!("Poor", "Faible") }
}

impl AuditApp {
    pub fn new(initial: Option<String>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let accent = Theme::get().accent;
        let list = completions(cx.global::<Prefs>());
        let input = cx.new(|cx| {
            let mut input = TextInput::new(placeholder(), accent, cx);
            input.completions = list;
            input
        });
        cx.subscribe_in(&input, window, |this, _, _: &Submitted, window, cx| this.start(window, cx)).detach();
        cx.subscribe(&input, |this, _, e: &NeedsCompletion, cx| this.suggest_online(e.0.clone(), cx)).detach();
        window.focus(&input.focus_handle(cx), cx);
        // Redraw in the other palette when the system switches between light and dark.
        cx.observe_window_appearance(window, |_, _, cx| cx.notify()).detach();
        // Redraw when the settings change elsewhere (Recent audits removed or cleared, language...).
        cx.observe_global::<Prefs>(|this, cx| {
            let list = completions(cx.global::<Prefs>());
            this.input.update(cx, |i, _| i.completions = list);
            cx.notify()
        })
        .detach();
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
            lang_epoch: crate::i18n::epoch(),
            update_task: None,
            recent_menu: None,
            all_recent: false,
            suggest_task: None,
            suggest_cache: Default::default(),
            lighthouse: None,
            lighthouse_error: None,
            lighthouse_tool: lighthouse::tool(),
        };
        // Quitting mid-run must not leave Lighthouse and its Chrome behind.
        cx.on_app_quit(|this, _| {
            this.lighthouse = None;
            async {}
        })
        .detach();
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
        if view == View::Lighthouse {
            self.lighthouse_tool = lighthouse::tool();
        }
        set_menus(cx);
        cx.notify();
    }

    // ---- Lighthouse ----

    /// Runs Lighthouse on the current audit's page and shows the comparison.
    fn run_lighthouse(&mut self, cx: &mut Context<Self>) {
        self.set_view(View::Lighthouse, cx);
        let Some(r) = self.current() else { return };
        // Two loads at once would slow each other down and skew both.
        if self.is_busy() || self.lighthouse.is_some() {
            return;
        }
        let key = r.key();
        let url = lighthouse::target(&r.audit);
        if !url.starts_with("http") {
            return;
        }
        self.lighthouse_error = None;
        let (run, outcome) = lighthouse::Run::start(url);
        let for_audit = key.clone();
        let task = cx.spawn(async move |this, cx| {
            let outcome = outcome.await.unwrap_or_else(|_| Err(t!("Lighthouse was interrupted.", "Lighthouse a été interrompu.").into()));
            let _ = this.update(cx, |this, cx| this.finish_lighthouse(for_audit, outcome, cx));
        });
        self.lighthouse = Some(LighthouseRun { key, _run: run, _task: task });
        cx.notify();
    }

    fn stop_lighthouse(&mut self, cx: &mut Context<Self>) {
        if self.lighthouse.take().is_some() {
            self.show_toast(t!("Lighthouse stopped", "Lighthouse arrêté"), cx);
        }
    }

    fn finish_lighthouse(&mut self, key: AuditKey, outcome: Result<Value, String>, cx: &mut Context<Self>) {
        self.lighthouse = None;
        match outcome {
            Ok(results) => {
                for r in self.history.iter_mut().filter(|r| r.key() == key) {
                    r.audit["lighthouse"] = results.clone();
                    // Keep the comparison in the app's own copy, unless a newer audit replaced it.
                    let Some(copy) = cx.global::<Prefs>().recent.iter().find(|p| p.url == key.0).and_then(|p| p.file.clone()) else { continue };
                    let saved = std::fs::read_to_string(&copy).ok().and_then(|t| serde_json::from_str::<Value>(&t).ok());
                    if saved.is_some_and(|d| d.get("savedAt").and_then(Value::as_u64) == Some(key.1) && d.pointer("/audit/url").and_then(Value::as_str) == Some(&key.0)) {
                        let _ = history::write_atomic(&copy, audit_file_json(&r.audit, &r.at).as_bytes());
                        let now = history::Recent::new(&key.0, Some(copy.clone()), &r.audit, &r.eval, key.1);
                        cx.global_mut::<Prefs>().refresh(&copy, now);
                    }
                }
                if self.current().is_none_or(|r| r.key() != key) {
                    self.show_toast(tf!("Lighthouse finished for {}", "Lighthouse a terminé pour {}", short_url(&key.0)), cx);
                }
            }
            Err(e) => self.lighthouse_error = Some((key, e)),
        }
        cx.notify();
    }

    fn lighthouse_button(&self, t: &Theme, r: &AuditResult, cx: &mut Context<Self>) -> gpui::Stateful<Div> {
        if self.lighthouse.is_some() {
            return self.button(t, "lighthouse-stop", t!("Stop Lighthouse", "Arrêter Lighthouse"), false).on_click(cx.listener(|this, _, _, cx| this.stop_lighthouse(cx)));
        }
        let again = r.audit.get("lighthouse").is_some();
        let label = if again { t!("Run Lighthouse again", "Relancer Lighthouse") } else { t!("Run Lighthouse", "Lancer Lighthouse") };
        let off = self.is_busy() || !lighthouse::target(&r.audit).starts_with("http");
        self.button(t, "lighthouse-run", label, !again)
            .when(off, |el| el.opacity(0.45))
            .on_click(cx.listener(|this, _, _, cx| this.run_lighthouse(cx)))
    }

    /// What the button will do, what is going on, or what went wrong.
    fn lighthouse_note(&self, r: &AuditResult) -> (String, bool) {
        let key = r.key();
        if let Some(run) = &self.lighthouse {
            return (
                if run.key == key {
                    t!("Lighthouse is loading the page in a hidden Chrome. This usually takes 20 to 60 seconds, longer the first time.", "Lighthouse charge la page dans un Chrome invisible. Cela prend en général 20 à 60 secondes, plus la première fois.").into()
                } else {
                    tf!("Lighthouse is still running for {}.", "Lighthouse tourne encore pour {}.", short_url(&run.key.0))
                },
                false,
            );
        }
        if let Some((_, e)) = self.lighthouse_error.as_ref().filter(|(k, _)| *k == key) {
            return (e.clone(), true);
        }
        let target = lighthouse::target(&r.audit);
        if !target.starts_with("http") {
            return (t!("Lighthouse only works on http(s) pages.", "Lighthouse ne fonctionne que sur les pages http(s).").into(), false);
        }
        let how = match self.lighthouse_tool {
            lighthouse::Tool::Installed => t!("Runs Google's Lighthouse on this computer, in Chrome.", "Lance Lighthouse de Google sur cet ordinateur, dans Chrome."),
            lighthouse::Tool::Npx => t!("Runs Google's Lighthouse on this computer, in Chrome. It isn't installed, so the first run downloads it from npm.", "Lance Lighthouse de Google sur cet ordinateur, dans Chrome. Il n'est pas installé : le premier lancement le télécharge depuis npm."),
            lighthouse::Tool::Missing => t!("Lighthouse needs Node.js (nodejs.org) and Google Chrome on this computer. Node.js wasn't found.", "Lighthouse nécessite Node.js (nodejs.org) et Google Chrome sur cet ordinateur. Node.js est introuvable."),
        };
        let frame = if target == s(&r.audit, "url") { String::new() } else { tf!(" Lighthouse can't measure pages made of frames, so it runs on the main frame: {}", " Lighthouse ne sait pas mesurer les pages à cadres : il analyse le cadre principal, {}", short_url(&target)) };
        (format!("{how}{frame}"), self.lighthouse_tool == lighthouse::Tool::Missing)
    }

    /// The Overview's way in: what Lighthouse does here, and its button.
    fn lighthouse_card(&self, t: &Theme, r: &AuditResult, cx: &mut Context<Self>) -> Div {
        let (note, bad) = self.lighthouse_note(r);
        let show = r.audit.get("lighthouse").is_some();
        t.surface(div())
            .px_5()
            .py(px(14.))
            .flex()
            .items_center()
            .gap_4()
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(div().font_family(t.display).text_size(px(19.)).child(t!("Compare with Lighthouse", "Comparer avec Lighthouse")))
                    .child(div().text_size(px(12.5)).text_color(if bad { t.bad } else { t.muted }).child(note)),
            )
            .child(div().flex_none().child(if show && self.lighthouse.is_none() {
                self.button(t, "lighthouse-show", t!("See the comparison", "Voir la comparaison"), true).on_click(cx.listener(|this, _, _, cx| this.set_view(View::Lighthouse, cx)))
            } else {
                self.lighthouse_button(t, r, cx)
            }))
    }

    fn lighthouse_view(&self, t: &Theme, r: &AuditResult, cx: &mut Context<Self>) -> AnyElement {
        let (note, bad) = self.lighthouse_note(r);
        let results = r.audit.get("lighthouse");
        // Once there are results, only progress and errors are worth saying.
        let say = results.is_none() || bad || self.lighthouse.is_some();
        let mut head = card(t, t!("3CS and Lighthouse side by side", "3CS et Lighthouse côte à côte"))
            .when(say, |el| el.child(div().text_color(if bad { t.bad } else { t.muted }).child(note)))
            .child(div().flex().child(self.lighthouse_button(t, r, cx)));
        let Some(results) = results else { return head.into_any_element() };
        let at = chrono_lite::Stamp::from_unix(results.get("at").and_then(Value::as_u64).unwrap_or(0));
        let mut facts = tf!("Lighthouse {} · desktop · {}", "Lighthouse {} · ordinateur · {}", s(results, "version"), at.label());
        if s(results, "url") != s(&r.audit, "url") {
            facts += &tf!(" · main frame only: {}", " · cadre principal seulement : {}", short_url(&s(results, "url")));
        }
        head = head.child(div().text_xs().text_color(t.faint).child(facts));

        let mut cats = grid(5);
        for (name, ours) in &r.eval.category_scores {
            let theirs = lighthouse::category_score(results, name);
            let side = |who: &str, score: Option<i64>, color: Hsla| {
                div()
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap_1()
                    .child(match score {
                        Some(v) => ring_in(t, v, color, 58., 6., 18.),
                        None => div().size(px(58.)).flex().items_center().justify_center().text_color(t.faint).child(t!("n/a", "n/d")),
                    })
                    .child(div().text_xs().text_color(t.muted).child(who.to_string()))
            };
            // Lighthouse's own bands: orange from 50.
            let their_color = theirs.map_or(t.faint, |v| if v >= 90 { t.good } else if v >= 50 { t.warn } else { t.bad });
            let gap = theirs.map(|v| ours - v);
            cats = cats.child(
                col(t.surface(div()), 160.)
                    .px_2()
                    .py(px(14.))
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap_2()
                    .child(div().font_weight(FontWeight::BOLD).text_center().child(evaluator::category_name(name)))
                    .child(div().flex().gap_3().child(side("3CS", Some(*ours), t.tone(*ours))).child(side("Lighthouse", theirs, their_color)))
                    .child(div().text_xs().text_color(t.muted).child(match gap {
                        None => String::new(),
                        Some(0) => t!("Same score", "Même score").into(),
                        Some(g) if g > 0 => tf!("3CS is {g} higher", "3CS : {g} de plus"),
                        Some(g) => tf!("3CS is {} lower", "3CS : {} de moins", -g),
                    })),
            );
        }

        let pairs = lighthouse::pairs();
        let (mut agree, mut differ) = (0, 0);
        let mut tables = Vec::new();
        for name in CATEGORY_ORDER {
            let mut c = card(t, evaluator::category_name(name)).gap_0().child(table_row(t, true).child(cell(t!("Check", "Contrôle").into(), 2.2)).child(cell("3CS".into(), 1.)).child(cell("Lighthouse".into(), 1.)).child(cell(t!("Result", "Résultat").into(), 1.)));
            for p in pairs.iter().filter(|p| p.category == name && p.kind != Match::OursOnly && !p.ids.is_empty()) {
                let (a, b) = (p.our_side(&r.audit), p.their_side(results));
                let only_theirs = p.kind == Match::TheirsOnly;
                if a.verdict == Verdict::None && b.verdict == Verdict::None {
                    continue;
                }
                let (word, color) = match lighthouse::agreement(&a, &b) {
                    Some(true) => { agree += 1; (t!("Agree", "D'accord"), t.good) }
                    Some(false) => { differ += 1; (t!("Differ", "Différent"), t.warn_text) }
                    None if only_theirs => (t!("Lighthouse only", "Lighthouse seulement"), t.faint),
                    None => (t!("Can't compare", "Non comparable"), t.faint),
                };
                let title = if only_theirs { p.theirs } else { p.ours };
                c = c.child(
                    table_row(t, false)
                        .child(cell_el(2.2).flex().flex_col().child(div().font_weight(FontWeight::SEMIBOLD).child(title)).when(!p.note.is_empty(), |el| el.child(div().text_xs().text_color(t.muted).child(p.note))))
                        .child(cell_el(1.).child(verdict(t, &a)))
                        .child(cell_el(1.).child(verdict(t, &b)))
                        .child(cell_el(1.).text_color(color).font_weight(FontWeight::SEMIBOLD).child(word)),
                );
            }
            tables.push(c);
        }
        head = head.child(
            div()
                .flex()
                .flex_wrap()
                .gap_3()
                .child(kpi(t, t!("Agree", "D'accord"), num(agree), Some(t.good), Some(t!("checks with the same outcome", "contrôles au même résultat").into())))
                .child(kpi(t, t!("Differ", "Différents"), num(differ), Some(if differ == 0 { t.good } else { t.warn }), Some(t!("one passes, the other fails", "l'un réussit, l'autre échoue").into()))),
        );
        div()
            .flex()
            .flex_col()
            .gap_4()
            .child(head)
            .child(cats)
            .children(tables)
            .child(div().text_sm().text_color(t.muted).child(t!("Scores with the same name don't use the same checks or weights: compare the lines, not just the totals. The Scoring Guide lists what matches what.", "Les scores de même nom n'utilisent ni les mêmes contrôles ni les mêmes poids : comparez les lignes, pas seulement les totaux. Le guide de notation indique les équivalences.")))
            .into_any_element()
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
        // Both would load the page at once and skew each other's timings.
        self.stop_lighthouse(cx);
        self.worker = Some(worker);
        self.status = Status::Loading { url: url.clone(), progress: 0.0, started: Instant::now() };
        window.set_window_title(&tf!("Auditing {}…", "Audit de {}…", short_url(&url)));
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
            let outcome = rx.await.unwrap_or_else(|_| Err(t!("The audit was interrupted.", "L'audit a été interrompu.").into()));
            #[cfg(target_os = "macos")]
            let outcome = match outcome {
                Ok(json) => Ok(capture_shots(&this, cx, json).await),
                failed => failed,
            };
            // One cold load is noisy: load twice more and keep the median of each timing.
            #[cfg(target_os = "macos")]
            let outcome = match outcome {
                Ok(json) if this.update(cx, |this, _| this.worker.as_ref().and_then(Worker::web).is_some()).unwrap_or(false) => {
                    Ok(median_timings(cx, &url, json).await)
                }
                other => other,
            };
            let _ = this.update_in(cx, |this, window, cx| this.finish(outcome, window, cx));
        }));
    }

    /// Puts the clipboard's address in the field and audits it straight away.
    fn paste_and_run(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let text = cx.read_from_clipboard().and_then(|c| c.text()).unwrap_or_default();
        // The first word: copied addresses often come with a trailing newline or text.
        let Some(target) = text.split_whitespace().next().map(str::to_string) else {
            self.show_toast(t!("The clipboard has no address to audit", "Le presse-papiers ne contient aucune adresse à auditer"), cx);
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
        } else {
            self.stop_lighthouse(cx);
        }
    }

    fn finish(&mut self, outcome: Result<String, String>, window: &mut Window, cx: &mut Context<Self>) {
        self.worker = None;
        self.task = None;
        let parsed = outcome.and_then(|json| serde_json::from_str::<Value>(&json).map_err(|e| tf!("Unreadable audit results: {e}", "Résultats d'audit illisibles : {e}")));
        let audit = match parsed {
            Ok(a) if s(&a, "url").starts_with("http") || s(&a, "url").starts_with("file") => a,
            Ok(_) => {
                self.status = Status::Failed(t!("The page didn't load. Check the address and your connection, then try again.", "La page ne s'est pas chargée. Vérifiez l'adresse et votre connexion, puis réessayez.").into());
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
        let copy = dir.join(history::copy_name(&file_stem_for(&url), &url));
        let saved = std::fs::create_dir_all(&dir).and_then(|_| history::write_atomic(&copy, audit_file_json(&audit, &at).as_bytes())).is_ok();
        let eval = evaluator::evaluate(&audit);
        cx.global_mut::<Prefs>().remember(history::Recent::new(&url, saved.then_some(copy), &audit, &eval, at.unix()));
        let shots = decode_shots(&audit);
        let ld = crate::jsonld::analyze(&audit);
        self.show(AuditResult { audit, eval, ld, at, opened_from: None, shots }, window, cx);
    }

    /// Makes `result` the current audit (dropping forward history, like a browser).
    fn show(&mut self, result: AuditResult, window: &mut Window, cx: &mut Context<Self>) {
        let url = s(&result.audit, "url");
        window.set_window_title(&format!("{} · {} · 3CS Audit", short_url(&url), result.eval.score));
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
            .map_err(|e| tf!("Couldn't read {}: {e}", "Impossible de lire {} : {e}", path.display()))
            .and_then(|text| serde_json::from_str::<Value>(&text).map_err(|_| tf!("{} isn't a 3CS audit file.", "{} n'est pas un fichier d'audit 3CS.", path.display())))
            .and_then(|doc| {
                let (audit, saved_at) = if doc.get("format").and_then(Value::as_str) == Some(AUDIT_FORMAT) {
                    (doc.get("audit").cloned().unwrap_or(Value::Null), doc.get("savedAt").and_then(Value::as_u64))
                } else {
                    (doc, None)
                };
                if s(&audit, "url").is_empty() {
                    Err(tf!("{} isn't a 3CS audit file.", "{} n'est pas un fichier d'audit 3CS.", path.display()))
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
                let now = history::Recent::new(&s(&audit, "url"), Some(path.to_path_buf()), &audit, &eval, at.unix());
                cx.global_mut::<Prefs>().refresh(path, now);
                let shots = decode_shots(&audit);
                let ld = crate::jsonld::analyze(&audit);
                self.show(AuditResult { audit, eval, ld, at, opened_from: Some(path.to_path_buf()), shots }, window, cx);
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
            prompt: Some(t!("Open Audit", "Ouvrir un audit").into()),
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
                    Ok(()) => tf!("Saved {}", "{} enregistré", path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default()),
                    Err(e) => tf!("Couldn't save: {e}", "Échec de l'enregistrement : {e}"),
                };
                let _ = this.update(cx, |this, cx| this.show_toast(message, cx));
            }
        })
        .detach();
    }

    /// Back to the start screen. The audits stay in history, so Back returns to the last one.
    fn go_home(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.is_busy() {
            return;
        }
        self.position = self.history.len();
        self.status = Status::Idle;
        self.input.update(cx, |i, cx| i.set_text("", cx));
        window.set_window_title("3CS Audit");
        cx.global_mut::<Prefs>().view = View::Overview;
        set_menus(cx);
        cx.notify();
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
        window.set_window_title(&format!("{} · {score} · 3CS Audit", short_url(&url)));
        cx.notify();
    }

    fn copy(&mut self, tips: bool, cx: &mut Context<Self>) {
        let Some(r) = self.current() else { return };
        let text = if tips { evaluator::tips_markdown(&r.audit, &r.eval) } else { r.eval.report.clone() };
        cx.write_to_clipboard(ClipboardItem::new_string(text));
        self.show_toast(if tips { t!("Upgrade tips copied", "Conseils copiés") } else { t!("Report copied", "Rapport copié") }, cx);
    }

    fn export_report(&mut self, cx: &mut Context<Self>) {
        let Some(r) = self.current() else { return };
        let report = r.eval.report.clone();
        let name = format!("3cs-audit-{}.txt", file_stem_for(&s(&r.audit, "url")));
        self.write_with_prompt(name, report, cx);
    }

    /// Changes when saved audits are cleared; asks first if that deletes some right away.
    fn set_limits(&mut self, limits: Limits, window: &mut Window, cx: &mut Context<Self>) {
        let mut rows = cx.global::<Prefs>().recent.clone();
        let gone = limits.expire(&mut rows, now_secs());
        let apply = move |cx: &mut App| {
            let prefs = cx.global_mut::<Prefs>();
            prefs.limits = limits;
            prefs.clear_expired();
            prefs.save();
            set_menus(cx);
            cx.refresh_windows();
        };
        if gone.is_empty() {
            return apply(cx);
        }
        let answer = window.prompt(
            gpui::PromptLevel::Warning,
            &if gone.len() == 1 { t!("Delete 1 older audit now?", "Supprimer 1 ancien audit maintenant ?").to_string() } else { tf!("Delete {} older audits now?", "Supprimer {} anciens audits maintenant ?", gone.len()) },
            Some(&tf!("This limit frees {} right away. Deleted audits can't be recovered.", "Cette limite libère {} tout de suite. Les audits supprimés ne peuvent pas être récupérés.", history::size_label(history::total_bytes(&gone)))),
            &[t!("Delete", "Supprimer"), t!("Cancel", "Annuler")],
            cx,
        );
        cx.spawn(async move |_, cx| {
            if answer.await == Ok(0) {
                let _ = cx.update(apply);
            }
        })
        .detach();
    }

    // ---- rendering ----

    fn theme(&self, window: &Window, cx: &App) -> Theme {
        theme_for(window, cx)
    }

    // ---- updates ----

    /// Asks GitHub for a newer release. `manual`: say so when already up to date or offline.
    /// Looks up sites starting with `typed` online (unless turned off), after a short pause
    /// in typing, and offers them to the address field.
    fn suggest_online(&mut self, typed: String, cx: &mut Context<Self>) {
        self.suggest_task = None;
        if !cx.global::<Prefs>().online_suggestions || !crate::sites::should_look_up(&typed) {
            return;
        }
        let key = typed.to_lowercase();
        if let Some(found) = self.suggest_cache.get(&key).cloned() {
            self.input.update(cx, |i, cx| i.offer_completions(&typed, found, cx));
            return;
        }
        self.suggest_task = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(Duration::from_millis(150)).await;
            let query = key.clone();
            let found = cx.background_executor().spawn(async move { crate::sites::look_up(&query) }).await;
            let _ = this.update(cx, |this, cx| {
                this.suggest_task = None;
                this.suggest_cache.insert(key, found.clone());
                this.input.update(cx, |i, cx| i.offer_completions(&typed, found, cx));
            });
        }));
    }

    pub fn check_for_updates(&mut self, manual: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.update_task.is_some() {
            return;
        }
        if manual {
            self.show_toast(t!("Checking for updates…", "Recherche de mises à jour…").to_string(), cx);
        }
        let check = cx.background_executor().spawn(async { updater::check() });
        self.update_task = Some(cx.spawn_in(window, async move |this, cx| {
            let outcome = check.await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.update_task = None;
                gpui::BorrowAppContext::update_global::<Prefs, _>(cx, |p, _| p.mark_update_check());
                match outcome {
                    Ok(Some(rel)) => this.offer_update(rel, window, cx),
                    Ok(None) if manual => this.show_toast(tf!("3CS Audit {} is the latest version.", "3CS Audit {} est la dernière version.", crate::net::VERSION), cx),
                    Err(e) if manual => this.show_toast(e, cx),
                    _ => {}
                }
            });
        }));
    }

    fn offer_update(&mut self, rel: updater::Release, window: &mut Window, cx: &mut Context<Self>) {
        let mut detail = tf!("You have {}. ", "Vous avez la version {}. ", crate::net::VERSION);
        detail.push_str(if rel.notes.is_empty() { t!("No release notes.", "Aucune note de version.") } else { &rel.notes });
        if detail.chars().count() > 600 {
            detail = detail.chars().take(600).collect::<String>() + "…";
        }
        let can_install = updater::install_target().is_ok();
        let buttons: &[&str] = if can_install { &[t!("Install and Restart", "Installer et redémarrer"), t!("Release Page", "Page de la version"), t!("Later", "Plus tard")] } else { &[t!("Release Page", "Page de la version"), t!("Later", "Plus tard")] };
        let answer = window.prompt(gpui::PromptLevel::Info, &tf!("3CS Audit {} is available", "3CS Audit {} est disponible", rel.version), Some(&detail), buttons, cx);
        self.update_task = Some(cx.spawn_in(window, async move |this, cx| {
            let Ok(choice) = answer.await else { return };
            let choice = if can_install { choice } else { choice + 1 };
            match choice {
                0 => {
                    let _ = this.update(cx, |this, cx| this.show_toast(tf!("Downloading 3CS Audit {}…", "Téléchargement de 3CS Audit {}…", rel.version), cx));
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
                .id("home")
                .flex()
                .items_center()
                .gap_2()
                .cursor_pointer()
                .active(|s| s.opacity(0.7))
                .tooltip(|_, cx| cx.new(|_| Tip(t!("Back to the start screen", "Retour à l'écran d'accueil"))).into())
                .on_click(cx.listener(|this, _, window, cx| this.go_home(window, cx)))
                // The mark is a light sketch, so it sits on a dark tile to show on the paper background.
                .when_some(logo(), |row, logo| {
                    row.child(div().flex_none().size(px(24.)).rounded(px(6.)).bg(t.ink).p(px(2.)).child(gpui::img(logo).size_full()))
                })
                .child(eyebrow(t, t!("3CS SITE AUDIT", "AUDIT DE SITE 3CS"))),
        );
        if let Some(r) = self.current() {
            let score = r.eval.score;
            side = side.child(
                div()
                    .flex_none()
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
                            .child(label(t, t!("OVERALL", "GLOBAL")))
                            .child(div().font_family(t.display).text_size(px(18.)).child(grade(score)))
                            .child(div().text_xs().text_color(t.muted).truncate().child(short_url(&s(&r.audit, "url"))))
                            .child(div().text_xs().text_color(t.muted).child(if r.opened_from.is_some() {
                                tf!("Saved copy · {}", "Copie enregistrée · {}", r.at.label())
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
                View::StructuredData => r.ld.errors() + r.ld.warnings(),
                _ => 0,
            });
            let critical = self.current().is_some_and(|r| match v {
                View::Issues => !r.eval.critical.is_empty(),
                View::Accessibility => a11y_items(&r.audit).iter().any(|i| a11y_fails(i)),
                View::StructuredData => r.ld.errors() > 0,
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
                            .bg(if critical { t.bad_soft } else { t.soft })
                            .text_color(if critical { t.bad } else { t.muted })
                            .child(c.to_string()),
                    )
                })
                .on_click(cx.listener(move |this, _, _, cx| this.set_view(v, cx)));
            nav = nav.child(item);
        }
        // The list takes the room left and scrolls in short windows, so the buttons below
        // always stay in view.
        side = side.child(div().id("nav-scroll").flex_1().min_h_0().overflow_y_scroll().child(nav));
        if self.current().is_some() {
            side = side.child(
                // Stacked full-width, as in the browser dashboard's narrow layout.
                div()
                    .flex_none()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .child(self.button(t, "copy-report", t!("Copy report", "Copier le rapport"), true).w_full().flex().justify_center().on_click(cx.listener(|this, _, _, cx| this.copy(false, cx))))
                    .child(self.button(t, "copy-tips", t!("Copy tips", "Copier les conseils"), false).w_full().flex().justify_center().on_click(cx.listener(|this, _, _, cx| this.copy(true, cx)))),
            );
        }
        side
    }

    fn address_bar(&self, t: &Theme, window: &Window, cx: &mut Context<Self>) -> Div {
        let busy = self.is_busy();
        let mut field = t.control(div()).relative().flex_1().min_w_0().px(px(15.)).py(px(9.)).child(self.input.clone());
        if let Some(menu) = self.suggestion_menu(t, window, cx) {
            field = field.child(div().absolute().top(relative(1.)).left_0().child(menu));
        }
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
            .tooltip(|_, cx| cx.new(|_| Tip(t!("Paste the copied address and run the audit", "Coller l'adresse copiée et lancer l'audit"))).into())
            .child(clipboard_icon(t))
            .on_click(cx.listener(|this, _, window, cx| this.paste_and_run(window, cx)));
        let action = if busy {
            self.button(t, "stop", t!("Stop", "Arrêter"), false).on_click(cx.listener(|this, _, window, cx| this.stop(window, cx)))
        } else {
            self.button(t, "run", t!("Run audit", "Lancer l'audit"), true).on_click(cx.listener(|this, _, window, cx| this.start(window, cx)))
        };
        let mut bar = div().flex().items_center().gap_3().child(field).child(paste).child(action);
        if self.current().is_some() && !busy {
            bar = bar.child(self.button(t, "rerun", t!("Re-run", "Relancer"), false).on_click(cx.listener(|this, _, window, cx| {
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
                kpi(t, t!("Text checked", "Textes vérifiés"), num(i(a, "contrastChecked")), None, Some(t!("Visible text elements, up to 400", "Éléments de texte visibles, jusqu'à 400").into()))
            } else {
                kpi(t, t!("Text checked", "Textes vérifiés"), t!("n/a", "n/d").into(), None, Some(t!("needs a rendered page", "nécessite une page rendue").into()))
            })
            .child(if contrast_measured {
                kpi(t, t!("Low contrast", "Contraste faible"), num(low), Some(if low > 0 { t.bad } else { t.good }), Some(if pairs > 0 { tf!("{pairs} colour pair{}", "{pairs} paire{} de couleurs", if pairs > 1 { "s" } else { "" }) } else { "WCAG AA".into() }))
            } else {
                kpi(t, t!("Low contrast", "Contraste faible"), t!("n/a", "n/d").into(), None, Some(t!("needs a rendered page", "nécessite une page rendue").into()))
            })
            .child(kpi(t, t!("Missing names / labels", "Noms / libellés manquants"), num(names as i64), Some(if names > 0 { t.warn } else { t.good }), Some(t!("Buttons, links, fields", "Boutons, liens, champs").into())))
            .child(kpi(t, t!("Images without alt", "Images sans alt"), num(missing_alt), Some(if missing_alt > 0 { t.warn } else { t.good }), None));

        let mut body = card(t, t!("Accessibility", "Accessibilité")).child(kpis);
        if !items.is_empty() {
            let kinds: [(&str, &str); 5] = [("all", t!("All", "Tout")), ("contrast", t!("Contrast", "Contraste")), ("name", t!("Names", "Noms")), ("label", t!("Labels", "Libellés")), ("alt", "Images")];
            let mut seg = div().flex().p(px(3.)).rounded_full().bg(t.soft).border_1().border_color(t.line);
            for (k, title) in kinds.into_iter().filter(|(k, _)| *k == "all" || count(k) > 0) {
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
                t!("Highlighted in red on each screenshot", "Encadré en rouge sur chaque capture")
            } else if engine::uses_fetch() {
                t!("Screenshots need a rendered page (macOS app)", "Les captures nécessitent une page rendue (app macOS)")
            } else {
                ""
            };
            body = body.child(div().flex().flex_wrap().items_center().gap(px(10.)).child(seg).child(div().text_xs().text_color(t.faint).child(note)));
        }
        let shown: Vec<&Value> = items.iter().filter(|i| self.a11y_filter == "all" || s(i, "kind") == self.a11y_filter).collect();
        if shown.is_empty() {
            let checked = if contrast_measured { tf!(" Contrast was checked on {} text elements.", " Le contraste a été vérifié sur {} éléments de texte.", num(i(a, "contrastChecked"))) } else { String::new() };
            body = body.child(empty(t, &tf!("No element-level accessibility problems found.{checked}", "Aucun problème d'accessibilité trouvé sur les éléments.{checked}")));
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
            Status::Loading { url, progress, .. } => Some(progress_card(t, &tf!("Loading {}…", "Chargement de {}…", short_url(url)), "", *progress)),
            Status::Measuring { url } => Some(progress_card(t, &tf!("Measuring {}…", "Mesure de {}…", short_url(url)), t!("Running the 3CS audit: vitals, accessibility, robots.txt, sitemap, headers and internal links.", "Audit 3CS en cours : signaux web, accessibilité, robots.txt, sitemap, en-têtes et liens internes."), 1.0)),
            Status::Failed(e) => Some(
                t.surface(div())
                    .p_4()
                    .flex()
                    .gap_3()
                    .items_center()
                    .child(dot(t.bad))
                    .child(div().flex().flex_col().child(div().font_family(t.display).text_size(px(17.)).child(t!("Audit unavailable", "Audit indisponible"))).child(div().text_sm().text_color(t.muted).child(e.clone()))),
            ),
        }
    }
}

impl Focusable for AuditApp {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl AuditApp {
    /// The address field's suggestions, under it while it has focus: recent audits
    /// marked as such. A click runs the audit.
    fn suggestion_menu(&self, t: &Theme, window: &Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let input = self.input.read(cx);
        if !input.focus_handle(cx).is_focused(window) {
            return None;
        }
        let items = input.suggestions();
        if items.is_empty() {
            return None;
        }
        let highlighted = input.menu_index();
        // As wide as the field (its text area plus the padding on both sides).
        let width = input.bounds().map_or(px(420.), |b| b.size.width + px(30.));
        let recent: Vec<String> = cx.global::<Prefs>().recent.iter().map(|r| short_url(&r.url).to_lowercase()).collect();
        let accent = t.accent;
        let mut panel = t
            .surface(div())
            .id("suggestions")
            .w(width)
            .mt_1()
            .py_1()
            .bg(t.ground)
            .text_sm()
            .shadow_lg()
            .occlude();
        for (i, item) in items.into_iter().enumerate() {
            let is_recent = recent.contains(&short_url(&item).to_lowercase());
            let row = div()
                .id(("suggestion", i))
                .flex()
                .items_center()
                .gap_2()
                .px_3()
                .py(px(6.))
                .mx_1()
                .rounded(px(6.))
                .cursor_pointer()
                .when(highlighted == Some(i), |el| el.bg(accent.opacity(0.16)))
                .hover(move |s| s.bg(accent.opacity(0.10)))
                .child(div().flex_1().min_w_0().overflow_hidden().whitespace_nowrap().child(item))
                .when(is_recent, |el| el.child(div().flex_none().text_xs().text_color(t.muted).child(t!("Recent", "Récent"))))
                .on_mouse_down(gpui::MouseButton::Left, cx.listener(move |this, _, window, cx| {
                    cx.stop_propagation();
                    this.input.update(cx, |input, cx| input.pick(i, cx));
                    this.start(window, cx);
                }));
            panel = panel.child(row);
        }
        Some(gpui::deferred(gpui::anchored().snap_to_window().child(panel)).with_priority(2).into_any_element())
    }

    /// The right-click menu of a Recent audits row, over a backdrop that closes it.
    fn recent_menu(&self, t: &Theme, index: usize, position: gpui::Point<gpui::Pixels>, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let Some(r) = cx.global::<Prefs>().recent.get(index) else { return div().into_any_element() };
        let reopen = if r.bytes > 0 { t!("Open", "Ouvrir") } else { t!("Re-run Audit", "Relancer l'audit") };
        let accent = t.accent;
        let item = |id: &'static str, label: &'static str, danger: bool, action: Box<dyn gpui::Action>| {
            div()
                .id(id)
                .px_3()
                .py(px(5.))
                .mx_1()
                .rounded(px(6.))
                .cursor_pointer()
                .when(danger, |el| el.text_color(t.bad))
                .hover(move |s| s.bg(accent.opacity(0.16)))
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.recent_menu = None;
                    cx.notify();
                    window.dispatch_action(action.boxed_clone(), cx);
                }))
                .child(label)
        };
        let panel = t
            .surface(div())
            .id("recent-menu")
            .min_w(px(210.))
            .py_1()
            .bg(t.ground)
            .text_sm()
            .shadow_lg()
            .occlude()
            .child(item("recent-open", reopen, false, Box::new(OpenRecent { index })))
            .child(item("recent-remove", t!("Remove from Recent Audits", "Retirer des audits récents"), false, Box::new(RemoveRecent { index })))
            .child(div().my_1().h(px(1.)).bg(t.line))
            .child(item("recent-clear", t!("Clear All Recent Audits", "Effacer tous les audits récents"), true, Box::new(ClearRecent)));
        let size = window.viewport_size();
        gpui::deferred(
            gpui::anchored().position_mode(gpui::AnchoredPositionMode::Window).position(point(px(0.), px(0.))).child(
                div()
                    .id("recent-menu-backdrop")
                    .w(size.width)
                    .h(size.height)
                    .occlude()
                    .on_mouse_down(gpui::MouseButton::Left, cx.listener(|this, _, _, cx| {
                        this.recent_menu = None;
                        cx.notify();
                    }))
                    .on_mouse_down(gpui::MouseButton::Right, cx.listener(|this, _, _, cx| {
                        this.recent_menu = None;
                        cx.notify();
                    }))
                    .child(gpui::anchored().position(position).snap_to_window().child(panel)),
            ),
        )
        .with_priority(2)
        .into_any_element()
    }
}

impl Render for AuditApp {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = self.theme(window, cx);
        let view = cx.global::<Prefs>().view;
        if self.lang_epoch != crate::i18n::epoch() {
            // The language changed: issues, tips and the report are written at evaluation time.
            self.lang_epoch = crate::i18n::epoch();
            self.input.update(cx, |i, _| i.placeholder = placeholder().into());
            for r in &mut self.history {
                r.eval = evaluator::evaluate(&r.audit);
                r.ld = crate::jsonld::analyze(&r.audit);
            }
            if let Some(r) = self.current() {
                let title = format!("{} · {} · 3CS Audit", short_url(&s(&r.audit, "url")), r.eval.score);
                window.set_window_title(&title);
            }
        }
        self.input.update(cx, |i, _| i.accent = t.accent);

        let mut main = div().flex_1().min_w_0().h_full().flex().flex_col().gap_4().pt(px(22.)).px(px(30.));
        main = main.child(self.address_bar(&t, window, cx));
        if let Some(status) = self.status_line(&t) {
            main = main.child(status);
        }
        let body: AnyElement = match (self.current(), view) {
            (_, View::Guide) => guide(&t).into_any_element(),
            (None, _) => welcome(&t, cx.global::<Prefs>(), self.all_recent).into_any_element(),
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
                                            .child(nonempty(&s(&r.audit, "title"), t!("Untitled page", "Page sans titre"))),
                                    ),
                            )
                            .child(div().text_xs().text_color(t.muted).child(short_url(&s(&r.audit, "url")))),
                    )
                    .child(match v {
                        View::Overview => overview(&t, r, self.lighthouse_card(&t, r, cx), cx),
                        View::Issues => issues(&t, r),
                        View::Performance => performance(&t, r),
                        View::Crawl => crawl(&t, r),
                        View::Accessibility => self.accessibility(&t, r, cx),
                        View::Content => content(&t, r),
                        View::StructuredData => structured_data(&t, r),
                        View::Links => links(&t, r),
                        View::Privacy => privacy(&t, r),
                        View::Passed => passed(&t, r),
                        View::Lighthouse => self.lighthouse_view(&t, r, cx),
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
            .on_action(cx.listener(|this, _: &crate::WhatsNew, window, cx| {
                cx.global_mut::<Prefs>().whats_new = true;
                if this.current().is_some() {
                    this.go_home(window, cx);
                } else {
                    cx.global_mut::<Prefs>().view = View::Overview;
                    cx.notify();
                }
            }))
            .on_action(cx.listener(|this, _: &CheckForUpdates, window, cx| this.check_for_updates(true, window, cx)))
            .on_action(cx.listener(|this, _: &About, _, cx| this.show_toast(format!("3CS Audit {}", env!("CARGO_PKG_VERSION")), cx)))
            .on_action(cx.listener(|this, a: &CopyText, _, cx| {
                cx.write_to_clipboard(ClipboardItem::new_string(a.text.clone()));
                this.show_toast(a.toast.clone(), cx);
            }))
            .on_action(cx.listener(|this, a: &ShowRecentMenu, _, cx| {
                this.recent_menu = Some((a.index, a.position));
                cx.notify();
            }))
            .on_action(cx.listener(|this, a: &OpenRecent, window, cx| {
                // The saved copy opens instantly and offline; Re-run fetches a fresh one.
                if let Some(r) = cx.global::<Prefs>().recent.get(a.index).cloned() {
                    // Before 0.6.5 two addresses could share a file, until `tidy_history` has been by.
                    match r.file.filter(|f| f.is_file() && (r.scored_by.is_some() || history::holds(f, &r.url))) {
                        Some(file) => this.load_file(&file, window, cx),
                        None => {
                            this.input.update(cx, |i, cx| i.set_text(r.url, cx));
                            this.start(window, cx);
                        }
                    }
                }
            }))
            .on_action(cx.listener(|this, _: &ToggleAllRecent, _, cx| {
                this.all_recent = !this.all_recent;
                cx.notify();
            }))
            .on_action(cx.listener(|this, a: &KeepDays, window, cx| {
                let limits = Limits { days: a.days, ..cx.global::<Prefs>().limits };
                this.set_limits(limits, window, cx);
            }))
            .on_action(cx.listener(|this, a: &KeepMegabytes, window, cx| {
                let limits = Limits { megabytes: a.megabytes, ..cx.global::<Prefs>().limits };
                this.set_limits(limits, window, cx);
            }))
            .on_action(|_: &CloseWindow, window, _| window.remove_window())
            .on_action(|_: &Minimize, window, _| window.minimize_window())
            .on_action(|_: &Zoom, window, _| window.zoom_window())
            .on_action(|_: &ToggleFullScreen, window, _| window.toggle_fullscreen());
        if self.current().is_some() {
            root = root
                .on_action(cx.listener(|this, _: &SaveAudit, _, cx| this.save_audit(cx)))
                .on_action(cx.listener(|this, _: &ExportReport, _, cx| this.export_report(cx)))
                .on_action(cx.listener(|this, _: &RunLighthouse, _, cx| this.run_lighthouse(cx)))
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
        // macOS: the titlebar is drawn by the app, so the empty strips along the top move the
        // window, and a double-click there zooms (or minimizes) as set in System Settings.
        if cfg!(target_os = "macos") && self.menu_bar.is_none() {
            root = root
                .child(title_drag_area("titlebar-side").left_0().w(px(248.)).h(px(46.)))
                .child(title_drag_area("titlebar-main").left(px(248.)).right_0().h(px(20.)));
        }
        if let Some((index, position)) = self.recent_menu {
            root = root.child(self.recent_menu(&t, index, position, window, cx));
        }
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

/// An invisible stretch of the macOS titlebar: drag to move the window, double-click to zoom.
fn title_drag_area(id: &'static str) -> gpui::Stateful<Div> {
    div().id(id).absolute().top_0().on_mouse_down(gpui::MouseButton::Left, |e, window, cx| {
        if e.click_count >= 2 {
            window.titlebar_double_click();
        } else {
            window.start_window_move();
        }
        cx.stop_propagation();
    })
}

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

/// Circular score gauge, in our own colour bands.
fn ring(t: &Theme, value: i64, size: f32, stroke: f32, font: f32) -> Div {
    ring_in(t, value, t.tone(value), size, stroke, font)
}

/// Circular score gauge drawn with GPU paths.
fn ring_in(t: &Theme, value: i64, color: Hsla, size: f32, stroke: f32, font: f32) -> Div {
    let track = t.track;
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
        .when(!note.is_empty(), |el| el.child(div().text_color(t.muted).child(note.to_string())))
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
    row(t, color, label.to_string(), detail, Some(match ok { Some(true) => "✓".into(), Some(false) => "✗".into(), None => t!("n/a", "n/d").into() }))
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
            .child(head.child(div().font_family(t.display).text_size(px(22.)).child(t!("n/a", "n/d"))))
            .child(div().h(px(8.)).rounded_full().bg(t.track))
            .child(div().text_xs().text_color(t.faint).child(if engine::uses_fetch() { t!("Needs a rendered page", "Nécessite une page rendue") } else { t!("Not exposed by WebKit for this page", "Non fourni par WebKit pour cette page") }));
    };
    let state = if v <= good { t.good } else if v <= poor { t.warn } else { t.bad };
    let shown = if unit == "ms" { format!("{} ms", num(v.round() as i64)) } else { evaluator::fmt_f(v) };
    let pos = (v / max).clamp(0.01, 0.99) as f32;
    let goal = if unit == "ms" { tf!("Good ≤ {} ms · Poor > {} ms", "Bon ≤ {} ms · Faible > {} ms", num(good as i64), num(poor as i64)) } else { tf!("Good ≤ {good} · Poor > {poor}", "Bon ≤ {good} · Faible > {poor}") };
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

fn placeholder() -> &'static str {
    t!("Enter a site to audit, e.g. example.com", "Saisissez un site à auditer, par ex. example.com")
}

/// This version's changes, shown once after an update and from Help ▸ What's New.
fn whats_new(t: &Theme) -> Div {
    let close = div()
        .id("whats-new-close")
        .flex_none()
        .size(px(28.))
        .rounded_full()
        .flex()
        .items_center()
        .justify_center()
        .text_color(t.muted)
        .cursor_pointer()
        .hover(|s| s.bg(t.line.opacity(0.45)))
        .tooltip(|_, cx| cx.new(|_| Tip(t!("Hide", "Masquer"))).into())
        .on_click(|_, window, cx| {
            cx.global_mut::<Prefs>().whats_new = false;
            window.refresh();
        })
        .child("✕");
    let mut card = t
        .surface(div())
        .p_5()
        .flex()
        .flex_col()
        .gap_2()
        .child(
            div()
                .flex()
                .items_center()
                .gap_2()
                .child(div().flex_1().font_family(t.display).text_size(px(20.)).child(tf!(
                    "What's new in 3CS Audit {}",
                    "Nouveautés de 3CS Audit {}",
                    env!("CARGO_PKG_VERSION")
                )))
                .child(close),
        );
    for note in crate::release_notes() {
        card = card.child(
            div()
                .flex()
                .gap(px(10.))
                .text_color(t.muted)
                .child(div().flex_none().mt(px(8.)).size(px(6.)).rounded_full().bg(t.accent))
                .child(div().flex_1().min_w_0().child(note)),
        );
    }
    card
}

/// One past audit: score ring, address, when and what it found. Click to reopen it.
fn recent_row(t: &Theme, index: usize, r: &history::Recent) -> gpui::Stateful<Div> {
    let mut facts = Vec::new();
    if r.at > 0 {
        facts.push(chrono_lite::Stamp::from_unix(r.at).label());
    }
    facts.push(match (r.critical, r.warnings) {
        (0, 0) => t!("No issues", "Aucun problème").to_string(),
        (c, w) => [
            (c, if c == 1 { t!("critical", "critique") } else { t!("critical", "critiques") }),
            (w, if w == 1 { t!("warning", "avertissement") } else { t!("warnings", "avertissements") }),
        ]
            .iter()
            .filter(|(n, _)| *n > 0)
            .map(|(n, what)| format!("{n} {what}"))
            .collect::<Vec<_>>()
            .join(", "),
    });
    if let Some(ms) = r.load_ms {
        facts.push(if ms >= 1000 { tf!("loads in {:.1} s", "chargée en {:.1} s", ms as f64 / 1000.0) } else { tf!("loads in {ms} ms", "chargée en {ms} ms") });
    }
    let reopen = if r.bytes > 0 { t!("Open", "Ouvrir") } else { t!("Re-run", "Relancer") };
    let hover = t.line.opacity(0.45);
    let accent = t.accent;
    let (muted, critical) = (t.muted, t.bad);
    div()
        .id(("recent", index))
        .flex()
        .items_center()
        .gap_3()
        .py(px(10.))
        .px_2()
        .rounded(px(12.))
        .border_t_1()
        .border_color(t.line)
        .cursor_pointer()
        .hover(move |s| s.bg(hover))
        .active(|s| s.opacity(0.8))
        .on_click(move |_, window, cx| window.dispatch_action(Box::new(crate::OpenRecent { index }), cx))
        .on_mouse_down(gpui::MouseButton::Right, move |e, window, cx| {
            window.dispatch_action(Box::new(crate::ShowRecentMenu { index, position: e.position }), cx)
        })
        .child(ring(t, r.score, 40., 4., 13.))
        .when(r.outdated, |el| {
            el.child(
                div()
                    .id(("recent-outdated", index))
                    .flex_none()
                    .px_2()
                    .py(px(2.))
                    .rounded_full()
                    .bg(t.warn.opacity(0.18))
                    .text_size(px(11.5))
                    .text_color(t.warn_text)
                    .tooltip(|_, cx| cx.new(|_| Tip(t!("Scored by an older version of 3CS Audit. Open or re-run it for the current score.", "Noté par une version précédente de 3CS Audit. Ouvrez-le ou relancez-le pour le score actuel."))).into())
                    .child(t!("Outdated", "Obsolète")),
            )
        })
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .child(div().font_weight(FontWeight::SEMIBOLD).truncate().child(short_url(&r.url)))
                .child(div().mt(px(1.)).text_size(px(12.5)).text_color(t.muted).truncate().child(facts.join(" · "))),
        )
        .child(
            div()
                .flex_none()
                .flex()
                .flex_col()
                .items_end()
                .child(div().text_size(px(12.5)).font_weight(FontWeight::BOLD).text_color(t.tone(r.score)).child(grade(r.score)))
                .child(div().text_size(px(12.)).text_color(accent).child(format!("{reopen} ›"))),
        )
        .child(
            div()
                .id(("recent-remove", index))
                .flex_none()
                .flex()
                .items_center()
                .justify_center()
                .size(px(26.))
                .rounded_full()
                .text_size(px(15.))
                .text_color(muted)
                .hover(move |s| s.bg(critical.opacity(0.14)).text_color(critical))
                .tooltip(|_, cx| cx.new(|_| Tip(t!("Remove from Recent Audits", "Retirer des audits récents"))).into())
                // Handled here alone: the row underneath would open the audit.
                .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_click(move |_, window, cx| {
                    cx.stop_propagation();
                    window.dispatch_action(Box::new(crate::RemoveRecent { index }), cx)
                })
                .child("×"),
        )
}

fn welcome(t: &Theme, prefs: &Prefs, all: bool) -> Div {
    let mut recent = card(t, t!("Recent audits", "Audits récents"));
    if prefs.recent.is_empty() {
        recent = recent.child(empty(t, t!("Audits you run show up here and under File ▸ Open Recent.", "Vos audits apparaissent ici et dans Fichier ▸ Ouvrir un audit récent.")));
    } else {
        const LATEST: usize = 8;
        recent = recent.child(div().text_size(px(12.5)).text_color(t.muted).child(tf!("{}. Limits: File ▸ Saved Audits.", "{}. Limites : Fichier ▸ Audits enregistrés.", history::summary(&prefs.recent))));
        let count = prefs.recent.len();
        for (index, r) in prefs.recent.iter().take(if all { count } else { LATEST }).enumerate() {
            recent = recent.child(recent_row(t, index, r));
        }
        if count > LATEST {
            recent = recent.child(
                div()
                    .id("recent-all")
                    .pt_2()
                    .px_2()
                    .border_t_1()
                    .border_color(t.line)
                    .cursor_pointer()
                    .text_size(px(12.5))
                    .text_color(t.accent)
                    .on_click(|_, window, cx| window.dispatch_action(Box::new(ToggleAllRecent), cx))
                    .child(if all { t!("Show fewer", "Afficher moins").to_string() } else { tf!("Show all {count}", "Tout afficher ({count})") }),
            );
        }
    }
    div()
        .flex()
        .flex_col()
        .gap_4()
        .pt_6()
        .when(prefs.whats_new, |el| el.child(whats_new(t)))
        .child(
            div()
                .flex()
                .flex_col()
                .gap_2()
                .child(eyebrow(t, t!("3CS BUILT-IN AUDIT", "AUDIT INTÉGRÉ 3CS")))
                .child(div().font_family(t.display).text_size(px(38.)).child(t!("Audit a website", "Auditer un site web")))
                .child(div().text_color(t.muted).max_w(px(620.)).child(
                    tf!("Type an address above and press Return, or copy one and press the clipboard button to paste and run it at once.{}", "Saisissez une adresse ci-dessus et appuyez sur Entrée, ou copiez-en une et cliquez sur le bouton presse-papiers pour la coller et lancer l'audit directement.{}", engine::description()),
                )),
        )
        .child(recent)
}

fn overview(t: &Theme, r: &AuditResult, lighthouse: Div, cx: &mut Context<AuditApp>) -> AnyElement {
    let a = &r.audit;
    let e = &r.eval;
    let mut cats = grid(5);
    for (idx, (name, score)) in e.category_scores.iter().enumerate() {
        // Each score card opens the report section that explains it.
        let target = match *name {
            "Performance" => View::Performance,
            "Accessibility" => View::Accessibility,
            "SEO" => View::Crawl,
            "Agentic Browsing" => View::StructuredData,
            _ => View::Issues,
        };
        cats = cats.child(
            col(t.surface(div()), 150.)
                .px_2()
                .py(px(14.))
                .flex()
                .flex_col()
                .items_center()
                .gap_2()
                .id(("category", idx))
                .cursor_pointer()
                .on_click(cx.listener(move |this, _, _, cx| this.set_view(target, cx)))
                .child(ring(t, *score, 84., 8., 25.))
                .child(div().mt_1().font_weight(FontWeight::BOLD).text_center().child(evaluator::category_name(name)))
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
            kpi(t, t!("Load", "Chargement"), format!("{} ms", num(load)), Some(if load <= 2500 { t.good } else { t.warn }), None)
        } else {
            kpi(t, t!("Load", "Chargement"), t!("n/a", "n/d").into(), None, Some(t!("needs a rendered page", "nécessite une page rendue").into()))
        })
        .child(if measured(a, "transferKB") {
            kpi(t, t!("Transfer", "Transfert"), tf!("{} KB", "{} Ko", num(kb)), Some(if kb <= 2048 { t.good } else { t.warn }), None)
        } else {
            kpi(t, "HTML", tf!("{} KB", "{} Ko", num(kb)), None, Some(t!("page only, not its files", "page seule, sans ses fichiers").into()))
        })
        .child(kpi(t, t!("Requests", "Requêtes"), num(i(a, "resources")), Some(if i(a, "resources") <= 100 { t.good } else { t.warn }), None))
        .child(kpi(t, t!("DOM nodes", "Nœuds DOM"), num(i(a, "domNodes")), Some(if i(a, "domNodes") <= 1500 { t.good } else { t.warn }), None))
        .child(kpi(t, t!("Words", "Mots"), num(i(a, "wordCount")), None, None))
        .child(kpi(t, t!("Trackers", "Traceurs"), trackers.to_string(), Some(if trackers == 0 { t.good } else { t.bad }), None));

    let mut top = card(t, t!("Fix first", "À corriger en premier"));
    if e.critical.is_empty() && e.warnings.is_empty() {
        top = top.child(empty(t, t!("Nothing to fix: every check passed.", "Rien à corriger : tous les contrôles sont réussis.")));
    }
    for issue in e.critical.iter().take(5) {
        top = top.child(row(t, t.bad, issue.clone(), tip_for(e, issue).map(|f| format!("→ {f}")), None));
    }
    for issue in e.warnings.iter().take(6usize.saturating_sub(e.critical.len().min(5))) {
        top = top.child(row(t, t.warn, issue.clone(), tip_for(e, issue).map(|f| format!("→ {f}")), None));
    }
    let summary = card(t, t!("Summary", "Résumé"))
        .child(row(t, t.bad, tf!("{} critical", "{} critiques", e.critical.len()), None, None))
        .child(row(t, t.warn, tf!("{} warnings", "{} avertissements", e.warnings.len()), None, None))
        .child(row(t, t.good, tf!("{} passed", "{} réussis", e.passed.len()), None, None))
        .child(row(t, t.accent, tf!("{} upgrade tips", "{} conseils d'amélioration", e.upgrade_tips.len()), None, None));

    div()
        .flex()
        .flex_col()
        .gap_4()
        .child(cats)
        .child(lighthouse)
        .child(card(t, t!("At a glance", "En un coup d'œil")).child(kpis))
        .child(grid(2).child(col(top, 420.)).child(col(summary, 240.)))
        .into_any_element()
}

fn tip_for(e: &Evaluation, issue: &str) -> Option<String> {
    e.upgrade_tips.iter().find(|(i, _)| i == issue).map(|(_, tip)| tip.clone())
}

/// A small button that copies `text` (via [`CopyText`], so the window shows a toast).
fn copy_button(t: &Theme, id: impl Into<gpui::ElementId>, label: Option<&str>, tip: &'static str, text: String, toast: &str) -> gpui::Stateful<Div> {
    let action = CopyText { text, toast: toast.to_string() };
    let accent = t.accent;
    let mut el = div()
        .id(id)
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .gap(px(6.))
        .h(px(28.))
        .rounded_full()
        .bg(t.card)
        .border_1()
        .border_color(t.line)
        .cursor_pointer()
        .hover(move |s| s.border_color(accent))
        .active(|s| s.opacity(0.75))
        .tooltip(move |_, cx| cx.new(|_| Tip(tip)).into())
        .on_click(move |_, window, cx| window.dispatch_action(Box::new(action.clone()), cx))
        .child(clipboard_icon(t));
    el = match label {
        Some(l) => el.px_3().child(div().text_size(px(12.)).font_weight(FontWeight::BOLD).text_color(t.muted).child(l.to_string())),
        None => el.w(px(28.)),
    };
    el
}

/// "Issue" and its fix, as copied to the clipboard.
fn issue_text(issue: &str, fix: Option<&str>) -> String {
    match fix {
        Some(fix) => tf!("{issue}\nFix: {fix}", "{issue}\nCorrectif : {fix}"),
        None => issue.to_string(),
    }
}

/// An Issues & Fixes card: a title with a "Copy all" button, then one row per issue with
/// its own copy button.
fn issue_card(t: &Theme, key: &'static str, title: &str, color: Hsla, items: &[(String, Option<String>)], none: &str) -> Div {
    let heading = div().flex().items_center().justify_between().gap_3().child(div().font_family(t.display).text_size(px(19.)).child(title.to_string()));
    let heading = if items.is_empty() {
        heading
    } else {
        let all = items.iter().map(|(i, f)| format!("- {}", issue_text(i, f.as_deref()).replace('\n', "\n  "))).collect::<Vec<_>>().join("\n");
        heading.child(copy_button(t, (key, usize::MAX), Some(t!("Copy all", "Tout copier")), t!("Copy every issue and fix in this section", "Copier tous les problèmes et correctifs de cette section"), format!("{title}\n{all}"), &tf!("{title} copied", "{title} copiés")))
    };
    let mut c = t.surface(div()).px_5().py(px(18.)).flex().flex_col().gap_3().min_w_0().child(heading);
    if items.is_empty() {
        c = c.child(empty(t, none));
    }
    for (n, (issue, fix)) in items.iter().enumerate() {
        c = c.child(
            row(t, color, issue.clone(), fix.as_ref().map(|f| format!("→ {f}")), None)
                .child(copy_button(t, (key, n), None, t!("Copy this issue and its fix", "Copier ce problème et son correctif"), issue_text(issue, fix.as_deref()), t!("Issue copied", "Problème copié"))),
        );
    }
    c
}

fn issues(t: &Theme, r: &AuditResult) -> AnyElement {
    let e = &r.eval;
    let with_fix = |list: &[String]| list.iter().map(|i| (i.clone(), tip_for(e, i))).collect::<Vec<_>>();
    let critical = issue_card(t, "copy-critical", &tf!("Critical ({})", "Critiques ({})", e.critical.len()), t.bad, &with_fix(&e.critical), t!("No critical issues.", "Aucun problème critique."));
    let warnings = issue_card(t, "copy-warnings", &tf!("Warnings ({})", "Avertissements ({})", e.warnings.len()), t.warn, &with_fix(&e.warnings), t!("No warnings.", "Aucun avertissement."));
    let flagged: Vec<&String> = e.critical.iter().chain(&e.warnings).collect();
    let extra: Vec<_> = e.upgrade_tips.iter().filter(|(i, _)| !flagged.contains(&i)).map(|(i, tip)| (i.clone(), Some(tip.clone()))).collect();
    let more = issue_card(t, "copy-more", t!("Other upgrade points", "Autres points d'amélioration"), t.accent, &extra, t!("None.", "Aucun."));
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

    let mut weight = card(t, t!("Page weight by type", "Poids de la page par type"));
    let breakdown = obj(a, "resourceBreakdown");
    let mut items: Vec<(String, i64, f64)> = breakdown
        .iter()
        .map(|(k, v)| (k.clone(), i(v, "n"), dbl(v, "kb").unwrap_or(0.0)))
        .collect();
    items.sort_by(|x, y| y.2.partial_cmp(&x.2).unwrap_or(std::cmp::Ordering::Equal).then(y.1.cmp(&x.1)));
    let max = items.iter().map(|i| i.2).fold(0.0, f64::max).max(1.0);
    if items.is_empty() {
        weight = weight.child(empty(t, t!("No resource timing data.", "Aucune donnée de chargement des ressources.")));
    }
    for (k, n, kb) in items {
        weight = weight.child(
            div()
                .flex()
                .items_center()
                .gap_3()
                .child(div().w(px(80.)).text_sm().child(k))
                .child(div().flex_1().child(bar(t, (kb / max) as f32, t.accent)))
                .child(div().w(px(130.)).text_xs().text_color(t.muted).text_right().child(tf!("{n} files · {} KB", "{n} fichiers · {} Ko", evaluator::fmt_f((kb * 10.0).round() / 10.0)))),
        );
    }

    let mut blocking = card(t, t!("Render-blocking in <head>", "Bloquant le rendu dans <head>"));
    let scripts = h.get("blockingScripts").and_then(Value::as_array).cloned().unwrap_or_default();
    let css = h.get("blockingCSS").and_then(Value::as_array).cloned().unwrap_or_default();
    if scripts.is_empty() && css.is_empty() {
        blocking = blocking.child(empty(t, t!("Nothing blocks the first render.", "Rien ne bloque le premier rendu.")));
    }
    // Biggest first, scripts and stylesheets together. Sizes WebKit hides for cross-origin
    // files come back as 0 and are treated as unknown (listed last, no size shown).
    let mut blockers: Vec<(&Value, &str, Option<f64>)> = scripts
        .iter()
        .map(|x| (x, "script", dbl(x, "kb")))
        .chain(css.iter().map(|x| (x, "stylesheet", dbl(x, "kb"))))
        .map(|(x, kind, kb)| (x, kind, kb.filter(|k| *k > 0.0)))
        .collect();
    blockers.sort_by(|a, b| b.2.unwrap_or(-1.0).total_cmp(&a.2.unwrap_or(-1.0)));
    for (item, kind, kb) in blockers.into_iter().take(20) {
        blocking = blocking.child(row(t, t.warn, s(item, "u"), Some(kind.into()), kb.map(|k| tf!("{} KB", "{} Ko", evaluator::fmt_f(k)))));
    }

    let lazy = card(t, t!("Loading hints", "Chargement différé"))
        .child(row(t, if i(&h, "belowEager") == 0 { t.good } else { t.warn }, t!("Below-the-fold images loaded eagerly", "Images sous la ligne de flottaison chargées immédiatement"), None, Some(i(&h, "belowEager").to_string())))
        .child(row(t, if i(&h, "aboveLazy") == 0 { t.good } else { t.warn }, t!("Above-the-fold images lazy-loaded", "Images au-dessus de la ligne de flottaison en lazy-loading"), None, Some(i(&h, "aboveLazy").to_string())))
        .child(row(t, if i(&h, "iframesEager") + i(&h, "videosEager") == 0 { t.good } else { t.warn }, t!("Eager iframes / videos below the fold", "Iframes / vidéos chargées immédiatement sous la ligne de flottaison"), None, Some((i(&h, "iframesEager") + i(&h, "videosEager")).to_string())))
        .child(row(t, t.accent, t!("Lazy images", "Images en lazy-loading"), None, Some(i(&h, "lazyTotal").to_string())))
        .child(row(t, match b(&h, "compressed") { Some(true) => t.good, Some(false) => t.bad, None => t.faint }, t!("HTML compression", "Compression HTML"), dbl(&h, "htmlKB").map(|k| tf!("{} KB of HTML", "{} Ko de HTML", evaluator::fmt_f(k))), Some(match b(&h, "compressed") { Some(true) => "on".into(), Some(false) => "off".into(), None => t!("n/a", "n/d").into() })));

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
        let note = if is_true(&x, "timedOut") { t!("Network checks timed out after 25 s.", "Les contrôles réseau ont expiré après 25 s.") } else { t!("Network checks are only available for http(s) pages.", "Les contrôles réseau ne sont disponibles que pour les pages http(s).") };
        return card(t, t!("Crawlability", "Exploration")).child(empty(t, note)).into_any_element();
    }
    let robots = Value::Object(obj(&x, "robots").clone());
    let sitemap = Value::Object(obj(&x, "sitemap").clone());
    let headers = x.get("headers").cloned().unwrap_or(Value::Null);
    let broken = Value::Object(obj(&x, "broken").clone());

    let state = s(&robots, "state");
    let blocked = s(&robots, "blockedBy");
    let mut rob = card(t, "robots.txt")
        .child(check_row(t, Some(state == "ok"), t!("robots.txt found", "robots.txt trouvé"), Some(if state.is_empty() { "unknown".into() } else { state.clone() })))
        .child(check_row(t, if state == "ok" { Some(blocked.is_empty()) } else { None }, t!("Allows this page", "Autorise cette page"), (!blocked.is_empty()).then(|| format!("Disallow: {blocked}"))));
    let sitemaps = robots.get("sitemaps").and_then(Value::as_array).cloned().unwrap_or_default();
    rob = rob.child(check_row(t, if state == "ok" { Some(!sitemaps.is_empty()) } else { None }, t!("Declares a sitemap", "Déclare un sitemap"), sitemaps.first().and_then(|v| v.as_str()).map(String::from)));
    let ai = robots.get("ai").and_then(Value::as_array).cloned().unwrap_or_default();
    for bot in ai {
        rob = rob.child(row(t, if is_true(&bot, "blocked") { t.warn } else { t.good }, tf!("AI crawler: {}", "Robot d'IA : {}", s(&bot, "b")), None, Some(if is_true(&bot, "blocked") { "blocked".into() } else { "allowed".into() })));
    }

    let sm = card(t, "Sitemap")
        .child(check_row(t, Some(is_true(&sitemap, "found")), t!("Sitemap found", "Sitemap trouvé"), is_true(&sitemap, "found").then(|| tf!("{} · {} URLs{}", "{} · {} URL{}", s(&sitemap, "url"), num(i(&sitemap, "count")), if is_true(&sitemap, "index") { t!(" (index)", " (index)") } else { "" }))))
        .child(check_row(t, b(&sitemap, "includesPage"), t!("Lists this page", "Liste cette page"), None));

    let hd = if headers.is_null() {
        card(t, t!("Security headers", "En-têtes de sécurité")).child(empty(t, t!("The headers request failed.", "La requête des en-têtes a échoué.")))
    } else {
        card(t, t!("Security headers", "En-têtes de sécurité"))
            .child(check_row(t, Some(is_true(&headers, "hsts")), "Strict-Transport-Security", None))
            .child(check_row(t, Some(is_true(&headers, "csp")), "Content-Security-Policy", None))
            .child(check_row(t, Some(is_true(&headers, "nosniff")), "X-Content-Type-Options: nosniff", None))
            .child(check_row(t, Some(is_true(&headers, "frame")), t!("Clickjacking protection", "Protection contre le clickjacking"), None))
            .child(check_row(t, Some(is_true(&headers, "referrer")), "Referrer-Policy", None))
            .child(check_row(t, Some(!is_true(&headers, "noindexHeader")), t!("No noindex in X-Robots-Tag", "Pas de noindex dans X-Robots-Tag"), None))
            .child(row(t, t.accent, t!("Server", "Serveur"), None, Some(nonempty(&s(&headers, "server"), "-"))))
            .child(row(t, t.accent, t!("Encoding", "Encodage"), None, Some(nonempty(&s(&headers, "encoding"), t!("none", "aucun")))))
    };

    let mut br = card(t, t!("Internal links", "Liens internes"))
        .child(
            div()
                .flex()
                .flex_wrap()
                .gap_3()
                .child(kpi(t, t!("Checked", "Vérifiés"), format!("{} / {}", i(&broken, "checked"), i(&broken, "total")), None, None))
                .child(kpi(t, t!("Broken", "Cassés"), i(&broken, "brokenCount").to_string(), Some(if i(&broken, "brokenCount") == 0 { t.good } else { t.bad }), None))
                .child(kpi(t, t!("No response", "Sans réponse"), i(&broken, "unreachableCount").to_string(), Some(if i(&broken, "unreachableCount") == 0 { t.good } else { t.warn }), None))
                .child(kpi(t, t!("Redirects", "Redirections"), i(&broken, "redirectCount").to_string(), Some(if i(&broken, "redirectCount") == 0 { t.good } else { t.warn }), None)),
        );
    for l in broken.get("broken").and_then(Value::as_array).cloned().unwrap_or_default() {
        br = br.child(row(t, t.bad, s(&l, "u"), None, Some(i(&l, "s").to_string())));
    }
    for l in broken.get("unreachable").and_then(Value::as_array).cloned().unwrap_or_default() {
        br = br.child(row(t, t.warn, s(&l, "u"), Some(t!("no response", "sans réponse").into()), None));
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
    let keywords = card(t, t!("Main keyword", "Mot-clé principal"))
        .child(div().font_family(t.display).text_size(px(22.)).child(nonempty(&primary, "-")))
        .child(
            div()
                .flex()
                .flex_wrap()
                .gap_2()
                .child(place(t!("Title", "Titre"), "inTitle"))
                .child(place("H1", "inH1"))
                .child(place("Description", "inDescription"))
                .child(place("URL", "inUrl"))
                .child(place(t!("First 100 words", "100 premiers mots"), "inFirst100")),
        )
        .when(is_true(&ki, "stuffed"), |el| el.child(row(t, t.bad, t!("Possible keyword stuffing", "Bourrage de mots-clés possible"), Some(t!("The main keyword is over 4.5% of the words.", "Le mot-clé principal dépasse 4,5 % des mots.").into()), None)));

    let list = |title: &str, key: &str| {
        let mut c = card(t, title);
        let items = ki.get(key).and_then(Value::as_array).cloned().unwrap_or_default();
        let max = items.iter().filter_map(|x| dbl(x, "p")).fold(0.0, f64::max).max(0.1);
        if items.is_empty() {
            c = c.child(empty(t, "-"));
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

    let meta = card(t, t!("Page basics", "Bases de la page"))
        .child(row(t, if s(a, "title").is_empty() { t.bad } else { t.good }, t!("Title", "Titre"), Some(nonempty(&s(a, "title"), t!("missing", "manquant"))), Some(s(a, "title").chars().count().to_string())))
        .child(row(t, if s(a, "description").is_empty() { t.bad } else { t.good }, t!("Meta description", "Meta description"), Some(nonempty(&s(a, "description"), t!("missing", "manquant"))), Some(s(a, "description").chars().count().to_string())))
        .child(row(t, if s(a, "canonical").is_empty() { t.warn } else { t.good }, t!("Canonical", "URL canonique"), Some(nonempty(&s(a, "canonical"), t!("missing", "manquant"))), None))
        .child(row(t, if s(a, "lang").is_empty() { t.warn } else { t.good }, t!("Language", "Langue"), Some(nonempty(&s(a, "lang"), t!("missing", "manquant"))), None))
        .child(row(t, t.accent, t!("Words", "Mots"), None, Some(num(i(&ki, "totalWords").max(i(a, "wordCount"))))))
        .child(row(t, t.accent, t!("Structured data (JSON-LD)", "Données structurées (JSON-LD)"), None, Some(i(a, "structuredData").to_string())))
        .child(row(t, if s(&ki, "metaKeywords").is_empty() { t.faint } else { t.accent }, t!("Meta keywords", "Meta keywords"), Some(nonempty(&s(&ki, "metaKeywords"), t!("none", "aucun"))), None));

    let mut outline = card(t, &tf!("Heading outline ({})", "Plan des titres ({})", i(a, "outlineTotal")));
    let heads = a.get("outline").and_then(Value::as_array).cloned().unwrap_or_default();
    if heads.is_empty() {
        outline = outline.child(empty(t, t!("No headings.", "Aucun titre.")));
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
        .child(grid(2).child(col(list(t!("Top words", "Mots les plus fréquents"), "topWords"), 320.)).child(col(list(t!("Top phrases", "Expressions les plus fréquentes"), "topPhrases"), 320.)))
        .child(outline)
        .into_any_element()
}

/// Code in a soft box, in a monospace font (long blocks are cut after `max_lines`).
fn code_box(t: &Theme, text: &str, max_lines: usize) -> Div {
    let lines: Vec<&str> = text.lines().collect();
    let mut shown = lines.iter().take(max_lines).copied().collect::<Vec<_>>().join("\n");
    if lines.len() > max_lines {
        shown += &tf!("\n… {} more lines (copy to see all)", "\n… {} lignes de plus (copiez pour tout voir)", lines.len() - max_lines);
    }
    div()
        .px_3()
        .py_2()
        .rounded(px(10.))
        .bg(t.soft)
        .border_1()
        .border_color(t.line)
        .font_family(if cfg!(windows) { "Consolas" } else { "Menlo" })
        .text_size(px(11.5))
        .line_height(px(17.))
        .overflow_hidden()
        .child(shown)
}

/// A card title with buttons on the right.
fn card_head(t: &Theme, title: &str) -> Div {
    div().flex().items_center().justify_between().gap_3().child(div().min_w_0().font_family(t.display).text_size(px(19.)).child(title.to_string()))
}

fn severity_color(t: &Theme, s: crate::jsonld::Severity) -> Hsla {
    match s {
        crate::jsonld::Severity::Error => t.bad,
        crate::jsonld::Severity::Warning => t.warn,
        crate::jsonld::Severity::Info => t.faint,
    }
}

fn finding_row(t: &Theme, f: &crate::jsonld::Finding) -> Div {
    row(t, severity_color(t, f.severity), f.message.clone(), Some(format!("{} · → {}", f.path, f.fix)), None)
}

fn structured_data(t: &Theme, r: &AuditResult) -> AnyElement {
    use crate::jsonld::Status;
    let ld = &r.ld;
    let url = s(&r.audit, "url");
    if !ld.collected {
        return card(t, t!("Structured data (JSON-LD)", "Données structurées (JSON-LD)"))
            .child(row(t, t.accent, t!("JSON-LD blocks", "Blocs JSON-LD"), None, Some(ld.blocks.to_string())))
            .child(empty(t, t!("This audit was saved by an older version, which only counted the blocks. Run the audit again for the full analysis.", "Cet audit a été enregistré par une version plus ancienne, qui ne faisait que compter les blocs. Relancez l'audit pour l'analyse complète.")))
            .into_any_element();
    }
    let errors = ld.errors();
    let warnings = ld.warnings();
    let eligible = ld.eligible();
    let kpis = div()
        .flex()
        .flex_wrap()
        .gap_3()
        .child(kpi(t, t!("Blocks", "Blocs"), ld.blocks.to_string(), None, None))
        .child(kpi(t, t!("Items", "Éléments"), ld.items.len().to_string(), None, None))
        .child(kpi(t, t!("Errors", "Erreurs"), errors.to_string(), Some(if errors == 0 { t.good } else { t.bad }), None))
        .child(kpi(t, t!("Warnings", "Avertissements"), warnings.to_string(), Some(if warnings == 0 { t.good } else { t.warn }), None))
        .child(kpi(t, t!("Rich results", "Résultats enrichis"), eligible.len().to_string(), Some(if eligible.is_empty() { t.line } else { t.good }), (!eligible.is_empty()).then(|| eligible.join(", "))));

    let summary = card_head(t, t!("Summary", "Résumé")).child(copy_button(
        t,
        "ld-copy-all",
        Some(t!("Copy full report", "Copier le rapport complet")),
        t!("Copy every finding, fix, corrected block and suggestion", "Copier chaque problème, correctif, bloc corrigé et suggestion"),
        ld.text(&url),
        t!("Structured data report copied", "Rapport des données structurées copié"),
    ));
    let mut overview = t.surface(div()).px_5().py(px(18.)).flex().flex_col().gap_3().min_w_0().child(summary);
    if ld.items.is_empty() && ld.syntax.is_empty() {
        overview = overview.child(empty(t, t!("No JSON-LD on this page.", "Pas de JSON-LD sur cette page.")));
    }
    for item in &ld.items {
        let color = match item.status {
            Status::Eligible => t.good,
            Status::Blocked => t.bad,
            Status::Limited => t.warn,
            Status::NoFeature => t.faint,
        };
        let name = match &item.feature {
            Some(f) => format!("{f} · {}", item.types.join(", ")),
            None => item.types.join(", "),
        };
        overview = overview.child(row(t, color, name, Some(item.status_note.clone()), (!item.label.is_empty()).then(|| item.label.clone())));
    }

    let mut col_el = div().flex().flex_col().gap_4().child(kpis).child(overview);

    for p in &ld.syntax {
        let mut c = t.surface(div()).px_5().py(px(18.)).flex().flex_col().gap_3().min_w_0();
        let mut head = card_head(t, &tf!("Block {}: invalid JSON", "Bloc {} : JSON invalide", p.block));
        if let Some(fixed) = &p.repaired {
            head = head.child(copy_button(t, ("ld-repaired", p.block), Some(t!("Copy repaired", "Copier la version réparée")), t!("Copy the block with the syntax fixed", "Copier le bloc avec la syntaxe corrigée"), fixed.clone(), t!("Repaired block copied", "Bloc réparé copié")));
        }
        c = c
            .child(head)
            .child(row(t, t.bad, p.message.clone(), Some(tf!("Line {}, column {} · → {}", "Ligne {}, colonne {} · → {}", p.line, p.column, p.fix)), None))
            .child(code_box(t, &p.excerpt, 4));
        if p.repaired.is_none() {
            c = c.child(empty(t, t!("The block couldn't be repaired automatically, so its contents weren't checked.", "Le bloc n'a pas pu être réparé automatiquement : son contenu n'a pas été vérifié.")));
        }
        col_el = col_el.child(c);
    }

    if !ld.page.is_empty() {
        let mut c = card(t, t!("Page and blocks", "Page et blocs"));
        for f in &ld.page {
            c = c.child(finding_row(t, f));
        }
        col_el = col_el.child(c);
    }

    for (n, item) in ld.items.iter().enumerate() {
        let title = if item.label.is_empty() { format!("{} · {}", item.types.join(", "), tf!("block {}", "bloc {}", item.block)) } else { format!("{} · {}", item.types.join(", "), item.label) };
        let mut head = card_head(t, &title);
        if !item.findings.is_empty() {
            let text = format!("{title}\n{}", item.findings.iter().map(crate::jsonld::finding_line).collect::<String>());
            head = head.child(copy_button(t, ("ld-item", n), Some(t!("Copy issues", "Copier les problèmes")), t!("Copy this item's issues and fixes", "Copier les problèmes et correctifs de cet élément"), text, t!("Issues copied", "Problèmes copiés")));
        }
        let mut c = t.surface(div()).px_5().py(px(18.)).flex().flex_col().gap_3().min_w_0().child(head);
        let mut fields = div().flex().flex_col().gap(px(3.));
        for (k, v) in &item.fields {
            fields = fields.child(
                div()
                    .flex()
                    .gap_3()
                    .text_size(px(12.5))
                    .child(div().flex_none().w(px(150.)).truncate().text_color(t.muted).font_weight(FontWeight::SEMIBOLD).child(k.clone()))
                    .child(div().flex_1().min_w_0().truncate().child(v.clone())),
            );
        }
        c = c.child(fields);
        if item.findings.is_empty() {
            c = c.child(check_row(t, Some(true), t!("No problems found", "Aucun problème trouvé"), None));
        }
        let mut sorted: Vec<&crate::jsonld::Finding> = item.findings.iter().collect();
        sorted.sort_by_key(|f| f.severity);
        for f in sorted {
            c = c.child(finding_row(t, f));
        }
        col_el = col_el.child(c);
    }

    let fixed: Vec<(usize, &(String, Vec<String>))> = ld.fixed.iter().enumerate().filter_map(|(n, f)| f.as_ref().map(|f| (n + 1, f))).collect();
    if !fixed.is_empty() {
        let mut c = card(t, t!("Corrected blocks", "Blocs corrigés"))
            .child(empty(t, t!("Automatic fixes are applied; \"TODO\" marks a value only you can fill in. Replace the page's block with this one.", "Les correctifs automatiques sont appliqués ; « TODO » marque une valeur que vous seul pouvez remplir. Remplacez le bloc de la page par celui-ci.")));
        for (block, (json, changes)) in fixed {
            c = c
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap_3()
                        .pt_2()
                        .border_t_1()
                        .border_color(t.line)
                        .child(div().font_weight(FontWeight::BOLD).child(tf!("Block {block}", "Bloc {block}")))
                        .child(copy_button(t, ("ld-fixed", block), Some(t!("Copy corrected block", "Copier le bloc corrigé")), t!("Copy the corrected <script> block", "Copier le bloc <script> corrigé"), json.clone(), t!("Corrected block copied", "Bloc corrigé copié"))),
                )
                .child(div().text_sm().text_color(t.muted).child(changes.iter().map(|c| format!("• {c}")).collect::<Vec<_>>().join("\n")))
                .child(code_box(t, json, 40));
        }
        col_el = col_el.child(c);
    }

    if !ld.suggestions.is_empty() {
        let mut c = card(t, t!("Missing structured data", "Données structurées manquantes"));
        for (n, g) in ld.suggestions.iter().enumerate() {
            c = c
                .child(
                    row(t, t.accent, g.title.clone(), Some(g.why.clone()), None)
                        .child(copy_button(t, ("ld-suggest", n), Some(t!("Copy block", "Copier le bloc")), t!("Copy this ready-made block; fill in the TODO values", "Copier ce bloc prêt à l'emploi ; remplissez les valeurs TODO"), g.json.clone(), t!("Block copied", "Bloc copié"))),
                )
                .child(code_box(t, &g.json, 30));
        }
        col_el = col_el.child(c);
    }
    if !ld.microdata.is_empty() || ld.rdfa > 0 {
        let mut c = card(t, t!("Other formats", "Autres formats"));
        if !ld.microdata.is_empty() {
            c = c.child(row(t, t.accent, t!("Microdata", "Microdonnées"), Some(ld.microdata.join(", ")), None));
        }
        if ld.rdfa > 0 {
            c = c.child(row(t, t.accent, "RDFa", None, Some(tf!("{} elements", "{} éléments", ld.rdfa))));
        }
        col_el = col_el.child(c);
    }
    col_el.into_any_element()
}

fn links(t: &Theme, r: &AuditResult) -> AnyElement {
    let li = Value::Object(obj(&r.audit, "linkIntel").clone());
    let regions = Value::Object(obj(&li, "regions").clone());
    let internal = card(t, t!("Internal linking", "Maillage interne"))
        .child(
            div()
                .flex()
                .flex_wrap()
                .gap_3()
                .child(kpi(t, t!("Internal", "Internes"), num(i(&li, "internalTotal")), Some(if i(&li, "internalUnique") >= 3 { t.good } else { t.warn }), Some(tf!("{} distinct", "{} distincts", i(&li, "internalUnique")))))
                .child(kpi(t, t!("In content", "Dans le contenu"), num(i(&regions, "content")), None, None))
                .child(kpi(t, t!("Nav", "Navigation"), num(i(&regions, "nav")), None, None))
                .child(kpi(t, t!("Footer", "Pied de page"), num(i(&regions, "footer")), None, None)),
        )
        .child(row(t, if is_true(&li, "breadcrumb") { t.good } else { t.faint }, t!("Breadcrumb", "Fil d'Ariane"), None, Some(if is_true(&li, "breadcrumb") { t!("yes", "oui").into() } else { t!("no", "non").into() })))
        .child(row(t, if is_true(&li, "linksHome") { t.good } else { t.warn }, t!("Links to home", "Liens vers l'accueil"), None, Some(if is_true(&li, "linksHome") { t!("yes", "oui").into() } else { t!("no", "non").into() })))
        .child(row(t, t.accent, t!("Average path depth", "Profondeur moyenne"), None, Some(evaluator::fmt_f(dbl(&li, "internalAvgDepth").unwrap_or(0.0)))))
        .child(row(t, if i(&li, "internalNofollow") == 0 { t.good } else { t.warn }, t!("Internal nofollow", "Internes en nofollow"), None, Some(i(&li, "internalNofollow").to_string())));
    let top = |title: &str, key: &str| {
        let mut c = card(t, title);
        let items = li.get(key).and_then(Value::as_array).cloned().unwrap_or_default();
        if items.is_empty() {
            c = c.child(empty(t, "-"));
        }
        for x in items.iter().take(12) {
            c = c.child(row(t, t.accent, s(x, "k"), None, Some(format!("×{}", i(x, "n")))));
        }
        c
    };
    let outbound = card(t, t!("Outbound links", "Liens sortants"))
        .child(
            div()
                .flex()
                .flex_wrap()
                .gap_3()
                .child(kpi(t, t!("Outbound", "Sortants"), num(i(&li, "externalTotal")), None, Some(tf!("{} domains", "{} domaines", i(&li, "externalDomains")))))
                .child(kpi(t, t!("Followed", "Suivis"), num(i(&li, "externalFollowed")), None, None))
                .child(kpi(t, t!("Nofollow", "Nofollow"), num(i(&li, "externalNofollow")), None, None))
                .child(kpi(t, t!("Sponsored / UGC", "Sponsorisés / UGC"), format!("{} / {}", i(&li, "externalSponsored"), i(&li, "externalUgc")), None, None)),
        );
    div()
        .flex()
        .flex_col()
        .gap_4()
        .child(grid(2).child(col(internal, 340.)).child(col(outbound, 340.)))
        .child(grid(2).child(col(top(t!("Most linked pages", "Pages les plus liées"), "topTargets"), 320.)).child(col(top(t!("Top outbound domains", "Principaux domaines sortants"), "topDomains"), 320.)))
        .into_any_element()
}

fn privacy(t: &Theme, r: &AuditResult) -> AnyElement {
    let a = &r.audit;
    let e = &r.eval;
    let mut names: Vec<String> = e.trackers.iter().map(|t| t.name.clone()).collect();
    names.sort();
    names.dedup();
    let mut trackers = card(t, &tf!("Trackers ({})", "Traceurs ({})", names.len()));
    if names.is_empty() {
        trackers = trackers.child(empty(t, t!("No known trackers detected.", "Aucun traceur connu détecté.")));
    }
    for name in &names {
        let hits: Vec<_> = e.trackers.iter().filter(|t| &t.name == name).collect();
        let kinds = hits.iter().map(|h| h.kind.clone()).collect::<Vec<_>>().join(", ");
        trackers = trackers.child(row(t, t.bad, name.clone(), hits.first().map(|h| h.purpose.clone()).filter(|p| !p.is_empty()), Some(kinds)));
    }
    let mut hosts = card(t, &tf!("Third-party hosts ({})", "Hôtes tiers ({})", i(a, "thirdPartyDomains")));
    let list = a.get("thirdPartyHosts").and_then(Value::as_array).cloned().unwrap_or_default();
    if list.is_empty() {
        hosts = hosts.child(empty(t, t!("None.", "Aucun.")));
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
        let detail = if vendor.is_empty() { t!("Unrecognised host (purpose unknown)", "Hôte inconnu (rôle inconnu)").to_string() } else if purpose.is_empty() { vendor } else { format!("{vendor}: {purpose}") };
        hosts = hosts.child(row(t, color, s(&hst, "h"), Some(detail), Some(format!("×{}", i(&hst, "n")))));
    }
    let storage = div()
        .flex()
        .flex_wrap()
        .gap_3()
        .child(kpi(t, t!("Cookies", "Cookies"), num(i(a, "cookieCount")), None, None))
        .child(kpi(t, t!("localStorage keys", "Clés localStorage"), num(i(a, "localStorageKeys").max(0)), None, None))
        .child(kpi(t, t!("Tracking requests", "Requêtes de suivi"), num(i(a, "trackingResources")), Some(if i(a, "trackingResources") == 0 { t.good } else { t.bad }), None))
        .child(kpi(t, t!("Third parties", "Tiers"), num(i(a, "thirdPartyDomains")), Some(if i(a, "thirdPartyDomains") <= 12 { t.good } else { t.warn }), None));
    div()
        .flex()
        .flex_col()
        .gap_4()
        .child(card(t, t!("Storage & requests", "Stockage et requêtes")).child(storage))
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
                            .border_color(t.focus),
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
            .child(if engine::uses_fetch() { t!("Screenshot needs a rendered page", "La capture nécessite une page rendue") } else { t!("Element could not be captured (off-screen, in a frame or hidden)", "Élément impossible à capturer (hors écran, dans un cadre ou masqué)") }),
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
        .text_color(if fails { t.bad } else { t.warn_text })
        .child(if fails { t!("FAILS", "ÉCHEC") } else { t!("WARNING", "AVERTISSEMENT") });
    let mut text = div()
        .flex_1()
        .min_w_0()
        .flex()
        .flex_col()
        .gap_2()
        .child(div().flex().flex_wrap().items_center().gap_2().child(sev).child(div().text_size(px(15.)).font_weight(FontWeight::BOLD).child(a11y_label(item))))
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
                        .child(t!("Sample Aa", "Exemple Aa")),
                )
                .child(swatch(&fg, t!("text", "texte")))
                .child(swatch(&bg, t!("background", "fond")))
                .child(
                    div()
                        .flex()
                        .items_baseline()
                        .gap_1()
                        .child(div().font_family(t.display).text_size(px(20.)).text_color(t.bad).child(format!("{}:1", evaluator::fmt_f(dbl(item, "ratio").unwrap_or(0.0)))))
                        .child(div().text_xs().text_color(t.muted).child(tf!("needs {}:1", "il faut {}:1", evaluator::fmt_f(dbl(item, "need").unwrap_or(4.5))))),
                ),
        );
        let more = i(item, "count") - 1;
        if more > 0 {
            text = text.child(div().text_xs().text_color(t.faint).child(tf!("Same colours on {more} more element{}.", "Mêmes couleurs sur {more} autre{0} élément{0}.", if more > 1 { "s" } else { "" })));
        }
    }
    text = text.child(div().text_color(t.muted).child(a11y_detail(item)));
    div()
        .flex()
        .gap(px(18.))
        .items_start()
        .py_4()
        .when(!first, |el| el.border_t_1().border_color(t.line))
        .child(picture)
        .child(text)
}

/// Element findings carry English text from the audit script; French is rebuilt here so
/// saved audits follow the language too.
fn a11y_label(item: &Value) -> String {
    let label = s(item, "label");
    if !crate::i18n::fr() {
        return label;
    }
    match label.as_str() {
        "Low text contrast" => "Contraste de texte faible",
        "Image without alt text" => "Image sans texte alternatif",
        "Button without a name" => "Bouton sans nom",
        "Link without a name" => "Lien sans nom",
        "Form field without a label" => "Champ de formulaire sans libellé",
        _ => return label,
    }
    .to_string()
}

fn a11y_detail(item: &Value) -> String {
    let detail = s(item, "detail");
    if !crate::i18n::fr() {
        return detail;
    }
    match s(item, "label").as_str() {
        "Low text contrast" => {
            let (fg, bg) = (s(item, "fg"), s(item, "bg"));
            let lum = |h: &str| hex_color(h).map(|c| c.to_rgb()).map(|c| 0.2126 * c.r + 0.7152 * c.g + 0.0722 * c.b);
            let hint = if lum(&fg) > lum(&bg) { "éclaircissez le texte ou assombrissez le fond" } else { "assombrissez le texte ou éclaircissez le fond" };
            format!(
                "Texte {fg} sur {bg} : {}:1, il faut {}:1 ({} px) ; {hint}.",
                evaluator::fmt_f(dbl(item, "ratio").unwrap_or(0.0)),
                evaluator::fmt_f(dbl(item, "need").unwrap_or(4.5)),
                dbl(item, "size").unwrap_or(0.0).round(),
            )
        }
        "Image without alt text" => "Ajoutez alt=\"…\" pour décrire l'image, ou alt=\"\" si elle est décorative.".into(),
        "Button without a name" => "Les lecteurs d'écran annoncent seulement « bouton ». Ajoutez un texte visible ou un aria-label.".into(),
        "Link without a name" => "Les lecteurs d'écran annoncent seulement « lien ». Ajoutez un texte, un aria-label ou un texte alternatif à l'image qu'il contient.".into(),
        "Form field without a label" => "Un placeholder n'est pas un libellé. Ajoutez un <label for> ou un aria-label.".into(),
        _ => detail,
    }
}

fn measured(a: &Value, key: &str) -> bool {
    !a.get("unmeasured").and_then(Value::as_array).is_some_and(|u| u.iter().any(|v| v.as_str() == Some(key)))
}

fn passed(t: &Theme, r: &AuditResult) -> AnyElement {
    let mut c = card(t, &tf!("Passed checks ({})", "Contrôles réussis ({})", r.eval.passed.len()));
    for p in &r.eval.passed {
        c = c.child(row(t, t.good, p.clone(), None, None));
    }
    let mut col = div().flex().flex_col().gap_4().child(c);
    if !r.eval.unmeasured.is_empty() {
        let mut n = card(t, &tf!("Not measured ({})", "Non mesurés ({})", r.eval.unmeasured.len())).child(
            div().text_sm().text_color(t.muted).child(t!("The quick engine reads the page without rendering it, so these are left out of the score: neither passed nor failed.", "Le moteur rapide lit la page sans l'afficher : ces contrôles ne comptent pas dans le score, ni réussis ni échoués.")),
        );
        for u in &r.eval.unmeasured {
            n = n.child(row(t, t.muted, u.clone(), None, None));
        }
        col = col.child(n);
    }
    col.into_any_element()
}

/// A line of a comparison table.
fn table_row(t: &Theme, head: bool) -> Div {
    let row = div().flex().gap_3().items_start().py(px(8.));
    if head { row.text_size(px(10.5)).font_weight(FontWeight::BOLD).text_color(t.muted) } else { row.border_t_1().border_color(t.line).text_size(px(13.)) }
}

/// A table cell; `share` sets its width relative to the others.
fn cell_el(share: f32) -> Div {
    let mut el = div().min_w_0().flex_basis(px(0.));
    el.style().flex_grow = Some(share);
    el
}

fn cell(text: String, share: f32) -> Div {
    cell_el(share).child(text)
}

fn verdict(t: &Theme, side: &lighthouse::Side) -> Div {
    let (word, color) = match side.verdict {
        Verdict::Pass => (t!("Pass", "Réussi"), t.good),
        Verdict::Fail => (t!("Fail", "Échec"), t.bad),
        Verdict::Info => (t!("Info only", "Indicatif"), t.faint),
        Verdict::None => (t!("n/a", "n/d"), t.faint),
    };
    let text = if side.text.is_empty() { word.to_string() } else { format!("{word} · {}", side.text) };
    div().flex().items_center().gap_2().child(dot(color)).child(div().min_w_0().child(text))
}

/// Which 3CS check matches which Lighthouse audit.
fn equivalences(t: &Theme) -> Div {
    let pairs = lighthouse::pairs();
    let mut all = card(t, t!("3CS and Lighthouse: what matches what", "3CS et Lighthouse : les équivalences")).child(div().text_sm().text_color(t.muted).child(t!(
        "Both score the same five categories from 0 to 100, but with their own checks and weights, so the totals can differ. 3CS also averages them into an overall score; Lighthouse doesn't. Green starts at 90 for both; red is below 60 for 3CS and below 50 for Lighthouse.",
        "Les deux notent les cinq mêmes catégories de 0 à 100, mais avec leurs propres contrôles et poids : les totaux peuvent différer. 3CS en fait aussi une moyenne globale, pas Lighthouse. Le vert commence à 90 pour les deux ; le rouge est sous 60 pour 3CS et sous 50 pour Lighthouse."
    )));
    for name in CATEGORY_ORDER {
        all = all.child(
            div()
                .flex()
                .flex_col()
                .child(div().mt_2().mb_1().font_family(t.display).text_size(px(17.)).child(evaluator::category_name(name)))
                .child(table_row(t, true).child(cell("3CS".into(), 1.5)).child(cell("Lighthouse".into(), 1.5)).child(cell(t!("Match", "Équivalence").into(), 0.8)).child(cell(t!("Difference", "Différence").into(), 1.8)))
                .children(pairs.iter().filter(|p| p.category == name).map(|p| {
                    let (word, color) = match p.kind {
                        Match::Same => (t!("Same", "Identique"), t.good),
                        Match::Close => (t!("Close", "Proche"), t.warn_text),
                        Match::OursOnly => (t!("3CS only", "3CS seulement"), t.faint),
                        Match::TheirsOnly => (t!("Lighthouse only", "Lighthouse seulement"), t.faint),
                    };
                    let name = |v: &str| if v.is_empty() { cell("–".into(), 1.5).text_color(t.faint) } else { cell(v.into(), 1.5).font_weight(FontWeight::SEMIBOLD) };
                    table_row(t, false)
                        .child(name(p.ours))
                        .child(name(p.theirs))
                        .child(cell(word.into(), 0.8).text_color(color).font_weight(FontWeight::SEMIBOLD))
                        .child(cell(p.note.into(), 1.8).text_color(t.muted))
                })),
        );
    }
    all
}

fn guide(t: &Theme) -> Div {
    let mut c = card(t, t!("How the score works", "Comment le score est calculé")).child(div().text_sm().text_color(t.muted).child(
        t!("The overall score is the average of five weighted categories. Critical groundwork weighs about 3×, cosmetic polish 1×, and near-misses earn half credit. Anything WebKit can't measure for a page never costs points.", "Le score global est la moyenne de cinq catégories pondérées. Les bases critiques comptent environ 3×, les finitions 1×, et les quasi-réussites rapportent la moitié des points. Ce que WebKit ne peut pas mesurer sur une page ne coûte jamais de points."),
    ));
    for (i, name) in CATEGORY_ORDER.iter().enumerate() {
        c = c.child(row(t, t.accent, evaluator::category_name(name), Some(evaluator::category_help(i).to_string()), None));
    }
    div().flex().flex_col().gap_4().child(c).child(equivalences(t))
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
                0..=59 => t!("Audited just now", "Audité à l'instant").into(),
                60..=3599 => tf!("Audited {} min ago", "Audité il y a {} min", secs / 60),
                3600..=86_399 => tf!("Audited {} h ago", "Audité il y a {} h", secs / 3600),
                86_400..=172_799 => t!("Audited yesterday", "Audité hier").into(),
                _ => tf!("Audited {} days ago", "Audité il y a {} jours", secs / 86_400),
            }
        }
    }
}
