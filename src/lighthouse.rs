//! Runs Google's Lighthouse on the audited page, on this computer (its command line tool, with
//! the installed Chrome), and pairs its audits with ours. The pairs feed both the comparison
//! view and the table in the scoring guide.

use std::{
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicU32, Ordering},
    },
    time::{Duration, Instant},
};

use futures::channel::oneshot;
use serde_json::{Map, Value, json};

use crate::evaluator::{b, dbl, i, is_true, obj, s};

// ---- the pairs ------------------------------------------------------------------------

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Match {
    /// Both measure the same thing.
    Same,
    /// Related, but the scope or the threshold differs (see the note).
    Close,
    /// Only 3CS checks this.
    OursOnly,
    /// Only Lighthouse checks this.
    TheirsOnly,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Verdict {
    Pass,
    Fail,
    /// Reported, but not judged (Lighthouse's informative audits).
    Info,
    /// Nothing of the kind on the page, or not measured.
    None,
}

pub struct Side {
    pub verdict: Verdict,
    pub text: String,
}

pub struct Pair {
    /// Our category (`CATEGORY_ORDER` key).
    pub category: &'static str,
    pub ours: &'static str,
    pub theirs: &'static str,
    /// Lighthouse audit ids (all must pass).
    pub ids: &'static [&'static str],
    pub kind: Match,
    pub note: &'static str,
    side: fn(&Value) -> Side,
}

impl Pair {
    pub fn our_side(&self, audit: &Value) -> Side {
        (self.side)(audit)
    }

    /// Lighthouse's outcome for this pair, from the stored results.
    pub fn their_side(&self, results: &Value) -> Side {
        let found: Vec<Side> = self.ids.iter().filter_map(|id| results.pointer(&format!("/audits/{id}"))).map(their_audit).collect();
        for want in [Verdict::Fail, Verdict::Pass, Verdict::Info] {
            if let Some(side) = found.iter().find(|f| f.verdict == want) {
                return Side { verdict: want, text: side.text.clone() };
            }
        }
        none()
    }
}

/// `Some(true)` when both judged the page and agree, `None` when one of them didn't judge.
pub fn agreement(ours: &Side, theirs: &Side) -> Option<bool> {
    let judged = |v: Verdict| matches!(v, Verdict::Pass | Verdict::Fail);
    (judged(ours.verdict) && judged(theirs.verdict)).then_some(ours.verdict == theirs.verdict)
}

fn none() -> Side {
    Side { verdict: Verdict::None, text: String::new() }
}
fn ok(pass: bool) -> Side {
    Side { verdict: if pass { Verdict::Pass } else { Verdict::Fail }, text: String::new() }
}
fn count(n: i64) -> Side {
    Side { text: if n > 0 { n.to_string() } else { String::new() }, ..ok(n == 0) }
}
fn measured(a: &Value, key: &str) -> bool {
    !a.get("unmeasured").and_then(Value::as_array).is_some_and(|u| u.iter().any(|v| v.as_str() == Some(key)))
}
fn vital(a: &Value, key: &str, good: f64) -> Side {
    match a.pointer(&format!("/extras/vitals/{key}")).and_then(Value::as_f64) {
        Some(v) => Side { text: if key == "cls" { format!("{v:.2}") } else { format!("{v:.0} ms") }, ..ok(v <= good) },
        None => none(),
    }
}
fn hint(a: &Value, key: &str) -> i64 {
    a.pointer(&format!("/extras/hints/{key}")).and_then(Value::as_i64).unwrap_or(0)
}
fn header(a: &Value, key: &str) -> Side {
    match a.pointer("/extras/headers").filter(|h| h.is_object()) {
        Some(h) => ok(is_true(h, key)),
        None => none(),
    }
}
fn kb(bytes: f64) -> String {
    tf!("{:.0} KB", "{:.0} Ko", bytes / 1024.0)
}

fn their_audit(a: &Value) -> Side {
    let mode = s(a, "mode");
    let score = dbl(a, "score");
    let verdict = match (mode.as_str(), score) {
        ("informative", _) => Verdict::Info,
        ("notApplicable" | "manual" | "error", _) | (_, None) => return none(),
        // Lighthouse's own line for a green result.
        (_, Some(score)) if score >= 0.9 => Verdict::Pass,
        _ => Verdict::Fail,
    };
    let text = match (dbl(a, "value"), s(a, "unit").as_str()) {
        (Some(v), "millisecond") => format!("{v:.0} ms"),
        (Some(v), "byte") => kb(v),
        (Some(v), "element") => format!("{v:.0}"),
        (Some(v), "unitless") => format!("{v:.2}"),
        _ if verdict == Verdict::Fail && i(a, "items") > 0 => i(a, "items").to_string(),
        _ => String::new(),
    };
    Side { verdict, text }
}

