//! The lightweight engine (Windows): no web view, just HTTP and the HTML itself.
//!
//! It fetches the page once, parses it with a small built-in parser and reproduces the
//! audit script's report from the markup, headers, robots.txt, sitemap and internal links.
//! Anything that needs a rendered page (paint timings, contrast, tap-target sizes, scripts'
//! own requests and cookies) is listed in `unmeasured`: the evaluator leaves those checks out
//! of the score instead of passing or failing them.
//! Definitions follow the audit script line by line; keep them in step with it.

pub mod html;

#[allow(dead_code)]
mod tables {
    include!(concat!(env!("OUT_DIR"), "/trackers.rs"));
}

use std::{
    collections::{HashMap, HashSet},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicU8, AtomicUsize, Ordering},
    },
    time::{Duration, Instant},
};

use futures::channel::oneshot;
use serde_json::{Map, Value, json};
use url::Url;

use html::Doc;

/// Fields the static engine can't observe. Dotted names point inside `extras`.
pub const UNMEASURED: &[&str] = &[
    "loadMS",
    "transferKB",
    "lowContrastText",
    "smallTapTargets",
    "localStorageKeys",
    "extras.hints.belowEager",
    "extras.hints.aboveLazy",
    "extras.hints.iframesEager",
    "extras.hints.videosEager",
];

/// Same interface as the WebKit worker, so the window drives either engine the same way.
pub struct Worker {
    progress: Arc<AtomicU8>,
    done: Arc<AtomicBool>,
    result: Arc<Mutex<Option<Result<String, String>>>>,
    cancelled: Arc<AtomicBool>,
}

impl Worker {
    /// No settling time needed: there's no page rendering to wait for.
    pub const SETTLE_MS: u64 = 0;

    #[cfg(not(target_os = "macos"))]
    pub fn settle_ms(&self) -> u64 {
        Self::SETTLE_MS
    }

    pub fn load(url: &str) -> Result<Self, String> {
        let target = Url::parse(url).map_err(|_| format!("Not a valid address: {url}"))?;
        let w = Worker {
            progress: Arc::default(),
            done: Arc::default(),
            result: Arc::default(),
            cancelled: Arc::default(),
        };
        let (progress, done, result, cancelled) = (w.progress.clone(), w.done.clone(), w.result.clone(), w.cancelled.clone());
        std::thread::Builder::new()
            .name("3cs-audit-fetch".into())
            .spawn(move || {
                let outcome = audit(&target, &progress, &cancelled);
                *result.lock().unwrap() = Some(outcome);
                done.store(true, Ordering::Release);
            })
            .map_err(|e| tf!("Couldn't start the audit: {e}", "Impossible de lancer l'audit : {e}"))?;
        Ok(w)
    }

    pub fn is_loading(&self) -> bool {
        !self.done.load(Ordering::Acquire)
    }

    pub fn progress(&self) -> f64 {
        self.progress.load(Ordering::Relaxed) as f64 / 100.0
    }

    pub fn run_audit(&self) -> oneshot::Receiver<Result<String, String>> {
        let (tx, rx) = oneshot::channel();
        let outcome = self.result.lock().unwrap().take().unwrap_or_else(|| Err(t!("The audit didn't finish in time.", "L'audit ne s'est pas terminé à temps.").into()));
        let _ = tx.send(outcome);
        rx
    }
}

impl Drop for Worker {
    fn drop(&mut self) {
        self.cancelled.store(true, Ordering::Relaxed);
    }
}

// ---------------------------------------------------------------------------------------------
// Fetching

struct Page {
    url: Url,
    status: u16,
    redirected: bool,
    headers: Vec<(String, String)>,
    body: String,
    ttfb_ms: Option<i64>,
    html_bytes: usize,
}

impl Page {
    fn header(&self, name: &str) -> String {
        self.headers.iter().find(|(k, _)| k.eq_ignore_ascii_case(name)).map(|(_, v)| v.clone()).unwrap_or_default()
    }
}

struct Probe {
    status: u16,
    url: Url,
    redirected: bool,
    content_type: String,
    body: String,
}

/// GET or HEAD with a per-request timeout; `None` when the request failed outright.
fn probe(agent: &ureq::Agent, url: &Url, head: bool, timeout_ms: u64, read_body: bool) -> Option<Probe> {
    use ureq::ResponseExt as _;
    let timeout = Some(Duration::from_millis(timeout_ms));
    let resp = if head {
        agent.head(url.as_str()).config().timeout_global(timeout).build().call()
    } else {
        agent.get(url.as_str()).config().timeout_global(timeout).build().call()
    };
    let mut resp = resp.ok()?;
    let final_url = Url::parse(&resp.get_uri().to_string()).unwrap_or_else(|_| url.clone());
    let content_type = resp.headers().get("content-type").and_then(|v| v.to_str().ok()).unwrap_or("").to_string();
    let body = if read_body && !head {
        resp.body_mut().with_config().limit(5 << 20).lossy_utf8(true).read_to_string().unwrap_or_default()
    } else {
        String::new()
    };
    Some(Probe { status: resp.status().as_u16(), redirected: final_url.as_str() != url.as_str(), url: final_url, content_type, body })
}

fn fetch_page(agent: &ureq::Agent, url: &Url) -> Result<Page, String> {
    use ureq::ResponseExt as _;
    if url.scheme() == "file" {
        let path = url.to_file_path().map_err(|_| t!("Not a local file", "Pas un fichier local").to_string())?;
        let bytes = std::fs::read(&path).map_err(|e| format!("Couldn't read {}: {e}", path.display()))?;
        return Ok(Page {
            url: url.clone(),
            status: 200,
            redirected: false,
            headers: vec![],
            html_bytes: bytes.len(),
            body: decode_html(&bytes, ""),
            ttfb_ms: None,
        });
    }
    let started = Instant::now();
    let mut resp = agent
        .get(url.as_str())
        .header("Accept", "text/html,application/xhtml+xml;q=0.9,*/*;q=0.8")
        .call()
        .map_err(|e| tf!("Couldn't load the page: {e}", "Impossible de charger la page : {e}"))?;
    let ttfb = started.elapsed().as_millis() as i64;
    let final_url = Url::parse(&resp.get_uri().to_string()).unwrap_or_else(|_| url.clone());
    let headers = resp
        .headers()
        .iter()
        .map(|(k, v)| (k.as_str().to_string(), String::from_utf8_lossy(v.as_bytes()).into_owned()))
        .collect::<Vec<_>>();
    let bytes = resp.body_mut().with_config().limit(20 << 20).read_to_vec().map_err(|e| tf!("Couldn't read the page: {e}", "Impossible de lire la page : {e}"))?;
    let content_type = resp.headers().get("content-type").and_then(|v| v.to_str().ok()).unwrap_or("").to_string();
    Ok(Page {
        redirected: final_url.as_str() != url.as_str(),
        url: final_url,
        status: resp.status().as_u16(),
        headers,
        html_bytes: bytes.len(),
        body: decode_html(&bytes, &content_type),
        ttfb_ms: Some(ttfb),
    })
}

