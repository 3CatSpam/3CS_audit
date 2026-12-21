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

/// A category's name for display (`CATEGORY_ORDER` keeps the English keys).
pub fn category_name(key: &str) -> &'static str {
    match key {
        "Performance" => "Performance",
        "Accessibility" => t!("Accessibility", "Accessibilité"),
        "Best Practices" => t!("Best Practices", "Bonnes pratiques"),
        "SEO" => "SEO",
        _ => t!("Agentic Browsing", "Navigation par agents"),
    }
}

/// How each category in `CATEGORY_ORDER` is weighted.
pub fn category_help(index: usize) -> &'static str {
    if crate::i18n::fr() { CATEGORY_HELP_FR[index] } else { CATEGORY_HELP[index] }
}

const CATEGORY_HELP_FR: [&str; 5] = [
    "Pondéré : chargement, LCP, CLS, FCP et TTFB, CSS/JS bloquant le rendu, lazy-loading, compression, poids de la page, taille du DOM. Les quasi-réussites rapportent la moitié des points ; les mesures que le moteur ne peut pas faire ne coûtent jamais de points.",
    "Pondéré : texte alternatif, langue et ordre des titres comptent le plus ; les pages où ≤ 10 % des éléments échouent obtiennent une partie des points.",
    "Pondéré : HTTPS, contenu mixte et sécurité des formulaires de mot de passe comptent le plus, puis les en-têtes de sécurité (HSTS, CSP, nosniff, framing, referrer).",
    "Pondéré : présence du titre et de la description, viewport, indexabilité et accès robots.txt comptent le plus ; un titre ou une description de longueur un peu décalée rapporte la moitié des points. Sitemap, liens cassés et placement des mots-clés comptent aussi.",
    "Pondéré : les contrôles nommés et une seule région principale comptent le plus ; quelques éléments sans nom rapportent une partie des points.",
];