/// Every check with a counterpart, then what only one of the two looks at. The limits
/// repeat `evaluator::evaluate`'s: keep them in step.
pub fn pairs() -> Vec<Pair> {
    use Match::*;
    let p = |category, ours, theirs, ids, kind, note, side| Pair { category, ours, theirs, ids, kind, note, side };
    const PERF: &str = "Performance";
    const A11Y: &str = "Accessibility";
    const BEST: &str = "Best Practices";
    const SEO: &str = "SEO";
    const AGENT: &str = "Agentic Browsing";
    vec![
        p(PERF, "Largest Contentful Paint (LCP)", "Largest Contentful Paint", &["largest-contentful-paint"], Same, t!("3CS times a real load; Lighthouse simulates a fixed connection.", "3CS chronomètre un vrai chargement ; Lighthouse simule une connexion fixe."), |a| vital(a, "lcp", 2500.0)),
        p(PERF, "First Contentful Paint (FCP)", "First Contentful Paint", &["first-contentful-paint"], Same, t!("Same difference as LCP.", "Même différence que pour le LCP."), |a| vital(a, "fcp", 1800.0)),
        p(PERF, "Cumulative Layout Shift (CLS)", "Cumulative Layout Shift", &["cumulative-layout-shift"], Same, t!("WebKit often doesn't report it.", "WebKit ne le fournit souvent pas."), |a| vital(a, "cls", 0.1)),
        p(PERF, t!("Server response (TTFB)", "Réponse du serveur (TTFB)"), t!("Server response time", "Temps de réponse du serveur"), &["server-response-time"], Close, t!("Limit: 800 ms for 3CS, 600 ms for Lighthouse, which leaves out the connection.", "Limite : 800 ms pour 3CS, 600 ms pour Lighthouse, qui ne compte pas la connexion."), |a| vital(a, "ttfb", 800.0)),
        p(PERF, t!("Transfer size", "Poids transféré"), t!("Total network payload", "Charge réseau totale"), &["total-byte-weight"], Close, t!("3CS wants 2 MB or less; Lighthouse sets its own limit.", "3CS vise 2 Mo ou moins ; Lighthouse a sa propre limite."), |a| {
            if !measured(a, "transferKB") { return none(); }
            let n = i(a, "transferKB");
            Side { text: kb(n as f64 * 1024.0), ..ok(n <= 2048) }
        }),
        p(PERF, t!("DOM size", "Taille du DOM"), t!("Optimize DOM size", "Optimiser la taille du DOM"), &["dom-size-insight"], Close, t!("3CS counts nodes (1,500 at most); Lighthouse judges their effect on rendering.", "3CS compte les nœuds (1 500 au plus) ; Lighthouse juge leur effet sur le rendu."), |a| {
            let n = i(a, "domNodes");
            Side { text: n.to_string(), ..ok(n <= 1500) }
        }),
        p(PERF, t!("Render-blocking scripts and styles", "Scripts et styles bloquants"), t!("Render-blocking requests", "Requêtes bloquant le rendu"), &["render-blocking-insight"], Close, t!("3CS counts files (2 stylesheets allowed); Lighthouse estimates the time lost.", "3CS compte les fichiers (2 feuilles de style tolérées) ; Lighthouse estime le temps perdu."), |a| {
            let (js, css) = (i(a, "blockingScripts"), hint(a, "blockingCSSCount"));
            Side { text: (js + css).to_string(), ..ok(js == 0 && css <= 2) }
        }),
        p(PERF, t!("HTML compression", "Compression HTML"), t!("Document request latency", "Latence de la requête du document"), &["document-latency-insight"], Close, t!("Lighthouse's audit also covers redirects and slow responses.", "L'audit de Lighthouse couvre aussi les redirections et les réponses lentes."), |a| {
            a.pointer("/extras/hints/compressed").and_then(Value::as_bool).map_or_else(none, ok)
        }),
        p(PERF, t!("Images with width and height", "Images avec largeur et hauteur"), t!("Image elements have explicit size", "Dimensions explicites des images"), &["unsized-images"], Same, "", |a| if i(a, "images") == 0 { none() } else { count(i(a, "missingDimensions")) }),
        p(PERF, t!("Top images not lazy-loaded", "Images du haut sans lazy-loading"), t!("LCP request discovery", "Découverte de la requête LCP"), &["lcp-discovery-insight"], Close, t!("Lighthouse only looks at the LCP image.", "Lighthouse ne regarde que l'image du LCP."), |a| {
            if !measured(a, "extras.hints.aboveLazy") || i(a, "images") == 0 { none() } else { count(hint(a, "aboveLazy")) }
        }),
        p(PERF, "", "Speed Index", &["speed-index"], TheirsOnly, t!("How fast the page fills in visually (10% of its score).", "Vitesse d'affichage visuel de la page (10 % de son score)."), |_| none()),
        p(PERF, "", "Total Blocking Time (TBT)", &["total-blocking-time"], TheirsOnly, t!("How long scripts block the page (30% of its score).", "Durée pendant laquelle les scripts bloquent la page (30 % de son score)."), |_| none()),
        p(PERF, t!("Page load time, number of requests, lazy-loading further down", "Temps de chargement, nombre de requêtes, lazy-loading plus bas"), "", &[], OursOnly, "", |_| none()),
        //
        p(A11Y, t!("Image alt text", "Texte alternatif des images"), t!("Images have alt attributes", "Attribut alt des images"), &["image-alt"], Same, t!("Lighthouse also counts it in SEO.", "Lighthouse le compte aussi dans le SEO."), |a| if i(a, "images") == 0 { none() } else { count(i(a, "missingAlt")) }),
        p(A11Y, t!("Text contrast (WCAG AA)", "Contraste du texte (WCAG AA)"), t!("Contrast ratio", "Rapport de contraste"), &["color-contrast"], Same, t!("3CS checks up to 400 text elements.", "3CS vérifie jusqu'à 400 éléments de texte."), |a| if !measured(a, "lowContrastText") || i(a, "contrastChecked") == 0 { none() } else { count(i(a, "lowContrastText")) }),
        p(A11Y, t!("Page language", "Langue de la page"), t!("<html> has a lang attribute", "Attribut lang sur <html>"), &["html-has-lang"], Same, "", |a| ok(!s(a, "lang").is_empty())),
        p(A11Y, t!("Heading order", "Ordre des titres"), t!("Headings in descending order", "Titres en ordre décroissant"), &["heading-order"], Same, "", |a| {
            let h: Vec<i64> = a.get("headings").and_then(Value::as_array).map(|v| v.iter().filter_map(Value::as_i64).collect()).unwrap_or_default();
            if h.is_empty() { none() } else { count(h.windows(2).filter(|w| w[1] > w[0] + 1).count() as i64) }
        }),
        p(A11Y, t!("Link names", "Noms des liens"), t!("Links have a discernible name", "Nom identifiable des liens"), &["link-name"], Same, "", |a| if i(a, "links") == 0 { none() } else { count(i(a, "emptyLinks")) }),
        p(A11Y, t!("Button names", "Noms des boutons"), t!("Buttons have an accessible name", "Nom accessible des boutons"), &["button-name"], Same, "", |a| count(i(a, "buttonsWithoutNames"))),
        p(A11Y, t!("Form labels", "Libellés des champs"), t!("Form elements and select labels", "Libellés des champs et listes"), &["label", "select-name"], Same, "", |a| count(i(a, "formsWithoutLabels"))),
        p(A11Y, t!("Iframe titles", "Titres des iframes"), t!("Frames have a title", "Titre des cadres"), &["frame-title"], Same, "", |a| count(i(a, "iframesWithoutTitles"))),
        p(A11Y, t!("Video captions", "Sous-titres des vidéos"), t!("Videos have captions", "Sous-titres des vidéos"), &["video-caption"], Same, "", |a| count(i(a, "videosWithoutCaptions"))),
        p(A11Y, t!("Zoom allowed", "Zoom autorisé"), t!("Viewport doesn't block zoom", "Le viewport ne bloque pas le zoom"), &["meta-viewport"], Same, t!("Lighthouse wants a maximum scale of 5 or more, 3CS of 2.", "Lighthouse demande une échelle maximale d'au moins 5, 3CS d'au moins 2."), |a| ok(!is_true(a, "zoomDisabled"))),
        p(A11Y, t!("Keyboard focus order (tabindex)", "Ordre du focus clavier (tabindex)"), t!("No tabindex above 0", "Pas de tabindex supérieur à 0"), &["tabindex"], Same, "", |a| count(i(a, "positiveTabindex"))),
        p(A11Y, t!("Nothing focusable is aria-hidden", "Rien de focalisable en aria-hidden"), t!("aria-hidden elements aren't focusable", "Éléments aria-hidden non focalisables"), &["aria-hidden-focus"], Same, "", |a| count(i(a, "hiddenFocusable"))),
        p(A11Y, t!("Unique element IDs", "Identifiants uniques"), t!("ARIA IDs are unique", "Identifiants ARIA uniques"), &["duplicate-id-aria"], Close, t!("Lighthouse only checks IDs used by ARIA.", "Lighthouse ne vérifie que les identifiants utilisés par ARIA."), |a| count(i(a, "duplicateIds"))),
        p(A11Y, t!("Tap target size (24×24 px)", "Taille des cibles tactiles (24×24 px)"), t!("Touch targets have enough size", "Taille suffisante des cibles tactiles"), &["target-size"], Close, t!("Lighthouse accepts small targets with space around them. 3CS warns without costing points.", "Lighthouse accepte les petites cibles espacées. 3CS avertit sans retirer de points."), |a| if !measured(a, "smallTapTargets") { none() } else { count(i(a, "smallTapTargets")) }),
        p(A11Y, t!("Autoplaying sound, placeholder alt text", "Son automatique, alt de remplissage"), "", &[], OursOnly, "", |_| none()),
        p(A11Y, "", t!("Valid ARIA roles, lists and tables", "Rôles ARIA, listes et tableaux valides"), &[], TheirsOnly, t!("Dozens of detailed ARIA rules.", "Des dizaines de règles ARIA détaillées."), |_| none()),
        //
        p(BEST, t!("HTTPS and mixed content", "HTTPS et contenu mixte"), t!("Uses HTTPS", "Utilise HTTPS"), &["is-on-https"], Same, t!("Two checks for 3CS, one for Lighthouse.", "Deux contrôles pour 3CS, un pour Lighthouse."), |a| ok(is_true(a, "https") && i(a, "mixedContent") == 0)),
        p(BEST, t!("HSTS header", "En-tête HSTS"), t!("Strong HSTS policy", "Règle HSTS stricte"), &["has-hsts"], Close, t!("Counts for 3CS; for information only in Lighthouse.", "Compte pour 3CS ; à titre indicatif dans Lighthouse."), |a| header(a, "hsts")),
        p(BEST, t!("Content-Security-Policy header", "En-tête Content-Security-Policy"), t!("CSP effective against XSS", "CSP efficace contre les attaques XSS"), &["csp-xss"], Close, t!("Counts for 3CS; for information only in Lighthouse.", "Compte pour 3CS ; à titre indicatif dans Lighthouse."), |a| header(a, "csp")),
        p(BEST, t!("Clickjacking protection", "Protection contre le clickjacking"), t!("Mitigate clickjacking", "Limiter le clickjacking"), &["clickjacking-mitigation"], Close, t!("Counts for 3CS; for information only in Lighthouse.", "Compte pour 3CS ; à titre indicatif dans Lighthouse."), |a| header(a, "frame")),
        p(BEST, t!("Meta refresh redirect", "Redirection meta refresh"), t!("No meta refresh", "Pas de meta refresh"), &["meta-refresh"], Same, t!("Lighthouse counts it in Accessibility.", "Lighthouse le compte dans l'accessibilité."), |a| ok(!is_true(a, "metaRefresh"))),
        p(BEST, t!("nosniff, Referrer-Policy, noopener links, password forms, old HTML tags", "nosniff, Referrer-Policy, liens noopener, formulaires de mot de passe, anciennes balises"), "", &[], OursOnly, "", |_| none()),
        p(BEST, "", t!("No browser errors in the console", "Pas d'erreur dans la console"), &["errors-in-console"], TheirsOnly, "", |_| none()),
        p(BEST, "", t!("No deprecated browser APIs", "Pas d'API obsolète"), &["deprecations"], TheirsOnly, t!("About scripts, not the old HTML tags 3CS flags.", "Concerne les scripts, pas les anciennes balises que 3CS signale."), |_| none()),
        p(BEST, "", t!("No third-party cookies", "Pas de cookies tiers"), &["third-party-cookies"], TheirsOnly, t!("3CS lists trackers under Privacy, outside the score.", "3CS liste les traceurs dans Confidentialité, hors score."), |_| none()),
        //
        p(SEO, t!("Page title", "Titre de la page"), t!("Document has a <title>", "Le document a un <title>"), &["document-title"], Close, t!("3CS also scores its length.", "3CS note aussi sa longueur."), |a| ok(!s(a, "title").is_empty())),
        p(SEO, t!("Meta description", "Meta description"), t!("Document has a meta description", "Le document a une meta description"), &["meta-description"], Close, t!("3CS also scores its length.", "3CS note aussi sa longueur."), |a| ok(!s(a, "description").is_empty())),
        p(SEO, t!("Indexable (noindex, robots.txt)", "Indexable (noindex, robots.txt)"), t!("Page isn't blocked from indexing", "Indexation non bloquée"), &["is-crawlable"], Same, t!("Three checks for 3CS, one for Lighthouse.", "Trois contrôles pour 3CS, un pour Lighthouse."), |a| {
            let blocked = a.pointer("/extras/robots/blockedBy").and_then(Value::as_str).is_some_and(|b| !b.is_empty());
            let by_header = a.pointer("/extras/headers/noindexHeader").and_then(Value::as_bool) == Some(true);
            ok(b(a, "noindex") != Some(true) && !blocked && !by_header)
        }),
        p(SEO, "robots.txt", t!("robots.txt is valid", "robots.txt est valide"), &["robots-txt"], Close, t!("3CS checks that it exists, Lighthouse its syntax.", "3CS vérifie sa présence, Lighthouse sa syntaxe."), |a| {
            match a.pointer("/extras/robots/state").and_then(Value::as_str) { Some("ok") => ok(true), Some("missing") => ok(false), _ => none() }
        }),
        p(SEO, t!("Descriptive link text", "Texte de lien descriptif"), t!("Links have descriptive text", "Texte descriptif des liens"), &["link-text"], Same, "", |a| if i(a, "links") == 0 { none() } else { count(i(a, "genericLinks")) }),
        p(SEO, t!("Canonical URL", "URL canonique"), t!("Valid rel=canonical", "rel=canonical valide"), &["canonical"], Close, t!("A missing one costs points in 3CS; Lighthouse only checks it if present.", "Son absence coûte des points dans 3CS ; Lighthouse ne le vérifie que s'il existe."), |a| ok(!s(a, "canonical").is_empty())),
        p(SEO, t!("Viewport tag", "Balise viewport"), t!("Optimize viewport for mobile", "Optimiser le viewport pour mobile"), &["viewport-insight"], Close, t!("Lighthouse lists it under Performance.", "Lighthouse le range dans Performance."), |a| ok(!s(a, "viewport").is_empty())),
        p(SEO, t!("H1, keywords, text length, internal and broken links, sitemap, JSON-LD", "H1, mots-clés, longueur du texte, liens internes et cassés, sitemap, JSON-LD"), "", &[], OursOnly, t!("Lighthouse only suggests checking structured data by hand.", "Lighthouse suggère seulement de vérifier les données structurées à la main."), |_| none()),
        p(SEO, "", t!("Successful HTTP status, crawlable links, hreflang", "Code HTTP valide, liens explorables, hreflang"), &["http-status-code", "crawlable-anchors", "hreflang"], TheirsOnly, "", |_| none()),
        //
        p(AGENT, t!("Named controls and form fields", "Contrôles et champs nommés"), t!("Accessibility tree is well-formed", "Arbre d'accessibilité bien formé"), &["agent-accessibility-tree"], Close, t!("Lighthouse groups several accessibility rules here.", "Lighthouse regroupe ici plusieurs règles d'accessibilité."), |a| count(i(a, "unnamedInteractiveElements").max(i(a, "formsWithoutLabels")))),
        p(AGENT, t!("One main region", "Une seule région principale"), t!("Document has a main landmark", "Le document a une région main"), &["landmark-one-main"], Same, t!("Lighthouse counts it in Accessibility.", "Lighthouse le compte dans l'accessibilité."), |a| ok(i(a, "mainCount") == 1)),
        p(AGENT, t!("Named dialogs and menus, table headers", "Dialogues et menus nommés, en-têtes de tableau"), "", &[], OursOnly, "", |_| none()),
        p(AGENT, "", "llms.txt, WebMCP", &["llms-txt", "webmcp-form-coverage", "webmcp-schema-validity"], TheirsOnly, t!("New files and tools made for AI agents.", "Nouveaux fichiers et outils destinés aux agents d'IA."), |_| none()),
    ]
}

