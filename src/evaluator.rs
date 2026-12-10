//! Port of `SEOAuditEvaluator.swift`: turns the raw page measurements returned by the
//! audit script into issues, fixes, category scores and the plain-text report.
//! Keep this in step with the Swift file so the app and the browser agree on scores.

use std::sync::LazyLock;

use serde_json::{Map, Value};
use unicode_segmentation::UnicodeSegmentation;

pub const CATEGORY_ORDER: [&str; 5] = [
    "Performance",
    "Accessibility",
    "Best Practices",
    "SEO",
    "Agentic Browsing",
];

pub const CATEGORY_HELP: [&str; 5] = [
    "Weighted: load, LCP, CLS, FCP and TTFB, render-blocking CSS/JS, lazy-loading, compression, page weight, DOM size. Near-misses earn half credit; metrics the engine can't measure never cost points.",
    "Weighted: alt text, language and heading order weigh most; pages where ≤ 10% of items fail earn partial credit.",
    "Weighted: HTTPS, mixed content and password-form safety weigh most, then security headers (HSTS, CSP, nosniff, framing, referrer).",
    "Weighted: title/description presence, viewport, indexability and robots.txt access weigh most; slightly-off title or description length earns half credit. Sitemap, broken links and keyword placement add more.",
    "Weighted: named controls and a single main region weigh most; a couple of unnamed stragglers earn partial credit.",
];

#[derive(Clone, Debug)]
pub struct TrackerHit {
    pub name: String,
    pub kind: String,
    pub detail: String,
    pub purpose: String,
}

#[derive(Clone, Debug)]
pub struct Evaluation {
    pub report: String,
    pub score: i64,
    /// In `CATEGORY_ORDER`.
    pub category_scores: Vec<(&'static str, i64)>,
    pub critical: Vec<String>,
    pub warnings: Vec<String>,
    pub passed: Vec<String>,
    pub upgrade_tips: Vec<(String, String)>,
    pub trackers: Vec<TrackerHit>,
    /// Checks the engine couldn't run (the Windows fetch engine has no rendered page).
    /// They're left out of the score, neither passed nor failed. Rust-side extension:
    /// the browser's WebKit reports never list any.
    pub unmeasured: Vec<String>,
}

// ---- JSON accessors mirroring Swift's `as?` casts -------------------------------------

static EMPTY: LazyLock<Map<String, Value>> = LazyLock::new(Map::new);

pub fn obj<'a>(v: &'a Value, key: &str) -> &'a Map<String, Value> {
    v.get(key).and_then(Value::as_object).unwrap_or(&*EMPTY)
}
fn obj_opt<'a>(v: &'a Value, key: &str) -> Option<&'a Map<String, Value>> {
    v.get(key).and_then(Value::as_object)
}
pub fn s(v: &Value, key: &str) -> String {
    v.get(key).and_then(Value::as_str).unwrap_or("").to_string()
}
/// `as? Int`: integers, and floats with no fractional part (NSNumber bridging).
pub fn int(v: &Value, key: &str) -> Option<i64> {
    let n = v.get(key)?;
    n.as_i64()
        .or_else(|| n.as_f64().filter(|f| f.fract() == 0.0 && f.is_finite()).map(|f| f as i64))
}
pub fn i(v: &Value, key: &str) -> i64 {
    int(v, key).unwrap_or(0)
}
pub fn dbl(v: &Value, key: &str) -> Option<f64> {
    v.get(key).and_then(Value::as_f64)
}
pub fn b(v: &Value, key: &str) -> Option<bool> {
    v.get(key).and_then(Value::as_bool)
}
pub fn is_true(v: &Value, key: &str) -> bool {
    b(v, key) == Some(true)
}
fn arr<'a>(v: &'a Value, key: &str) -> &'a [Value] {
    v.get(key).and_then(Value::as_array).map(Vec::as_slice).unwrap_or(&[])
}
fn as_value(m: &Map<String, Value>) -> Value {
    Value::Object(m.clone())
}

/// Swift's `"\(double)"`: whole numbers keep a trailing `.0`.
pub fn fmt_f(x: f64) -> String {
    if x.is_finite() && x.fract() == 0.0 {
        format!("{x:.1}")
    } else {
        format!("{x}")
    }
}

fn chars(s: &str) -> usize {
    s.graphemes(true).count()
}

// ---- evaluation ---------------------------------------------------------------------

struct Checks {
    critical: Vec<String>,
    warnings: Vec<String>,
    passed: Vec<String>,
    tips: Vec<(String, String)>,
}

impl Checks {
    fn check(&mut self, ok: bool, failure: impl Into<String>, success: impl Into<String>, critical: bool, tip: &str) {
        if ok {
            self.passed.push(success.into());
        } else {
            let failure = failure.into();
            if critical {
                self.critical.push(failure.clone());
            } else {
                self.warnings.push(failure.clone());
            }
            if !tip.is_empty() {
                self.tips.push((failure, tip.to_string()));
            }
        }
    }
    fn warn(&mut self, warning: impl Into<String>, issue: impl Into<String>, tip: &str) {
        self.warnings.push(warning.into());
        self.tips.push((issue.into(), tip.to_string()));
    }
}

fn weighted_score(checks: &[(f64, f64)]) -> i64 {
    let total: f64 = checks.iter().map(|c| c.1).sum();
    if total <= 0.0 {
        return 100;
    }
    let earned: f64 = checks.iter().map(|c| c.0 * c.1).sum();
    (earned / total * 100.0).round() as i64
}
fn full(ok: bool) -> f64 {
    if ok { 1.0 } else { 0.0 }
}
/// 0 offenders = full credit, ≤ 10% = half credit, else 0.
fn ratio_credit(failed: i64, total: i64) -> f64 {
    if total <= 0 || failed == 0 {
        return 1.0;
    }
    if failed as f64 / total as f64 <= 0.1 { 0.5 } else { 0.0 }
}
/// A couple of stragglers still earn partial credit.
fn count_credit(count: i64) -> f64 {
    if count == 0 { 1.0 } else if count <= 2 { 0.5 } else { 0.0 }
}
/// Just over the threshold earns half credit.
fn threshold_credit(value: i64, limit: i64) -> f64 {
    if value <= limit {
        1.0
    } else if value as f64 <= limit as f64 * 1.5 {
        0.5
    } else {
        0.0
    }
}
/// Unknown data (engine doesn't expose a metric, request failed) never costs points.
fn metric_credit(value: Option<f64>, good: f64, poor: f64) -> f64 {
    match value {
        None => 1.0,
        Some(v) if v <= good => 1.0,
        Some(v) if v <= poor => 0.5,
        Some(_) => 0.0,
    }
}