const CATEGORY_HELP: [&str; 5] = [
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
    c.check(!title.is_empty(), t!("Missing page title", "Titre de page manquant"), t!("Page has a title", "La page a un titre"), true,
        t!("Add a <title> describing the page in 30–60 characters: it becomes the blue link text in search results.", "Ajoutez un <title> qui décrit la page en 30 à 60 caractères : c'est le lien bleu affiché dans les résultats de recherche."));
    if !title.is_empty() {
        c.check((30..=60).contains(&title_len), tf!("Title length is {title_len} (target 30–60)", "Le titre fait {title_len} caractères (cible : 30–60)"), t!("Title length is healthy", "Longueur du titre correcte"), false,
            t!("Rewrite the title to 30–60 characters: main keyword first, brand name last.", "Réécrivez le titre en 30 à 60 caractères : mot-clé principal en premier, nom de marque à la fin."));
    }
    c.check(!description.is_empty(), t!("Missing meta description", "Meta description manquante"), t!("Meta description present", "Meta description présente"), true,
        t!("Add <meta name=\"description\"> (70–160 characters) summarizing the page: search engines show it under the title.", "Ajoutez <meta name=\"description\"> (70 à 160 caractères) qui résume la page : les moteurs de recherche l'affichent sous le titre."));
    if !description.is_empty() {
        c.check((70..=160).contains(&desc_len), tf!("Description length is {desc_len} (target 70–160)", "La description fait {desc_len} caractères (cible : 70–160)"), t!("Description length is healthy", "Longueur de la description correcte"), false,
            t!("Trim or expand the meta description to 70–160 characters so it is not truncated.", "Raccourcissez ou allongez la meta description à 70–160 caractères pour qu'elle ne soit pas tronquée."));
    }
    c.check(h1.len() == 1, tf!("Expected exactly one H1; found {}", "Un seul H1 attendu ; {} trouvé(s)", h1.len()), t!("Exactly one H1", "Un seul H1"), true,
        t!("Use exactly one <h1> per page and demote the others to <h2>/<h3>: the H1 is the page's headline for crawlers.", "Utilisez un seul <h1> par page et passez les autres en <h2>/<h3> : le H1 est le titre principal de la page pour les robots."));
    c.check(!s(a, "canonical").is_empty(), t!("Missing canonical URL", "URL canonique manquante"), t!("Canonical URL present", "URL canonique présente"), false,
        t!("Add <link rel=\"canonical\" href=\"…\"> pointing at the preferred URL to stop duplicate-content splits.", "Ajoutez <link rel=\"canonical\" href=\"…\"> vers l'URL de référence pour éviter le contenu dupliqué."));
    c.check(!s(a, "viewport").is_empty(), t!("Missing viewport meta tag", "Balise meta viewport manquante"), t!("Viewport configured", "Viewport configuré"), true,
        t!("Add <meta name=\"viewport\" content=\"width=device-width, initial-scale=1\">, or mobile rendering breaks.", "Ajoutez <meta name=\"viewport\" content=\"width=device-width, initial-scale=1\">, sinon l'affichage mobile est cassé."));
    c.check(!s(a, "lang").is_empty(), t!("Missing html lang attribute", "Attribut lang manquant sur html"), t!("Document language declared", "Langue du document déclarée"), false,
        t!("Set <html lang=\"…\"> to the page language; screen readers and search engines both rely on it.", "Indiquez la langue de la page avec <html lang=\"…\"> ; lecteurs d'écran et moteurs de recherche s'en servent."));
    c.check(b(a, "noindex") != Some(true), t!("Page declares noindex", "La page déclare noindex"), t!("Page is indexable", "La page est indexable"), true,
        t!("Remove the noindex robots directive (meta or X-Robots-Tag header) if this page should appear in search results.", "Supprimez la directive noindex (meta ou en-tête X-Robots-Tag) si cette page doit apparaître dans les résultats de recherche."));
    c.check(missing_alt == 0, tf!("{missing_alt} of {images} images missing useful alt text", "{missing_alt} image(s) sur {images} sans texte alternatif utile"), t!("All images have alt text", "Toutes les images ont un texte alternatif"), false,
        t!("Describe every meaningful image in its alt attribute; mark purely decorative ones with alt=\"\".", "Décrivez chaque image utile dans son attribut alt ; marquez les images purement décoratives avec alt=\"\"."));
    c.check(empty_links == 0, tf!("{empty_links} of {links} links have no accessible name", "{empty_links} lien(s) sur {links} sans nom accessible"), t!("All links have accessible names", "Tous les liens ont un nom accessible"), false,
        t!("Give icon- or image-only links an aria-label so screen readers can announce them.", "Ajoutez un aria-label aux liens composés uniquement d'une icône ou d'une image pour que les lecteurs d'écran puissent les annoncer."));
    c.check(i(a, "genericLinks") == 0, t!("Generic link text such as ‘click here’ found", "Texte de lien générique trouvé (« cliquez ici »)"), t!("Link text is descriptive", "Les textes de lien sont descriptifs"), false,
        t!("Replace “click here”-style link text with words that describe the destination.", "Remplacez les textes du type « cliquez ici » par des mots qui décrivent la destination."));
    let heading_skips = headings.windows(2).filter(|w| w[1] > w[0] + 1).count();
    c.check(heading_skips == 0, t!("Heading hierarchy skips a level", "La hiérarchie des titres saute un niveau"), t!("Heading hierarchy is ordered", "La hiérarchie des titres est ordonnée"), false,
        t!("Step headings one level at a time (h1 → h2 → h3) without skipping levels.", "Descendez d'un niveau de titre à la fois (h1 → h2 → h3) sans en sauter."));
    // The JSON-LD analyser (Structured Data view); audits from before 0.6.1 only carry counts.
    let ld = crate::jsonld::analyze(a);
    let ld_errors = ld.errors() - ld.syntax.len();
    c.check(i(a, "invalidStructuredData") == 0, t!("Invalid JSON-LD structured data", "Données structurées JSON-LD invalides"), t!("JSON-LD parses correctly", "Le JSON-LD est valide"), false,
        if ld.collected {
            t!("Open Structured Data: it points to the exact line, explains the mistake and gives a repaired copy of the block.", "Ouvrez Données structurées : la vue indique la ligne exacte, explique l'erreur et donne une copie réparée du bloc.")
        } else {
            t!("Fix the JSON-LD blocks so they parse: Google's Rich Results Test pinpoints the exact lines.", "Corrigez les blocs JSON-LD pour qu'ils soient valides : le test des résultats enrichis de Google indique les lignes exactes.")
        });
    if ld.collected && !ld.items.is_empty() {
        c.check(ld_errors == 0, tf!("{ld_errors} structured data error(s) block rich results", "{ld_errors} erreur(s) de données structurées bloquent les résultats enrichis"), t!("Structured data has what rich results require", "Les données structurées ont ce qu'exigent les résultats enrichis"), false,
            t!("Open Structured Data for each error, its fix and a corrected copy of the block to paste back.", "Ouvrez Données structurées pour chaque erreur, son correctif et une copie corrigée du bloc à recoller."));
        let ld_warnings = ld.warnings();
        if ld_warnings > 0 {
            c.tips.push((
                tf!("{ld_warnings} structured data recommendation(s)", "{ld_warnings} recommandation(s) sur les données structurées"),
                t!("Recommended properties make rich results richer (images, ratings, dates): see Structured Data.", "Les propriétés recommandées enrichissent les résultats (images, notes, dates) : voir Données structurées.").into(),
            ));
        }
    }
    for g in &ld.suggestions {
        c.tips.push((
            tf!("No {} structured data", "Pas de données structurées {}", g.title),
            tf!("{} Structured Data has a ready-made block to copy.", "{} Données structurées propose un bloc prêt à copier.", g.why),
        ));
    }
    c.check(i(a, "formsWithoutLabels") == 0, t!("Form controls without accessible labels", "Champs de formulaire sans libellé accessible"), t!("Form controls are labelled", "Les champs de formulaire ont un libellé"), false,
        t!("Pair every input, select and textarea with a <label for=\"…\"> or aria-label.", "Associez chaque input, select et textarea à un <label for=\"…\"> ou un aria-label."));
    c.check(i(a, "duplicateIds") == 0, t!("Duplicate element IDs found", "Identifiants d'éléments en double"), t!("Element IDs are unique", "Les identifiants d'éléments sont uniques"), false,
        t!("Make every id unique: duplicates silently break anchors, labels and scripts.", "Rendez chaque id unique : les doublons cassent sans bruit les ancres, les libellés et les scripts."));
    c.check(is_true(a, "https"), t!("Page is not served over HTTPS", "La page n'est pas servie en HTTPS"), t!("Page uses HTTPS", "La page utilise HTTPS"), true,
        t!("Serve the site over HTTPS with a valid certificate (Let's Encrypt is free) and redirect all HTTP traffic.", "Servez le site en HTTPS avec un certificat valide (Let's Encrypt est gratuit) et redirigez tout le trafic HTTP."));
    c.check(i(a, "mixedContent") == 0, t!("Mixed-content resources found", "Contenu mixte trouvé"), t!("No mixed content", "Aucun contenu mixte"), true,
        t!("Load every sub-resource over https://. Browsers block or flag http:// scripts, images and iframes on secure pages.", "Chargez toutes les ressources en https:// : les navigateurs bloquent ou signalent les scripts, images et iframes en http:// sur les pages sécurisées."));
    c.check(i(a, "unsafeBlankLinks") == 0, t!("New-window links missing noopener/noreferrer", "Liens vers une nouvelle fenêtre sans noopener/noreferrer"), t!("New-window links are isolated", "Les liens vers une nouvelle fenêtre sont isolés"), false,
        t!("Add rel=\"noopener\" (or \"noreferrer\") to every target=\"_blank\" link.", "Ajoutez rel=\"noopener\" (ou \"noreferrer\") à chaque lien target=\"_blank\"."));
    c.check(i(a, "buttonsWithoutNames") == 0, t!("Buttons without accessible names", "Boutons sans nom accessible"), t!("Buttons have accessible names", "Les boutons ont un nom accessible"), false,
        t!("Name icon-only buttons with aria-label or visible text.", "Nommez les boutons composés d'une icône avec un aria-label ou un texte visible."));
    c.check(i(a, "iframesWithoutTitles") == 0, t!("Iframes without titles", "Iframes sans titre"), t!("Iframes have titles", "Les iframes ont un titre"), false,
        t!("Add a short title attribute describing each iframe's purpose.", "Ajoutez à chaque iframe un attribut title court qui décrit son rôle."));
    c.check(i(a, "videosWithoutCaptions") == 0, t!("Videos without caption tracks", "Vidéos sans sous-titres"), t!("Video captions are present", "Les vidéos ont des sous-titres"), false,
        t!("Provide <track kind=\"captions\"> for every video element.", "Fournissez un <track kind=\"captions\"> pour chaque vidéo."));
    c.check(i(a, "passwordFormsGet") == 0, t!("Password form submits with GET", "Formulaire de mot de passe envoyé en GET"), t!("Password forms avoid GET", "Les formulaires de mot de passe n'utilisent pas GET"), true,
        t!("Switch password forms to method=\"post\" so credentials never land in URLs, history or server logs.", "Passez les formulaires de mot de passe en method=\"post\" pour que les identifiants n'apparaissent jamais dans les URL, l'historique ou les journaux du serveur."));
    c.check(i(a, "deprecatedElements") == 0, t!("Deprecated HTML elements found", "Éléments HTML obsolètes trouvés"), t!("No deprecated HTML elements", "Aucun élément HTML obsolète"), false,
        t!("Replace <font>/<center>/<marquee>/<frameset> markup with CSS and modern layout.", "Remplacez les balises <font>/<center>/<marquee>/<frameset> par du CSS et une mise en page moderne."));
    // Only on old <frameset> pages (both engines merge the frames before measuring).
    if let Some(frames) = obj_opt(a, "frameset").map(as_value) {
        let (total, read) = (i(&frames, "frames"), i(&frames, "read"));
        c.critical.push(tf!("Page is built with frames (<frameset>, {total} frames)", "La page est construite avec des cadres (<frameset>, {total} cadres)"));
        c.tips.push((c.critical[c.critical.len() - 1].clone(),
            t!("Rebuild it as one HTML page with <nav> and <main>. The page's own document is empty, so search engines index each frame separately, without its menu, and phones display it poorly.", "Reconstruisez-la en une seule page HTML avec <nav> et <main>. Le document de la page est vide : les moteurs de recherche indexent chaque cadre séparément, sans son menu, et les téléphones l'affichent mal.").into()));
        if read < total {
            let w = tf!("{} frame(s) from other sites couldn't be read", "{} cadre(s) d'autres sites illisible(s)", total - read);
            c.warn(w.clone(), w, t!("Their words, links and images are missing from this report. Audit their addresses directly.", "Leurs mots, liens et images manquent dans ce rapport. Auditez directement leurs adresses."));
        }
    }
    c.check(b(a, "metaRefresh") != Some(true), t!("Meta refresh redirect detected", "Redirection meta refresh détectée"), t!("No meta refresh redirect", "Aucune redirection meta refresh"), false,
        t!("Replace the meta refresh with a server-side 301/302 redirect.", "Remplacez le meta refresh par une redirection 301/302 côté serveur."));
    c.check(i(a, "landmarks") > 0, t!("No semantic page landmarks", "Aucune région sémantique"), t!("Semantic landmarks present", "Régions sémantiques présentes"), false,
        t!("Wrap the page in semantic regions: <main>, <nav>, <header>, <footer>.", "Structurez la page en régions sémantiques : <main>, <nav>, <header>, <footer>."));
    let low_contrast = i(a, "lowContrastText");
    if measured("lowContrastText") {
        c.check(low_contrast == 0, tf!("{low_contrast} text elements below WCAG AA contrast", "{low_contrast} éléments de texte sous le contraste WCAG AA"), t!("Text contrast meets WCAG AA", "Le contraste du texte respecte WCAG AA"), false,
            t!("Raise text contrast to at least 4.5:1 (3:1 for large text) against its background.", "Augmentez le contraste du texte à au moins 4,5:1 (3:1 pour les grands textes) par rapport au fond."));
    } else {
        unmeasured.push(t!("Text contrast (WCAG AA)", "Contraste du texte (WCAG AA)").into());
    }
    c.check(b(a, "zoomDisabled") != Some(true), t!("Pinch-zoom is disabled by the viewport", "Le zoom est désactivé par le viewport"), t!("Zooming is allowed", "Le zoom est autorisé"), false,
        t!("Remove user-scalable=no / maximum-scale below 2 from the viewport tag so people can zoom.", "Retirez user-scalable=no / un maximum-scale inférieur à 2 de la balise viewport pour permettre le zoom."));
    c.check(i(a, "positiveTabindex") == 0, t!("Positive tabindex values reorder keyboard focus", "Des tabindex positifs changent l'ordre du focus clavier"), t!("Keyboard focus follows the page order", "Le focus clavier suit l'ordre de la page"), false,
        t!("Use tabindex=\"0\" or DOM order instead of positive tabindex values.", "Utilisez tabindex=\"0\" ou l'ordre du DOM plutôt que des tabindex positifs."));
    c.check(i(a, "hiddenFocusable") == 0, t!("Focusable elements hidden from screen readers (aria-hidden)", "Éléments focalisables masqués aux lecteurs d'écran (aria-hidden)"), t!("No focusable content is aria-hidden", "Aucun contenu focalisable n'est en aria-hidden"), false,
        t!("Don't put links, buttons or fields inside aria-hidden=\"true\"; hide them with inert or remove them from the tab order.", "Ne mettez pas de liens, boutons ou champs dans aria-hidden=\"true\" ; masquez-les avec inert ou retirez-les de l'ordre de tabulation."));
    c.check(i(a, "autoplayWithSound") == 0, t!("Media autoplays with sound", "Média en lecture automatique avec le son"), t!("No media autoplays with sound", "Aucun média en lecture automatique avec le son"), false,
        t!("Mute autoplaying media or let the user start it.", "Coupez le son des médias en lecture automatique ou laissez l'utilisateur les lancer."));
    c.check(i(a, "placeholderAltText") == 0, t!("Images with placeholder alt text (file names, ‘image’…)", "Images avec un alt de remplissage (noms de fichiers, « image »…)"), t!("Alt text is descriptive", "Les textes alternatifs sont descriptifs"), false,
        t!("Describe what each image shows; use alt=\"\" only for purely decorative images.", "Décrivez ce que montre chaque image ; réservez alt=\"\" aux images purement décoratives."));
    c.check(i(a, "unnamedImageRoles") == 0, t!("role=\"img\" elements without a name", "Éléments role=\"img\" sans nom"), t!("role=\"img\" elements are named", "Les éléments role=\"img\" ont un nom"), false,
        t!("Give every role=\"img\" element an aria-label.", "Donnez un aria-label à chaque élément role=\"img\"."));
    if measured("smallTapTargets") {
        c.check(i(a, "smallTapTargets") == 0, tf!("{} controls smaller than 24×24 px", "{} contrôles plus petits que 24×24 px", i(a, "smallTapTargets")), t!("Controls are large enough to tap", "Les contrôles sont assez grands pour être touchés"), false,
            t!("Make buttons, links and checkboxes at least 24×24 px (WCAG 2.2 target size).", "Faites des boutons, liens et cases d'au moins 24×24 px (taille de cible WCAG 2.2)."));
    } else {
        unmeasured.push(t!("Tap target sizes", "Taille des cibles tactiles").into());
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
        tf!("Weak internal linking: only {internal_unique} distinct internal link target{}", "Maillage interne faible : seulement {internal_unique} cible{0} interne{0} distincte{0}", if internal_unique == 1 { "" } else { "s" }),
        tf!("Internal linking is present ({internal_unique} distinct targets)", "Maillage interne présent ({internal_unique} cibles distinctes)"), false,
        t!("Link to at least 3–5 related pages of your own site from this page so crawlers and visitors can move through the site.", "Depuis cette page, liez au moins 3 à 5 pages connexes de votre site pour que robots et visiteurs puissent y circuler."));
    c.check(internal_total == 0 || content_links > 0, t!("No contextual internal links inside the main content", "Aucun lien interne dans le contenu principal"), t!("Internal links appear inside the content", "Des liens internes figurent dans le contenu"), false,
        t!("Add links from the body text (not only the menu/footer) to related pages, using descriptive anchor text.", "Ajoutez des liens depuis le texte (pas seulement le menu ou le pied de page) vers des pages connexes, avec des ancres descriptives."));
    c.check(internal_empty + internal_generic == 0, tf!("{} internal links with empty or generic anchor text", "{} liens internes avec une ancre vide ou générique", internal_empty + internal_generic), t!("Internal anchor text is descriptive", "Les ancres internes sont descriptives"), false,
        t!("Use anchors that describe the target page (“pricing plans”, not “here”): they tell search engines what the linked page is about.", "Utilisez des ancres qui décrivent la page cible (« nos tarifs », pas « ici ») : elles indiquent aux moteurs de recherche le sujet de la page liée."));
    c.check(internal_nofollow == 0, tf!("{internal_nofollow} internal links marked nofollow", "{internal_nofollow} liens internes en nofollow"), t!("Internal links are followed", "Les liens internes sont suivis"), false,
        t!("Remove rel=\"nofollow\" from your own pages: it blocks link equity from flowing through the site.", "Retirez rel=\"nofollow\" de vos propres pages : il empêche le jus de lien de circuler sur le site."));
    c.check(avg_depth <= 4.0, tf!("Internal links point deep in the site (average depth {})", "Les liens internes pointent loin dans le site (profondeur moyenne {})", fmt_f(avg_depth)), t!("Internal links stay shallow", "Les liens internes restent peu profonds"), false,
        t!("Keep important pages within 3 clicks of the home page: surface deep pages from hubs and the navigation.", "Gardez les pages importantes à moins de 3 clics de l'accueil : remontez les pages profondes via des pages hubs et la navigation."));
    if breadcrumb_expected {
        c.check(is_true(&li, "breadcrumb"), t!("No breadcrumb trail on a nested page", "Pas de fil d'Ariane sur une page imbriquée"), t!("Breadcrumb trail present", "Fil d'Ariane présent"), false,
            t!("Add a breadcrumb (and BreadcrumbList JSON-LD): it shows the page hierarchy to visitors and search engines.", "Ajoutez un fil d'Ariane (et un JSON-LD BreadcrumbList) : il montre la hiérarchie de la page aux visiteurs et aux moteurs de recherche."));
    }
    c.check(links <= 300, tf!("Very high link count ({links} links)", "Nombre de liens très élevé ({links} liens)"), t!("Link count is reasonable", "Nombre de liens raisonnable"), false,
        t!("Pages with hundreds of links dilute link equity: prune footer/mega-menu links and keep the important ones.", "Les pages avec des centaines de liens diluent le jus de lien : élaguez le pied de page et le méga-menu et gardez l'essentiel."));
    c.check(b(a, "firstHeadingIsH1") != Some(false), t!("The first heading on the page is not an H1", "Le premier titre de la page n'est pas un H1"), t!("Heading hierarchy starts with an H1", "La hiérarchie des titres commence par un H1"), false,
        t!("Start the page outline with the <h1>; headings should descend h1 → h2 → h3.", "Commencez le plan de la page par le <h1> ; les titres doivent descendre h1 → h2 → h3."));
    c.check(duplicate_headings == 0, tf!("{duplicate_headings} duplicate heading texts", "{duplicate_headings} titres en double"), t!("Headings are unique", "Les titres sont uniques"), false,
        t!("Give every heading its own wording so each section targets a distinct topic.", "Formulez chaque titre différemment pour que chaque section vise un sujet distinct."));
    c.check(keyword_words >= 300, tf!("Thin content: {keyword_words} words (target 300+)", "Contenu mince : {keyword_words} mots (cible : 300+)"), t!("Content length is sufficient", "Longueur du contenu suffisante"), false,
        t!("Expand the page with useful, original content: very short pages rarely rank for their keywords.", "Étoffez la page avec un contenu utile et original : les pages très courtes se classent rarement sur leurs mots-clés."));
    if !primary.is_empty() {
        c.check(is_true(&ki, "inTitle"), tf!("Main keyword “{primary}” is missing from the title", "Le mot-clé principal « {primary} » est absent du titre"), t!("Main keyword appears in the title", "Le mot-clé principal figure dans le titre"), false,
            &tf!("Place the main keyword (“{primary}”) near the start of the <title>.", "Placez le mot-clé principal (« {primary} ») au début du <title>."));
        c.check(is_true(&ki, "inH1"), tf!("Main keyword “{primary}” is missing from the H1", "Le mot-clé principal « {primary} » est absent du H1"), t!("Main keyword appears in the H1", "Le mot-clé principal figure dans le H1"), false,
            &tf!("Work the main keyword (“{primary}”) into the <h1> naturally.", "Intégrez naturellement le mot-clé principal (« {primary} ») dans le <h1>."));
        c.check(is_true(&ki, "inDescription"), tf!("Main keyword “{primary}” is missing from the meta description", "Le mot-clé principal « {primary} » est absent de la meta description"), t!("Main keyword appears in the meta description", "Le mot-clé principal figure dans la meta description"), false,
            &tf!("Mention “{primary}” in the meta description: search engines bold matching words in results.", "Mentionnez « {primary} » dans la meta description : les moteurs de recherche mettent les mots correspondants en gras."));
    }
    c.check(b(&ki, "stuffed") != Some(true), tf!("Possible keyword stuffing: “{primary}” exceeds 4.5% of the words", "Bourrage de mots-clés possible : « {primary} » dépasse 4,5 % des mots"), t!("No keyword stuffing detected", "Aucun bourrage de mots-clés détecté"), false,
        &tf!("Reduce repetition of “{primary}” and use synonyms and related terms instead.", "Répétez moins « {primary} » et utilisez plutôt des synonymes et des termes proches."));
    if external_total > 0 && external_followed > 100 {
        let w = tf!("{external_followed} followed outbound links", "{external_followed} liens sortants suivis");
        c.warn(w.clone(), w, t!("Add rel=\"nofollow\", \"sponsored\" or \"ugc\" to paid, user-generated or untrusted outbound links so you don't pass them your authority.", "Ajoutez rel=\"nofollow\", \"sponsored\" ou \"ugc\" aux liens sortants payants, générés par les utilisateurs ou peu fiables pour ne pas leur transmettre votre autorité."));
    }
    if i(a, "missingAutocomplete") > 0 {
        c.warn(t!("Form fields missing autocomplete hints", "Champs de formulaire sans indication autocomplete"), t!("Form fields missing autocomplete hints", "Champs de formulaire sans indication autocomplete"),
            t!("Add autocomplete=\"email\" / \"new-password\" / \"tel\" hints so browsers fill forms correctly.", "Ajoutez des indications autocomplete=\"email\" / \"new-password\" / \"tel\" pour que les navigateurs remplissent correctement les formulaires."));
    }
    if i(a, "thirdPartyDomains") > 12 {
        c.warn(tf!("Heavy third-party surface: {} domains", "Beaucoup de tiers : {} domaines", i(a, "thirdPartyDomains")), t!("Heavy third-party surface", "Beaucoup de tiers"),
            t!("Every third-party domain adds DNS, TLS and main-thread cost: bundle or drop what the page doesn't need.", "Chaque domaine tiers coûte en DNS, TLS et thread principal : regroupez ou supprimez ce dont la page n'a pas besoin."));
    }
    if !trackers.is_empty() {
        let preview = tracker_names.iter().take(4).cloned().collect::<Vec<_>>().join(", ");
        let more = if tracker_names.len() > 4 { tf!(" (+{} more)", " (+{} autres)", tracker_names.len() - 4) } else { String::new() };
        c.warn(tf!("Trackers detected: {preview}{more}", "Traceurs détectés : {preview}{more}"), t!("Trackers detected", "Traceurs détectés"),
            t!("Remove or consent-gate the trackers listed below: each one is a third-party request and a privacy liability.", "Supprimez les traceurs ci-dessous ou soumettez-les au consentement : chacun est une requête tierce et un risque pour la vie privée."));
    }
    if i(a, "inlineStyles") > 50 {
        c.warn(tf!("Large number of inline styles: {}", "Beaucoup de styles en ligne : {}", i(a, "inlineStyles")), t!("Large number of inline styles", "Beaucoup de styles en ligne"),
            t!("Move repeated inline styles into CSS classes: the browser then caches them across pages.", "Déplacez les styles en ligne répétés dans des classes CSS : le navigateur les met alors en cache d'une page à l'autre."));
    }
    if i(a, "domNodes") > 1500 {
        c.warn(tf!("Large DOM: {} nodes", "DOM volumineux : {} nœuds", i(a, "domNodes")), t!("Large DOM", "DOM volumineux"),
            t!("Flatten the DOM below 1,500 nodes: virtualize long lists and drop wrapper-only divs.", "Réduisez le DOM sous 1 500 nœuds : virtualisez les longues listes et supprimez les div qui ne servent qu'à envelopper."));
    }
    if i(a, "blockingScripts") > 0 {
        c.warn(tf!("{} parser-blocking scripts in <head>", "{} scripts bloquants dans <head>", i(a, "blockingScripts")), t!("Parser-blocking scripts in <head>", "Scripts bloquants dans <head>"),
            t!("Add async or defer to head scripts, or move them to the end of <body>.", "Ajoutez async ou defer aux scripts du <head>, ou déplacez-les à la fin du <body>."));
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
        c.check(v <= 2500, tf!("Largest Contentful Paint is {v} ms (target ≤ 2,500 ms)", "Le Largest Contentful Paint est de {v} ms (cible : ≤ 2 500 ms)"), tf!("Largest Contentful Paint is fast ({v} ms)", "Largest Contentful Paint rapide ({v} ms)"), false,
            t!("Speed up the largest visible element: preload the hero image, compress it, and cut render-blocking CSS/JS above it.", "Accélérez le plus grand élément visible : préchargez l'image principale, compressez-la et réduisez le CSS/JS bloquant au-dessus."));
    }
    if let Some(v) = cls {
        c.check(v <= 0.1, tf!("Cumulative Layout Shift is {} (target ≤ 0.1)", "Le Cumulative Layout Shift est de {} (cible : ≤ 0,1)", fmt_f(v)), tf!("Layout is stable (CLS {})", "La mise en page est stable (CLS {})", fmt_f(v)), false,
            t!("Reserve space for images, ads and embeds with width/height or aspect-ratio so content doesn't jump while loading.", "Réservez la place des images, publicités et intégrations avec width/height ou aspect-ratio pour que le contenu ne saute pas au chargement."));
    }
    if let Some(v) = fcp {
        c.check(v <= 1800, tf!("First Contentful Paint is {v} ms (target ≤ 1,800 ms)", "Le First Contentful Paint est de {v} ms (cible : ≤ 1 800 ms)"), tf!("First Contentful Paint is fast ({v} ms)", "First Contentful Paint rapide ({v} ms)"), false,
            t!("Inline critical CSS, defer non-critical scripts and shorten the server response so something paints sooner.", "Intégrez le CSS critique, différez les scripts non essentiels et accélérez la réponse du serveur pour afficher quelque chose plus tôt."));
    }
    if let Some(v) = ttfb {
        c.check(v <= 800, tf!("Server response (TTFB) is {v} ms (target ≤ 800 ms)", "La réponse du serveur (TTFB) est de {v} ms (cible : ≤ 800 ms)"), tf!("Server responds quickly (TTFB {v} ms)", "Le serveur répond vite (TTFB {v} ms)"), false,
            t!("Add server-side caching or a CDN and trim slow database work: everything else waits for the first byte.", "Ajoutez un cache serveur ou un CDN et allégez les requêtes lentes en base : tout le reste attend le premier octet."));
    }
    let below_eager = i(&hints, "belowEager");
    let above_lazy = i(&hints, "aboveLazy");
    let iframes_eager = i(&hints, "iframesEager");
    let videos_eager = i(&hints, "videosEager");
    let blocking_css = i(&hints, "blockingCSSCount");
    if measured("extras.hints.belowEager") {
        c.check(below_eager == 0, tf!("{below_eager} below-the-fold images are not lazy-loaded", "{below_eager} images sous la ligne de flottaison ne sont pas en lazy-loading"), t!("Below-the-fold images are lazy-loaded", "Les images sous la ligne de flottaison sont en lazy-loading"), false,
            t!("Add loading=\"lazy\" to images further down the page so they don't compete with what's visible first.", "Ajoutez loading=\"lazy\" aux images plus bas dans la page pour qu'elles ne concurrencent pas ce qui est visible en premier."));
        c.check(above_lazy == 0, tf!("{above_lazy} above-the-fold images use loading=\"lazy\" (delays LCP)", "{above_lazy} images au-dessus de la ligne de flottaison utilisent loading=\"lazy\" (retarde le LCP)"), t!("Above-the-fold images load immediately", "Les images au-dessus de la ligne de flottaison se chargent immédiatement"), false,
            t!("Remove loading=\"lazy\" from images visible on first paint (especially the hero) and consider fetchpriority=\"high\".", "Retirez loading=\"lazy\" des images visibles au premier affichage (surtout l'image principale) et envisagez fetchpriority=\"high\"."));
        c.check(iframes_eager + videos_eager == 0, tf!("{} below-the-fold iframes/videos load eagerly", "{} iframes/vidéos sous la ligne de flottaison se chargent immédiatement", iframes_eager + videos_eager), t!("Embeds below the fold are deferred", "Les intégrations sous la ligne de flottaison sont différées"), false,
            t!("Use loading=\"lazy\" on iframes and preload=\"none\" on videos that start below the fold.", "Utilisez loading=\"lazy\" sur les iframes et preload=\"none\" sur les vidéos situées sous la ligne de flottaison."));
    } else {
        unmeasured.push(t!("Lazy-loading below the fold (needs page layout)", "Lazy-loading sous la ligne de flottaison (nécessite la mise en page)").into());
    }
    c.check(blocking_css <= 2, tf!("{blocking_css} render-blocking stylesheets in <head>", "{blocking_css} feuilles de style bloquantes dans <head>"), tf!("Few render-blocking stylesheets ({blocking_css})", "Peu de feuilles de style bloquantes ({blocking_css})"), false,
        t!("Merge stylesheets, inline the critical CSS and load the rest with media=\"print\" + onload or rel=\"preload\".", "Fusionnez les feuilles de style, intégrez le CSS critique et chargez le reste avec media=\"print\" + onload ou rel=\"preload\"."));
    if let Some(compressed) = b(&hints, "compressed") {
        c.check(compressed, t!("HTML is served without compression", "Le HTML est servi sans compression"), t!("HTML is compressed", "Le HTML est compressé"), false,
            t!("Enable gzip or Brotli on the server: HTML, CSS and JS usually shrink by 70% or more.", "Activez gzip ou Brotli sur le serveur : HTML, CSS et JS diminuent souvent de 70 % ou plus."));
    }
    if net_checked {
        let state = s(&robots, "state");
        if state == "missing" {
            c.warn(t!("No robots.txt found", "Aucun robots.txt trouvé"), t!("No robots.txt found", "Aucun robots.txt trouvé"),
                t!("Add /robots.txt with a Sitemap: line so crawlers know what to fetch and where your sitemap is.", "Ajoutez un /robots.txt avec une ligne Sitemap: pour que les robots sachent quoi explorer et où se trouve votre sitemap."));
        } else if state == "ok" {
            let blocked_by = s(&robots, "blockedBy");
            c.check(blocked_by.is_empty(), tf!("robots.txt blocks this page for all crawlers (Disallow: {blocked_by})", "robots.txt bloque cette page pour tous les robots (Disallow: {blocked_by})"), t!("robots.txt allows this page", "robots.txt autorise cette page"), true,
                t!("Remove or narrow the Disallow rule: blocked pages can't be crawled, so they rarely rank.", "Supprimez ou restreignez la règle Disallow : les pages bloquées ne peuvent pas être explorées et se classent donc rarement."));
            c.check(!arr(&robots, "sitemaps").is_empty(), t!("robots.txt doesn't declare a sitemap", "robots.txt ne déclare pas de sitemap"), t!("robots.txt declares a sitemap", "robots.txt déclare un sitemap"), false,
                t!("Add a line like Sitemap: https://example.com/sitemap.xml to robots.txt.", "Ajoutez une ligne comme Sitemap: https://example.com/sitemap.xml dans robots.txt."));
        }
        if is_true(&sitemap, "found") {
            if b(&sitemap, "includesPage") == Some(false) {
                c.warn(t!("This page is not listed in the sitemap", "Cette page n'est pas dans le sitemap"), t!("This page is not listed in the sitemap", "Cette page n'est pas dans le sitemap"),
                    t!("Add this URL to sitemap.xml so crawlers discover it faster, or confirm it is intentionally excluded.", "Ajoutez cette URL au sitemap.xml pour que les robots la découvrent plus vite, ou vérifiez qu'elle est exclue volontairement."));
            } else {
                c.passed.push(tf!("Sitemap found{}", "Sitemap trouvé{}", if is_true(&sitemap, "includesPage") { t!(" and lists this page", " et liste cette page") } else { "" }));
            }
        } else if b(&sitemap, "unreadable") != Some(true) {
            c.warn(t!("No sitemap.xml found", "Aucun sitemap.xml trouvé"), t!("No sitemap.xml found", "Aucun sitemap.xml trouvé"),
                t!("Publish an XML sitemap (and reference it in robots.txt) so search engines can find every page.", "Publiez un sitemap XML (et indiquez-le dans robots.txt) pour que les moteurs de recherche trouvent chaque page."));
        }
        if let Some(h) = &headers {
            c.check(b(h, "noindexHeader") != Some(true), t!("X-Robots-Tag header says noindex", "L'en-tête X-Robots-Tag indique noindex"), t!("No noindex in X-Robots-Tag", "Pas de noindex dans X-Robots-Tag"), true,
                t!("Remove the noindex directive from the X-Robots-Tag response header if the page should rank.", "Retirez la directive noindex de l'en-tête X-Robots-Tag si la page doit être classée."));
            if is_https {
                c.check(is_true(h, "hsts"), t!("Missing Strict-Transport-Security (HSTS) header", "En-tête Strict-Transport-Security (HSTS) manquant"), t!("HSTS header present", "En-tête HSTS présent"), false,
                    t!("Send Strict-Transport-Security: max-age=31536000; includeSubDomains so browsers always use HTTPS.", "Envoyez Strict-Transport-Security: max-age=31536000; includeSubDomains pour que les navigateurs utilisent toujours HTTPS."));
            }
            c.check(is_true(h, "csp"), t!("Missing Content-Security-Policy header", "En-tête Content-Security-Policy manquant"), t!("Content-Security-Policy present", "Content-Security-Policy présent"), false,
                t!("Add a Content-Security-Policy to limit where scripts, frames and images may load from: it blunts XSS.", "Ajoutez une Content-Security-Policy pour limiter d'où peuvent venir scripts, cadres et images : elle atténue les attaques XSS."));
            c.check(is_true(h, "nosniff"), t!("Missing X-Content-Type-Options: nosniff", "X-Content-Type-Options: nosniff manquant"), t!("X-Content-Type-Options is nosniff", "X-Content-Type-Options vaut nosniff"), false,
                t!("Send X-Content-Type-Options: nosniff so browsers don't guess file types.", "Envoyez X-Content-Type-Options: nosniff pour que les navigateurs ne devinent pas le type des fichiers."));
            c.check(is_true(h, "frame"), t!("No clickjacking protection (X-Frame-Options / frame-ancestors)", "Aucune protection contre le clickjacking (X-Frame-Options / frame-ancestors)"), t!("Clickjacking protection present", "Protection contre le clickjacking présente"), false,
                t!("Send X-Frame-Options: SAMEORIGIN or a CSP frame-ancestors rule.", "Envoyez X-Frame-Options: SAMEORIGIN ou une règle CSP frame-ancestors."));
            c.check(is_true(h, "referrer"), t!("Missing Referrer-Policy header", "En-tête Referrer-Policy manquant"), t!("Referrer-Policy present", "Referrer-Policy présent"), false,
                t!("Send Referrer-Policy: strict-origin-when-cross-origin to avoid leaking full URLs.", "Envoyez Referrer-Policy: strict-origin-when-cross-origin pour ne pas divulguer les URL complètes."));
        }
        let broken_count = i(&broken, "brokenCount");
        let unreachable = i(&broken, "unreachableCount");
        let redirects = i(&broken, "redirectCount");
        c.check(broken_count == 0, tf!("{broken_count} broken internal links (4xx/5xx)", "{broken_count} liens internes cassés (4xx/5xx)"), tf!("No broken internal links ({} checked)", "Aucun lien interne cassé ({} vérifiés)", i(&broken, "checked")), true,
            t!("Fix or remove links that return errors: they waste crawl budget and frustrate visitors.", "Corrigez ou supprimez les liens en erreur : ils gaspillent le budget d'exploration et agacent les visiteurs."));
        if unreachable > 0 {
            let w = tf!("{unreachable} internal links did not respond", "{unreachable} liens internes n'ont pas répondu");
            c.warn(w.clone(), w, t!("Open these URLs manually: timeouts or blocked requests can point at dead or very slow pages.", "Ouvrez ces URL à la main : les délais dépassés ou requêtes bloquées peuvent signaler des pages mortes ou très lentes."));
        }
        if redirects > 0 {
            let w = tf!("{redirects} internal links go through redirects", "{redirects} liens internes passent par des redirections");
            c.warn(w.clone(), w, t!("Link straight to the final URL instead of a redirect: it saves a round trip and preserves link equity.", "Liez directement l'URL finale plutôt qu'une redirection : cela évite un aller-retour et préserve le jus de lien."));
        }
    }

    let load_ms = i(a, "loadMS");
    let transfer_kb = i(a, "transferKB");
    let dom_nodes = i(a, "domNodes");
    let resources = i(a, "resources");
    let blocking_scripts = i(a, "blockingScripts");
    let missing_dimensions = i(a, "missingDimensions");
    if !measured("loadMS") {
        unmeasured.push(t!("Full page load time and transfer size (only the HTML is fetched)", "Temps de chargement complet et poids transféré (seul le HTML est récupéré)").into());
    }
    if load_ms > 2500 && measured("loadMS") {
        c.tips.push((tf!("Load time is {load_ms} ms (target ≤ 2,500 ms)", "Le temps de chargement est de {load_ms} ms (cible : ≤ 2 500 ms)"),
            t!("Cut load time: compress images to WebP/AVIF, lazy-load below-the-fold media and cache aggressively.", "Réduisez le temps de chargement : compressez les images en WebP/AVIF, chargez en différé les médias sous la ligne de flottaison et mettez en cache.").into()));
    }
    if transfer_kb > 2048 && measured("transferKB") {
        c.tips.push((tf!("Transfer size is {transfer_kb} KB (target ≤ 2 MB)", "Le poids transféré est de {transfer_kb} Ko (cible : ≤ 2 Mo)"),
            t!("Trim page weight: the biggest wins are usually images, web fonts and video posters.", "Allégez la page : les plus gros gains viennent souvent des images, polices web et affiches vidéo.").into()));
    }
    if resources > 100 {
        c.tips.push((tf!("{resources} resources requested (target ≤ 100)", "{resources} ressources demandées (cible : ≤ 100)"),
            t!("Consolidate requests: bundle JS/CSS, sprite icons and drop unused third-party tags.", "Regroupez les requêtes : assemblez JS/CSS, utilisez des sprites d'icônes et supprimez les balises tierces inutiles.").into()));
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
        (count_credit(ld_errors as i64), if ld.collected && !ld.items.is_empty() { 1.0 } else { 0.0 }),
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
    let category_text = category_scores.iter().map(|(n, v)| format!("{}: {v}/100", category_name(n))).collect::<Vec<_>>().join("  ");
    let bullets = |items: &[String]| if items.is_empty() { t!("None", "Aucun").to_string() } else { items.iter().map(|x| format!("• {x}")).collect::<Vec<_>>().join("\n") };
    let passed_text = c.passed.iter().map(|x| format!("✓ {x}")).collect::<Vec<_>>().join("\n");
    let tips_text = if c.tips.is_empty() {
        t!("None: every check passed.", "Aucun : tous les contrôles sont réussis.").to_string()
    } else {
        c.tips.iter().map(|(issue, tip)| format!("• {issue}\n  → {tip}")).collect::<Vec<_>>().join("\n")
    };
    let tracker_text = if trackers.is_empty() {
        t!("None detected", "Aucun détecté").to_string()
    } else {
        tracker_names.iter().map(|name| {
            let kinds = trackers.iter().filter(|t| &t.name == name).map(|t| format!("{} ({})", t.kind, t.detail)).collect::<Vec<_>>().join(", ");
            let purpose = trackers.iter().find(|t| &t.name == name).map(|t| t.purpose.clone()).unwrap_or_default();
            format!("• {name}: {kinds}{}", if purpose.is_empty() { String::new() } else { tf!("\n  Purpose: {purpose}", "\n  Rôle : {purpose}") })
        }).collect::<Vec<_>>().join("\n")
    };
    let third_party = arr(a, "thirdPartyHosts");
    let third_party_text = if third_party.is_empty() {
        t!("None", "Aucun").to_string()
    } else {
        third_party.iter().map(|e| {
            let vendor = s(e, "v");
            let purpose = s(e, "p");
            format!("• {} ×{}{}", s(e, "h"), i(e, "n"), if vendor.is_empty() {
                t!(" (unrecognised host, purpose unknown)", " (hôte inconnu, rôle inconnu)").to_string()
            } else {
                format!(" ({vendor}{})", if purpose.is_empty() { String::new() } else { format!(": {purpose}") })
            })
        }).collect::<Vec<_>>().join("\n")
    };
    let yes = |v: bool| if v { t!("yes", "oui") } else { t!("no", "non") };
    let mark = |v: bool| if v { "✓" } else { "✗" };
    let top_targets: Vec<String> = arr(&li, "topTargets").iter().take(5).map(|t| format!("  – {} ×{}", s(t, "k"), i(t, "n"))).collect();
    let linking_text = tf!(
        "Internal links: {internal_total} ({internal_unique} distinct)  Content: {content_links}  Nav: {}  Header: {}  Footer: {}\nBreadcrumb: {}  Links to home: {}  Avg depth: {}\n{}\nHeadings: {}", "Liens internes : {internal_total} ({internal_unique} distincts)  Contenu : {content_links}  Navigation : {}  En-tête : {}  Pied de page : {}\nFil d'Ariane : {}  Liens vers l'accueil : {}  Profondeur moy. : {}\n{}\nTitres : {}",
        i(&regions, "nav"), i(&regions, "header"), i(&regions, "footer"),
        yes(is_true(&li, "breadcrumb")), yes(is_true(&li, "linksHome")), fmt_f(avg_depth),
        if top_targets.is_empty() { t!("No internal link targets.", "Aucune cible de lien interne.").to_string() } else { tf!("Most linked pages:\n{}", "Pages les plus liées :\n{}", top_targets.join("\n")) },
        i(a, "outlineTotal"),
    );
    let phrase_list = |items: &[Value]| items.iter().map(|x| format!("{} ×{} ({}%)", s(x, "k"), i(x, "n"), fmt_f(dbl(x, "p").unwrap_or(0.0)))).collect::<Vec<_>>().join(", ");
    let top_words = arr(&ki, "topWords");
    let top_phrases = arr(&ki, "topPhrases");
    let meta_keywords = s(&ki, "metaKeywords");
    let keyword_text = tf!(
        "Main keyword: {}  Title: {}  H1: {}  Description: {}  URL: {}  First 100 words: {}\nTop words: {}\nTop phrases: {}\nMeta keywords: {}", "Mot-clé principal : {}  Titre : {}  H1 : {}  Description : {}  URL : {}  100 premiers mots : {}\nMots fréquents : {}\nExpressions fréquentes : {}\nMeta keywords : {}",
        if primary.is_empty() { "-" } else { &primary }, mark(in_title), mark(in_h1), mark(is_true(&ki, "inDescription")),
        mark(is_true(&ki, "inUrl")), mark(is_true(&ki, "inFirst100")),
        if top_words.is_empty() { "-".to_string() } else { phrase_list(top_words) },
        if top_phrases.is_empty() { "-".to_string() } else { phrase_list(top_phrases) },
        if meta_keywords.is_empty() { t!("none", "aucun") } else { &meta_keywords },
    );
    let outbound_domains = arr(&li, "topDomains").iter().take(5).map(|d| format!("{} ×{}", s(d, "k"), i(d, "n"))).collect::<Vec<_>>().join(", ");
    let outbound_text = tf!(
        "Outbound links: {external_total} to {} domains  Followed: {external_followed}  Nofollow: {}  Sponsored: {}  UGC: {}\nTop domains: {}\nInbound backlinks cannot be read from the page itself: use the lookup links in the report page.", "Liens sortants : {external_total} vers {} domaines  Suivis : {external_followed}  Nofollow : {}  Sponsorisés : {}  UGC : {}\nPrincipaux domaines : {}\nLes backlinks entrants ne peuvent pas être lus depuis la page : utilisez les liens de recherche de la page du rapport.",
        i(&li, "externalDomains"), i(&li, "externalNofollow"), i(&li, "externalSponsored"), i(&li, "externalUgc"),
        if outbound_domains.is_empty() { "-" } else { &outbound_domains },
    );
    let vital = |label: &str, v: Option<String>, unit: &str| match v { None => tf!("{label}: n/a", "{label} : n/d"), Some(v) => format!("{label}: {v}{unit}") };
    let script_lines = arr(&hints, "blockingScripts").iter().take(6).map(|x| format!("  – script {}", s(x, "u"))).collect::<Vec<_>>().join("\n");
    let css_lines = arr(&hints, "blockingCSS").iter().take(6).map(|x| format!("  – css {}", s(x, "u"))).collect::<Vec<_>>().join("\n");
    let performance_text = tf!(
        "{}  {}  {}  {}\nLazy-loading: {} lazy images, {below_eager} below-the-fold eager, {above_lazy} above-the-fold lazy, {iframes_eager} eager iframes, {videos_eager} eager videos\nRender-blocking: {blocking_scripts} scripts, {blocking_css} stylesheets\n{script_lines}\n{css_lines}", "{}  {}  {}  {}\nLazy-loading : {} images différées, {below_eager} immédiates sous la ligne de flottaison, {above_lazy} différées au-dessus, {iframes_eager} iframes immédiates, {videos_eager} vidéos immédiates\nBloquant le rendu : {blocking_scripts} scripts, {blocking_css} feuilles de style\n{script_lines}\n{css_lines}",
        vital("LCP", lcp.map(|v| v.to_string()), " ms"), vital("FCP", fcp.map(|v| v.to_string()), " ms"),
        vital("TTFB", ttfb.map(|v| v.to_string()), " ms"), vital("CLS", cls.map(fmt_f), ""),
        i(&hints, "lazyTotal"),
    );
    let crawl_text = if !net_checked {
        t!("Network checks unavailable for this page.", "Contrôles réseau indisponibles pour cette page.").to_string()
    } else {
        let h = headers.clone().unwrap_or(Value::Null);
        let broken_list = arr(&broken, "broken").iter().take(10).map(|x| format!("  – {} {}", i(x, "s"), s(x, "u"))).collect::<Vec<_>>().join("\n");
        let blocked_by = s(&robots, "blockedBy");
        let state = s(&robots, "state");
        tf!(
            "robots.txt: {}{}\nSitemap: {}\nHeaders: HSTS {}  CSP {}  nosniff {}  frame {}  referrer {}\nInternal links checked: {broken_checked} of {}  Broken: {}  No response: {}  Redirects: {}\n{broken_list}", "robots.txt : {}{}\nSitemap : {}\nEn-têtes : HSTS {}  CSP {}  nosniff {}  frame {}  referrer {}\nLiens internes vérifiés : {broken_checked} sur {}  Cassés : {}  Sans réponse : {}  Redirections : {}\n{broken_list}",
            if state.is_empty() { "unknown" } else { &state },
            if blocked_by.is_empty() { String::new() } else { tf!(", blocks this page ({blocked_by})", ", bloque cette page ({blocked_by})") },
            if is_true(&sitemap, "found") { tf!("found ({} URLs)", "trouvé ({} URL)", i(&sitemap, "count")) } else { t!("not found", "introuvable").to_string() },
            mark(is_true(&h, "hsts")), mark(is_true(&h, "csp")), mark(is_true(&h, "nosniff")), mark(is_true(&h, "frame")), mark(is_true(&h, "referrer")),
            i(&broken, "total"), i(&broken, "brokenCount"), i(&broken, "unreachableCount"), i(&broken, "redirectCount"),
        )
    };
    let load_text = if measured("loadMS") { format!("{load_ms} ms") } else { t!("n/a", "n/d").to_string() };
    let transfer_text = if measured("transferKB") { tf!("{transfer_kb} KB", "{transfer_kb} Ko") } else { t!("n/a", "n/d").to_string() };
    let mut report = tf!(
        "SITE AUDIT: {score}/100\n{category_text}\nURL: {}\nTitle: {}\nMeta description: {}\nH1: {}\nLoad: {load_text}  Transfer: {transfer_text}\nDOM: {dom_nodes} nodes  Resources: {resources}\nImages: {images}  Links: {links}  JSON-LD: {}\nWords: {}  Third-party domains: {}\nTracking resources: {}  Cookies: {}\n\nCRITICAL\n{}\n\nWARNINGS\n{}\n\nUPGRADE POINTS\n{tips_text}\n\nINTERNAL LINKING\n{linking_text}\n\nKEYWORDS\n{keyword_text}\n\nOUTBOUND LINKS & BACKLINKS\n{outbound_text}\n\nPERFORMANCE DETAILS\n{performance_text}\n\nCRAWLABILITY\n{crawl_text}\n\nTRACKERS SPOTTED ({})\n{tracker_text}\n\nTHIRD-PARTY DOMAINS ({})\n{third_party_text}\n\nPASSED AUDITS\n{passed_text}", "AUDIT DU SITE : {score}/100\n{category_text}\nURL : {}\nTitre : {}\nMeta description : {}\nH1 : {}\nChargement : {load_text}  Transfert : {transfer_text}\nDOM : {dom_nodes} nœuds  Ressources : {resources}\nImages : {images}  Liens : {links}  JSON-LD : {}\nMots : {}  Domaines tiers : {}\nRessources de suivi : {}  Cookies : {}\n\nCRITIQUE\n{}\n\nAVERTISSEMENTS\n{}\n\nPOINTS D'AMÉLIORATION\n{tips_text}\n\nMAILLAGE INTERNE\n{linking_text}\n\nMOTS-CLÉS\n{keyword_text}\n\nLIENS SORTANTS ET BACKLINKS\n{outbound_text}\n\nDÉTAILS DE PERFORMANCE\n{performance_text}\n\nEXPLORATION\n{crawl_text}\n\nTRACEURS DÉTECTÉS ({})\n{tracker_text}\n\nDOMAINES TIERS ({})\n{third_party_text}\n\nCONTRÔLES RÉUSSIS\n{passed_text}",
        s(a, "url"),
        if title.is_empty() { "-" } else { &title },
        if description.is_empty() { "-" } else { &description },
        if h1.is_empty() { "-".to_string() } else { h1.join(" | ") },
        i(a, "structuredData"), i(a, "wordCount"), i(a, "thirdPartyDomains"), i(a, "trackingResources"), i(a, "cookieCount"),
        bullets(&c.critical), bullets(&c.warnings),
        trackers.len(), i(a, "thirdPartyDomains"),
    );

    if ld.collected && (ld.blocks > 0 || !ld.suggestions.is_empty()) {
        report.push_str("\n\n");
        report.push_str(&ld.text(&s(a, "url")));
    }

    if !unmeasured.is_empty() {
        report.push_str(&tf!(
            "\n\nNOT MEASURED (quick engine: no rendered page, left out of the score)\n{}", "\n\nNON MESURÉ (moteur rapide : pas de page rendue, hors score)\n{}",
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
    let header = format!("# Audit upgrade tips: {}", s(audit, "url"));
    if e.upgrade_tips.is_empty() {
        return tf!("{header}\n- [x] All checks passed: nothing to upgrade.", "{header}\n- [x] Tous les contrôles sont réussis : rien à améliorer.");
    }
    let lines = e.upgrade_tips.iter().map(|(i, t)| format!("- [ ] {i}: {t}")).collect::<Vec<_>>().join("\n");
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
    fn framesets_are_flagged() {
        let e = evaluate(&json!({ "url": "http://example.com/", "frameset": { "frames": 3, "read": 2 } }));
        assert!(e.critical.iter().any(|c| c.contains("<frameset>")));
        assert!(e.warnings.iter().any(|w| w.starts_with("1 frame")));
        assert!(!evaluate(&json!({ "url": "http://example.com/" })).critical.iter().any(|c| c.contains("frameset")));
    }

    #[test]
    fn swift_number_formatting() {
        assert_eq!(fmt_f(0.0), "0.0");
        assert_eq!(fmt_f(0.05), "0.05");
        assert_eq!(fmt_f(2.5), "2.5");
    }
}