/// Lighthouse's id for one of our categories.
pub fn category_id(name: &str) -> String {
    name.to_lowercase().replace(' ', "-")
}

/// Lighthouse's 0–100 score for one of our categories.
pub fn category_score(results: &Value, name: &str) -> Option<i64> {
    results.pointer(&format!("/scores/{}", category_id(name))).and_then(Value::as_i64)
}

/// The address to run Lighthouse on. A `<frameset>` never paints anything itself, which
/// Lighthouse waits for in vain, so its main frame is used.
pub fn target(audit: &Value) -> String {
    let main = s(&Value::Object(obj(audit, "frameset").clone()), "main");
    if main.is_empty() { s(audit, "url") } else { main }
}

/// Keeps what the comparison needs of Lighthouse's report (which can weigh megabytes).
fn summarize(report: &Value, at: u64) -> Result<Value, String> {
    let failed = report.pointer("/runtimeError/message").and_then(Value::as_str);
    if let Some(e) = failed.filter(|_| report.pointer("/runtimeError/code").and_then(Value::as_str) != Some("NO_ERROR")) {
        return Err(tf!("Lighthouse couldn't audit the page: {e}", "Lighthouse n'a pas pu auditer la page : {e}"));
    }
    let mut scores = Map::new();
    for (id, c) in obj(report, "categories") {
        scores.insert(id.clone(), dbl(c, "score").map_or(Value::Null, |v| json!((v * 100.0).round() as i64)));
    }
    if scores.is_empty() {
        return Err(t!("Lighthouse returned an empty report.", "Lighthouse a renvoyé un rapport vide.").into());
    }
    let mut audits = Map::new();
    for id in pairs().iter().flat_map(|p| p.ids) {
        if let Some(a) = report.pointer(&format!("/audits/{id}")) {
            audits.insert(id.to_string(), json!({
                "score": a.get("score"), "mode": a.get("scoreDisplayMode"),
                "value": a.get("numericValue"), "unit": a.get("numericUnit"),
                "items": a.pointer("/details/items").and_then(Value::as_array).map_or(0, Vec::len),
            }));
        }
    }
    Ok(json!({ "version": report.get("lighthouseVersion"), "url": report.get("requestedUrl"), "at": at, "scores": scores, "audits": audits }))
}