pub fn evaluate(audit: &Value) -> Evaluation {
    let a = audit;
    let title = s(a, "title");
    let description = s(a, "description");
    let h1: Vec<String> = arr(a, "h1").iter().filter_map(|v| v.as_str().map(String::from)).collect();
    let headings: Vec<i64> = arr(a, "headings").iter().filter_map(Value::as_i64).collect();
    let missing_alt = i(a, "missingAlt");
    let images = i(a, "images");
    let empty_links = i(a, "emptyLinks");
    let links = i(a, "links");
    let mut c = Checks { critical: vec![], warnings: vec![], passed: vec![], tips: vec![] };
    let skipped: Vec<&str> = arr(a, "unmeasured").iter().filter_map(Value::as_str).collect();
    let measured = |key: &str| !skipped.contains(&key);
    // Weight of a scored item: nothing when the engine couldn't measure it.
    let w = |key: &str, weight: f64| if measured(key) { weight } else { 0.0 };
    let mut unmeasured: Vec<String> = Vec::new();

    let trackers: Vec<TrackerHit> = arr(a, "trackers")
        .iter()
        .filter_map(|e| {
            let name = e.get("n")?.as_str()?.to_string();
            let kind = e.get("k").and_then(Value::as_str).unwrap_or("script").to_string();
            Some(TrackerHit { name, kind, detail: s(e, "d"), purpose: s(e, "p") })
        })
        .collect();

    let title_len = chars(&title);
    let desc_len = chars(&description);
    c.check(!title.is_empty(), "Missing page title", "Page has a title", true,
        "Add a <title> describing the page in 30–60 characters — it becomes the blue link text in search results.");
    if !title.is_empty() {
        c.check((30..=60).contains(&title_len), format!("Title length is {title_len} (target 30–60)"), "Title length is healthy", false,
            "Rewrite the title to 30–60 characters: main keyword first, brand name last.");
    }
    c.check(!description.is_empty(), "Missing meta description", "Meta description present", true,
        "Add <meta name=\"description\"> (70–160 characters) summarizing the page — search engines show it under the title.");
    if !description.is_empty() {
        c.check((70..=160).contains(&desc_len), format!("Description length is {desc_len} (target 70–160)"), "Description length is healthy", false,
            "Trim or expand the meta description to 70–160 characters so it is not truncated.");
    }
    c.check(h1.len() == 1, format!("Expected exactly one H1; found {}", h1.len()), "Exactly one H1", true,
        "Use exactly one <h1> per page and demote the others to <h2>/<h3> — the H1 is the page's headline for crawlers.");
    c.check(!s(a, "canonical").is_empty(), "Missing canonical URL", "Canonical URL present", false,
        "Add <link rel=\"canonical\" href=\"…\"> pointing at the preferred URL to stop duplicate-content splits.");
    c.check(!s(a, "viewport").is_empty(), "Missing viewport meta tag", "Viewport configured", true,
        "Add <meta name=\"viewport\" content=\"width=device-width, initial-scale=1\"> — without it mobile rendering breaks.");
    c.check(!s(a, "lang").is_empty(), "Missing html lang attribute", "Document language declared", false,
        "Set <html lang=\"…\"> to the page language; screen readers and search engines both rely on it.");
    c.check(b(a, "noindex") != Some(true), "Page declares noindex", "Page is indexable", true,
        "Remove the noindex robots directive (meta or X-Robots-Tag header) if this page should appear in search results.");
    c.check(missing_alt == 0, format!("{missing_alt} of {images} images missing useful alt text"), "All images have alt text", false,
        "Describe every meaningful image in its alt attribute; mark purely decorative ones with alt=\"\".");
    c.check(empty_links == 0, format!("{empty_links} of {links} links have no accessible name"), "All links have accessible names", false,
        "Give icon- or image-only links an aria-label so screen readers can announce them.");
    c.check(i(a, "genericLinks") == 0, "Generic link text such as ‘click here’ found", "Link text is descriptive", false,
        "Replace “click here”-style link text with words that describe the destination.");
    let heading_skips = headings.windows(2).filter(|w| w[1] > w[0] + 1).count();
    c.check(heading_skips == 0, "Heading hierarchy skips a level", "Heading hierarchy is ordered", false,
        "Step headings one level at a time (h1 → h2 → h3) without skipping levels.");
    c.check(i(a, "invalidStructuredData") == 0, "Invalid JSON-LD structured data", "JSON-LD parses correctly", false,
        "Fix the JSON-LD blocks so they parse — Google's Rich Results Test pinpoints the exact lines.");
    c.check(i(a, "formsWithoutLabels") == 0, "Form controls without accessible labels", "Form controls are labelled", false,
        "Pair every input, select and textarea with a <label for=\"…\"> or aria-label.");
    c.check(i(a, "duplicateIds") == 0, "Duplicate element IDs found", "Element IDs are unique", false,
        "Make every id unique — duplicates silently break anchors, labels and scripts.");
    c.check(is_true(a, "https"), "Page is not served over HTTPS", "Page uses HTTPS", true,
        "Serve the site over HTTPS with a valid certificate (Let's Encrypt is free) and redirect all HTTP traffic.");
    c.check(i(a, "mixedContent") == 0, "Mixed-content resources found", "No mixed content", true,
        "Load every sub-resource over https:// — browsers block or flag http:// scripts, images and iframes on secure pages.");
    c.check(i(a, "unsafeBlankLinks") == 0, "New-window links missing noopener/noreferrer", "New-window links are isolated", false,
        "Add rel=\"noopener\" (or \"noreferrer\") to every target=\"_blank\" link.");
    c.check(i(a, "buttonsWithoutNames") == 0, "Buttons without accessible names", "Buttons have accessible names", false,
        "Name icon-only buttons with aria-label or visible text.");
    c.check(i(a, "iframesWithoutTitles") == 0, "Iframes without titles", "Iframes have titles", false,
        "Add a short title attribute describing each iframe's purpose.");
    c.check(i(a, "videosWithoutCaptions") == 0, "Videos without caption tracks", "Video captions are present", false,
        "Provide <track kind=\"captions\"> for every video element.");
    c.check(i(a, "passwordFormsGet") == 0, "Password form submits with GET", "Password forms avoid GET", true,
        "Switch password forms to method=\"post\" so credentials never land in URLs, history or server logs.");
    c.check(i(a, "deprecatedElements") == 0, "Deprecated HTML elements found", "No deprecated HTML elements", false,
        "Replace <font>/<center>/<marquee>/<frameset> markup with CSS and modern layout.");
    c.check(b(a, "metaRefresh") != Some(true), "Meta refresh redirect detected", "No meta refresh redirect", false,
        "Replace the meta refresh with a server-side 301/302 redirect.");
    c.check(i(a, "landmarks") > 0, "No semantic page landmarks", "Semantic landmarks present", false,
        "Wrap the page in semantic regions: <main>, <nav>, <header>, <footer>.");
    let low_contrast = i(a, "lowContrastText");
    if measured("lowContrastText") {
        c.check(low_contrast == 0, format!("{low_contrast} text elements below WCAG AA contrast"), "Text contrast meets WCAG AA", false,
            "Raise text contrast to at least 4.5:1 (3:1 for large text) against its background.");
    } else {
        unmeasured.push("Text contrast (WCAG AA)".into());
    }
    c.check(b(a, "zoomDisabled") != Some(true), "Pinch-zoom is disabled by the viewport", "Zooming is allowed", false,
        "Remove user-scalable=no / maximum-scale below 2 from the viewport tag so people can zoom.");
    c.check(i(a, "positiveTabindex") == 0, "Positive tabindex values reorder keyboard focus", "Keyboard focus follows the page order", false,
        "Use tabindex=\"0\" or DOM order instead of positive tabindex values.");
    c.check(i(a, "hiddenFocusable") == 0, "Focusable elements hidden from screen readers (aria-hidden)", "No focusable content is aria-hidden", false,
        "Don't put links, buttons or fields inside aria-hidden=\"true\"; hide them with inert or remove them from the tab order.");
    c.check(i(a, "autoplayWithSound") == 0, "Media autoplays with sound", "No media autoplays with sound", false,
        "Mute autoplaying media or let the user start it.");
    c.check(i(a, "placeholderAltText") == 0, "Images with placeholder alt text (file names, ‘image’…)", "Alt text is descriptive", false,
        "Describe what each image shows; use alt=\"\" only for purely decorative images.");
    c.check(i(a, "unnamedImageRoles") == 0, "role=\"img\" elements without a name", "role=\"img\" elements are named", false,
        "Give every role=\"img\" element an aria-label.");
    if measured("smallTapTargets") {
        c.check(i(a, "smallTapTargets") == 0, format!("{} controls smaller than 24×24 px", i(a, "smallTapTargets")), "Controls are large enough to tap", false,
            "Make buttons, links and checkboxes at least 24×24 px (WCAG 2.2 target size).");
    } else {
        unmeasured.push("Tap target sizes".into());
    }
    let mut tracker_names: Vec<String> = trackers.iter().map(|t| t.name.clone()).collect();
    tracker_names.sort();
    tracker_names.dedup();

    // Internal linking, heading hierarchy, keywords and outbound links.
    let li = as_value(obj(a, "linkIntel"));
    let ki = as_value(obj(a, "keywordIntel"));
    let internal_total = i(&li, "internalTotal");
    let internal_unique = i(&li, "internalUnique");
    let internal_nofollow = i(&li, "internalNofollow");
    let internal_empty = i(&li, "internalEmptyAnchors");
    let internal_generic = i(&li, "internalGenericAnchors");
    let regions = as_value(obj(&li, "regions"));
    let content_links = i(&regions, "content");
    let external_total = i(&li, "externalTotal");
    let external_followed = i(&li, "externalFollowed");
    let duplicate_headings = i(a, "duplicateHeadings");
    let primary = s(&ki, "primary");
    let keyword_words = i(&ki, "totalWords");
    let avg_depth = dbl(&li, "internalAvgDepth").unwrap_or(0.0);
    let breadcrumb_expected = url::Url::parse(&s(a, "url"))
        .ok()
        .and_then(|u| u.path_segments().map(|p| p.filter(|s| !s.is_empty()).count()))
        .unwrap_or(0)
        >= 2;

    c.check(internal_unique >= 3,
        format!("Weak internal linking: only {internal_unique} distinct internal link target{}", if internal_unique == 1 { "" } else { "s" }),
        format!("Internal linking is present ({internal_unique} distinct targets)"), false,
        "Link to at least 3–5 related pages of your own site from this page so crawlers and visitors can move through the site.");
    c.check(internal_total == 0 || content_links > 0, "No contextual internal links inside the main content", "Internal links appear inside the content", false,
        "Add links from the body text (not only the menu/footer) to related pages, using descriptive anchor text.");
    c.check(internal_empty + internal_generic == 0, format!("{} internal links with empty or generic anchor text", internal_empty + internal_generic), "Internal anchor text is descriptive", false,
        "Use anchors that describe the target page (“pricing plans”, not “here”) — they tell search engines what the linked page is about.");
    c.check(internal_nofollow == 0, format!("{internal_nofollow} internal links marked nofollow"), "Internal links are followed", false,
        "Remove rel=\"nofollow\" from your own pages — it blocks link equity from flowing through the site.");
    c.check(avg_depth <= 4.0, format!("Internal links point deep in the site (average depth {})", fmt_f(avg_depth)), "Internal links stay shallow", false,
        "Keep important pages within 3 clicks of the home page — surface deep pages from hubs and the navigation.");
    if breadcrumb_expected {
        c.check(is_true(&li, "breadcrumb"), "No breadcrumb trail on a nested page", "Breadcrumb trail present", false,
            "Add a breadcrumb (and BreadcrumbList JSON-LD): it shows the page hierarchy to visitors and search engines.");
    }
    c.check(links <= 300, format!("Very high link count ({links} links)"), "Link count is reasonable", false,
        "Pages with hundreds of links dilute link equity — prune footer/mega-menu links and keep the important ones.");
    c.check(b(a, "firstHeadingIsH1") != Some(false), "The first heading on the page is not an H1", "Heading hierarchy starts with an H1", false,
        "Start the page outline with the <h1> — headings should descend h1 → h2 → h3.");
    c.check(duplicate_headings == 0, format!("{duplicate_headings} duplicate heading texts"), "Headings are unique", false,
        "Give every heading its own wording so each section targets a distinct topic.");
    c.check(keyword_words >= 300, format!("Thin content: {keyword_words} words (target 300+)"), "Content length is sufficient", false,
        "Expand the page with useful, original content — very short pages rarely rank for their keywords.");
    if !primary.is_empty() {
        c.check(is_true(&ki, "inTitle"), format!("Main keyword “{primary}” is missing from the title"), "Main keyword appears in the title", false,
            &format!("Place the main keyword (“{primary}”) near the start of the <title>."));
        c.check(is_true(&ki, "inH1"), format!("Main keyword “{primary}” is missing from the H1"), "Main keyword appears in the H1", false,
            &format!("Work the main keyword (“{primary}”) into the <h1> naturally."));
        c.check(is_true(&ki, "inDescription"), format!("Main keyword “{primary}” is missing from the meta description"), "Main keyword appears in the meta description", false,
            &format!("Mention “{primary}” in the meta description — search engines bold matching words in results."));
    }
    c.check(b(&ki, "stuffed") != Some(true), format!("Possible keyword stuffing: “{primary}” exceeds 4.5% of the words"), "No keyword stuffing detected", false,
        &format!("Reduce repetition of “{primary}” and use synonyms and related terms instead."));
    if external_total > 0 && external_followed > 100 {
        let w = format!("{external_followed} followed outbound links");
        c.warn(w.clone(), w, "Add rel=\"nofollow\", \"sponsored\" or \"ugc\" to paid, user-generated or untrusted outbound links so you don't pass them your authority.");
    }
    if i(a, "missingAutocomplete") > 0 {
        c.warn("Form fields missing autocomplete hints", "Form fields missing autocomplete hints",
            "Add autocomplete=\"email\" / \"new-password\" / \"tel\" hints so browsers fill forms correctly.");
    }
    if i(a, "thirdPartyDomains") > 12 {
        c.warn(format!("Heavy third-party surface: {} domains", i(a, "thirdPartyDomains")), "Heavy third-party surface",
            "Every third-party domain adds DNS, TLS and main-thread cost — bundle or drop what the page doesn't need.");
    }
    if !trackers.is_empty() {
        let preview = tracker_names.iter().take(4).cloned().collect::<Vec<_>>().join(", ");
        let more = if tracker_names.len() > 4 { format!(" (+{} more)", tracker_names.len() - 4) } else { String::new() };
        c.warn(format!("Trackers detected: {preview}{more}"), "Trackers detected",
            "Remove or consent-gate the trackers listed below — each one is a third-party request and a privacy liability.");
    }
    if i(a, "inlineStyles") > 50 {
        c.warn(format!("Large number of inline styles: {}", i(a, "inlineStyles")), "Large number of inline styles",
            "Move repeated inline styles into CSS classes — the browser then caches them across pages.");
    }
    if i(a, "domNodes") > 1500 {
        c.warn(format!("Large DOM: {} nodes", i(a, "domNodes")), "Large DOM",
            "Flatten the DOM below 1,500 nodes: virtualize long lists and drop wrapper-only divs.");
    }
    if i(a, "blockingScripts") > 0 {
        c.warn(format!("{} parser-blocking scripts in <head>", i(a, "blockingScripts")), "Parser-blocking scripts in <head>",
            "Add async or defer to head scripts, or move them to the end of <body>.");
    }

    // Web vitals, loading hints, crawlability and delivery checks.
    let extras = as_value(obj(a, "extras"));
    let vitals = as_value(obj(&extras, "vitals"));
    let hints = as_value(obj(&extras, "hints"));
    let net_checked = is_true(&extras, "net");
    let robots = as_value(obj(&extras, "robots"));
    let sitemap = as_value(obj(&extras, "sitemap"));
    let headers = obj_opt(&extras, "headers").map(as_value);
    let broken = as_value(obj(&extras, "broken"));
    let lcp = int(&vitals, "lcp");
    let fcp = int(&vitals, "fcp");
    let ttfb = int(&vitals, "ttfb");
    let cls = dbl(&vitals, "cls");
    let is_https = is_true(a, "https");

    if let Some(v) = lcp {
        c.check(v <= 2500, format!("Largest Contentful Paint is {v} ms (target ≤ 2,500 ms)"), format!("Largest Contentful Paint is fast ({v} ms)"), false,
            "Speed up the largest visible element: preload the hero image, compress it, and cut render-blocking CSS/JS above it.");
    }
    if let Some(v) = cls {
        c.check(v <= 0.1, format!("Cumulative Layout Shift is {} (target ≤ 0.1)", fmt_f(v)), format!("Layout is stable (CLS {})", fmt_f(v)), false,
            "Reserve space for images, ads and embeds with width/height or aspect-ratio so content doesn't jump while loading.");
    }
    if let Some(v) = fcp {
        c.check(v <= 1800, format!("First Contentful Paint is {v} ms (target ≤ 1,800 ms)"), format!("First Contentful Paint is fast ({v} ms)"), false,
            "Inline critical CSS, defer non-critical scripts and shorten the server response so something paints sooner.");
    }
    if let Some(v) = ttfb {
        c.check(v <= 800, format!("Server response (TTFB) is {v} ms (target ≤ 800 ms)"), format!("Server responds quickly (TTFB {v} ms)"), false,
            "Add server-side caching or a CDN and trim slow database work — everything else waits for the first byte.");
    }
    let below_eager = i(&hints, "belowEager");
    let above_lazy = i(&hints, "aboveLazy");
    let iframes_eager = i(&hints, "iframesEager");
    let videos_eager = i(&hints, "videosEager");
    let blocking_css = i(&hints, "blockingCSSCount");
    if measured("extras.hints.belowEager") {
        c.check(below_eager == 0, format!("{below_eager} below-the-fold images are not lazy-loaded"), "Below-the-fold images are lazy-loaded", false,
            "Add loading=\"lazy\" to images further down the page so they don't compete with what's visible first.");
        c.check(above_lazy == 0, format!("{above_lazy} above-the-fold images use loading=\"lazy\" (delays LCP)"), "Above-the-fold images load immediately", false,
            "Remove loading=\"lazy\" from images visible on first paint (especially the hero) and consider fetchpriority=\"high\".");
        c.check(iframes_eager + videos_eager == 0, format!("{} below-the-fold iframes/videos load eagerly", iframes_eager + videos_eager), "Embeds below the fold are deferred", false,
            "Use loading=\"lazy\" on iframes and preload=\"none\" on videos that start below the fold.");
    } else {
        unmeasured.push("Lazy-loading below the fold (needs page layout)".into());
    }
    c.check(blocking_css <= 2, format!("{blocking_css} render-blocking stylesheets in <head>"), format!("Few render-blocking stylesheets ({blocking_css})"), false,
        "Merge stylesheets, inline the critical CSS and load the rest with media=\"print\" + onload or rel=\"preload\".");
    if let Some(compressed) = b(&hints, "compressed") {
        c.check(compressed, "HTML is served without compression", "HTML is compressed", false,
            "Enable gzip or Brotli on the server — HTML, CSS and JS usually shrink by 70% or more.");
    }
    if net_checked {
        let state = s(&robots, "state");
        if state == "missing" {
            c.warn("No robots.txt found", "No robots.txt found",
                "Add /robots.txt with a Sitemap: line so crawlers know what to fetch and where your sitemap is.");
        } else if state == "ok" {
            let blocked_by = s(&robots, "blockedBy");
            c.check(blocked_by.is_empty(), format!("robots.txt blocks this page for all crawlers (Disallow: {blocked_by})"), "robots.txt allows this page", true,
                "Remove or narrow the Disallow rule — blocked pages can't be crawled, so they rarely rank.");
            c.check(!arr(&robots, "sitemaps").is_empty(), "robots.txt doesn't declare a sitemap", "robots.txt declares a sitemap", false,
                "Add a line like Sitemap: https://example.com/sitemap.xml to robots.txt.");
        }
        if is_true(&sitemap, "found") {
            if b(&sitemap, "includesPage") == Some(false) {
                c.warn("This page is not listed in the sitemap", "This page is not listed in the sitemap",
                    "Add this URL to sitemap.xml so crawlers discover it faster — or confirm it is intentionally excluded.");
            } else {
                c.passed.push(format!("Sitemap found{}", if is_true(&sitemap, "includesPage") { " and lists this page" } else { "" }));
            }
        } else if b(&sitemap, "unreadable") != Some(true) {
            c.warn("No sitemap.xml found", "No sitemap.xml found",
                "Publish an XML sitemap (and reference it in robots.txt) so search engines can find every page.");
        }
        if let Some(h) = &headers {
            c.check(b(h, "noindexHeader") != Some(true), "X-Robots-Tag header says noindex", "No noindex in X-Robots-Tag", true,
                "Remove the noindex directive from the X-Robots-Tag response header if the page should rank.");
            if is_https {
                c.check(is_true(h, "hsts"), "Missing Strict-Transport-Security (HSTS) header", "HSTS header present", false,
                    "Send Strict-Transport-Security: max-age=31536000; includeSubDomains so browsers always use HTTPS.");
            }
            c.check(is_true(h, "csp"), "Missing Content-Security-Policy header", "Content-Security-Policy present", false,
                "Add a Content-Security-Policy to limit where scripts, frames and images may load from — it blunts XSS.");
            c.check(is_true(h, "nosniff"), "Missing X-Content-Type-Options: nosniff", "X-Content-Type-Options is nosniff", false,
                "Send X-Content-Type-Options: nosniff so browsers don't guess file types.");
            c.check(is_true(h, "frame"), "No clickjacking protection (X-Frame-Options / frame-ancestors)", "Clickjacking protection present", false,
                "Send X-Frame-Options: SAMEORIGIN or a CSP frame-ancestors rule.");
            c.check(is_true(h, "referrer"), "Missing Referrer-Policy header", "Referrer-Policy present", false,
                "Send Referrer-Policy: strict-origin-when-cross-origin to avoid leaking full URLs.");
        }
        let broken_count = i(&broken, "brokenCount");
        let unreachable = i(&broken, "unreachableCount");
        let redirects = i(&broken, "redirectCount");
        c.check(broken_count == 0, format!("{broken_count} broken internal links (4xx/5xx)"), format!("No broken internal links ({} checked)", i(&broken, "checked")), true,
            "Fix or remove links that return errors — they waste crawl budget and frustrate visitors.");
        if unreachable > 0 {
            let w = format!("{unreachable} internal links did not respond");
            c.warn(w.clone(), w, "Open these URLs manually: timeouts or blocked requests can point at dead or very slow pages.");
        }
        if redirects > 0 {
            let w = format!("{redirects} internal links go through redirects");
            c.warn(w.clone(), w, "Link straight to the final URL instead of a redirect — it saves a round trip and preserves link equity.");
        }
    }

    let load_ms = i(a, "loadMS");
    let transfer_kb = i(a, "transferKB");
    let dom_nodes = i(a, "domNodes");
    let resources = i(a, "resources");
    let blocking_scripts = i(a, "blockingScripts");
    let missing_dimensions = i(a, "missingDimensions");
    if !measured("loadMS") {
        unmeasured.push("Full page load time and transfer size (only the HTML is fetched)".into());
    }
    if load_ms > 2500 && measured("loadMS") {
        c.tips.push((format!("Load time is {load_ms} ms (target ≤ 2,500 ms)"),
            "Cut load time: compress images to WebP/AVIF, lazy-load below-the-fold media and cache aggressively.".into()));
    }
    if transfer_kb > 2048 && measured("transferKB") {
        c.tips.push((format!("Transfer size is {transfer_kb} KB (target ≤ 2 MB)"),
            "Trim page weight — the biggest wins are usually images, web fonts and video posters.".into()));
    }
    if resources > 100 {
        c.tips.push((format!("{resources} resources requested (target ≤ 100)"),
            "Consolidate requests: bundle JS/CSS, sprite icons and drop unused third-party tags.".into()));
    }

    // Weighted scoring: critical groundwork weighs 3x, cosmetic polish 1x, and near-misses
    // earn half credit so one cosmetic miss no longer craters a score.
    let heading_credit = match heading_skips { 0 => 1.0, 1 => 0.5, _ => 0.0 };
    let h1_credit = match h1.len() { 1 => 1.0, 0 | 2 => 0.5, _ => 0.0 };
    let title_length_credit = if (30..=60).contains(&title_len) { 1.0 } else if (25..=75).contains(&title_len) { 0.5 } else { 0.0 };
    let desc_length_credit = if (70..=160).contains(&desc_len) { 1.0 } else if (50..=200).contains(&desc_len) { 0.5 } else { 0.0 };
    let main_count = i(a, "mainCount");
    let compressed_credit = if b(&hints, "compressed") == Some(false) { 0.0 } else { 1.0 };
    let robots_ok = s(&robots, "state") == "ok";
    let robots_blocked = !s(&robots, "blockedBy").is_empty();
    let sitemap_credit = if !net_checked {
        1.0
    } else if is_true(&sitemap, "found") {
        if b(&sitemap, "includesPage") == Some(false) { 0.5 } else { 1.0 }
    } else if is_true(&sitemap, "unreadable") {
        1.0
    } else {
        0.0
    };
    let broken_checked = i(&broken, "checked");
    let broken_credit = if !net_checked { 1.0 } else { ratio_credit(i(&broken, "brokenCount"), broken_checked.max(1)) };
    let header_credit = |key: &str| match &headers { None => 1.0, Some(h) => full(is_true(h, key)) };
    let in_title = is_true(&ki, "inTitle");
    let in_h1 = is_true(&ki, "inH1");

    let performance = weighted_score(&[
        (threshold_credit(load_ms, 2500), w("loadMS", 3.0)),
        (threshold_credit(transfer_kb, 2048), w("transferKB", 2.0)),
        (threshold_credit(dom_nodes, 1500), 1.5),
        (threshold_credit(resources, 100), 1.0),
        (count_credit(blocking_scripts), 2.0),
        (ratio_credit(missing_dimensions, images), 1.5),
        (metric_credit(lcp.map(|v| v as f64), 2500.0, 4000.0), 2.5),
        (metric_credit(cls, 0.1, 0.25), 2.0),
        (metric_credit(fcp.map(|v| v as f64), 1800.0, 3000.0), 1.5),
        (metric_credit(ttfb.map(|v| v as f64), 800.0, 1800.0), 1.5),
        (ratio_credit(below_eager, images.max(1)), w("extras.hints.belowEager", 1.5)),
        (count_credit(above_lazy), w("extras.hints.aboveLazy", 1.0)),
        (if blocking_css <= 2 { 1.0 } else if blocking_css <= 4 { 0.5 } else { 0.0 }, 1.5),
        (compressed_credit, 1.5),
    ]);
    let accessibility = weighted_score(&[
        (full(!s(a, "lang").is_empty()), 2.0),
        (ratio_credit(missing_alt, images), 3.0),
        (ratio_credit(empty_links, links), 2.0),
        (count_credit(i(a, "formsWithoutLabels")), 2.0),
        (count_credit(i(a, "buttonsWithoutNames")), 1.5),
        (count_credit(i(a, "iframesWithoutTitles")), 1.0),
        (count_credit(i(a, "videosWithoutCaptions")), 1.0),
        (count_credit(i(a, "duplicateIds")), 1.5),
        (heading_credit, 2.0),
        (ratio_credit(low_contrast, i(a, "contrastChecked").max(1)), w("lowContrastText", 3.0)),
        (full(b(a, "zoomDisabled") != Some(true)), 1.5),
        (count_credit(i(a, "positiveTabindex")), 1.0),
        (count_credit(i(a, "hiddenFocusable")), 1.5),
        (count_credit(i(a, "autoplayWithSound")), 1.0),
        (count_credit(i(a, "placeholderAltText")), 1.0),
        (count_credit(i(a, "unnamedImageRoles")), 1.0),
    ]);
    let best_practices = weighted_score(&[
        (full(is_https), 3.0),
        (ratio_credit(i(a, "mixedContent"), resources), 3.0),
        (count_credit(i(a, "unsafeBlankLinks")), 1.5),
        (full(i(a, "passwordFormsGet") == 0), 3.0),
        (count_credit(i(a, "deprecatedElements")), 1.0),
        (full(b(a, "metaRefresh") != Some(true)), 1.0),
        (count_credit(i(a, "invalidStructuredData")), 1.5),
        (if is_https { header_credit("hsts") } else { 1.0 }, 1.5),
        (header_credit("nosniff"), 1.0),
        (header_credit("csp"), 1.0),
        (header_credit("frame"), 1.0),
        (header_credit("referrer"), 0.5),
    ]);
    let seo = weighted_score(&[
        (full(!title.is_empty()), 3.0),
        (title_length_credit, 1.0),
        (full(!description.is_empty()), 3.0),
        (desc_length_credit, 1.0),
        (h1_credit, 2.0),
        (full(!s(a, "canonical").is_empty()), 1.5),
        (full(!s(a, "viewport").is_empty()), 3.0),
        (full(b(a, "noindex") != Some(true)), 3.0),
        (count_credit(i(a, "genericLinks")), 1.0),
        (count_credit(i(a, "invalidStructuredData")), 1.0),
        (if internal_unique >= 3 { 1.0 } else if internal_unique >= 1 { 0.5 } else { 0.0 }, 2.0),
        (full(internal_total == 0 || content_links > 0), 1.0),
        (count_credit(internal_empty + internal_generic), 1.0),
        (full(internal_nofollow == 0), 1.0),
        (full(b(a, "firstHeadingIsH1") != Some(false)), 1.0),
        (count_credit(duplicate_headings), 1.0),
        (if keyword_words >= 300 { 1.0 } else if keyword_words >= 150 { 0.5 } else { 0.0 }, 1.5),
        (if primary.is_empty() || in_title { 1.0 } else { 0.0 }, 1.5),
        (if primary.is_empty() || in_h1 { 1.0 } else { 0.0 }, 1.0),
        (full(b(&ki, "stuffed") != Some(true)), 1.0),
        (if net_checked && robots_ok { full(!robots_blocked) } else { 1.0 }, 3.0),
        (if !net_checked { 1.0 } else if s(&robots, "state") == "missing" { 0.0 } else { 1.0 }, 1.0),
        (sitemap_credit, 1.5),
        (broken_credit, 2.0),
        (match &headers { None => 1.0, Some(h) => full(b(h, "noindexHeader") != Some(true)) }, 3.0),
    ]);
    let agentic = weighted_score(&[
        (count_credit(i(a, "unnamedInteractiveElements")), 2.0),
        (count_credit(i(a, "dialogsWithoutNames")), 1.5),
        (count_credit(i(a, "unnamedNavigation")), 1.5),
        (if main_count == 1 { 1.0 } else { 0.5 }, 2.0),
        (count_credit(i(a, "tablesWithoutHeaders")), 1.0),
        (count_credit(i(a, "contentEditableWithoutLabel")), 1.0),
        (count_credit(i(a, "formsWithoutLabels")), 2.0),
        (heading_credit, 2.0),
    ]);
    let category_scores = vec![
        ("Performance", performance),
        ("Accessibility", accessibility),
        ("Best Practices", best_practices),
        ("SEO", seo),
        ("Agentic Browsing", agentic),
    ];
    let score = (category_scores.iter().map(|c| c.1).sum::<i64>() as f64 / category_scores.len() as f64).round() as i64;

    // ---- plain-text report ----
    let category_text = category_scores.iter().map(|(n, v)| format!("{n}: {v}/100")).collect::<Vec<_>>().join("  ");
    let bullets = |items: &[String]| if items.is_empty() { "None".to_string() } else { items.iter().map(|x| format!("• {x}")).collect::<Vec<_>>().join("\n") };
    let passed_text = c.passed.iter().map(|x| format!("✓ {x}")).collect::<Vec<_>>().join("\n");
    let tips_text = if c.tips.is_empty() {
        "None — every check passed.".to_string()
    } else {
        c.tips.iter().map(|(issue, tip)| format!("• {issue}\n  → {tip}")).collect::<Vec<_>>().join("\n")
    };
    let tracker_text = if trackers.is_empty() {
        "None detected".to_string()
    } else {
        tracker_names.iter().map(|name| {
            let kinds = trackers.iter().filter(|t| &t.name == name).map(|t| format!("{} ({})", t.kind, t.detail)).collect::<Vec<_>>().join(", ");
            let purpose = trackers.iter().find(|t| &t.name == name).map(|t| t.purpose.clone()).unwrap_or_default();
            format!("• {name}: {kinds}{}", if purpose.is_empty() { String::new() } else { format!("\n  Purpose: {purpose}") })
        }).collect::<Vec<_>>().join("\n")
    };
    let third_party = arr(a, "thirdPartyHosts");
    let third_party_text = if third_party.is_empty() {
        "None".to_string()
    } else {
        third_party.iter().map(|e| {
            let vendor = s(e, "v");
            let purpose = s(e, "p");
            format!("• {} ×{}{}", s(e, "h"), i(e, "n"), if vendor.is_empty() {
                " — unrecognised host (purpose unknown)".to_string()
            } else {
                format!(" — {vendor}{}", if purpose.is_empty() { String::new() } else { format!(": {purpose}") })
            })
        }).collect::<Vec<_>>().join("\n")
    };
    let yes = |v: bool| if v { "yes" } else { "no" };
    let mark = |v: bool| if v { "✓" } else { "✗" };
    let top_targets: Vec<String> = arr(&li, "topTargets").iter().take(5).map(|t| format!("  – {} ×{}", s(t, "k"), i(t, "n"))).collect();
    let linking_text = format!(
        "Internal links: {internal_total} ({internal_unique} distinct)  Content: {content_links}  Nav: {}  Header: {}  Footer: {}\nBreadcrumb: {}  Links to home: {}  Avg depth: {}\n{}\nHeadings: {}",
        i(&regions, "nav"), i(&regions, "header"), i(&regions, "footer"),
        yes(is_true(&li, "breadcrumb")), yes(is_true(&li, "linksHome")), fmt_f(avg_depth),
        if top_targets.is_empty() { "No internal link targets.".to_string() } else { format!("Most linked pages:\n{}", top_targets.join("\n")) },
        i(a, "outlineTotal"),
    );
    let phrase_list = |items: &[Value]| items.iter().map(|x| format!("{} ×{} ({}%)", s(x, "k"), i(x, "n"), fmt_f(dbl(x, "p").unwrap_or(0.0)))).collect::<Vec<_>>().join(", ");
    let top_words = arr(&ki, "topWords");
    let top_phrases = arr(&ki, "topPhrases");
    let meta_keywords = s(&ki, "metaKeywords");
    let keyword_text = format!(
        "Main keyword: {}  Title: {}  H1: {}  Description: {}  URL: {}  First 100 words: {}\nTop words: {}\nTop phrases: {}\nMeta keywords: {}",
        if primary.is_empty() { "—" } else { &primary }, mark(in_title), mark(in_h1), mark(is_true(&ki, "inDescription")),
        mark(is_true(&ki, "inUrl")), mark(is_true(&ki, "inFirst100")),
        if top_words.is_empty() { "—".to_string() } else { phrase_list(top_words) },
        if top_phrases.is_empty() { "—".to_string() } else { phrase_list(top_phrases) },
        if meta_keywords.is_empty() { "none" } else { &meta_keywords },
    );
    let outbound_domains = arr(&li, "topDomains").iter().take(5).map(|d| format!("{} ×{}", s(d, "k"), i(d, "n"))).collect::<Vec<_>>().join(", ");
    let outbound_text = format!(
        "Outbound links: {external_total} to {} domains  Followed: {external_followed}  Nofollow: {}  Sponsored: {}  UGC: {}\nTop domains: {}\nInbound backlinks cannot be read from the page itself — use the lookup links in the report page.",
        i(&li, "externalDomains"), i(&li, "externalNofollow"), i(&li, "externalSponsored"), i(&li, "externalUgc"),
        if outbound_domains.is_empty() { "—" } else { &outbound_domains },
    );
    let vital = |label: &str, v: Option<String>, unit: &str| match v { None => format!("{label}: n/a"), Some(v) => format!("{label}: {v}{unit}") };
    let script_lines = arr(&hints, "blockingScripts").iter().take(6).map(|x| format!("  – script {}", s(x, "u"))).collect::<Vec<_>>().join("\n");
    let css_lines = arr(&hints, "blockingCSS").iter().take(6).map(|x| format!("  – css {}", s(x, "u"))).collect::<Vec<_>>().join("\n");
    let performance_text = format!(
        "{}  {}  {}  {}\nLazy-loading: {} lazy images, {below_eager} below-the-fold eager, {above_lazy} above-the-fold lazy, {iframes_eager} eager iframes, {videos_eager} eager videos\nRender-blocking: {blocking_scripts} scripts, {blocking_css} stylesheets\n{script_lines}\n{css_lines}",
        vital("LCP", lcp.map(|v| v.to_string()), " ms"), vital("FCP", fcp.map(|v| v.to_string()), " ms"),
        vital("TTFB", ttfb.map(|v| v.to_string()), " ms"), vital("CLS", cls.map(fmt_f), ""),
        i(&hints, "lazyTotal"),
    );
    let crawl_text = if !net_checked {
        "Network checks unavailable for this page.".to_string()
    } else {
        let h = headers.clone().unwrap_or(Value::Null);
        let broken_list = arr(&broken, "broken").iter().take(10).map(|x| format!("  – {} {}", i(x, "s"), s(x, "u"))).collect::<Vec<_>>().join("\n");
        let blocked_by = s(&robots, "blockedBy");
        let state = s(&robots, "state");
        format!(
            "robots.txt: {}{}\nSitemap: {}\nHeaders: HSTS {}  CSP {}  nosniff {}  frame {}  referrer {}\nInternal links checked: {broken_checked} of {}  Broken: {}  No response: {}  Redirects: {}\n{broken_list}",
            if state.is_empty() { "unknown" } else { &state },
            if blocked_by.is_empty() { String::new() } else { format!(" — blocks this page ({blocked_by})") },
            if is_true(&sitemap, "found") { format!("found ({} URLs)", i(&sitemap, "count")) } else { "not found".to_string() },
            mark(is_true(&h, "hsts")), mark(is_true(&h, "csp")), mark(is_true(&h, "nosniff")), mark(is_true(&h, "frame")), mark(is_true(&h, "referrer")),
            i(&broken, "total"), i(&broken, "brokenCount"), i(&broken, "unreachableCount"), i(&broken, "redirectCount"),
        )
    };
    let load_text = if measured("loadMS") { format!("{load_ms} ms") } else { "n/a".to_string() };
    let transfer_text = if measured("transferKB") { format!("{transfer_kb} KB") } else { "n/a".to_string() };
    let mut report = format!(
        "SITE AUDIT —{score}/100\n{category_text}\nURL: {}\nTitle: {}\nMeta description: {}\nH1: {}\nLoad: {load_text}  Transfer: {transfer_text}\nDOM: {dom_nodes} nodes  Resources: {resources}\nImages: {images}  Links: {links}  JSON-LD: {}\nWords: {}  Third-party domains: {}\nTracking resources: {}  Cookies: {}\n\nCRITICAL\n{}\n\nWARNINGS\n{}\n\nUPGRADE POINTS\n{tips_text}\n\nINTERNAL LINKING\n{linking_text}\n\nKEYWORDS\n{keyword_text}\n\nOUTBOUND LINKS & BACKLINKS\n{outbound_text}\n\nPERFORMANCE DETAILS\n{performance_text}\n\nCRAWLABILITY\n{crawl_text}\n\nTRACKERS SPOTTED ({})\n{tracker_text}\n\nTHIRD-PARTY DOMAINS ({})\n{third_party_text}\n\nPASSED AUDITS\n{passed_text}",
        s(a, "url"),
        if title.is_empty() { "—" } else { &title },
        if description.is_empty() { "—" } else { &description },
        if h1.is_empty() { "—".to_string() } else { h1.join(" | ") },
        i(a, "structuredData"), i(a, "wordCount"), i(a, "thirdPartyDomains"), i(a, "trackingResources"), i(a, "cookieCount"),
        bullets(&c.critical), bullets(&c.warnings),
        trackers.len(), i(a, "thirdPartyDomains"),
    );

    if !unmeasured.is_empty() {
        report.push_str(&format!(
            "\n\nNOT MEASURED (quick engine: no rendered page, left out of the score)\n{}",
            bullets(&unmeasured)
        ));
    }

    Evaluation {
        report,
        score,
        category_scores,
        critical: c.critical,
        warnings: c.warnings,
        passed: c.passed,
        upgrade_tips: c.tips,
        trackers,
        unmeasured,
    }
}