/// Page bytes as text. Valid UTF-8 is taken as is; otherwise, pages that declare a Western
/// charset or none at all (mostly old ones) are read as windows-1252, as browsers do. Other
/// charsets aren't supported and keep replacement characters.
fn decode_html(bytes: &[u8], content_type: &str) -> String {
    if let Ok(text) = std::str::from_utf8(bytes) {
        return text.to_string();
    }
    let label = |s: &str| {
        let s = s.to_ascii_lowercase();
        let rest = s.split_once("charset").map(|(_, r)| r.trim_start().trim_start_matches('=').trim_start_matches([' ', '"', '\'']).to_string());
        rest.map(|r| r.chars().take_while(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_')).collect::<String>()).filter(|r| !r.is_empty())
    };
    let head = String::from_utf8_lossy(&bytes[..bytes.len().min(4096)]).into_owned();
    let charset = label(content_type).or_else(|| label(&head)).unwrap_or_else(|| "windows-1252".into());
    if !matches!(charset.as_str(), "windows-1252" | "cp1252" | "iso-8859-1" | "iso8859-1" | "latin1" | "iso-8859-15" | "us-ascii" | "ascii") {
        return String::from_utf8_lossy(bytes).into_owned();
    }
    const HIGH: [char; 32] = [
        '€', '\u{81}', '‚', 'ƒ', '„', '…', '†', '‡', 'ˆ', '‰', 'Š', '‹', 'Œ', '\u{8d}', 'Ž', '\u{8f}', '\u{90}', '‘', '’', '“', '”', '•', '–', '—',
        '˜', '™', 'š', '›', 'œ', '\u{9d}', 'ž', 'Ÿ',
    ];
    bytes.iter().map(|&b| if (0x80..0xa0).contains(&b) { HIGH[(b - 0x80) as usize] } else { b as char }).collect()
}

/// Old `<frameset>` pages are empty themselves: the same-site frames' contents are moved into
/// one body, as `assets/frames.js` does for WebKit. Returns the report's `frameset` entry.
fn merge_frames(agent: &ureq::Agent, doc: &mut Doc, page: &mut Page, cancelled: &AtomicBool) -> Option<Value> {
    const MAX_FRAMES: usize = 12;
    let set = doc.first("frameset")?;
    let list = |d: &Doc, base: &Url| -> Vec<(Option<Url>, String)> {
        d.tagged(&["frame"]).map(|f| (d.val(f, "src").and_then(|s| base.join(s).ok()), d.val(f, "name").unwrap_or("frame").to_string())).collect()
    };
    let mut todo: std::collections::VecDeque<_> = list(doc, &page.url).into_iter().collect();
    // The frameset becomes the page's body; its tags stay counted as deprecated markup.
    doc.els[set].kids.clear();
    doc.els[set].tag = "body".into();
    let (mut total, mut read) = (todo.len(), 0);
    let (mut main, mut most) = (String::new(), 0);
    let mut seen = HashSet::new();
    while let Some((src, name)) = todo.pop_front() {
        let Some(src) = src.filter(|u| origin(u) == origin(&page.url)) else { continue };
        if seen.len() >= MAX_FRAMES || cancelled.load(Ordering::Relaxed) || !seen.insert(src.to_string()) {
            continue;
        }
        let Ok(frame) = fetch_page(agent, &src) else { continue };
        if origin(&frame.url) != origin(&page.url) {
            continue;
        }
        read += 1;
        page.html_bytes += frame.html_bytes;
        let inner = Doc::parse(&frame.body);
        if inner.first("frameset").is_some() {
            let more = list(&inner, &frame.url);
            total += more.len();
            todo.extend(more);
            continue;
        }
        let class = format!("frame-{}", name.replace(|c: char| !c.is_alphanumeric() && c != '-' && c != '_', "-"));
        let id = doc.els.len();
        doc.els.push(html::El { tag: "div".into(), attrs: vec![("class".into(), class)], parent: set, kids: vec![], in_head: false });
        doc.els[set].kids.push(html::Kid::El(id));
        doc.graft(id, &inner, &frame.url);
        let size = squash(&doc.inner_text(id)).len();
        if main.is_empty() || size > most {
            (main, most) = (frame.url.to_string(), size);
        }
    }
    Some(json!({ "frames": total, "read": read, "main": main }))
}

// ---------------------------------------------------------------------------------------------
// Helpers mirroring the script's JS idioms

fn round1(x: f64) -> f64 {
    (x * 10.0).round() / 10.0
}
fn kb1(bytes: usize) -> f64 {
    round1(bytes as f64 / 1024.0)
}
/// `.trim().replace(/\s+/g, ' ')`
fn squash(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}
fn clip(s: &str, n: usize) -> String {
    s.chars().take(n).collect()
}
/// JS truthiness of `getAttribute(name)`: present and non-empty.
fn truthy(d: &Doc, e: usize, name: &str) -> bool {
    d.attr(e, name).is_some_and(|v| !v.is_empty())
}
fn attr_is(d: &Doc, e: usize, name: &str, value: &str) -> bool {
    d.attr(e, name).is_some_and(|v| v.eq_ignore_ascii_case(value))
}
fn rel_has(d: &Doc, e: usize, token: &str) -> bool {
    d.attr(e, "rel").is_some_and(|v| v.split_ascii_whitespace().any(|t| t.eq_ignore_ascii_case(token)))
}
fn input_type(d: &Doc, e: usize) -> String {
    d.attr(e, "type").unwrap_or("").trim().to_ascii_lowercase()
}
fn is_hidden_input(d: &Doc, e: usize) -> bool {
    d.is(e, &["input"]) && input_type(d, e) == "hidden"
}
fn meta_named(d: &Doc, name: &str) -> Option<usize> {
    d.tagged(&["meta"]).find(|&m| attr_is(d, m, "name", name))
}
/// What the JSON-LD analyser needs (the WebKit engine collects the same with `jsonld::COLLECT_JS`).
fn json_ld(d: &Doc, blocks: &[usize], resolve: &dyn Fn(&str) -> Option<Url>, body: usize) -> Value {
    let clip = |s: String, n: usize| if s.len() > n { s.chars().take(n).collect() } else { s };
    let prop = |p: &str| {
        d.tagged(&["meta"])
            .find(|&m| d.attr(m, "property").is_some_and(|v| v.eq_ignore_ascii_case(p)))
            .and_then(|m| d.attr(m, "content"))
            .unwrap_or("")
            .trim()
            .to_string()
    };
    let abs = |u: &str| if u.is_empty() { String::new() } else { resolve(u).map(|u| u.to_string()).unwrap_or_default() };
    let mut microdata: Vec<String> = Vec::new();
    for e in d.all().filter(|&e| d.has(e, "itemscope") && d.has(e, "itemtype")) {
        if d.ancestors(e).any(|a| d.has(a, "itemscope")) {
            continue;
        }
        let t = d.attr(e, "itemtype").unwrap_or("").split_whitespace().next().unwrap_or("");
        let t = t.trim_start_matches("https://").trim_start_matches("http://").trim_start_matches("www.").trim_start_matches("schema.org/").to_string();
        if !t.is_empty() && !microdata.contains(&t) && microdata.len() < 20 {
            microdata.push(t);
        }
    }
    let icon = d
        .tagged(&["link"])
        .find(|&l| rel_has(d, l, "apple-touch-icon"))
        .or_else(|| d.tagged(&["link"]).find(|&l| rel_has(d, l, "icon")))
        .and_then(|l| d.attr(l, "href"))
        .unwrap_or("");
    let crumb = |v: Option<&str>| v.is_some_and(|v| v.to_lowercase().contains("breadcrumb"));
    let text = d.inner_text(body).split_whitespace().collect::<Vec<_>>().join(" ");
    json!({
        "blocks": blocks.iter().take(40).map(|&s| json!({ "text": clip(d.text_content(s), 200_000) })).collect::<Vec<_>>(),
        "microdata": microdata,
        "rdfa": d.all().filter(|&e| d.has(e, "typeof")).count(),
        "page": {
            "ogType": prop("og:type"),
            "ogTitle": prop("og:title"),
            "ogSiteName": prop("og:site_name"),
            "ogImage": abs(&prop("og:image")),
            "published": prop("article:published_time"),
            "modified": prop("article:modified_time"),
            "price": Some(prop("product:price:amount")).filter(|p| !p.is_empty()).unwrap_or_else(|| prop("og:price:amount")),
            "currency": Some(prop("product:price:currency")).filter(|p| !p.is_empty()).unwrap_or_else(|| prop("og:price:currency")),
            "icon": abs(icon),
            "breadcrumbNav": d.all().any(|e| crumb(d.attr(e, "aria-label")) || crumb(d.attr(e, "class")) || crumb(d.attr(e, "id"))),
            "text": clip(text, 80_000),
        },
    })
}

fn meta_content(d: &Doc, name: &str) -> String {
    meta_named(d, name).and_then(|m| d.attr(m, "content")).unwrap_or("").to_string()
}
fn hostname(u: &Url) -> String {
    u.host_str().unwrap_or("").to_string()
}
fn origin(u: &Url) -> String {
    u.origin().ascii_serialization()
}
fn search(u: &Url) -> String {
    match u.query() {
        Some(q) if !q.is_empty() => format!("?{q}"),
        _ => String::new(),
    }
}
/// `el.labels` is non-empty: a `<label for=id>` or an enclosing `<label>`.
fn has_label(d: &Doc, e: usize, label_for: &HashSet<String>) -> bool {
    if !d.is(e, &["input", "select", "textarea", "button", "meter", "output", "progress"]) || is_hidden_input(d, e) {
        return false;
    }
    d.attr(e, "id").is_some_and(|id| !id.is_empty() && label_for.contains(id)) || d.ancestors(e).any(|a| d.is(a, &["label"]))
}
/// Element-level findings for the Accessibility view, the audit script's `addIssue` calls
/// without the contrast ones (those need rendered colours) and without screenshots.
fn a11y_issues(d: &Doc, label_for: &HashSet<String>) -> Vec<Value> {
    // `describe()`: up to three levels of tag#id / tag.class, stopping at an id.
    let describe = |e: usize| {
        let mut parts = Vec::new();
        for n in std::iter::once(e).chain(d.ancestors(e)).filter(|&n| !d.els[n].tag.starts_with('#')).take(3) {
            let tag = d.els[n].tag.clone();
            if let Some(id) = d.attr(n, "id").filter(|i| !i.is_empty()) {
                parts.insert(0, format!("{tag}#{id}"));
                break;
            }
            let cls: Vec<&str> = d.attr(n, "class").unwrap_or("").split_whitespace().filter(|c| !c.starts_with(|ch: char| ch.is_ascii_digit())).take(2).collect();
            parts.insert(0, if cls.is_empty() { tag } else { format!("{tag}.{}", cls.join(".")) });
        }
        parts.join(" > ")
    };
    // The script skips invisible elements; statically only hidden markup can be told apart.
    let visible = |e: usize| {
        !std::iter::once(e).chain(d.ancestors(e)).any(|n| {
            d.has(n, "hidden") || d.attr(n, "style").is_some_and(|s| {
                let s = s.replace(' ', "").to_lowercase();
                s.contains("display:none") || s.contains("visibility:hidden")
            })
        }) && !d.ancestors(e).any(|n| d.is(n, &["template", "noscript"]))
    };
    let acc_name = |e: usize| {
        truthy(d, e, "aria-label")
            || d.has(e, "aria-labelledby")
            || truthy(d, e, "title")
            || !d.text_content(e).trim().is_empty()
            || has_img_alt(d, e, true)
            || d.has_descendant(e, |c| d.is(c, &["title"]) && d.ancestors(c).any(|a| d.is(a, &["svg"])))
    };
    let snippet = |s: &str| s.chars().take(80).collect::<String>();
    let mut out = Vec::new();
    let mut take = |list: Vec<usize>, f: &dyn Fn(usize) -> Value| {
        for e in list.into_iter().filter(|&e| visible(e)).take(4) {
            if out.len() >= 30 {
                return;
            }
            let mut v = f(e);
            v["sel"] = json!(describe(e));
            v["shot"] = json!(out.len());
            out.push(v);
        }
    };
    take(d.tagged(&["img"]).filter(|&i| !d.has(i, "alt")).collect(), &|i| {
        let src = d.attr(i, "src").unwrap_or("");
        json!({ "kind": "alt", "label": "Image without alt text", "text": snippet(src.rsplit('/').next().unwrap_or("")), "detail": "Add alt=\"…\" describing the image, or alt=\"\" if it is decorative." })
    });
    take(d.all().filter(|&b| (d.is(b, &["button"]) || d.attr(b, "role") == Some("button")) && !acc_name(b)).collect(), &|_| {
        json!({ "kind": "name", "label": "Button without a name", "text": "", "detail": "Screen readers announce just \"button\". Add visible text or aria-label." })
    });
    take(d.tagged(&["a"]).filter(|&a| d.has(a, "href") && !acc_name(a)).collect(), &|a| {
        json!({ "kind": "name", "label": "Link without a name", "text": snippet(d.attr(a, "href").unwrap_or("")), "detail": "Screen readers announce just \"link\". Add text, aria-label, or alt text on the image inside." })
    });
    take(
        d.all()
            .filter(|&f| {
                let field = d.is(f, &["select", "textarea"])
                    || (d.is(f, &["input"]) && !matches!(d.attr(f, "type").unwrap_or("").to_lowercase().as_str(), "hidden" | "submit" | "button" | "image"));
                field && !has_label(d, f, label_for) && !d.has(f, "aria-label") && !d.has(f, "aria-labelledby") && !d.has(f, "title")
            })
            .collect(),
        &|f| {
            let text = d.attr(f, "placeholder").or(d.attr(f, "name")).unwrap_or("");
            json!({ "kind": "label", "label": "Form field without a label", "text": text, "detail": "A placeholder is not a label. Add a <label for> or aria-label." })
        },
    );
    out
}

fn has_img_alt(d: &Doc, e: usize, non_empty: bool) -> bool {
    d.has_descendant(e, |c| d.is(c, &["img"]) && d.attr(c, "alt").is_some_and(|a| !non_empty || !a.is_empty()))
}
fn percent_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' && i + 2 < b.len() + 0 && i + 2 <= b.len() - 1 {
            if let Ok(v) = u8::from_str_radix(&s[i + 1..i + 3], 16) {
                out.push(v);
                i += 3;
                continue;
            }
        }
        out.push(b[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// `/^(?:click here|here|read more|learn more)$/i`
fn generic_anchor(text: &str) -> bool {
    matches!(text.to_lowercase().as_str(), "click here" | "here" | "read more" | "learn more")
}
fn generic_internal_anchor(text: &str) -> bool {
    matches!(
        text.to_lowercase().as_str(),
        "click here" | "here" | "read more" | "learn more" | "more" | "lire la suite" | "en savoir plus" | "cliquez ici" | "ici"
    )
}
/// The script's `placeholderAlt` pattern.
fn placeholder_alt(alt: &str) -> bool {
    let a = alt.trim().to_lowercase();
    if a.is_empty() {
        return false;
    }
    let digits = |s: &str| !s.is_empty() && s.bytes().all(|c| c.is_ascii_digit());
    let word = matches!(a.as_str(), "image" | "img" | "photo" | "picture" | "graphic" | "icon" | "logo" | "untitled")
        || a.strip_prefix("dsc").is_some_and(|r| r.bytes().all(|c| c.is_ascii_digit() || c == b'_'))
        || a.strip_prefix("img").is_some_and(|r| digits(r.strip_prefix(['_', '-']).unwrap_or(r)));
    let ext = [".png", ".jpg", ".jpeg", ".gif", ".webp", ".svg", ".avif"].iter().any(|x| a.ends_with(x));
    word || ext
}

// Keyword helpers (`tokens`, `stem`, `good`).
const ELISIONS: &[&str] = &["l", "d", "j", "m", "t", "s", "n", "c", "qu", "jusqu", "lorsqu", "puisqu", "quelqu"];
fn tokens(text: &str) -> Vec<String> {
    let lower = text.to_lowercase();
    let mut out = Vec::new();
    let mut cur = String::new();
    let flush = |cur: &mut String, out: &mut Vec<String>| {
        if cur.is_empty() {
            return;
        }
        let mut w = std::mem::take(cur);
        for p in ELISIONS {
            if let Some(rest) = w.strip_prefix(p) {
                if let Some(rest) = rest.strip_prefix(['\'', '’']) {
                    w = rest.to_string();
                    break;
                }
            }
        }
        for suffix in ["'s", "’s"] {
            if let Some(stripped) = w.strip_suffix(suffix) {
                w = stripped.to_string();
                break;
            }
        }
        let w = w.trim_matches(['-', '\'', '’']).to_string();
        if !w.is_empty() {
            out.push(w);
        }
    };
    for c in lower.chars() {
        if c.is_alphanumeric() || (!cur.is_empty() && matches!(c, '\'' | '’' | '-')) {
            cur.push(c);
        } else {
            flush(&mut cur, &mut out);
        }
    }
    flush(&mut cur, &mut out);
    out
}
fn stem(w: &str) -> String {
    let len = |s: &str| s.chars().count();
    let mut s = w.to_string();
    if len(&s) <= 3 {
        return s;
    }
    if s.ends_with("eaux") {
        s.pop();
    } else if s.ends_with("aux") && len(&s) > 4 {
        s.truncate(s.len() - 3);
        s.push_str("al");
    } else if s.ends_with("ies") && len(&s) > 4 {
        s.truncate(s.len() - 3);
        s.push('y');
    } else if (s.ends_with("ing") || s.ends_with("ment")) && len(&s) > 6 {
        let cut = if s.ends_with("ment") { 4 } else { 3 };
        s.truncate(s.len() - cut);
    } else if s.ends_with("ed") && len(&s) > 5 {
        s.truncate(s.len() - 2);
    } else if (s.ends_with('s') || s.ends_with('x')) && !(s.ends_with("ss") || s.ends_with("us")) {
        s.pop();
    }
    if s.ends_with('e') && len(&s) > 4 {
        s.pop();
    }
    s
}

/// Insertion-ordered counter (JS objects keep insertion order; `sort` is stable).
#[derive(Default)]
struct Tally {
    order: Vec<(String, i64, Vec<(String, i64)>)>,
    index: HashMap<String, usize>,
}
impl Tally {
    fn bump(&mut self, key: String, form: &str) {
        let idx = *self.index.entry(key.clone()).or_insert_with(|| {
            self.order.push((key, 0, vec![]));
            self.order.len() - 1
        });
        let entry = &mut self.order[idx];
        entry.1 += 1;
        match entry.2.iter_mut().find(|(f, _)| f == form) {
            Some(f) => f.1 += 1,
            None => entry.2.push((form.to_string(), 1)),
        }
    }
    fn top(&self, limit: usize, total: usize) -> Vec<Value> {
        let mut rows: Vec<_> = self.order.iter().filter(|e| e.1 >= 2).collect();
        rows.sort_by(|a, b| b.1.cmp(&a.1));
        rows.into_iter()
            .take(limit)
            .map(|(stem, n, forms)| {
                let mut forms = forms.clone();
                forms.sort_by(|a, b| b.1.cmp(&a.1));
                json!({ "k": forms[0].0, "s": stem, "n": n, "p": round1(*n as f64 / total as f64 * 100.0) })
            })
            .collect()
    }
}

// ---------------------------------------------------------------------------------------------
// The audit

fn audit(target: &Url, progress: &AtomicU8, cancelled: &AtomicBool) -> Result<String, String> {
    let started = Instant::now();
    let agent = crate::net::agent(Duration::from_secs(30));
    progress.store(5, Ordering::Relaxed);
    let mut page = fetch_page(&agent, target)?;
    if cancelled.load(Ordering::Relaxed) {
        return Err(t!("Stopped.", "Arrêté.").into());
    }
    progress.store(40, Ordering::Relaxed);
    let mut doc = Doc::parse(&page.body);
    let frameset = merge_frames(&agent, &mut doc, &mut page, cancelled);
    let mut report = measure(&doc, &page);
    if let Some(f) = frameset {
        report["deprecatedElements"] = json!(report["deprecatedElements"].as_i64().unwrap_or(0) + 1);
        report["resources"] = json!(report["resources"].as_i64().unwrap_or(0) + f["read"].as_i64().unwrap_or(0));
        report.insert("frameset".into(), f);
    }
    progress.store(50, Ordering::Relaxed);
    let res: Vec<(String, String)> = report
        .remove("_res")
        .and_then(|v| serde_json::from_value::<Vec<(String, String)>>(v).ok())
        .unwrap_or_default();
    if matches!(page.url.scheme(), "http" | "https") {
        let m = measure_resources(&agent, &res, page.html_bytes, started, cancelled);
        report.insert("transferKB".into(), json!((m.bytes as f64 / 1024.0).round() as i64));
        report.insert("loadMS".into(), json!(m.load_ms));
        report.insert("unmeasured".into(), json!(UNMEASURED.iter().filter(|k| !matches!(**k, "loadMS" | "transferKB")).collect::<Vec<_>>()));
        if let Some(Value::Object(b)) = report.get_mut("resourceBreakdown") {
            for (kind, kb) in m.kb_by_kind {
                if let Some(e) = b.get_mut(&kind) {
                    e["kb"] = json!(round1(kb));
                }
            }
        }
    }
    progress.store(55, Ordering::Relaxed);
    let extras = network_extras(&agent, &doc, &page, &report, progress, cancelled);
    report.insert("extras".into(), extras);
    progress.store(100, Ordering::Relaxed);
    Ok(Value::Object(report).to_string())
}

struct ResourceTotals {
    /// Bytes on the wire for the page and everything the markup references.
    bytes: usize,
    /// Milliseconds from the first request until the last referenced resource arrived.
    load_ms: i64,
    kb_by_kind: Vec<(String, f64)>,
}

/// Downloads what the markup references (8 at a time, like a browser's connection pool) to get a
/// real transfer size and network load time without rendering. Script execution and
/// resources requested by scripts are not included, so this is a floor, not a render time.
fn measure_resources(agent: &ureq::Agent, res: &[(String, String)], html_bytes: usize, started: Instant, cancelled: &AtomicBool) -> ResourceTotals {
    const MAX_RESOURCES: usize = 150;
    let list: Vec<&(String, String)> = res.iter().take(MAX_RESOURCES).collect();
    let next = AtomicUsize::new(0);
    let sizes: Mutex<Vec<(usize, usize)>> = Mutex::new(Vec::new());
    let deadline = Instant::now() + Duration::from_secs(20);
    std::thread::scope(|scope| {
        for _ in 0..8.min(list.len()) {
            scope.spawn(|| {
                loop {
                    let i = next.fetch_add(1, Ordering::Relaxed);
                    if i >= list.len() || cancelled.load(Ordering::Relaxed) || Instant::now() > deadline {
                        return;
                    }
                    let Ok(mut resp) = agent.get(&list[i].0).config().timeout_global(Some(Duration::from_secs(15))).build().call() else { continue };
                    if resp.status().as_u16() >= 400 {
                        continue;
                    }
                    let advertised = resp.headers().get("content-length").and_then(|v| v.to_str().ok()).and_then(|v| v.parse::<usize>().ok());
                    let Ok(body) = resp.body_mut().with_config().limit(10 << 20).read_to_vec() else { continue };
                    sizes.lock().unwrap().push((i, advertised.unwrap_or(body.len())));
                }
            });
        }
    });
    let sizes = sizes.into_inner().unwrap_or_default();
    let mut kinds: Vec<(String, f64)> = Vec::new();
    let mut bytes = html_bytes;
    for (i, n) in sizes {
        bytes += n;
        let kind = &list[i].1;
        match kinds.iter_mut().find(|k| &k.0 == kind) {
            Some(k) => k.1 += n as f64 / 1024.0,
            None => kinds.push((kind.clone(), n as f64 / 1024.0)),
        }
    }
    ResourceTotals { bytes, load_ms: started.elapsed().as_millis() as i64, kb_by_kind: kinds }
}

fn measure(d: &Doc, page: &Page) -> Map<String, Value> {
    let loc = &page.url;
    let base = d
        .tagged(&["base"])
        .find_map(|b| d.attr(b, "href"))
        .and_then(|h| loc.join(h).ok())
        .unwrap_or_else(|| loc.clone());
    let resolve = |raw: &str| base.join(raw.trim()).ok();
    let body = d.first("body").unwrap_or(0);
    let images: Vec<usize> = d.tagged(&["img"]).collect();
    let links: Vec<usize> = d.all().filter(|&e| d.is(e, &["a", "area"]) && d.has(e, "href")).collect();
    let anchors: Vec<usize> = d.tagged(&["a"]).filter(|&a| d.has(a, "href")).collect();
    let label_for: HashSet<String> = d.tagged(&["label"]).filter_map(|l| d.attr(l, "for").map(str::to_string)).collect();
    let ld_json: Vec<usize> = d.tagged(&["script"]).filter(|&s| d.attr(s, "type") == Some("application/ld+json")).collect();
    let viewport = meta_content(d, "viewport");
    let robots_meta = meta_content(d, "robots");
    let title = squash(&d.first("title").map(|t| d.text_content(t)).unwrap_or_default());
    let description = meta_content(d, "description").trim().to_string();
    let is_https = loc.scheme() == "https";
    let html_el = d.first("html");

    let mut r = Map::new();
    let mut set = |k: &str, v: Value| {
        r.insert(k.to_string(), v);
    };

    // ---- seoIntel ----
    let host = hostname(loc).trim_start_matches("www.").to_string();
    let page_key = format!("{}{}", origin(loc), loc.path());
    struct Link {
        u: String,
        h: String,
        t: String,
        nf: bool,
        sp: bool,
        ugc: bool,
        r: &'static str,
        d: i64,
        q: bool,
    }
    let skip_scheme = |raw: &str| {
        let l = raw.to_ascii_lowercase();
        ["javascript:", "mailto:", "tel:", "sms:", "data:"].iter().any(|p| l.starts_with(p))
    };
    let (mut internal, mut external) = (Vec::<Link>::new(), Vec::<Link>::new());
    for &a in &anchors {
        let raw = d.attr(a, "href").unwrap_or("");
        if raw.is_empty() || raw.starts_with('#') || skip_scheme(raw) {
            continue;
        }
        let Some(u) = resolve(raw) else { continue };
        if !matches!(u.scheme(), "http" | "https") {
            continue;
        }
        let rel = d.attr(a, "rel").unwrap_or("").to_lowercase();
        let text = squash(&d.text_content(a));
        let text = if !text.is_empty() {
            text
        } else if truthy(d, a, "aria-label") {
            d.attr(a, "aria-label").unwrap().to_string()
        } else {
            d.descendants(a).into_iter().find(|&c| d.is(c, &["img"]) && d.has(c, "alt")).and_then(|c| d.attr(c, "alt")).unwrap_or("").to_string()
        };
        let h = hostname(&u).trim_start_matches("www.").to_string();
        let region = if d.closest(a, |e| d.is(e, &["nav"]) || d.role(e) == "navigation").is_some() {
            "nav"
        } else if d.closest(a, |e| d.is(e, &["footer"])).is_some() {
            "footer"
        } else if d.closest(a, |e| d.is(e, &["header"])).is_some() {
            "header"
        } else if d.closest(a, |e| d.is(e, &["aside"])).is_some() {
            "aside"
        } else {
            "content"
        };
        let link = Link {
            u: format!("{}{}{}", origin(&u), u.path(), search(&u)),
            t: clip(&text, 80),
            nf: rel.contains("nofollow"),
            sp: rel.contains("sponsored"),
            ugc: rel.split(|c: char| !c.is_alphanumeric()).any(|w| w == "ugc"),
            r: region,
            d: u.path().split('/').filter(|s| !s.is_empty()).count() as i64,
            q: !search(&u).is_empty(),
            h: h.clone(),
        };
        if h == host || h.ends_with(&format!(".{host}")) { internal.push(link) } else { external.push(link) }
    }
    let tally = |list: &[&Link], key: &dyn Fn(&Link) -> String, sample: bool| -> Vec<Value> {
        let mut order: Vec<(String, i64, String)> = Vec::new();
        let mut index: HashMap<String, usize> = HashMap::new();
        for e in list {
            let k = key(e);
            let i = *index.entry(k.clone()).or_insert_with(|| {
                order.push((k, 0, if sample { e.t.clone() } else { String::new() }));
                order.len() - 1
            });
            order[i].1 += 1;
            if sample && order[i].2.is_empty() {
                order[i].2 = e.t.clone();
            }
        }
        order.sort_by(|a, b| b.1.cmp(&a.1));
        order.into_iter().map(|(k, n, t)| json!({ "k": k, "n": n, "t": t })).collect()
    };
    let not_self: Vec<&Link> = internal.iter().filter(|e| e.u != page_key).collect();
    let internal_targets = tally(&not_self, &|e| e.u.clone(), true);
    let ext_refs: Vec<&Link> = external.iter().collect();
    let external_domains = tally(&ext_refs, &|e| e.h.clone(), false);
    let mut regions = Map::new();
    for k in ["nav", "header", "footer", "aside", "content"] {
        regions.insert(k.into(), json!(internal.iter().filter(|e| e.r == k).count()));
    }
    let breadcrumb = d.all().any(|e| {
        d.attr(e, "aria-label").is_some_and(|v| v.to_lowercase().contains("breadcrumb"))
            || d.attr(e, "class").is_some_and(|v| v.to_lowercase().contains("breadcrumb"))
            || d.attr(e, "itemtype").is_some_and(|v| v.contains("BreadcrumbList"))
    }) || ld_json.iter().any(|&s| d.text_content(s).contains("BreadcrumbList"));
    let avg_depth = if internal.is_empty() { 0.0 } else { round1(internal.iter().map(|e| e.d).sum::<i64>() as f64 / internal.len() as f64) };
    set(
        "linkIntel",
        json!({
            "internalTotal": internal.len(),
            "internalUnique": internal_targets.len(),
            "selfLinks": internal.iter().filter(|e| e.u == page_key).count(),
            "internalNofollow": internal.iter().filter(|e| e.nf).count(),
            "internalEmptyAnchors": internal.iter().filter(|e| e.t.is_empty()).count(),
            "internalGenericAnchors": internal.iter().filter(|e| generic_internal_anchor(&e.t)).count(),
            "internalQueryLinks": internal.iter().filter(|e| e.q).count(),
            "internalAvgDepth": avg_depth,
            "linksHome": internal.iter().any(|e| e.d == 0),
            "regions": regions,
            "topTargets": internal_targets.iter().take(8).collect::<Vec<_>>(),
            "breadcrumb": breadcrumb,
            "externalTotal": external.len(),
            "externalDomains": external_domains.len(),
            "externalFollowed": external.iter().filter(|e| !e.nf && !e.sp && !e.ugc).count(),
            "externalNofollow": external.iter().filter(|e| e.nf).count(),
            "externalSponsored": external.iter().filter(|e| e.sp).count(),
            "externalUgc": external.iter().filter(|e| e.ugc).count(),
            "topDomains": external_domains.iter().take(8).collect::<Vec<_>>(),
            "host": host,
        }),
    );

    // Keywords: main content when it holds ≥ 100 words, else the whole body.
    let stop: HashSet<&str> = tables::STOP_WORDS.split(' ').collect();
    let scope = d.all().find(|&e| d.is(e, &["main", "article"]) || d.role(e) == "main");
    let text = match scope {
        Some(s) if d.inner_text(s).split_whitespace().count().max(1) >= 100 => d.inner_text(s),
        _ => d.inner_text(body),
    };
    let words = tokens(&text);
    let good = |w: &str| w.chars().count() >= 3 && !stop.contains(w) && !w.bytes().all(|c| c.is_ascii_digit());
    let (mut uni, mut bi) = (Tally::default(), Tally::default());
    for (i, w) in words.iter().enumerate() {
        if good(w) {
            uni.bump(stem(w), w);
        }
        if let Some(next) = words.get(i + 1) {
            if good(w) && good(next) {
                bi.bump(format!("{} {}", stem(w), stem(next)), &format!("{w} {next}"));
            }
        }
    }
    let total = words.len().max(1);
    let top_words = uni.top(10, total);
    let top_phrases = bi.top(8, total);
    let primary = top_words.first().map(|w| w["k"].as_str().unwrap_or("").to_string()).unwrap_or_default();
    let primary_stem = top_words.first().map(|w| w["s"].as_str().unwrap_or("").to_string()).unwrap_or_default();
    let stems = |s: &str| tokens(s).iter().map(|w| stem(w)).collect::<HashSet<_>>();
    let has_primary = |s: &str| !primary.is_empty() && stems(s).contains(&primary_stem);
    let h1s: Vec<usize> = d.tagged(&["h1"]).collect();
    let h1_text = h1s.iter().map(|&h| d.text_content(h)).collect::<Vec<_>>().join(" ").to_lowercase();
    let url_words = percent_decode(loc.path()).replace(['/', '_', '.', '-'], " ");
    let first100: HashSet<String> = words.iter().take(100).map(|w| stem(w)).collect();
    let top_p = top_words.first().and_then(|w| w["p"].as_f64()).unwrap_or(0.0);
    set(
        "keywordIntel",
        json!({
            "totalWords": words.len(),
            "metaKeywords": meta_content(d, "keywords").trim(),
            "topWords": top_words,
            "topPhrases": top_phrases,
            "primary": primary,
            "inTitle": has_primary(&title),
            "inH1": has_primary(&h1_text),
            "inDescription": has_primary(&description),
            "inUrl": has_primary(&url_words),
            "inFirst100": !primary.is_empty() && first100.contains(&primary_stem),
            "stuffed": words.len() >= 100 && top_p > 4.5,
        }),
    );
    let headings: Vec<(i64, String)> = d
        .tagged(&["h1", "h2", "h3", "h4", "h5", "h6"])
        .map(|h| (d.els[h].tag[1..].parse().unwrap_or(1), clip(&squash(&d.text_content(h)), 90)))
        .filter(|h| !h.1.is_empty())
        .collect();
    let mut seen = HashSet::new();
    let duplicate_headings = headings.iter().filter(|h| !seen.insert(h.1.to_lowercase())).count();
    set("outline", json!(headings.iter().take(60).map(|(l, t)| json!({ "l": l, "t": t })).collect::<Vec<_>>()));
    set("outlineTotal", json!(headings.len()));
    set("duplicateHeadings", json!(duplicate_headings));
    set("firstHeadingIsH1", json!(headings.first().is_some_and(|h| h.0 == 1)));

    // ---- page basics ----
    set("url", json!(loc.as_str()));
    set("title", json!(title));
    set("description", json!(description));
    let canonical = d.tagged(&["link"]).find(|&l| attr_is(d, l, "rel", "canonical"));
    set("canonical", json!(canonical.and_then(|l| d.attr(l, "href")).and_then(resolve).map(|u| u.to_string()).unwrap_or_default()));
    set("robots", json!(robots_meta));
    set("viewport", json!(viewport));
    set("lang", json!(html_el.and_then(|h| d.attr(h, "lang")).unwrap_or("")));
    let charset = d
        .tagged(&["meta"])
        .find_map(|m| d.attr(m, "charset").map(str::to_string))
        .or_else(|| page.header("content-type").split("charset=").nth(1).map(|c| c.trim().to_string()))
        .unwrap_or_else(|| "UTF-8".into())
        .to_uppercase();
    set("charset", json!(charset));
    set("https", json!(is_https));
    let rm = robots_meta.to_lowercase();
    set("noindex", json!(rm.split([',', ' ', '\t', '\n']).any(|t| t == "noindex")));
    set("h1", json!(h1s.iter().map(|&h| d.text_content(h).trim().to_string()).filter(|t| !t.is_empty()).collect::<Vec<_>>()));
    set("headings", json!(d.tagged(&["h1", "h2", "h3", "h4", "h5", "h6"]).map(|h| d.els[h].tag[1..].parse::<i64>().unwrap_or(1)).collect::<Vec<_>>()));
    set("images", json!(images.len()));
    set("missingAlt", json!(images.iter().filter(|&&i| d.attr(i, "alt").is_none_or(|a| a.trim().is_empty())).count()));
    set("missingDimensions", json!(images.iter().filter(|&&i| !d.has(i, "width") || !d.has(i, "height")).count()));
    set("lazyImages", json!(images.iter().filter(|&&i| attr_is(d, i, "loading", "lazy")).count()));
    set("links", json!(links.len()));
    set(
        "emptyLinks",
        json!(links.iter().filter(|&&a| d.text_content(a).trim().is_empty() && !truthy(d, a, "aria-label") && !has_img_alt(d, a, false)).count()),
    );
    set("genericLinks", json!(links.iter().filter(|&&a| generic_anchor(d.text_content(a).trim())).count()));
    set("jsonLd", json_ld(d, &ld_json, &resolve, body));
    set("structuredData", json!(ld_json.len()));
    set("invalidStructuredData", json!(ld_json.iter().filter(|&&s| serde_json::from_str::<Value>(&d.text_content(s)).is_err()).count()));
    let meta_prop = |p: &str| d.tagged(&["meta"]).any(|m| d.attr(m, "property") == Some(p));
    set("openGraph", json!(meta_prop("og:title") && meta_prop("og:description")));
    set("twitterCard", json!(d.tagged(&["meta"]).any(|m| d.attr(m, "name") == Some("twitter:card"))));
    set("favicon", json!(d.tagged(&["link"]).any(|l| rel_has(d, l, "icon"))));
    set("hreflang", json!(d.tagged(&["link"]).filter(|&l| attr_is(d, l, "rel", "alternate") && d.has(l, "hreflang")).count()));
    let fields: Vec<usize> = d.tagged(&["input", "select", "textarea"]).filter(|&e| !is_hidden_input(d, e)).collect();
    set(
        "formsWithoutLabels",
        json!(fields.iter().filter(|&&e| !has_label(d, e, &label_for) && !truthy(d, e, "aria-label") && !truthy(d, e, "aria-labelledby")).count()),
    );
    let ids: Vec<&str> = d.all().filter_map(|e| d.attr(e, "id")).filter(|i| !i.is_empty()).collect();
    set("duplicateIds", json!(ids.len() - ids.iter().collect::<HashSet<_>>().len()));
    let blocking_scripts: Vec<usize> = d
        .tagged(&["script"])
        .filter(|&s| d.els[s].in_head && d.has(s, "src") && !d.has(s, "async") && !d.has(s, "defer") && d.attr(s, "type") != Some("module"))
        .collect();
    set("blockingScripts", json!(blocking_scripts.len()));
    let http_ref = |e: usize, k: &str| d.attr(e, k).is_some_and(|v| v.len() >= 7 && v[..7].eq_ignore_ascii_case("http://"));
    set("mixedContent", json!(if is_https { d.all().filter(|&e| http_ref(e, "src") || http_ref(e, "href")).count() } else { 0 }));
    set(
        "unsafeBlankLinks",
        json!(d.tagged(&["a"]).filter(|&a| d.attr(a, "target") == Some("_blank") && !d.attr(a, "rel").unwrap_or("").to_lowercase().contains("noopener") && !d.attr(a, "rel").unwrap_or("").to_lowercase().contains("noreferrer")).count()),
    );
    let unnamed = |e: usize| {
        d.text_content(e).trim().is_empty() && !truthy(d, e, "aria-label") && !truthy(d, e, "aria-labelledby") && !truthy(d, e, "title")
    };
    set("buttonsWithoutNames", json!(d.all().filter(|&e| (d.is(e, &["button"]) || d.role(e) == "button") && unnamed(e)).count()));
    set(
        "unnamedInteractiveElements",
        json!(d
            .all()
            .filter(|&e| {
                let interactive = d.is(e, &["button", "select", "textarea"])
                    || (d.is(e, &["a"]) && d.has(e, "href"))
                    || (d.is(e, &["input"]) && !is_hidden_input(d, e))
                    || matches!(d.role(e), "button" | "link" | "menuitem");
                interactive && unnamed(e) && !has_label(d, e, &label_for) && !has_img_alt(d, e, true)
            })
            .count()),
    );
    set("iframesWithoutTitles", json!(d.tagged(&["iframe"]).filter(|&f| !truthy(d, f, "title")).count()));
    set(
        "videosWithoutCaptions",
        json!(d.tagged(&["video"]).filter(|&v| !d.has_descendant(v, |t| d.is(t, &["track"]) && matches!(d.attr(t, "kind"), Some("captions" | "subtitles")))).count()),
    );
    set(
        "dialogsWithoutNames",
        json!(d
            .all()
            .filter(|&e| (d.is(e, &["dialog"]) || matches!(d.role(e), "dialog" | "alertdialog"))
                && !truthy(d, e, "aria-label")
                && !truthy(d, e, "aria-labelledby")
                && !d.has_descendant(e, |h| d.is(h, &["h1", "h2", "h3"])))
            .count()),
    );
    let navs: Vec<usize> = d.all().filter(|&e| d.is(e, &["nav"]) || d.role(e) == "navigation").collect();
    set("navigationCount", json!(navs.len()));
    set("unnamedNavigation", json!(navs.iter().filter(|&&n| !truthy(d, n, "aria-label") && !truthy(d, n, "aria-labelledby")).count()));
    set("mainCount", json!(d.all().filter(|&e| d.is(e, &["main"]) || d.role(e) == "main").count()));
    set("tablesWithoutHeaders", json!(d.tagged(&["table"]).filter(|&t| !d.has_descendant(t, |c| d.is(c, &["th"]))).count()));
    set(
        "contentEditableWithoutLabel",
        json!(d.all().filter(|&e| d.attr(e, "contenteditable") == Some("true") && !truthy(d, e, "aria-label") && !truthy(d, e, "aria-labelledby")).count()),
    );
    set(
        "skipLinks",
        json!(anchors
            .iter()
            .filter(|&&a| d.attr(a, "href").is_some_and(|h| h.starts_with('#'))
                && format!("{} {}", d.text_content(a), d.attr(a, "aria-label").unwrap_or("")).to_lowercase().contains("skip"))
            .count()),
    );
    set(
        "passwordFormsGet",
        json!(d
            .tagged(&["form"])
            .filter(|&f| d.has_descendant(f, |i| d.is(i, &["input"]) && input_type(d, i) == "password")
                && !matches!(d.attr(f, "method").unwrap_or("").trim().to_lowercase().as_str(), "post" | "dialog"))
            .count()),
    );
    set(
        "missingAutocomplete",
        json!(d
            .tagged(&["input"])
            .filter(|&i| (matches!(input_type(d, i).as_str(), "email" | "password") || d.attr(i, "name").is_some_and(|n| n.to_lowercase().contains("name")))
                && !truthy(d, i, "autocomplete"))
            .count()),
    );
    set("deprecatedElements", json!(d.tagged(&["font", "center", "marquee", "frameset", "frame"]).count()));
    set("metaRefresh", json!(d.tagged(&["meta"]).any(|m| attr_is(d, m, "http-equiv", "refresh"))));
    set("inlineStyles", json!(d.all().filter(|&e| d.has(e, "style")).count()));
    set(
        "landmarks",
        json!(d.all().filter(|&e| d.is(e, &["main", "nav", "header", "footer", "aside"]) || matches!(d.role(e), "main" | "navigation")).count()),
    );

    // ---- a11yExtras (layout-dependent ones are unmeasured) ----
    let vp = viewport.to_lowercase();
    let max_scale = vp
        .split(',')
        .find_map(|p| p.split_once('=').filter(|(k, _)| k.trim() == "maximum-scale").map(|(_, v)| v.trim().to_string()))
        .and_then(|v| v.parse::<f64>().ok());
    let user_scalable_off = vp.split(',').any(|p| p.split_once('=').is_some_and(|(k, v)| k.trim() == "user-scalable" && matches!(v.trim(), "no" | "0")));
    let focusable = |e: usize| {
        (d.is(e, &["a"]) && d.has(e, "href"))
            || d.is(e, &["button", "select", "textarea"])
            || (d.is(e, &["input"]) && !is_hidden_input(d, e))
            || d.attr(e, "tabindex").is_some_and(|t| t != "-1")
            || d.attr(e, "contenteditable") == Some("true")
    };
    set("contrastChecked", json!(0));
    set("lowContrastText", json!(0));
    set("a11yIssues", json!(a11y_issues(d, &label_for)));
    set("positiveTabindex", json!(d.all().filter(|&e| d.attr(e, "tabindex").and_then(|t| t.trim().parse::<i64>().ok()).is_some_and(|t| t > 0)).count()));
    set("zoomDisabled", json!(user_scalable_off || max_scale.is_some_and(|m| m < 2.0)));
    set(
        "hiddenFocusable",
        json!(d.all().filter(|&e| d.attr(e, "aria-hidden") == Some("true") && (focusable(e) || d.has_descendant(e, focusable))).count()),
    );
    set("autoplayWithSound", json!(d.tagged(&["video", "audio"]).filter(|&m| d.has(m, "autoplay") && !d.has(m, "muted")).count()));
    set("placeholderAltText", json!(images.iter().filter(|&&i| placeholder_alt(d.attr(i, "alt").unwrap_or(""))).count()));
    set(
        "unnamedImageRoles",
        json!(d.all().filter(|&e| d.role(e) == "img" && !truthy(d, e, "aria-label") && !truthy(d, e, "aria-labelledby") && !truthy(d, e, "title")).count()),
    );
    set("smallTapTargets", json!(0));

    // ---- resources referenced by the markup (what a browser would request first) ----
    let mut resources: Vec<(Url, &'static str)> = Vec::new();
    for e in d.all() {
        let (attr, kind) = match d.els[e].tag.as_str() {
            "script" => ("src", "Scripts"),
            "img" => ("src", "Images"),
            "iframe" => ("src", "Other"),
            "source" | "video" | "audio" => ("src", "Media"),
            "embed" => ("src", "Other"),
            "link" if rel_has(d, e, "stylesheet") => ("href", "CSS"),
            "link" if rel_has(d, e, "icon") || rel_has(d, e, "preload") || rel_has(d, e, "modulepreload") || rel_has(d, e, "manifest") => ("href", "Other"),
            _ => continue,
        };
        if let Some(u) = d.val(e, attr).and_then(resolve).filter(|u| matches!(u.scheme(), "http" | "https")) {
            let kind = if kind == "Other" || kind == "Media" {
                let p = u.path().to_lowercase();
                if [".woff", ".woff2", ".ttf", ".otf", ".eot"].iter().any(|x| p.ends_with(x)) {
                    "Fonts"
                } else if [".png", ".jpg", ".jpeg", ".gif", ".webp", ".avif", ".svg", ".ico"].iter().any(|x| p.ends_with(x)) {
                    "Images"
                } else {
                    kind
                }
            } else {
                kind
            };
            resources.push((u, kind));
        }
    }
    let page_host = hostname(loc);
    let third: Vec<&Url> = resources.iter().map(|(u, _)| u).filter(|u| hostname(u) != page_host).collect();
    let mut host_counts: Vec<(String, i64, String)> = Vec::new();
    for u in &third {
        let h = hostname(u);
        match host_counts.iter_mut().find(|c| c.0 == h) {
            Some(c) => c.1 += 1,
            None => host_counts.push((h, 1, u.to_string())),
        }
    }
    let site = |h: &str| h.rsplit('.').take(2).collect::<Vec<_>>().into_iter().rev().collect::<Vec<_>>().join(".");
    host_counts.sort_by(|a, b| b.1.cmp(&a.1));
    let third_hosts: Vec<Value> = host_counts
        .iter()
        .take(60)
        .map(|(h, n, u)| {
            if let Some(v) = vendor_for(h).or_else(|| vendor_for(u)) {
                json!({ "h": h, "n": n, "v": v, "p": purpose_of(v), "t": "tracker" })
            } else if let Some((name, purpose)) = infra_for(h).or_else(|| infra_for(u)) {
                json!({ "h": h, "n": n, "v": name, "p": purpose, "t": "service" })
            } else if site(h) == site(&page_host) {
                json!({ "h": h, "n": n, "v": "Same site", "p": format!("First-party subdomain ({}): the site's own assets or API", site(&page_host)), "t": "first-party" })
            } else {
                json!({ "h": h, "n": n, "v": "", "p": "", "t": "unknown" })
            }
        })
        .collect();

    // Trackers: every referenced URL, plus cookies the server sets.
    let mut trackers: Vec<Value> = Vec::new();
    let mut seen_trackers = HashSet::new();
    let mut push = |name: &str, kind: &str, detail: String| {
        if seen_trackers.insert(format!("{name}|{detail}")) {
            trackers.push(json!({ "n": name, "k": kind, "d": detail, "p": purpose_of(name) }));
        }
    };
    let mut scanned: Vec<String> = resources.iter().map(|(u, _)| u.to_string()).collect();
    for e in d.all() {
        let attr = match d.els[e].tag.as_str() {
            "script" | "img" | "iframe" | "source" | "video" | "audio" => "src",
            "link" => "href",
            _ => continue,
        };
        if let Some(u) = d.val(e, attr).and_then(resolve) {
            scanned.push(u.to_string());
        }
    }
    for u in scanned.iter().filter(|u| u.starts_with("http")) {
        if let Some(v) = vendor_for(u) {
            push(v, "script", Url::parse(u).ok().map(|x| hostname(&x)).unwrap_or_else(|| clip(u, 60)));
        }
    }
    let cookies: Vec<String> = page
        .headers
        .iter()
        .filter(|(k, _)| k.eq_ignore_ascii_case("set-cookie"))
        .filter_map(|(_, v)| v.split('=').next().map(|n| n.trim().to_string()))
        .filter(|n| !n.is_empty())
        .collect();
    for name in &cookies {
        let lower = name.to_lowercase();
        if let Some((_, vendor)) = tables::COOKIES.iter().find(|(prefix, _)| lower.starts_with(&prefix.trim_end_matches('*').to_lowercase())) {
            push(vendor, "cookie", name.clone());
        }
    }

    let mut breakdown = Map::new();
    for (_, kind) in &resources {
        let entry = breakdown.entry(kind.to_string()).or_insert_with(|| json!({ "n": 0, "kb": null }));
        entry["n"] = json!(entry["n"].as_i64().unwrap_or(0) + 1);
    }
    breakdown.insert("HTML".into(), json!({ "n": 1, "kb": kb1(page.html_bytes) }));
    let implied = ["html", "head", "body"].iter().filter(|t| d.first(t).is_none()).count();

    set("wordCount", json!(d.inner_text(body).split_whitespace().count()));
    set("cookieCount", json!(cookies.len()));
    set("localStorageKeys", json!(0));
    set("sessionStorageKeys", json!(0));
    set("thirdPartyResources", json!(third.len()));
    set("thirdPartyDomains", json!(host_counts.len()));
    set("trackingResources", json!(trackers.len()));
    set("thirdPartyHosts", json!(third_hosts));
    set("resourceBreakdown", Value::Object(breakdown));
    set("domNodes", json!(d.els.len() - 1 + implied));
    set("resources", json!(resources.len()));
    set("transferKB", json!((page.html_bytes as f64 / 1024.0).round() as i64));
    set("loadMS", json!(0));
    // Handed to `audit`, which downloads them to measure transfer size and load time.
    set("_res", json!(resources.iter().map(|(u, k)| json!([u.as_str(), k])).collect::<Vec<_>>()));
    set("trackers", json!(trackers));
    set("engine", json!("fetch"));
    set("unmeasured", json!(UNMEASURED));
    r
}

fn vendor_for(u: &str) -> Option<&'static str> {
    let lower = u.to_lowercase();
    tables::VENDORS.iter().find(|(_, pats)| pats.split('|').any(|p| lower.contains(p))).map(|(name, _)| *name)
}
fn purpose_of(name: &str) -> &'static str {
    tables::PURPOSE.iter().find(|(n, _)| *n == name).map(|(_, p)| *p).unwrap_or("")
}
fn infra_for(u: &str) -> Option<(&'static str, &'static str)> {
    let lower = u.to_lowercase();
    tables::INFRA.iter().find(|(_, pats, _)| pats.split('|').any(|p| lower.contains(p))).map(|(name, _, purpose)| (*name, *purpose))
}

/// `extras`: vitals and loading hints from what we have, then the same network checks as the
/// script (headers, robots.txt, sitemap, internal links), capped at 25 s like the script.
fn network_extras(agent: &ureq::Agent, d: &Doc, page: &Page, report: &Map<String, Value>, progress: &AtomicU8, cancelled: &AtomicBool) -> Value {
    let loc = &page.url;
    let short = |u: &Url| format!("{}{}{}", if hostname(u) == hostname(loc) { String::new() } else { hostname(u) }, u.path(), search(u));
    let base = loc.clone();
    let resolve = |raw: &str| base.join(raw.trim()).ok();
    let lazy = report.get("lazyImages").and_then(Value::as_i64).unwrap_or(0);
    let scripts: Vec<Value> = d
        .tagged(&["script"])
        .filter(|&s| d.els[s].in_head && d.has(s, "src") && !d.has(s, "async") && !d.has(s, "defer") && d.attr(s, "type") != Some("module"))
        .filter_map(|s| d.attr(s, "src").and_then(resolve))
        .map(|u| json!({ "u": short(&u), "kb": null }))
        .collect();
    let css: Vec<Value> = d
        .tagged(&["link"])
        .filter(|&l| d.els[l].in_head && rel_has(d, l, "stylesheet") && !d.has(l, "disabled"))
        .filter(|&l| matches!(d.attr(l, "media").unwrap_or("all").trim().to_lowercase().as_str(), "" | "all" | "screen"))
        .filter_map(|l| d.attr(l, "href").and_then(resolve))
        .map(|u| json!({ "u": short(&u), "kb": null }))
        .collect();
    let encoding = page.header("content-encoding");
    let compressed = (page.html_bytes > 8192).then(|| !encoding.is_empty() && encoding != "identity");
    let vitals = json!({ "fcp": null, "ttfb": page.ttfb_ms, "lcp": null, "cls": null, "lcpTag": "", "supported": [] });
    let hints = json!({
        "imagesChecked": 0, "lazyTotal": lazy,
        "belowEager": 0, "belowEagerSample": [], "aboveLazy": 0, "aboveLazySample": [],
        "iframesEager": 0, "videosEager": 0,
        "blockingScripts": scripts.iter().take(12).collect::<Vec<_>>(), "blockingCSS": css.iter().take(12).collect::<Vec<_>>(), "blockingCSSCount": css.len(),
        "htmlKB": kb1(page.html_bytes), "compressed": compressed,
    });
    if !matches!(loc.scheme(), "http" | "https") {
        return json!({ "vitals": vitals, "hints": hints, "net": false });
    }

    // Headers come from the page response itself: no second request needed.
    let csp = page.header("content-security-policy");
    let xrobots = page.header("x-robots-tag");
    let headers = json!({
        "status": page.status, "finalURL": loc.as_str(), "redirected": page.redirected,
        "csp": !csp.is_empty(), "hsts": !page.header("strict-transport-security").is_empty(),
        "nosniff": page.header("x-content-type-options").to_lowercase().contains("nosniff"),
        "referrer": !page.header("referrer-policy").is_empty(),
        "frame": !page.header("x-frame-options").is_empty() || csp.to_lowercase().contains("frame-ancestors"),
        "cache": page.header("cache-control"), "xrobots": xrobots, "noindexHeader": xrobots.to_lowercase().contains("noindex"),
        "encoding": encoding, "server": page.header("server"),
    });

    let deadline = Instant::now() + Duration::from_secs(25);
    let origin_url = Url::parse(&origin(loc)).unwrap_or_else(|_| loc.clone());
    let (robots, sitemap, broken) = std::thread::scope(|scope| {
        let crawl = scope.spawn(|| {
            let robots = robots_check(agent, &origin_url, loc);
            let sitemap = sitemap_check(agent, &origin_url, loc, &robots, &short);
            (robots, sitemap)
        });
        let broken = broken_links(agent, d, loc, &short, deadline, progress, cancelled);
        let (robots, sitemap) = crawl.join().unwrap_or((json!({ "state": "error", "sitemaps": [] }), json!({ "found": false })));
        (robots, sitemap, broken)
    });
    if Instant::now() > deadline + Duration::from_secs(10) {
        return json!({ "vitals": vitals, "hints": hints, "net": false, "timedOut": true });
    }
    json!({ "vitals": vitals, "hints": hints, "net": true, "headers": headers, "robots": robots, "sitemap": sitemap, "broken": broken })
}

/// robots.txt `Allow`/`Disallow` pattern match (`*` wildcard, trailing `$` anchor).
fn robots_match(pattern: &str, path: &str) -> bool {
    let (pat, anchored) = match pattern.strip_suffix('$') {
        Some(p) => (p, true),
        None => (pattern, false),
    };
    let parts: Vec<&str> = pat.split('*').collect();
    let mut pos = 0;
    for (i, part) in parts.iter().enumerate() {
        if i == 0 {
            if !path.starts_with(part) {
                return false;
            }
            pos = part.len();
        } else if let Some(found) = path[pos..].find(part) {
            pos += found + part.len();
        } else {
            return false;
        }
    }
    if !anchored {
        return true;
    }
    // Anchored: the last literal part must end the path.
    let last = parts.last().copied().unwrap_or("");
    if parts.len() == 1 { path == pat } else { path.ends_with(last) && pos <= path.len() }
}

fn robots_check(agent: &ureq::Agent, origin: &Url, loc: &Url) -> Value {
    let Some(url) = origin.join("/robots.txt").ok() else { return json!({ "state": "error", "sitemaps": [] }) };
    let Some(r) = probe(agent, &url, false, 6000, true) else { return json!({ "state": "error", "sitemaps": [] }) };
    let ok = (200..300).contains(&r.status);
    let text = if ok { r.body } else { String::new() };
    if !ok || r.content_type.to_lowercase().contains("html") || clip(&text, 300).to_lowercase().contains("<html") {
        return json!({ "state": "missing", "status": r.status, "sitemaps": [] });
    }
    let lines: Vec<String> = text.lines().map(|l| l.split('#').next().unwrap_or("").trim().to_string()).filter(|l| !l.is_empty()).collect();
    let sitemaps: Vec<String> = lines
        .iter()
        .filter(|l| l.to_lowercase().starts_with("sitemap:"))
        .map(|l| l[8..].trim_start().to_string())
        .collect();
    struct Group {
        agents: Vec<String>,
        rules: Vec<(String, String)>,
    }
    let mut groups: Vec<Group> = Vec::new();
    let mut last_ua = false;
    for l in &lines {
        let Some((k, v)) = l.split_once(':') else { continue };
        let k = k.trim();
        if k.is_empty() || !k.chars().all(|c| c.is_ascii_alphabetic() || c == '-') {
            continue;
        }
        let (k, v) = (k.to_lowercase(), v.trim().to_string());
        if k == "user-agent" {
            if groups.is_empty() || !last_ua {
                groups.push(Group { agents: vec![], rules: vec![] });
            }
            groups.last_mut().unwrap().agents.push(v.to_lowercase());
            last_ua = true;
        } else if k == "allow" || k == "disallow" {
            if let Some(g) = groups.last_mut() {
                g.rules.push((k, v));
            }
            last_ua = false;
        } else {
            last_ua = false;
        }
    }
    let path = format!("{}{}", loc.path(), search(loc));
    let verdict = |gs: &[&Group]| -> String {
        let mut best: Option<(&str, usize, &str)> = None;
        for g in gs {
            for (k, v) in &g.rules {
                if v.is_empty() || !robots_match(v, &path) {
                    continue;
                }
                if best.is_none_or(|b| v.len() > b.1 || (v.len() == b.1 && k == "allow")) {
                    best = Some((k, v.len(), v));
                }
            }
        }
        best.filter(|b| b.0 == "disallow").map(|b| b.2.to_string()).unwrap_or_default()
    };
    let star: Vec<&Group> = groups.iter().filter(|g| g.agents.iter().any(|a| a == "*")).collect();
    let ai_bots = ["gptbot", "chatgpt-user", "claudebot", "claude-web", "anthropic-ai", "perplexitybot", "google-extended", "ccbot", "bytespider", "applebot-extended"];
    let ai: Vec<Value> = ai_bots
        .iter()
        .filter(|b| groups.iter().any(|g| g.agents.iter().any(|a| a == *b)))
        .map(|b| {
            let gs: Vec<&Group> = groups.iter().filter(|g| g.agents.iter().any(|a| a == b)).collect();
            json!({ "b": b, "blocked": !verdict(&gs).is_empty() })
        })
        .collect();
    json!({ "state": "ok", "sitemaps": sitemaps, "groups": groups.len(), "blockedBy": verdict(&star), "ai": ai, "sizeKB": kb1(text.len()) })
}

fn sitemap_check(agent: &ureq::Agent, origin: &Url, loc: &Url, robots: &Value, short: &dyn Fn(&Url) -> String) -> Value {
    let declared: Vec<String> = robots["sitemaps"].as_array().map(|a| a.iter().filter_map(|v| v.as_str().map(String::from)).collect()).unwrap_or_default();
    let candidates: Vec<Url> = if declared.is_empty() {
        origin.join("/sitemap.xml").into_iter().collect()
    } else {
        declared.iter().take(2).filter_map(|u| loc.join(u).ok()).collect()
    };
    let norm = |s: &str| loc.join(s).map(|x| format!("{}{}", origin_of(&x), x.path().trim_end_matches('/'))).unwrap_or_else(|_| s.to_string());
    let me = norm(loc.as_str());
    let mut unreadable = false;
    for u in candidates {
        let Some(r) = probe(agent, &u, false, 8000, true).filter(|r| (200..300).contains(&r.status)) else {
            if !declared.is_empty() {
                unreadable = true;
            }
            continue;
        };
        let lower = r.body.to_lowercase();
        if !lower.contains("<urlset") && !lower.contains("<sitemapindex") {
            continue;
        }
        let mut locs = Vec::new();
        let mut rest = r.body.as_str();
        while let Some(start) = find_ci(rest, "<loc>") {
            let after = &rest[start + 5..];
            let Some(end) = find_ci(after, "</loc>") else { break };
            let value = after[..end].trim();
            if !value.is_empty() && !value.contains(char::is_whitespace) && !value.contains('<') {
                locs.push(value.to_string());
            }
            rest = &after[end..];
        }
        let is_index = lower.contains("<sitemapindex");
        return json!({
            "found": true, "url": short(&u), "index": is_index, "count": locs.len(),
            "includesPage": if is_index { Value::Null } else { json!(locs.iter().any(|l| norm(l) == me)) },
            "declared": !declared.is_empty(),
        });
    }
    json!({ "found": false, "declared": !declared.is_empty(), "unreadable": unreadable })
}

fn origin_of(u: &Url) -> String {
    origin(u)
}

fn find_ci(hay: &str, needle: &str) -> Option<usize> {
    hay.to_ascii_lowercase().find(needle)
}

fn broken_links(
    agent: &ureq::Agent,
    d: &Doc,
    loc: &Url,
    short: &(dyn Fn(&Url) -> String + Sync),
    deadline: Instant,
    progress: &AtomicU8,
    cancelled: &AtomicBool,
) -> Value {
    let here = {
        let mut h = loc.clone();
        h.set_fragment(None);
        h.to_string()
    };
    let page_origin = origin(loc);
    let mut seen = HashSet::new();
    let mut targets: Vec<Url> = Vec::new();
    for a in d.tagged(&["a"]) {
        let raw = d.attr(a, "href").unwrap_or("");
        let l = raw.to_ascii_lowercase();
        if raw.is_empty() || raw.starts_with('#') || ["javascript:", "mailto:", "tel:", "sms:", "data:"].iter().any(|p| l.starts_with(p)) {
            continue;
        }
        let Ok(mut u) = loc.join(raw.trim()) else { continue };
        if origin(&u) != page_origin {
            continue;
        }
        u.set_fragment(None);
        let k = u.to_string();
        if k == here || !seen.insert(k) {
            continue;
        }
        targets.push(u);
    }
    let sample: Vec<Url> = targets.iter().take(40).cloned().collect();
    let next = AtomicUsize::new(0);
    let results: Mutex<Vec<(usize, Value, u16, bool)>> = Mutex::new(Vec::new());
    std::thread::scope(|scope| {
        for _ in 0..6 {
            scope.spawn(|| loop {
                if Instant::now() > deadline || cancelled.load(Ordering::Relaxed) {
                    return;
                }
                let i = next.fetch_add(1, Ordering::Relaxed);
                let Some(u) = sample.get(i) else { return };
                let mut r = probe(agent, u, true, 6000, false);
                if r.as_ref().is_some_and(|r| matches!(r.status, 403 | 405 | 501)) {
                    r = probe(agent, u, false, 6000, false);
                }
                let status = r.as_ref().map(|r| r.status).unwrap_or(0);
                let redirected = r.as_ref().is_some_and(|r| r.redirected);
                let to = r.as_ref().filter(|r| r.redirected).map(|r| short(&r.url)).unwrap_or_default();
                let row = json!({ "u": short(u), "s": status, "red": redirected && status < 400, "to": to });
                let mut results = results.lock().unwrap();
                results.push((i, row, status, redirected && status < 400));
                let done = results.len();
                progress.store((55 + done * 40 / sample.len().max(1)).min(95) as u8, Ordering::Relaxed);
            });
        }
    });
    let mut results = results.into_inner().unwrap();
    results.sort_by_key(|r| r.0);
    let bad: Vec<&Value> = results.iter().filter(|r| r.2 >= 400).map(|r| &r.1).collect();
    let dead: Vec<&Value> = results.iter().filter(|r| r.2 == 0).map(|r| &r.1).collect();
    let red: Vec<&Value> = results.iter().filter(|r| r.3).map(|r| &r.1).collect();
    json!({
        "total": targets.len(), "checked": results.len(),
        "brokenCount": bad.len(), "unreachableCount": dead.len(), "redirectCount": red.len(),
        "broken": bad.iter().take(20).collect::<Vec<_>>(), "unreachable": dead.iter().take(10).collect::<Vec<_>>(),
        "redirects": red.iter().take(12).collect::<Vec<_>>(),
    })
}

/// Runs the whole static audit synchronously and prints the report (`--fetch-audit <url>`).
pub fn audit_blocking(url: &str) -> Result<String, String> {
    let target = Url::parse(url).map_err(|e| e.to_string())?;
    audit(&target, &AtomicU8::new(0), &AtomicBool::new(false))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tables_came_from_the_script() {
        assert!(tables::VENDORS.iter().any(|(n, _)| *n == "Google Analytics"));
        assert!(tables::INFRA.iter().any(|(n, _, _)| *n == "Google Fonts"));
        assert!(tables::COOKIES.iter().any(|(c, _)| *c == "_ga"));
        assert!(tables::STOP_WORDS.split(' ').any(|w| w == "the"));
        assert_eq!(vendor_for("https://www.googletagmanager.com/gtag/js"), Some("Google Tag Manager / gtag"));
    }

    #[test]
    fn keywords_match_the_script() {
        assert_eq!(tokens("L'audit du site: qu'il links’s -x-"), vec!["audit", "du", "site", "il", "links", "x"]);
        assert_eq!(stem("links"), "link");
        assert_eq!(stem("linking"), "link");
        assert_eq!(stem("chats"), "chat");
        assert_eq!(stem("chevaux"), "cheval");
        assert_eq!(stem("stories"), "story");
        assert_eq!(stem("baking"), "baking");
        assert!(placeholder_alt("IMG_1234") && placeholder_alt("photo.JPG") && placeholder_alt("dsc0001") && !placeholder_alt("A loaf"));
    }

    #[test]
    fn robots_patterns() {
        assert!(robots_match("/private", "/private/x"));
        assert!(robots_match("/*.pdf$", "/a/b.pdf"));
        assert!(!robots_match("/*.pdf$", "/a/b.pdf?x"));
        assert!(robots_match("/a*b", "/axxb/c"));
        assert!(!robots_match("/b", "/a"));
    }

    #[test]
    fn reads_old_charsets() {
        assert_eq!(decode_html("été".as_bytes(), "text/html; charset=iso-8859-1"), "été");
        assert_eq!(decode_html(b"\xe9t\xe9 \x80", ""), "été €");
        assert_eq!(decode_html(b"<meta charset=\"ISO-8859-1\">\xe9", "text/html"), "<meta charset=\"ISO-8859-1\">é");
        assert!(decode_html(b"\xe9", "text/html; charset=utf-8").contains('\u{fffd}'));
        assert!(decode_html(b"\xe9", "text/html; charset=shift_jis").contains('\u{fffd}'));
    }

    /// A frameset saved on disk: words, links and images come from the frames.
    #[test]
    fn merges_framesets() {
        let dir = std::env::temp_dir().join(format!("3cs-frames-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("sub")).unwrap();
        std::fs::write(dir.join("index.html"), "<html><head><title>Site</title></head><frameset cols='1,*'><frame src=menu.html name=left><frame src=sub/main.html><frame src='https://other.example/'></frameset><noframes><body>old</body></noframes></html>").unwrap();
        std::fs::write(dir.join("menu.html"), "<html><head><title>menu</title></head><body><a href='sub/main.html'>Home page</a></body></html>").unwrap();
        std::fs::write(dir.join("sub/main.html"), b"<html><head><title>m</title><script src=x.js></script></head><body><h1>Bienvenue</h1><p>derni\xe8re mise \xe0 jour</p><img src=a.png></body></html>").unwrap();
        let r: Value = serde_json::from_str(&audit_blocking(Url::from_file_path(dir.join("index.html")).unwrap().as_str()).unwrap()).unwrap();
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(r["title"], "Site");
        assert_eq!(r["wordCount"], 7);
        assert_eq!(r["h1"], json!(["Bienvenue"]));
        assert_eq!((&r["images"], &r["links"]), (&json!(1), &json!(1)));
        assert_eq!(r["blockingScripts"], 0);
        assert_eq!(r["deprecatedElements"], 4);
        assert_eq!((&r["frameset"]["frames"], &r["frameset"]["read"]), (&json!(3), &json!(2)));
        assert!(r["frameset"]["main"].as_str().unwrap().ends_with("sub/main.html"));
    }

    #[test]
    fn measures_a_static_page() {
        let html = r#"<!doctype html><html lang="en"><head><title>Sourdough baking guide for home bakers</title>
            <meta name="description" content="Learn sourdough."><meta name="viewport" content="width=device-width, maximum-scale=1">
            <script src="/slow.js"></script><script async src="https://www.google-analytics.com/analytics.js"></script></head>
            <body><nav><a href="/blog/post/">Blog</a></nav><main><h1>Sourdough baking</h1><h3>Skip</h3>
            <img src="a.png"><a href="https://example.org" target="_blank">click here</a><button></button>
            <input type="email" id="e"><label for="e">Email</label></main></body></html>"#;
        let page = Page {
            url: Url::parse("https://example.com/").unwrap(),
            status: 200,
            redirected: false,
            headers: vec![("Set-Cookie".into(), "_ga=1; Path=/".into())],
            html_bytes: html.len(),
            body: html.into(),
            ttfb_ms: Some(20),
        };
        let d = Doc::parse(&page.body);
        let r = Value::Object(measure(&d, &page));
        assert_eq!(r["title"], "Sourdough baking guide for home bakers");
        assert_eq!(r["blockingScripts"], 1);
        assert_eq!(r["missingAlt"], 1);
        assert_eq!(r["genericLinks"], 1);
        assert_eq!(r["unsafeBlankLinks"], 1);
        assert_eq!(r["buttonsWithoutNames"], 1);
        assert_eq!(r["formsWithoutLabels"], 0);
        assert_eq!(r["zoomDisabled"], true);
        assert_eq!(r["headings"], json!([1, 3]));
        assert_eq!(r["linkIntel"]["internalTotal"], 1);
        assert_eq!(r["linkIntel"]["regions"]["nav"], 1);
        assert_eq!(r["thirdPartyDomains"], 1);
        let names: Vec<&str> = r["trackers"].as_array().unwrap().iter().map(|t| t["n"].as_str().unwrap()).collect();
        assert!(names.contains(&"Google Analytics"));
        assert_eq!(r["engine"], "fetch");
        // The evaluator accepts it and leaves layout checks out of the score.
        let eval = crate::evaluator::evaluate(&r);
        assert!(eval.critical.iter().any(|c| c.contains("H1") || c.contains("HTTPS")) || eval.score > 0);
    }
}