// ---- running it -----------------------------------------------------------------------

/// The major version whose audit ids `pairs` uses.
const PACKAGE: &str = "lighthouse@13";
const TIMEOUT: Duration = Duration::from_secs(240);

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Tool {
    /// The `lighthouse` command is installed.
    Installed,
    /// Node is there: `npx` fetches Lighthouse from npm (and keeps it).
    Npx,
    Missing,
}

/// Which way Lighthouse can run on this computer.
pub fn tool() -> Tool {
    find().map_or(Tool::Missing, |(t, _)| t)
}

fn find() -> Option<(Tool, PathBuf)> {
    let ext = if cfg!(windows) { ".cmd" } else { "" };
    let dirs = search_dirs();
    let locate = |name: &str| dirs.iter().map(|d| d.join(format!("{name}{ext}"))).find(|p| p.is_file());
    locate("lighthouse").map(|p| (Tool::Installed, p)).or_else(|| locate("npx").map(|p| (Tool::Npx, p)))
}

/// `PATH`, plus where Node usually lives: apps opened from the Finder get a bare `PATH`.
fn search_dirs() -> Vec<PathBuf> {
    let mut dirs: Vec<PathBuf> = std::env::var_os("PATH").map(|p| std::env::split_paths(&p).collect()).unwrap_or_default();
    #[cfg(windows)]
    {
        dirs.extend(std::env::var_os("APPDATA").map(|d| PathBuf::from(d).join("npm")));
        dirs.extend(std::env::var_os("ProgramFiles").map(|d| PathBuf::from(d).join("nodejs")));
    }
    #[cfg(not(windows))]
    {
        dirs.extend(["/opt/homebrew/bin", "/usr/local/bin"].map(PathBuf::from));
        if let Some(home) = std::env::var_os("HOME").map(PathBuf::from) {
            dirs.push(home.join(".volta/bin"));
            // Version managers: the newest Node first.
            for (root, bin) in [(".nvm/versions/node", "bin"), (".local/share/fnm/node-versions", "installation/bin")] {
                let mut found: Vec<(semver::Version, PathBuf)> = std::fs::read_dir(home.join(root))
                    .into_iter()
                    .flatten()
                    .flatten()
                    .filter_map(|e| Some((semver::Version::parse(e.file_name().to_str()?.trim_start_matches('v')).ok()?, e.path().join(bin))))
                    .collect();
                found.sort_by(|a, b| b.0.cmp(&a.0));
                dirs.extend(found.into_iter().map(|f| f.1));
            }
        }
    }
    dirs
}