/// Markdown checklist of every upgrade tip (the dashboard's "Copy tips").
pub fn tips_markdown(audit: &Value, e: &Evaluation) -> String {
    let header = format!("# Audit upgrade tips — {}", s(audit, "url"));
    if e.upgrade_tips.is_empty() {
        return format!("{header}\n- [x] All checks passed — nothing to upgrade.");
    }
    let lines = e.upgrade_tips.iter().map(|(i, t)| format!("- [ ] {i} — {t}")).collect::<Vec<_>>().join("\n");
    format!("{header}\n{lines}")
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn empty_page_scores_and_flags_basics() {
        let e = evaluate(&json!({ "url": "https://example.com/" }));
        assert!(e.critical.contains(&"Missing page title".to_string()));
        assert!(e.critical.contains(&"Page is not served over HTTPS".to_string()));
        assert_eq!(e.category_scores.len(), 5);
        assert!(e.score > 0 && e.score < 100);
    }

    #[test]
    fn healthy_page_passes_core_checks() {
        let e = evaluate(&json!({
            "url": "https://example.com/",
            "title": "A healthy page title that is long enough ok",
            "description": "A meta description that is comfortably between seventy and one hundred sixty characters long.",
            "h1": ["Hello"], "headings": [1, 2, 3], "canonical": "https://example.com/",
            "viewport": "width=device-width", "lang": "en", "https": true, "landmarks": 3, "mainCount": 1,
            "linkIntel": { "internalUnique": 5, "internalTotal": 8, "regions": { "content": 3 } },
            "keywordIntel": { "totalWords": 600 }
        }));
        assert!(e.critical.is_empty(), "{:?}", e.critical);
        assert_eq!(e.category_scores[2].1, 100); // Best Practices
    }

    #[test]
    fn swift_number_formatting() {
        assert_eq!(fmt_f(0.0), "0.0");
        assert_eq!(fmt_f(0.05), "0.05");
        assert_eq!(fmt_f(2.5), "2.5");
    }
}