#[derive(Default)]
struct Control {
    cancelled: AtomicBool,
    interrupted: AtomicBool,
    /// 0 when nothing runs.
    pid: AtomicU32,
}

impl Control {
    /// Asks Lighthouse to stop, once. On Ctrl-C it closes the Chrome it opened.
    fn interrupt(&self) {
        let pid = self.pid.load(Ordering::SeqCst);
        if pid != 0 && !self.interrupted.swap(true, Ordering::SeqCst) {
            signal(pid, false);
        }
    }
}

/// Signals the whole group: npx, Node and Lighthouse.
fn signal(pid: u32, force: bool) {
    #[cfg(windows)]
    let mut cmd = {
        let _ = force;
        let mut c = Command::new("taskkill");
        c.args(["/T", "/F", "/PID", &pid.to_string()]);
        c
    };
    #[cfg(not(windows))]
    let mut cmd = {
        let mut c = Command::new("/bin/kill");
        c.args([if force { "-KILL" } else { "-INT" }, "--", &format!("-{pid}")]);
        c
    };
    quiet(&mut cmd);
    let _ = cmd.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).status();
}

/// No console window flashing up on Windows.
fn quiet(cmd: &mut Command) {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt as _;
        cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    #[cfg(not(windows))]
    let _ = cmd;
}

/// A Lighthouse run in the background. Dropping it stops Lighthouse.
pub struct Run(Arc<Control>);

impl Run {
    pub fn start(url: String) -> (Run, oneshot::Receiver<Result<Value, String>>) {
        let (tx, rx) = oneshot::channel();
        let control = Arc::new(Control::default());
        let shared = control.clone();
        std::thread::spawn(move || {
            let _ = tx.send(run(&url, &shared));
        });
        (Run(control), rx)
    }

    pub fn stop(&self) {
        self.0.cancelled.store(true, Ordering::SeqCst);
        self.0.interrupt();
    }
}

impl Drop for Run {
    fn drop(&mut self) {
        self.stop();
    }
}

fn run(url: &str, control: &Control) -> Result<Value, String> {
    let (tool, program) = find().ok_or_else(|| t!("Lighthouse needs Node.js. Install it from nodejs.org, then try again.", "Lighthouse nécessite Node.js. Installez-le depuis nodejs.org, puis réessayez.").to_string())?;
    let at = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default();
    let dir = std::env::temp_dir().join(format!("3cs-lighthouse-{}-{}", std::process::id(), at.as_nanos()));
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let outcome = run_in(&dir, tool, &program, url, control).and_then(|report| summarize(&report, at.as_secs()));
    let _ = std::fs::remove_dir_all(&dir);
    outcome
}

fn chrome_flags(url: &str) -> &'static str {
    // Chrome tries https:// first even for http:// addresses, and Lighthouse loses the page
    // when the site has no HTTPS at all. It takes both features off to prevent that.
    if url.starts_with("http://") { "--chrome-flags=--headless=new --disable-features=HttpsUpgrades,HttpsFirstBalancedModeAutoEnable" } else { "--chrome-flags=--headless=new" }
}

fn run_in(dir: &Path, tool: Tool, program: &Path, url: &str, control: &Control) -> Result<Value, String> {
    let (report, log) = (dir.join("report.json"), dir.join("log.txt"));
    let mut cmd = Command::new(program);
    if tool == Tool::Npx {
        cmd.args(["--yes", "--prefer-offline", PACKAGE]);
    }
    // Desktop, like the 1280 px page our own audit loads.
    cmd.arg(url).args(["--preset=desktop", "--output=json", "--quiet", "--no-enable-error-reporting", chrome_flags(url)]);
    let mut output = std::ffi::OsString::from("--output-path=");
    output.push(&report);
    cmd.arg(output);
    // `node` sits next to npx.
    let path = program.parent().map(Path::to_path_buf).into_iter().chain(search_dirs());
    if let Ok(path) = std::env::join_paths(path) {
        cmd.env("PATH", path);
    }
    let file = std::fs::File::create(&log).map_err(|e| e.to_string())?;
    cmd.current_dir(dir).stdin(Stdio::null()).stdout(Stdio::null()).stderr(file);
    quiet(&mut cmd);
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt as _;
        cmd.process_group(0);
    }
    let mut child = cmd.spawn().map_err(|e| tf!("Couldn't start Lighthouse: {e}", "Impossible de lancer Lighthouse : {e}"))?;
    control.pid.store(child.id(), Ordering::SeqCst);
    let ended = wait(&mut child, control);
    control.pid.store(0, Ordering::SeqCst);
    ended?;
    // A page that couldn't be audited still gets a report, which says why.
    match std::fs::read_to_string(&report).ok().and_then(|r| serde_json::from_str(&r).ok()) {
        Some(report) => Ok(report),
        None => Err(explain(&String::from_utf8_lossy(&std::fs::read(&log).unwrap_or_default()))),
    }
}

fn wait(child: &mut Child, control: &Control) -> Result<(), String> {
    let started = Instant::now();
    let mut stopping: Option<Instant> = None;
    loop {
        if child.try_wait().map_err(|e| e.to_string())?.is_some() {
            break;
        }
        if stopping.is_none() && (control.cancelled.load(Ordering::SeqCst) || started.elapsed() > TIMEOUT) {
            control.interrupt();
            stopping = Some(Instant::now());
        }
        if stopping.is_some_and(|s| s.elapsed() > Duration::from_secs(5)) {
            signal(child.id(), true);
            let _ = child.wait();
            break;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    if control.cancelled.load(Ordering::SeqCst) {
        Err(t!("Stopped.", "Arrêté.").into())
    } else if stopping.is_some() {
        Err(t!("Lighthouse took more than 4 minutes and was stopped.", "Lighthouse a dépassé 4 minutes et a été arrêté.").into())
    } else {
        Ok(())
    }
}

/// What went wrong, from Lighthouse's (or npm's) output.
fn explain(log: &str) -> String {
    if log.contains("No Chrome installations found") || log.contains("ERR_LAUNCHER") || log.contains("CHROME_PATH") {
        return t!("Lighthouse needs Google Chrome, which wasn't found on this computer.", "Lighthouse nécessite Google Chrome, introuvable sur cet ordinateur.").into();
    }
    if log.contains("npm error") && ["ENOTFOUND", "ETIMEDOUT", "ECONNREFUSED", "EAI_AGAIN"].iter().any(|e| log.contains(e)) {
        return t!("Couldn't download Lighthouse from npm. Check your connection.", "Impossible de télécharger Lighthouse depuis npm. Vérifiez votre connexion.").into();
    }
    let lines = || log.lines().map(str::trim).filter(|l| !l.is_empty());
    let line = lines().find(|l| l.contains("rror")).or_else(|| lines().last()).unwrap_or(t!("no details given", "aucun détail fourni"));
    let line: String = line.trim_start_matches("Runtime error encountered: ").chars().take(300).collect();
    tf!("Lighthouse failed: {line}", "Lighthouse a échoué : {line}")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn report() -> Value {
        json!({
            "lighthouseVersion": "13.9.1", "requestedUrl": "https://example.com/",
            "categories": { "performance": { "score": 0.704 }, "seo": { "score": null } },
            "audits": {
                "largest-contentful-paint": { "score": 1, "scoreDisplayMode": "numeric", "numericValue": 604.4, "numericUnit": "millisecond" },
                "image-alt": { "score": 0, "scoreDisplayMode": "binary", "details": { "items": [1, 2] } },
                "has-hsts": { "score": 1, "scoreDisplayMode": "informative" },
                "label": { "score": null, "scoreDisplayMode": "notApplicable" },
                "select-name": { "score": 1, "scoreDisplayMode": "binary" },
                "screenshot-thumbnails": { "score": 1, "scoreDisplayMode": "informative", "details": { "items": ["big"] } }
            }
        })
    }

    #[test]
    fn keeps_what_the_comparison_needs() {
        let r = summarize(&report(), 5).unwrap();
        assert_eq!(category_score(&r, "Performance"), Some(70));
        assert_eq!(category_score(&r, "SEO"), None);
        assert!(r["audits"].get("screenshot-thumbnails").is_none());
        let side = |id: &str| pairs().iter().find(|p| p.ids.contains(&id)).unwrap().their_side(&r);
        assert_eq!((side("largest-contentful-paint").verdict, side("largest-contentful-paint").text.as_str()), (Verdict::Pass, "604 ms"));
        assert_eq!((side("image-alt").verdict, side("image-alt").text.as_str()), (Verdict::Fail, "2"));
        assert_eq!(side("has-hsts").verdict, Verdict::Info);
        assert_eq!(side("label").verdict, Verdict::Pass);
        assert_eq!(side("robots-txt").verdict, Verdict::None);
    }

    #[test]
    fn reports_failures() {
        let e = summarize(&json!({ "runtimeError": { "code": "NO_FCP", "message": "No paint" }, "categories": { "seo": {} } }), 0);
        assert!(e.unwrap_err().contains("No paint"));
        assert!(summarize(&json!({}), 0).is_err());
        assert!(explain("x\nRuntime error encountered: Target closed\n  at y").ends_with("failed: Target closed"));
        assert!(explain("Error: No Chrome installations found.").contains("Chrome"));
    }

    #[test]
    fn compares_both_sides() {
        let audit = json!({ "images": 3, "missingAlt": 2, "extras": { "vitals": { "lcp": 3000 } } });
        let r = summarize(&report(), 0).unwrap();
        let agree = |id: &str| {
            let all = pairs();
            let p = all.iter().find(|p| p.ids.contains(&id)).unwrap();
            agreement(&p.our_side(&audit), &p.their_side(&r))
        };
        assert_eq!(agree("image-alt"), Some(true));
        assert_eq!(agree("largest-contentful-paint"), Some(false));
        assert_eq!(agree("has-hsts"), None);
        assert_eq!(agree("speed-index"), None);
    }

    #[test]
    fn pairs_are_complete() {
        for p in pairs() {
            assert!(crate::evaluator::CATEGORY_ORDER.contains(&p.category));
            assert_eq!(p.ours.is_empty(), p.kind == Match::TheirsOnly, "{}{}", p.ours, p.theirs);
            assert_eq!(p.theirs.is_empty(), p.kind == Match::OursOnly, "{}{}", p.ours, p.theirs);
            assert!(!matches!(p.kind, Match::Same | Match::Close) || !p.ids.is_empty());
        }
    }

    #[test]
    fn framesets_use_their_main_frame() {
        assert_eq!(target(&json!({ "url": "http://a.com/" })), "http://a.com/");
        assert_eq!(target(&json!({ "url": "http://a.com/", "frameset": { "main": "http://a.com/b.htm" } })), "http://a.com/b.htm");
    }

    /// The real thing (needs Node, Chrome and a network): `LH_URL=… cargo test real_run -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn real_run() {
        let url = std::env::var("LH_URL").unwrap_or_else(|_| "https://example.com/".into());
        let r = run(&url, &Control::default()).unwrap();
        println!("{r:#}");
        assert!(category_score(&r, "Performance").is_some());
        let known = obj(&r, "audits");
        let gone: Vec<_> = pairs().iter().flat_map(|p| p.ids).filter(|id| !known.contains_key(**id)).collect();
        assert!(gone.is_empty(), "audits this Lighthouse doesn't have: {gone:?}");
    }

    /// Stopping must also close the Chrome Lighthouse opened.
    #[test]
    #[ignore]
    fn real_stop() {
        let (run, rx) = Run::start("https://example.com/".into());
        std::thread::sleep(Duration::from_secs(8));
        let started = Instant::now();
        run.stop();
        assert!(futures::executor::block_on(rx).unwrap().is_err());
        println!("stopped in {:?}", started.elapsed());
    }
}
