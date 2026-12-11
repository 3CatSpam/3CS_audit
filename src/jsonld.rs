//! JSON-LD analyser: reads every `<script type="application/ld+json">` block the engines
//! collected (`audit.jsonLd`) and explains, property by property, what is broken, what
//! Google's rich results need, and how to fix it, with a corrected copy of each block and
//! ready-made blocks for structured data the page is missing.
//!
//! The rules follow Google Search Central's structured data documentation (required and
//! recommended properties per rich result) and the schema.org vocabulary.

use std::collections::{HashMap, HashSet};

use serde_json::{Map, Value, json};
use url::Url;

// ---- results ------------------------------------------------------------------------

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub enum Severity {
    Error,
    Warning,
    Info,
}

#[derive(Clone, Debug)]
pub struct Finding {
    pub severity: Severity,
    /// Where: `Product › offers › price`.
    pub path: String,
    pub message: String,
    pub fix: String,
}

/// A block that isn't valid JSON.
#[derive(Clone, Debug)]
pub struct SyntaxProblem {
    pub block: usize,
    pub line: usize,
    pub column: usize,
    pub message: String,
    pub fix: String,
    /// The offending line with a caret under the column.
    pub excerpt: String,
    /// The block after automatic repairs, when they were enough to make it parse.
    pub repaired: Option<String>,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Status {
    /// Has the properties its rich result needs.
    Eligible,
    /// Errors keep it out of rich results.
    Blocked,
    /// Google no longer shows this rich result (or only for some sites).
    Limited,
    /// Understood by search engines, but no rich result exists for the type.
    NoFeature,
}

/// One top-level item (a node of a block, or of its `@graph`).
#[derive(Clone, Debug)]
pub struct Item {
    /// 1-based block number.
    pub block: usize,
    pub types: Vec<String>,
    /// Its name, headline or title, for the heading.
    pub label: String,
    pub feature: Option<String>,
    pub status: Status,
    pub status_note: String,
    /// A few key properties and their values.
    pub fields: Vec<(String, String)>,
    pub findings: Vec<Finding>,
}

/// A block of structured data the page should probably have.
#[derive(Clone, Debug)]
pub struct Suggestion {
    pub title: String,
    pub why: String,
    pub json: String,
}

#[derive(Clone, Debug, Default)]
pub struct Report {
    /// The audit carries the blocks themselves (audits from before 0.6.1 only have counts).
    pub collected: bool,
    pub blocks: usize,
    pub syntax: Vec<SyntaxProblem>,
    pub items: Vec<Item>,
    /// Problems that belong to the page or a block rather than one item.
    pub page: Vec<Finding>,
    /// Per block (index = block − 1): the corrected block, when anything changed, and what changed.
    pub fixed: Vec<Option<(String, Vec<String>)>>,
    pub suggestions: Vec<Suggestion>,
    pub microdata: Vec<String>,
    pub rdfa: usize,
}

impl Report {
    fn all(&self) -> impl Iterator<Item = &Finding> {
        self.page.iter().chain(self.items.iter().flat_map(|i| i.findings.iter()))
    }
    pub fn errors(&self) -> usize {
        self.syntax.len() + self.all().filter(|f| f.severity == Severity::Error).count()
    }
    pub fn warnings(&self) -> usize {
        self.all().filter(|f| f.severity == Severity::Warning).count()
    }
    pub fn notes(&self) -> usize {
        self.all().filter(|f| f.severity == Severity::Info).count()
    }
    pub fn eligible(&self) -> Vec<String> {
        let mut out: Vec<String> = Vec::new();
        for i in self.items.iter().filter(|i| i.status == Status::Eligible) {
            if let Some(f) = &i.feature
                && !out.contains(f)
            {
                out.push(f.clone());
            }
        }
        out
    }

    /// Everything, as plain text for a developer (or a ticket).
    pub fn text(&self, url: &str) -> String {
        let mut s = tf!("Structured data (JSON-LD) report for {url}\n", "Rapport des données structurées (JSON-LD) pour {url}\n");
        s += &tf!(
            "{} blocks, {} items: {} errors, {} warnings, {} notes\n",
            "{} blocs, {} éléments : {} erreurs, {} avertissements, {} remarques\n",
            self.blocks,
            self.items.len(),
            self.errors(),
            self.warnings(),
            self.notes()
        );
        let eligible = self.eligible();
        if !eligible.is_empty() {
            s += &tf!("Eligible rich results: {}\n", "Résultats enrichis possibles : {}\n", eligible.join(", "));
        }
        for p in &self.syntax {
            s += &tf!("\n[Block {}] Invalid JSON, line {}, column {}: {}\n", "\n[Bloc {}] JSON invalide, ligne {}, colonne {} : {}\n", p.block, p.line, p.column, p.message);
            s += &format!("{}\n", p.excerpt);
            s += &tf!("Fix: {}\n", "Correctif : {}\n", p.fix);
        }
        if !self.page.is_empty() {
            s += t!("\nPage\n", "\nPage\n");
            for f in &self.page {
                s += &finding_line(f);
            }
        }
        for item in &self.items {
            s += &format!("\n{} · {} {}", item.types.join(", "), t!("block", "bloc"), item.block);
            if !item.label.is_empty() {
                s += &format!(" · {}", item.label);
            }
            s += &format!("\n{}\n", item.status_note);
            for f in &item.findings {
                s += &finding_line(f);
            }
        }
        for (n, fixed) in self.fixed.iter().enumerate() {
            if let Some((json, changes)) = fixed {
                s += &tf!("\nCorrected block {}:\n", "\nBloc {} corrigé :\n", n + 1);
                for c in changes {
                    s += &format!("- {c}\n");
                }
                s += &format!("{json}\n");
            }
        }
        for g in &self.suggestions {
            s += &format!("\n{}: {}\n{}\n", g.title, g.why, g.json);
        }
        s
    }
}

fn severity_label(s: Severity) -> &'static str {
    match s {
        Severity::Error => t!("Error", "Erreur"),
        Severity::Warning => t!("Warning", "Avertissement"),
        Severity::Info => t!("Note", "Remarque"),
    }
}

pub fn finding_line(f: &Finding) -> String {
    format!("- {} · {}: {}\n  → {}\n", severity_label(f.severity), f.path, f.message, f.fix)
}

/// Collects what the analyser needs in the page (WebKit engine). The fetch engine builds the
/// same object in `fetch::json_ld`.
pub const COLLECT_JS: &str = r#"(() => {
  const clip = (s, n) => { s = s || ''; return s.length > n ? s.slice(0, n) : s; };
  const blocks = [...document.querySelectorAll('script[type="application/ld+json" i]')].slice(0, 40).map(s => ({ text: clip(s.textContent, 200000) }));
  const microdata = [...new Set([...document.querySelectorAll('[itemscope][itemtype]')]
    .filter(e => !(e.parentElement && e.parentElement.closest('[itemscope]')))
    .map(e => (e.getAttribute('itemtype') || '').trim().split(/\s+/)[0].replace(/^https?:\/\/(www\.)?schema\.org\//i, ''))
    .filter(Boolean))].slice(0, 20);
  const m = sel => ((document.querySelector(sel) || {}).getAttribute ? document.querySelector(sel).getAttribute('content') || '' : '').trim();
  const abs = u => { try { return u ? new URL(u, document.baseURI).href : ''; } catch (e) { return ''; } };
  const icon = document.querySelector('link[rel~="apple-touch-icon" i]') || document.querySelector('link[rel~="icon" i]');
  return {
    blocks, microdata, rdfa: document.querySelectorAll('[typeof]').length,
    page: {
      ogType: m('meta[property="og:type" i]'), ogTitle: m('meta[property="og:title" i]'), ogSiteName: m('meta[property="og:site_name" i]'),
      ogImage: abs(m('meta[property="og:image" i]')),
      published: m('meta[property="article:published_time" i]'), modified: m('meta[property="article:modified_time" i]'),
      price: m('meta[property="product:price:amount" i]') || m('meta[property="og:price:amount" i]'),
      currency: m('meta[property="product:price:currency" i]') || m('meta[property="og:price:currency" i]'),
      icon: abs(icon && icon.getAttribute('href')),
      breadcrumbNav: !!document.querySelector('[aria-label*="breadcrumb" i], [class*="breadcrumb" i], [id*="breadcrumb" i]'),
      text: clip(((document.body && document.body.innerText) || '').replace(/\s+/g, ' ').trim(), 80000),
    },
  };
})()"#;

// ---- analysis entry point -----------------------------------------------------------

/// What the page shows, for cross-checks and templates.
struct Ctx {
    url: Option<Url>,
    host: String,
    title: String,
    h1: Vec<String>,
    canonical: String,
    /// Visible text, lowercased with collapsed spaces ("" when not collected).
    text: String,
    today: String,
    lang: String,
}

pub fn analyze(audit: &Value) -> Report {
    let mut r = Report::default();
    let Some(sd) = audit.get("jsonLd").and_then(Value::as_object) else {
        r.blocks = audit.get("structuredData").and_then(Value::as_u64).unwrap_or(0) as usize;
        return r;
    };
    r.collected = true;
    let page = sd.get("page").cloned().unwrap_or(Value::Null);
    let str_of = |v: &Value, k: &str| v.get(k).and_then(Value::as_str).unwrap_or("").trim().to_string();
    let url = Url::parse(&str_of(audit, "url")).ok();
    let cx = Ctx {
        host: url.as_ref().and_then(|u| u.host_str()).unwrap_or("").trim_start_matches("www.").to_lowercase(),
        url,
        title: str_of(audit, "title"),
        h1: audit.get("h1").and_then(Value::as_array).map(|a| a.iter().filter_map(Value::as_str).map(String::from).collect()).unwrap_or_default(),
        canonical: str_of(audit, "canonical"),
        text: normalize_text(&str_of(&page, "text")),
        today: today(),
        lang: str_of(audit, "lang"),
    };
    r.microdata = sd.get("microdata").and_then(Value::as_array).map(|a| a.iter().filter_map(Value::as_str).map(String::from).collect()).unwrap_or_default();
    r.rdfa = sd.get("rdfa").and_then(Value::as_u64).unwrap_or(0) as usize;

    let blocks: Vec<String> = sd
        .get("blocks")
        .and_then(Value::as_array)
        .map(|a| a.iter().filter_map(|b| b.get("text").and_then(Value::as_str).or(b.as_str())).map(String::from).collect())
        .unwrap_or_default();
    r.blocks = blocks.len();
    let mut ids: HashMap<String, Vec<String>> = HashMap::new();
    let mut refs: Vec<(String, String)> = Vec::new();
    let mut type_counts: HashMap<String, Vec<(usize, String)>> = HashMap::new();
    let (typed_ids, extensions) = id_index(&blocks);

    for (n, raw) in blocks.iter().enumerate() {
        let block = n + 1;
        let where_ = tf!("Block {block}", "Bloc {block}");
        r.fixed.push(None);
        if raw.trim().is_empty() {
            r.page.push(Finding {
                severity: Severity::Warning,
                path: where_,
                message: t!("The script tag is empty.", "La balise script est vide.").into(),
                fix: t!("Remove the empty <script type=\"application/ld+json\"> tag, or fill it.", "Supprimez la balise <script type=\"application/ld+json\"> vide, ou remplissez-la.").into(),
            });
            continue;
        }
        for (key, line) in duplicate_keys(raw) {
            r.page.push(Finding {
                severity: Severity::Warning,
                path: where_.clone(),
                message: tf!("`{key}` appears twice in the same object (line {line}); only the last value counts.", "`{key}` apparaît deux fois dans le même objet (ligne {line}) ; seule la dernière valeur compte."),
                fix: t!("Keep one copy of the property, or turn the values into an array: [\"a\", \"b\"].", "Gardez une seule fois la propriété, ou regroupez les valeurs dans un tableau : [\"a\", \"b\"].").into(),
            });
        }
        let mut changes = Vec::new();
        let parsed = match serde_json::from_str::<Value>(raw) {
            Ok(v) => v,
            Err(e) => {
                let repaired = repair(raw);
                let reparsed = repaired.as_ref().and_then(|t| serde_json::from_str::<Value>(t).ok());
                r.syntax.push(syntax_problem(block, raw, &e, reparsed.as_ref().map(|v| serde_json::to_string_pretty(v).unwrap_or_default())));
                match reparsed {
                    Some(v) => {
                        changes.push(t!("Repaired the JSON syntax.", "Syntaxe JSON réparée.").into());
                        v
                    }
                    None => continue,
                }
            }
        };
        let mut fixed = parsed.clone();
        // Top-level shape: an object, an array of objects, or an object with @graph.
        let mut tops: Vec<&mut Map<String, Value>> = Vec::new();
        match &mut fixed {
            Value::Object(o) => {
                check_context(o, &where_, &mut r.page, &mut changes, true);
                if o.contains_key("@graph") && !o.contains_key("@type") {
                    if let Some(Value::Array(g)) = o.get_mut("@graph") {
                        tops.extend(g.iter_mut().filter_map(Value::as_object_mut));
                    }
                } else {
                    tops.push(o);
                }
            }
            Value::Array(a) => {
                for (k, v) in a.iter_mut().enumerate() {
                    if let Value::Object(o) = v {
                        check_context(o, &format!("{where_} #{}", k + 1), &mut r.page, &mut changes, true);
                        tops.push(o);
                    }
                }
            }
            _ => {
                r.page.push(Finding {
                    severity: Severity::Error,
                    path: where_.clone(),
                    message: t!("The block holds a bare value, not an object.", "Le bloc contient une valeur seule, pas un objet.").into(),
                    fix: t!("Structured data is an object: { \"@context\": \"https://schema.org\", \"@type\": …, … }.", "Les données structurées sont un objet : { \"@context\": \"https://schema.org\", \"@type\": …, … }.").into(),
                });
                continue;
            }
        }
        for node in tops {
            let mut out = Out::default();
            let original_fields = fields_of(node);
            let id = node.get("@id").and_then(Value::as_str).map(String::from);
            // An untyped node with the @id of a typed one adds properties to it (JSON-LD merges them).
            if let Some(target) = id.as_ref().filter(|_| type_list(node).is_empty()).and_then(|id| typed_ids.get(id)) {
                walk(&cx, node, &target.0.join(", "), 0, None, &mut out);
                changes.extend(out.changes.drain(..));
                collect_ids(node, &mut ids, &mut refs);
                r.items.push(Item {
                    block,
                    fields: original_fields,
                    label: String::new(),
                    types: target.0.clone(),
                    feature: None,
                    status: Status::NoFeature,
                    status_note: tf!("Adds properties to the {} in block {} (same @id).", "Ajoute des propriétés au {} du bloc {} (même @id).", target.0.join(", "), target.1),
                    findings: out.findings,
                });
                continue;
            }
            out.extra = id.as_ref().filter(|_| !type_list(node).is_empty()).and_then(|id| extensions.get(id)).cloned();
            let root = type_list(node)
                .first()
                .map(|t| type_names().find(|k| k.eq_ignore_ascii_case(t)).map_or_else(|| t.clone(), |k| k.to_string()))
                .unwrap_or_else(|| t!("(no @type)", "(sans @type)").into());
            walk(&cx, node, &root, 0, None, &mut out);
            collect_ids(node, &mut ids, &mut refs);
            let types = type_list(node);
            let label = label_of(node);
            for t in &types {
                type_counts.entry(t.clone()).or_default().push((block, label.clone()));
            }
            changes.extend(out.changes.drain(..));
            out.findings = collapse(out.findings);
            let (feature, status, note) = feature_status(&types, &out.findings);
            r.items.push(Item { block, fields: original_fields, label, types, feature, status, status_note: note, findings: out.findings });
        }
        if !changes.is_empty() {
            let mut seen = HashSet::new();
            changes.retain(|c| seen.insert(c.clone()));
            let pretty = serde_json::to_string_pretty(&fixed).unwrap_or_default();
            r.fixed[n] = Some((format!("<script type=\"application/ld+json\">\n{pretty}\n</script>"), changes));
        }
    }

    page_checks(&cx, audit, &page, &mut r, &ids, &refs, &type_counts);
    r.suggestions = suggestions(&cx, audit, &page, &type_counts);
    r
}

// ---- walking --------------------------------------------------------------------------

#[derive(Default)]
struct Out {
    findings: Vec<Finding>,
    changes: Vec<String>,
    /// A currency found inside a price string (e.g. "€19.99"), for the offer's priceCurrency.
    currency_hint: Option<String>,
    /// Properties other nodes with the same @id add to the top-level node being checked.
    extra: Option<Map<String, Value>>,
}

impl Out {
    fn add(&mut self, severity: Severity, path: &str, message: impl Into<String>, fix: impl Into<String>) {
        self.findings.push(Finding { severity, path: path.to_string(), message: message.into(), fix: fix.into() });
    }
}

fn child_path(path: &str, key: &str, index: Option<usize>) -> String {
    match index {
        Some(i) => format!("{path} › {key} #{}", i + 1),
        None => format!("{path} › {key}"),
    }
}

/// Checks one node and everything under it. `node` is the corrected copy: fixes are applied
/// to it as they are found, and missing properties are added as "TODO" placeholders.
fn walk(cx: &Ctx, node: &mut Map<String, Value>, path: &str, depth: usize, parent: Option<&[String]>, out: &mut Out) {
    if depth > 12 {
        return;
    }
    fix_keys(node, path, out);
    let types = normalize_types(node, path, out);
    if types.is_empty() && depth == 0 && !node.contains_key("@id") {
        out.add(
            Severity::Error,
            path,
            t!("This item has no @type, so search engines can't tell what it describes.", "Cet élément n'a pas de @type : les moteurs de recherche ne savent pas ce qu'il décrit."),
            t!("Add \"@type\" with a schema.org type such as \"Organization\", \"Product\" or \"Article\".", "Ajoutez \"@type\" avec un type schema.org comme \"Organization\", \"Product\" ou \"Article\"."),
        );
    }
    out.currency_hint = None;
    vocabulary_checks(node, &types, path, out);
    let keys: Vec<String> = node.keys().cloned().collect();
    for key in &keys {
        if key.starts_with('@') {
            continue;
        }
        if let Some(v) = node.get_mut(key) {
            check_value(cx, &types, key, v, &child_path(path, key, None), out);
        }
    }
    for key in &keys {
        if key.starts_with('@') && key != "@graph" {
            continue;
        }
        match node.get_mut(key) {
            Some(Value::Object(child)) => {
                let p = child_path(path, key, None);
                walk(cx, child, &p, depth + 1, Some(&types), out);
            }
            Some(Value::Array(list)) => {
                let many = list.len() > 1;
                for (i, v) in list.iter_mut().enumerate() {
                    if let Value::Object(child) = v {
                        let p = child_path(path, key, many.then_some(i));
                        walk(cx, child, &p, depth + 1, Some(&types), out);
                    }
                }
            }
            _ => {}
        }
    }
    let mut add: Vec<(String, Value)> = Vec::new();
    let extra = if depth == 0 { out.extra.take() } else { None };
    let merged;
    let view: &Map<String, Value> = match extra {
        Some(ext) => {
            let mut m = node.clone();
            for (k, v) in ext {
                m.entry(k).or_insert(v);
            }
            merged = m;
            &merged
        }
        None => node,
    };
    rules(cx, &types, view, path, depth, parent, out, &mut add);
    for (k, v) in add {
        if !node.contains_key(&k) {
            out.changes.push(tf!("Added a placeholder for `{k}` ({path}).", "Ajout d'un emplacement à remplir pour `{k}` ({path})."));
            node.insert(k, v);
        }
    }
}

fn check_context(o: &mut Map<String, Value>, path: &str, page: &mut Vec<Finding>, changes: &mut Vec<String>, top: bool) {
    for wrong in ["context", "@Context", "@CONTEXT", "Context"] {
        if let Some(v) = o.remove(wrong) {
            page.push(Finding {
                severity: Severity::Error,
                path: path.into(),
                message: tf!("`{wrong}` should be spelled `@context`.", "`{wrong}` doit s'écrire `@context`."),
                fix: t!("Keywords start with @ and are lowercase: \"@context\".", "Les mots-clés commencent par @ et sont en minuscules : \"@context\".").into(),
            });
            o.insert("@context".into(), v);
            changes.push(t!("Renamed the context key to `@context`.", "Clé de contexte renommée en `@context`.").into());
        }
    }
    match o.get("@context") {
        None if top => {
            page.push(Finding {
                severity: Severity::Error,
                path: path.into(),
                message: t!("No @context: without it the properties aren't tied to schema.org and Google ignores the block.", "Pas de @context : sans lui les propriétés ne sont pas liées à schema.org et Google ignore le bloc.").into(),
                fix: t!("Add \"@context\": \"https://schema.org\" as the first property.", "Ajoutez \"@context\": \"https://schema.org\" en première propriété.").into(),
            });
            let mut fresh = Map::new();
            fresh.insert("@context".into(), json!("https://schema.org"));
            fresh.extend(std::mem::take(o));
            *o = fresh;
            changes.push(t!("Added \"@context\": \"https://schema.org\".", "Ajout de \"@context\": \"https://schema.org\".").into());
        }
        Some(Value::String(c)) => {
            let lc = c.trim().to_lowercase();
            let clean = lc.trim_end_matches('/');
            if clean == "https://schema.org" || clean == "http://schema.org" {
                return;
            }
            let message = if clean == "schema.org" || clean == "www.schema.org" || clean.ends_with("://www.schema.org") {
                tf!("@context is \"{c}\", which isn't the schema.org address.", "@context vaut « {c} », ce n'est pas l'adresse de schema.org.")
            } else if clean.contains("schema.org") {
                tf!("@context \"{c}\" points to a schema.org page, not the vocabulary.", "@context « {c} » pointe vers une page de schema.org, pas vers le vocabulaire.")
            } else {
                tf!("@context is \"{c}\": the items won't be read as schema.org.", "@context vaut « {c} » : les éléments ne seront pas lus comme du schema.org.")
            };
            page.push(Finding {
                severity: Severity::Error,
                path: path.into(),
                message,
                fix: t!("Use exactly \"@context\": \"https://schema.org\".", "Utilisez exactement \"@context\": \"https://schema.org\".").into(),
            });
            o.insert("@context".into(), json!("https://schema.org"));
            changes.push(t!("Set @context to \"https://schema.org\".", "@context remplacé par \"https://schema.org\".").into());
        }
        Some(Value::Object(c)) => {
            let vocab = c.get("@vocab").and_then(Value::as_str).unwrap_or("");
            if !vocab.contains("schema.org") {
                page.push(Finding {
                    severity: Severity::Warning,
                    path: path.into(),
                    message: t!("@context is an object without a schema.org @vocab.", "@context est un objet sans @vocab schema.org.").into(),
                    fix: t!("Unless you need a custom context, use \"@context\": \"https://schema.org\".", "Sauf besoin d'un contexte personnalisé, utilisez \"@context\": \"https://schema.org\".").into(),
                });
            }
        }
        Some(Value::Array(list)) => {
            if !list.iter().any(|v| v.as_str().is_some_and(|s| s.contains("schema.org")) || v.get("@vocab").and_then(Value::as_str).is_some_and(|s| s.contains("schema.org"))) {
                page.push(Finding {
                    severity: Severity::Warning,
                    path: path.into(),
                    message: t!("@context doesn't include schema.org.", "@context n'inclut pas schema.org.").into(),
                    fix: t!("Add \"https://schema.org\" to the @context.", "Ajoutez \"https://schema.org\" au @context.").into(),
                });
            }
        }
        _ => {}
    }
}

/// Keyword and property-name mistakes: `type` for `@type`, wrong case, near-miss spellings.
fn fix_keys(node: &mut Map<String, Value>, path: &str, out: &mut Out) {
    let keys: Vec<String> = node.keys().cloned().collect();
    for key in keys {
        let lower = key.to_lowercase();
        let keyword = match lower.as_str() {
            "type" | "@type" if key != "@type" => Some("@type"),
            "id" | "@id" if key != "@id" && lower.starts_with('@') => Some("@id"),
            "@graph" if key != "@graph" => Some("@graph"),
            "context" | "@context" if key != "@context" => Some("@context"),
            _ => None,
        };
        // `type`/`id` without @ are only mistakes when the real keyword is absent.
        let target = match keyword {
            Some(k) if !node.contains_key(k) => Some((k.to_string(), Severity::Error)),
            Some(_) => None,
            None if key.starts_with('@') => None,
            None if is_property(&key) => None,
            None => property_names()
                .find(|p| p.to_lowercase() == lower)
                .map(|p| (p.to_string(), Severity::Error))
                .or_else(|| {
                    let close = property_names().map(|p| (levenshtein(&lower, &p.to_lowercase()), p)).min_by_key(|(d, _)| *d)?;
                    ((close.0 == 1 && key.len() >= 7) || (close.0 == 2 && key.len() >= 10)).then(|| (close.1.to_string(), Severity::Warning))
                }),
        };
        let Some((to, severity)) = target else { continue };
        if node.contains_key(&to) {
            continue;
        }
        if severity == Severity::Error {
            out.add(
                Severity::Error,
                &child_path(path, &key, None),
                tf!("`{key}` isn't recognised: names are case-sensitive, it should be `{to}`.", "`{key}` n'est pas reconnu : les noms sont sensibles à la casse, il faut `{to}`."),
                tf!("Rename it to `{to}`.", "Renommez-le en `{to}`."),
            );
            if let Some(v) = node.remove(&key) {
                node.insert(to.clone(), v);
                out.changes.push(tf!("Renamed `{key}` to `{to}`.", "`{key}` renommé en `{to}`."));
            }
        } else {
            out.add(
                Severity::Warning,
                &child_path(path, &key, None),
                tf!("`{key}` isn't a schema.org property, so it's ignored. Did you mean `{to}`?", "`{key}` n'est pas une propriété schema.org : elle est ignorée. Vouliez-vous dire `{to}` ?"),
                tf!("If you meant `{to}`, rename it.", "S'il s'agit de `{to}`, renommez-la."),
            );
        }
    }
}

/// Properties schema.org doesn't have, has replaced, or doesn't define on this type.
fn vocabulary_checks(node: &mut Map<String, Value>, types: &[String], path: &str, out: &mut Out) {
    let keys: Vec<String> = node.keys().filter(|k| !k.starts_with('@')).cloned().collect();
    for key in keys {
        let p = child_path(path, &key, None);
        if let Some((_, new)) = vocab::SUPERSEDED.iter().find(|(old, _)| *old == key) {
            out.add(Severity::Warning, &p, tf!("`{key}` is deprecated: schema.org replaced it with `{new}`.", "`{key}` est obsolète : schema.org l'a remplacée par `{new}`."), tf!("Rename it to `{new}`.", "Renommez-la en `{new}`."));
            if !node.contains_key(*new)
                && let Some(v) = node.remove(&key)
            {
                node.insert(new.to_string(), v);
                out.changes.push(tf!("Renamed `{key}` to `{new}`.", "`{key}` renommé en `{new}`."));
            }
            continue;
        }
        if !is_property(&key) {
            // Near misses were reported by fix_keys.
            if !out.findings.iter().any(|f| f.path == p) {
                out.add(Severity::Warning, &p, tf!("`{key}` isn't a schema.org property, so it's ignored.", "`{key}` n'est pas une propriété schema.org : elle est ignorée."), t!("Remove it, or use the matching schema.org property.", "Retirez-la, ou utilisez la propriété schema.org correspondante."));
            }
            continue;
        }
        if !types.is_empty() && !defined_on(&key, types) {
            out.add(
                Severity::Info,
                &p,
                tf!("schema.org doesn't define `{key}` on {}.", "schema.org ne définit pas `{key}` sur {}.", types.join(", ")),
                t!("Search engines may ignore it; check the type's property list on schema.org.", "Les moteurs de recherche peuvent l'ignorer ; vérifiez la liste des propriétés du type sur schema.org."),
            );
        }
    }
}

/// Reads @type, fixing `https://schema.org/X`, `schema:X` and wrong case; flags unknown types.
fn normalize_types(node: &mut Map<String, Value>, path: &str, out: &mut Out) -> Vec<String> {
    let raw: Vec<String> = match node.get("@type") {
        Some(Value::String(s)) => vec![s.clone()],
        Some(Value::Array(a)) => a.iter().filter_map(Value::as_str).map(String::from).collect(),
        Some(other) if !other.is_null() => {
            out.add(Severity::Error, &child_path(path, "@type", None), t!("@type must be text, such as \"Product\".", "@type doit être du texte, comme \"Product\"."), t!("Write the type name as a string.", "Écrivez le nom du type entre guillemets."));
            return vec![];
        }
        _ => return vec![],
    };
    let mut fixed = Vec::new();
    let mut changed = false;
    for t in raw {
        let trimmed = t.trim();
        let bare = trimmed
            .trim_start_matches("https://schema.org/")
            .trim_start_matches("http://schema.org/")
            .trim_start_matches("https://www.schema.org/")
            .trim_start_matches("http://www.schema.org/")
            .trim_start_matches("schema:")
            .to_string();
        if bare != t {
            changed = true;
        }
        if is_type(&bare) {
            fixed.push(bare);
            continue;
        }
        if let Some(right) = type_names().find(|k| k.eq_ignore_ascii_case(&bare)) {
            out.add(
                Severity::Error,
                &child_path(path, "@type", None),
                tf!("Type \"{bare}\" doesn't exist: types are case-sensitive, it should be \"{right}\".", "Le type « {bare} » n'existe pas : les types sont sensibles à la casse, il faut « {right} »."),
                tf!("Write \"@type\": \"{right}\".", "Écrivez \"@type\": \"{right}\"."),
            );
            fixed.push(right.to_string());
            changed = true;
            continue;
        }
        let close = type_names().map(|k| (levenshtein(&bare.to_lowercase(), &k.to_lowercase()), k)).min_by_key(|(d, _)| *d);
        match close {
            Some((d, k)) if d <= 2 && bare.len() >= 5 => {
                out.add(
                    Severity::Error,
                    &child_path(path, "@type", None),
                    tf!("\"{bare}\" isn't a schema.org type. Did you mean \"{k}\"?", "« {bare} » n'est pas un type schema.org. Vouliez-vous dire « {k} » ?"),
                    tf!("Write \"@type\": \"{k}\".", "Écrivez \"@type\": \"{k}\"."),
                );
                fixed.push(k.to_string());
                changed = true;
            }
            _ => {
                out.add(
                    Severity::Warning,
                    &child_path(path, "@type", None),
                    tf!("\"{bare}\" isn't a schema.org type, so search engines won't understand it.", "« {bare} » n'est pas un type schema.org : les moteurs de recherche ne le comprendront pas."),
                    t!("Check the spelling on schema.org, or use the closest standard type.", "Vérifiez l'orthographe sur schema.org, ou utilisez le type standard le plus proche."),
                );
                fixed.push(bare);
            }
        }
    }
    if changed {
        let v = if fixed.len() == 1 { json!(fixed[0]) } else { json!(fixed) };
        node.insert("@type".into(), v);
        out.changes.push(tf!("Normalised @type to {}.", "@type normalisé en {}.", fixed.join(", ")));
    }
    fixed
}

fn type_list(node: &Map<String, Value>) -> Vec<String> {
    match node.get("@type").or_else(|| node.get("type")) {
        Some(Value::String(s)) => vec![s.rsplit(['/', ':']).next().unwrap_or(s).to_string()],
        Some(Value::Array(a)) => a.iter().filter_map(Value::as_str).map(|s| s.rsplit(['/', ':']).next().unwrap_or(s).to_string()).collect(),
        _ => vec![],
    }
}

fn label_of(node: &Map<String, Value>) -> String {
    for k in ["name", "headline", "title"] {
        if let Some(s) = node.get(k).and_then(Value::as_str) {
            let s = s.trim();
            if !s.is_empty() {
                return clip(&crate::fetch::html::decode(s), 80);
            }
        }
    }
    String::new()
}

fn fields_of(node: &Map<String, Value>) -> Vec<(String, String)> {
    node.iter()
        .filter(|(k, _)| !k.starts_with('@'))
        .take(14)
        .map(|(k, v)| (k.clone(), summary(v)))
        .collect()
}

fn summary(v: &Value) -> String {
    match v {
        Value::String(s) => clip(s.trim(), 90),
        Value::Number(n) => n.to_string(),
        Value::Bool(b) => b.to_string(),
        Value::Null => "null".into(),
        Value::Array(a) if a.iter().all(|x| x.is_string() || x.is_number()) => clip(&a.iter().map(summary).collect::<Vec<_>>().join(", "), 90),
        Value::Array(a) => tf!("{} items", "{} éléments", a.len()),
        Value::Object(o) => {
            let ty = type_list(o).join(", ");
            let label = label_of(o);
            let main = if label.is_empty() { o.get("url").or_else(|| o.get("@id")).and_then(Value::as_str).map(|s| clip(s, 60)).unwrap_or_default() } else { label };
            match (ty.is_empty(), main.is_empty()) {
                (false, false) => format!("{ty}: {main}"),
                (false, true) => ty,
                (true, false) => main,
                (true, true) => "{…}".into(),
            }
        }
    }
}

fn clip(s: &str, n: usize) -> String {
    let s = s.split_whitespace().collect::<Vec<_>>().join(" ");
    if s.chars().count() > n { format!("{}…", s.chars().take(n).collect::<String>()) } else { s }
}

/// The same finding on several list items becomes one line: "(×12)", path "… #1–12".
fn collapse(findings: Vec<Finding>) -> Vec<Finding> {
    let norm = |p: &str| p.split(' ').map(|w| if w.starts_with('#') && w[1..].bytes().all(|b| b.is_ascii_digit()) { "#" } else { w }).collect::<Vec<_>>().join(" ");
    let mut out: Vec<(Finding, String, usize)> = Vec::new();
    for f in findings {
        let key = norm(&f.path);
        if key != f.path
            && let Some(slot) = out.iter_mut().find(|(g, k, _)| *k == key && g.severity == f.severity && g.message == f.message && g.fix == f.fix)
        {
            slot.2 += 1;
            continue;
        }
        out.push((f, key, 1));
    }
    out.into_iter()
        .map(|(mut f, key, n)| {
            if n > 1 {
                f.path = key.replace(" #", "");
                f.message = format!("{} (×{n})", f.message);
            }
            f
        })
        .collect()
}

/// Top-level nodes across all blocks: typed @ids (types, block) and the properties untyped
/// nodes add to an @id.
#[allow(clippy::type_complexity)]
fn id_index(blocks: &[String]) -> (HashMap<String, (Vec<String>, usize)>, HashMap<String, Map<String, Value>>) {
    let mut typed = HashMap::new();
    let mut untyped: HashMap<String, Map<String, Value>> = HashMap::new();
    for (n, raw) in blocks.iter().enumerate() {
        let Some(v) = serde_json::from_str::<Value>(raw).ok().or_else(|| repair(raw).and_then(|t| serde_json::from_str(&t).ok())) else { continue };
        let nodes: Vec<&Map<String, Value>> = match &v {
            Value::Object(o) if o.contains_key("@graph") && !o.contains_key("@type") => o.get("@graph").and_then(Value::as_array).map(|g| g.iter().filter_map(Value::as_object).collect()).unwrap_or_default(),
            Value::Object(o) => vec![o],
            Value::Array(a) => a.iter().filter_map(Value::as_object).collect(),
            _ => vec![],
        };
        for o in nodes {
            let Some(id) = o.get("@id").and_then(Value::as_str) else { continue };
            let types = type_list(o);
            if types.is_empty() {
                let entry = untyped.entry(id.to_string()).or_default();
                for (k, v) in o.iter().filter(|(k, _)| !k.starts_with('@')) {
                    entry.entry(k.clone()).or_insert_with(|| v.clone());
                }
            } else {
                typed.entry(id.to_string()).or_insert((types, n + 1));
            }
        }
    }
    untyped.retain(|id, _| typed.contains_key(id));
    (typed, untyped)
}

fn collect_ids(v: &Map<String, Value>, ids: &mut HashMap<String, Vec<String>>, refs: &mut Vec<(String, String)>) {
    if let Some(id) = v.get("@id").and_then(Value::as_str) {
        let only_ref = v.keys().all(|k| k == "@id");
        if only_ref {
            refs.push((id.to_string(), String::new()));
        } else {
            ids.entry(id.to_string()).or_default().extend(type_list(v));
        }
    }
    for child in v.values() {
        match child {
            Value::Object(o) => collect_ids(o, ids, refs),
            Value::Array(a) => a.iter().filter_map(Value::as_object).for_each(|o| collect_ids(o, ids, refs)),
            _ => {}
        }
    }
}

// ---- values ---------------------------------------------------------------------------

const URL_KEYS: &[&str] = &[
    "url", "logo", "sameAs", "contentUrl", "embedUrl", "thumbnailUrl", "hasMap", "downloadUrl", "installUrl", "acquireLicensePage", "discussionUrl", "merchantReturnLink",
    "image", "item", "mainEntityOfPage", "urlTemplate", "target", "significantLink", "relatedLink", "archivedAt", "screenshot", "photo", "license", "applicationUrl", "photos",
];
const DATE_KEYS: &[&str] = &[
    "datePublished", "dateModified", "dateCreated", "uploadDate", "startDate", "endDate", "validFrom", "validThrough", "priceValidUntil", "datePosted", "expires", "birthDate",
    "deathDate", "foundingDate", "availabilityStarts", "availabilityEnds", "releaseDate", "dateIssued", "lastReviewed", "previousStartDate", "sdDatePublished", "dissolutionDate",
];
/// Dates whose time part should carry a time zone.
const ZONED_KEYS: &[&str] = &["datePublished", "dateModified", "startDate", "endDate", "uploadDate", "datePosted", "validThrough", "doorTime"];
const DURATION_KEYS: &[&str] = &["prepTime", "cookTime", "totalTime", "performTime", "timeRequired", "duration"];
const PRICE_KEYS: &[&str] = &["price", "lowPrice", "highPrice", "minPrice", "maxPrice"];
const TEXT_KEYS: &[&str] = &["name", "headline", "description", "text", "reviewBody", "alternateName", "caption", "title", "jobTitle", "articleBody", "alternativeHeadline"];

fn strings_mut(v: &mut Value) -> Vec<&mut String> {
    match v {
        Value::String(s) => vec![s],
        Value::Array(a) => a.iter_mut().filter_map(|x| if let Value::String(s) = x { Some(s) } else { None }).collect(),
        _ => vec![],
    }
}

fn check_value(cx: &Ctx, types: &[String], key: &str, v: &mut Value, path: &str, out: &mut Out) {
    // Template leftovers anywhere.
    for s in strings_mut(v) {
        let t = s.trim();
        let lt = t.to_lowercase();
        if matches!(lt.as_str(), "undefined" | "null" | "nan" | "[object object]" | "todo" | "tbd" | "xxx")
            || t.contains("{{")
            || t.contains("}}")
            || t.contains("{%")
            || t.contains("<%")
            || t.contains("${")
            || lt.contains("lorem ipsum")
            || lt.starts_with("todo:")
        {
            out.add(
                Severity::Error,
                path,
                tf!("Holds placeholder or template text: \"{}\".", "Contient un texte de remplissage ou de gabarit : « {} ».", clip(t, 60)),
                t!("The page template didn't fill this value in. Output the real value, or leave the property out.", "Le gabarit de la page n'a pas rempli cette valeur. Affichez la vraie valeur, ou retirez la propriété."),
            );
            return;
        }
    }
    if URL_KEYS.contains(&key) {
        if key == "license" && v.as_str().is_some_and(|s| !s.contains('/')) {
            return;
        }
        check_urls(cx, key, v, path, out);
    }
    if DATE_KEYS.contains(&key) || key == "doorTime" {
        for s in strings_mut(v) {
            check_date(cx, key, s, path, out);
        }
    }
    if DURATION_KEYS.contains(&key) && !(key == "duration" && types.iter().any(|t| t == "QuantitativeValue")) {
        for s in strings_mut(v) {
            check_duration(s, path, out);
        }
    }
    if PRICE_KEYS.contains(&key) {
        check_price(v, path, out);
    }
    match key {
        "priceCurrency" | "currency" => {
            for s in strings_mut(v) {
                check_currency(s, path, out);
            }
        }
        "availability" => enum_check(v, path, AVAILABILITY, true, out),
        "itemCondition" => enum_check(v, path, CONDITION, true, out),
        "eventStatus" => enum_check(v, path, EVENT_STATUS, true, out),
        "eventAttendanceMode" => enum_check(v, path, ATTENDANCE, true, out),
        "dayOfWeek" => enum_check(v, path, DAYS, true, out),
        "returnPolicyCategory" => enum_check(v, path, RETURN_POLICY, true, out),
        "employmentType" => enum_check(v, path, EMPLOYMENT, false, out),
        "ratingValue" | "bestRating" | "worstRating" => number_check(v, path, false, out),
        "ratingCount" | "reviewCount" | "answerCount" | "upvoteCount" | "offerCount" | "commentCount" | "numberOfItems" => number_check(v, path, true, out),
        "position" => {
            if let Value::String(s) = v
                && let Ok(n) = s.trim().parse::<u64>()
            {
                out.add(Severity::Info, path, tf!("position is the text \"{s}\".", "position est le texte « {s} »."), t!("Write it as a number: \"position\": 1.", "Écrivez-la comme un nombre : \"position\": 1."));
                *v = json!(n);
                out.changes.push(t!("Turned text positions into numbers.", "Positions converties en nombres.").into());
            }
        }
        "latitude" | "longitude" => check_coordinate(key, v, path, out),
        "telephone" => {
            if let Some(s) = v.as_str()
                && !s.trim().starts_with('+')
                && s.chars().filter(char::is_ascii_digit).count() >= 6
            {
                out.add(Severity::Info, path, tf!("\"{s}\" has no country code.", "« {s} » n'a pas d'indicatif pays."), t!("Write numbers in international format, such as +33 1 23 45 67 89.", "Écrivez les numéros au format international, comme +33 1 23 45 67 89."));
            }
        }
        "email" => {
            if let Some(s) = v.as_str()
                && !s.contains('@')
            {
                out.add(Severity::Warning, path, tf!("\"{s}\" isn't an email address.", "« {s} » n'est pas une adresse e-mail."), t!("Use a full address such as contact@example.com.", "Utilisez une adresse complète comme contact@exemple.fr."));
            }
        }
        "addressCountry" => {
            if let Value::String(s) = v {
                check_country(s, path, out);
            }
        }
        "inLanguage" => {
            for s in strings_mut(v) {
                check_language(s, path, out);
            }
        }
        "priceRange" => {
            if let Some(s) = v.as_str()
                && s.chars().count() > 100
            {
                out.add(Severity::Warning, path, t!("priceRange is over 100 characters.", "priceRange dépasse 100 caractères."), t!("Keep it short: \"€€\" or \"10–25 EUR\".", "Restez bref : \"€€\" ou \"10–25 EUR\"."));
            }
        }
        "openingHours" => {
            for s in strings_mut(v) {
                if !opening_hours_ok(s) {
                    out.add(
                        Severity::Warning,
                        path,
                        tf!("\"{s}\" isn't in the openingHours format.", "« {s} » n'est pas au format openingHours."),
                        t!("Use \"Mo-Fr 09:00-18:00\" (two-letter days, 24-hour times), or openingHoursSpecification.", "Utilisez \"Mo-Fr 09:00-18:00\" (jours en deux lettres, heures sur 24 h), ou openingHoursSpecification."),
                    );
                }
            }
        }
        "opens" | "closes" => {
            if let Some(s) = v.as_str()
                && !time_ok(s)
            {
                out.add(Severity::Error, path, tf!("\"{s}\" isn't a time.", "« {s} » n'est pas une heure."), t!("Write 24-hour times: \"09:00\" or \"18:30:00\".", "Écrivez les heures sur 24 h : \"09:00\" ou \"18:30:00\"."));
            }
        }
        "gtin" | "gtin8" | "gtin12" | "gtin13" | "gtin14" => {
            if let Some(s) = v.as_str().map(str::to_string).or_else(|| v.as_u64().map(|n| n.to_string())) {
                check_gtin(&s, path, out);
            }
        }
        "author" | "creator" if !types.iter().any(|t| t == "Comment") => {
            if let Value::String(s) = v {
                let name = ["by ", "By ", "BY ", "par ", "Par ", "posted by ", "Posted by ", "written by ", "Written by "].iter().fold(s.trim(), |n, p| n.strip_prefix(p).unwrap_or(n)).trim().to_string();
                if !name.is_empty() && !name.contains(" and ") && !name.contains(" et ") && !name.contains(',') {
                    out.add(
                        Severity::Warning,
                        path,
                        tf!("{key} is plain text (\"{}\").", "{key} est du texte simple (« {} »).", clip(s, 40)),
                        tf!("Use {{ \"@type\": \"Person\", \"name\": \"{name}\", \"url\": \"…\" }} (or Organization) so Google can identify the author.", "Utilisez {{ \"@type\": \"Person\", \"name\": \"{name}\", \"url\": \"…\" }} (ou Organization) pour que Google identifie l'auteur."),
                    );
                    *v = json!({ "@type": "Person", "name": name });
                    out.changes.push(t!("Turned author text into a Person object (change to Organization if needed).", "Texte d'auteur converti en objet Person (remplacez par Organization si besoin).").into());
                }
            }
        }
        "brand" => {
            if let Value::String(s) = v
                && !s.trim().is_empty()
            {
                out.add(Severity::Info, path, t!("brand is plain text.", "brand est du texte simple."), t!("Google prefers a Brand object: { \"@type\": \"Brand\", \"name\": \"…\" }.", "Google préfère un objet Brand : { \"@type\": \"Brand\", \"name\": \"…\" }."));
                *v = json!({ "@type": "Brand", "name": s.trim() });
                out.changes.push(t!("Turned brand text into a Brand object.", "brand converti en objet Brand.").into());
            }
        }
        _ => {}
    }
    if TEXT_KEYS.contains(&key) {
        check_text(types, key, v, path, out);
    }
}

fn check_urls(cx: &Ctx, key: &str, v: &mut Value, path: &str, out: &mut Out) {
    let mut seen = HashSet::new();
    let page_url = cx.url.clone();
    for s in strings_mut(v) {
        let raw = s.clone();
        let t = raw.trim();
        if t.is_empty() || t == "#" {
            out.add(Severity::Error, path, t!("The URL is empty.", "L'URL est vide."), t!("Give the full address (https://…), or remove the property.", "Indiquez l'adresse complète (https://…), ou retirez la propriété."));
            continue;
        }
        if key == "sameAs" && !seen.insert(t.to_lowercase()) {
            out.add(Severity::Info, path, tf!("{t} is listed twice.", "{t} est listé deux fois."), t!("List each profile once.", "Listez chaque profil une seule fois."));
        }
        let lower = t.to_lowercase();
        if lower.starts_with("javascript:") || lower.starts_with("data:") {
            out.add(Severity::Error, path, t!("This isn't a web address.", "Ce n'est pas une adresse web."), t!("Use a full https:// URL.", "Utilisez une URL https:// complète."));
            continue;
        }
        if let Ok(u) = Url::parse(t) {
            if !matches!(u.scheme(), "http" | "https") {
                if !(key == "sameAs" || matches!(u.scheme(), "mailto" | "tel")) {
                    out.add(Severity::Warning, path, tf!("\"{t}\" isn't an http(s) address.", "« {t} » n'est pas une adresse http(s)."), t!("Use a full https:// URL.", "Utilisez une URL https:// complète."));
                }
                continue;
            }
            let host = u.host_str().unwrap_or("").to_lowercase();
            let page_host = page_url.as_ref().and_then(|u| u.host_str()).unwrap_or("").to_lowercase();
            let same_site = !page_host.is_empty() && (host == page_host || host.trim_start_matches("www.") == page_host.trim_start_matches("www."));
            if !same_site && ["example.com", "example.org", "example.net", "localhost", "127.0.0.1", "yourdomain.com", "your-domain.com", "domain.com", "yoursite.com", "website.com"].iter().any(|h| host == *h || host.ends_with(&format!(".{h}"))) {
                out.add(Severity::Error, path, tf!("\"{t}\" is a placeholder or local address.", "« {t} » est une adresse d'exemple ou locale."), t!("Replace it with the real public URL.", "Remplacez-la par la vraie URL publique."));
                continue;
            }
            if t != raw || t.contains(' ') {
                let clean = t.replace(' ', "%20");
                out.add(Severity::Warning, path, t!("The URL has spaces in or around it.", "L'URL contient des espaces."), t!("Remove surrounding spaces and encode inner ones as %20.", "Retirez les espaces autour et encodez ceux de l'intérieur en %20."));
                *s = clean;
                out.changes.push(t!("Cleaned spaces in URLs.", "Espaces nettoyés dans les URL.").into());
            }
            continue;
        }
        if t.starts_with("//") {
            out.add(Severity::Warning, path, tf!("\"{t}\" has no https:.", "« {t} » n'a pas de https:."), t!("Write the full URL starting with https://.", "Écrivez l'URL complète en commençant par https://."));
            *s = format!("https:{t}");
            out.changes.push(t!("Made protocol-relative URLs absolute.", "URL sans protocole rendues absolues.").into());
            continue;
        }
        // Relative: search engines resolve it against the page, but many tools don't.
        let resolved = page_url.as_ref().and_then(|b| b.join(t).ok()).map(|u| u.to_string());
        let looks_relative = t.starts_with('/') || t.starts_with("./") || t.starts_with("../") || (!t.contains(' ') && (t.contains('/') || t.contains('.')));
        if looks_relative {
            out.add(
                Severity::Warning,
                path,
                tf!("\"{t}\" is a relative URL.", "« {t} » est une URL relative."),
                match &resolved {
                    Some(r) => tf!("Use the absolute URL: {r}", "Utilisez l'URL absolue : {r}"),
                    None => t!("Use the absolute URL, starting with https://.", "Utilisez l'URL absolue, commençant par https://.").into(),
                },
            );
            if let Some(r) = resolved {
                *s = r;
                out.changes.push(t!("Made relative URLs absolute.", "URL relatives rendues absolues.").into());
            }
        } else if key != "license" {
            out.add(Severity::Error, path, tf!("\"{}\" isn't a URL.", "« {} » n'est pas une URL.", clip(t, 60)), t!("Give a full address starting with https://.", "Indiquez une adresse complète commençant par https://."));
        }
    }
}

// ---- dates ----------------------------------------------------------------------------

struct Dt {
    ymd: (i32, u32, u32),
    time: bool,
    zone: bool,
}

fn days_in_month(y: i32, m: u32) -> u32 {
    match m {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        _ if (y % 4 == 0 && y % 100 != 0) || y % 400 == 0 => 29,
        _ => 28,
    }
}

fn digits(s: &str, n: usize) -> Option<u32> {
    (s.len() == n && s.bytes().all(|b| b.is_ascii_digit())).then(|| s.parse().ok()).flatten()
}

/// ISO 8601 as schema.org uses it: YYYY, YYYY-MM, YYYY-MM-DD, then Thh:mm[:ss[.fff]] and Z or ±hh:mm.
fn parse_date(s: &str) -> Option<Dt> {
    let (date, rest) = match s.find('T') {
        Some(i) => (&s[..i], Some(&s[i + 1..])),
        None => (s, None),
    };
    let parts: Vec<&str> = date.split('-').collect();
    let y = digits(parts.first()?, 4)? as i32;
    let m = match parts.get(1) {
        Some(p) => digits(p, 2)?,
        None => 1,
    };
    let d = match parts.get(2) {
        Some(p) => digits(p, 2)?,
        None => 1,
    };
    if parts.len() > 3 || !(1..=12).contains(&m) || d == 0 || d > days_in_month(y, m) {
        return None;
    }
    let mut dt = Dt { ymd: (y, m, d), time: false, zone: false };
    if let Some(rest) = rest {
        if parts.len() != 3 {
            return None;
        }
        let (clock, zone) = if let Some(c) = rest.strip_suffix('Z').or_else(|| rest.strip_suffix('z')) {
            (c, true)
        } else if let Some(i) = rest.rfind(['+', '-']) {
            let z = &rest[i + 1..];
            let zok = digits(z, 2).is_some() || digits(z, 4).is_some() || (z.len() == 5 && digits(&z[..2], 2).is_some() && &z[2..3] == ":" && digits(&z[3..], 2).is_some());
            if !zok {
                return None;
            }
            (&rest[..i], true)
        } else {
            (rest, false)
        };
        let c: Vec<&str> = clock.split(':').collect();
        if c.len() < 2 || c.len() > 3 {
            return None;
        }
        let h = digits(c[0], 2)?;
        let mi = digits(c[1], 2)?;
        if h > 24 || mi > 59 {
            return None;
        }
        if let Some(sec) = c.get(2) {
            let whole = sec.split('.').next()?;
            if digits(whole, 2)? > 60 || sec.split('.').nth(1).is_some_and(|f| f.is_empty() || !f.bytes().all(|b| b.is_ascii_digit())) {
                return None;
            }
        }
        dt.time = true;
        dt.zone = zone;
    }
    Some(dt)
}

const MONTHS: [&[&str]; 12] = [
    &["jan", "janv", "janvier"],
    &["feb", "fév", "fev", "février", "fevrier"],
    &["mar", "mars"],
    &["apr", "avr", "avril"],
    &["may", "mai"],
    &["jun", "juin"],
    &["jul", "juil", "juillet"],
    &["aug", "aoû", "aou", "août", "aout"],
    &["sep", "sept", "septembre"],
    &["oct", "octobre"],
    &["nov", "novembre"],
    &["dec", "déc", "décembre", "decembre"],
];

fn month_of(word: &str) -> Option<u32> {
    let w = word.trim_end_matches('.').to_lowercase();
    if w.len() < 3 {
        return None;
    }
    for (i, names) in MONTHS.iter().enumerate() {
        if names.iter().any(|n| w == *n || (w.len() >= 3 && n.starts_with(&w)) || w.starts_with(n)) {
            return Some(i as u32 + 1);
        }
    }
    None
}

/// Rewrites common non-ISO dates; `Err(reason)` when it can't be done unambiguously.
fn fix_date(s: &str) -> Result<String, &'static str> {
    let t = s.trim();
    // 2024-05-03 10:00(:00)
    if t.len() >= 16 && t.as_bytes().get(10) == Some(&b' ') && parse_date(&t[..10]).is_some() {
        let candidate = format!("{}T{}", &t[..10], t[11..].replace(' ', ""));
        if parse_date(&candidate).is_some() {
            return Ok(candidate);
        }
    }
    // 2024/05/03, 2024.05.03, 2024-5-3
    let seps: Vec<&str> = t.split(['/', '.', '-']).collect();
    if seps.len() == 3 && seps.iter().all(|p| !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit())) {
        let n: Vec<u32> = seps.iter().map(|p| p.parse().unwrap_or(0)).collect();
        let (y, m, d) = if seps[0].len() == 4 {
            (n[0], n[1], n[2])
        } else if seps[2].len() == 4 {
            if n[0] > 12 && n[1] <= 12 {
                (n[2], n[1], n[0])
            } else if n[1] > 12 && n[0] <= 12 {
                (n[2], n[0], n[1])
            } else {
                return Err("ambiguous");
            }
        } else {
            return Err("unknown");
        };
        let out = format!("{y:04}-{m:02}-{d:02}");
        return if parse_date(&out).is_some() { Ok(out) } else { Err("unknown") };
    }
    // Unix timestamps.
    if t.bytes().all(|b| b.is_ascii_digit()) && (t.len() == 10 || t.len() == 13) {
        let secs: i64 = t[..10].parse().unwrap_or(0);
        let (y, m, d) = civil(secs.div_euclid(86400));
        let r = secs.rem_euclid(86400);
        return Ok(format!("{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}Z", r / 3600, r % 3600 / 60, r % 60));
    }
    // "May 5, 2024", "5 mai 2024", "Mon, 05 May 2024 10:00:00 +0000"
    let words: Vec<&str> = t.split(|c: char| c.is_whitespace() || c == ',').filter(|w| !w.is_empty()).collect();
    let month = words.iter().find_map(|w| month_of(w));
    let year = words.iter().find_map(|w| digits(w, 4));
    let day = words.iter().find_map(|w| {
        let w = w.trim_end_matches("st").trim_end_matches("nd").trim_end_matches("rd").trim_end_matches("th").trim_end_matches("er");
        w.parse::<u32>().ok().filter(|d| (1..=31).contains(d) && w.len() <= 2)
    });
    if let (Some(m), Some(y), Some(d)) = (month, year, day) {
        let mut out = format!("{y:04}-{m:02}-{d:02}");
        if parse_date(&out).is_none() {
            return Err("unknown");
        }
        if let Some(clock) = words.iter().find(|w| w.contains(':')) {
            let c: Vec<&str> = clock.split(':').collect();
            if c.len() >= 2 && c.iter().all(|p| p.len() == 2 && p.bytes().all(|b| b.is_ascii_digit())) {
                out += &format!("T{}", c.join(":"));
                if let Some(z) = words.iter().find(|w| (w.starts_with('+') || w.starts_with('-')) && w.len() == 5) {
                    out += &format!("{}:{}", &z[..3], &z[3..]);
                } else if words.iter().any(|w| matches!(*w, "GMT" | "UTC" | "Z")) {
                    out += "Z";
                }
            }
        }
        if parse_date(&out).is_some() {
            return Ok(out);
        }
    }
    Err("unknown")
}

fn check_date(cx: &Ctx, key: &str, s: &mut String, path: &str, out: &mut Out) {
    let t = s.trim().to_string();
    let parsed = parse_date(&t);
    let Some(dt) = parsed else {
        match fix_date(&t) {
            Ok(fixed) => {
                out.add(Severity::Error, path, tf!("\"{t}\" isn't an ISO 8601 date.", "« {t} » n'est pas une date ISO 8601."), tf!("Write it as \"{fixed}\".", "Écrivez-la \"{fixed}\"."));
                *s = fixed;
                out.changes.push(t!("Rewrote dates in ISO 8601.", "Dates réécrites en ISO 8601.").into());
            }
            Err("ambiguous") => out.add(
                Severity::Error,
                path,
                tf!("\"{t}\" isn't an ISO 8601 date, and day and month can't be told apart.", "« {t} » n'est pas une date ISO 8601, et le jour et le mois ne peuvent pas être distingués."),
                t!("Write it as YYYY-MM-DD, e.g. 2025-03-07.", "Écrivez-la AAAA-MM-JJ, par ex. 2025-03-07."),
            ),
            Err(_) => out.add(
                Severity::Error,
                path,
                tf!("\"{}\" isn't an ISO 8601 date.", "« {} » n'est pas une date ISO 8601.", clip(&t, 40)),
                t!("Use YYYY-MM-DD, or YYYY-MM-DDThh:mm+01:00 with a time.", "Utilisez AAAA-MM-JJ, ou AAAA-MM-JJThh:mm+01:00 avec une heure."),
            ),
        }
        return;
    };
    if dt.time && !dt.zone && ZONED_KEYS.contains(&key) {
        out.add(
            Severity::Warning,
            path,
            tf!("\"{t}\" has a time but no time zone, so it can be read hours off.", "« {t} » a une heure mais pas de fuseau horaire : elle peut être lue avec des heures d'écart."),
            t!("Add the offset: \"…T10:00:00+01:00\" (or Z for UTC).", "Ajoutez le décalage : \"…T10:00:00+01:00\" (ou Z pour UTC)."),
        );
    }
    let day = format!("{:04}-{:02}-{:02}", dt.ymd.0, dt.ymd.1, dt.ymd.2);
    if matches!(key, "datePublished" | "dateCreated" | "uploadDate" | "datePosted") && day > cx.today {
        out.add(Severity::Warning, path, tf!("{key} is in the future ({day}).", "{key} est dans le futur ({day})."), t!("Use the date the content was actually published.", "Utilisez la date de publication réelle."));
    }
}

fn date_day(v: Option<&Value>) -> Option<String> {
    let s = v?.as_str()?;
    let d = parse_date(s.trim())?;
    Some(format!("{:04}-{:02}-{:02}", d.ymd.0, d.ymd.1, d.ymd.2))
}

/// Days since 1970-01-01 → (y, m, d). Howard Hinnant's algorithm.
fn civil(z: i64) -> (i64, u32, u32) {
    let z = z + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (yoe + era * 400 + i64::from(m <= 2), m, d)
}

fn today() -> String {
    let secs = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0);
    let (y, m, d) = civil(secs.div_euclid(86400));
    format!("{y:04}-{m:02}-{d:02}")
}

// ---- durations ------------------------------------------------------------------------

fn duration_ok(s: &str) -> bool {
    let Some(rest) = s.strip_prefix('P') else { return false };
    if rest.is_empty() {
        return false;
    }
    let mut in_time = false;
    let mut num = String::new();
    let mut any = false;
    let mut order = 0;
    for c in rest.chars() {
        if c == 'T' {
            if in_time || !num.is_empty() {
                return false;
            }
            in_time = true;
            order = 0;
            continue;
        }
        if c.is_ascii_digit() || (c == '.' && !num.is_empty()) {
            num.push(c);
            continue;
        }
        let rank = match (in_time, c) {
            (false, 'Y') => 1,
            (false, 'M') => 2,
            (false, 'W') => 3,
            (false, 'D') => 4,
            (true, 'H') => 1,
            (true, 'M') => 2,
            (true, 'S') => 3,
            _ => return false,
        };
        if num.is_empty() || rank <= order || (num.contains('.') && c != 'S') {
            return false;
        }
        order = rank;
        num.clear();
        any = true;
    }
    num.is_empty() && any && !(in_time && order == 0)
}

fn fix_duration(s: &str) -> Option<String> {
    let t = s.trim();
    if duration_ok(&t.to_uppercase()) {
        return Some(t.to_uppercase());
    }
    let l = t.to_lowercase();
    let build = |d: u64, h: u64, m: u64, sec: u64| {
        let (h, m) = (h + m / 60, m % 60);
        let mut o = String::from("P");
        if d > 0 {
            o += &format!("{d}D");
        }
        if h + m + sec > 0 {
            o.push('T');
            if h > 0 {
                o += &format!("{h}H");
            }
            if m > 0 {
                o += &format!("{m}M");
            }
            if sec > 0 {
                o += &format!("{sec}S");
            }
        }
        (o.len() > 1).then_some(o)
    };
    // h:mm or h:mm:ss
    let c: Vec<&str> = l.split(':').collect();
    if (2..=3).contains(&c.len()) && c.iter().all(|p| !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit())) {
        let n: Vec<u64> = c.iter().map(|p| p.parse().unwrap_or(0)).collect();
        return build(0, n[0], n[1], n.get(2).copied().unwrap_or(0));
    }
    // "1 hour 30 minutes", "1h30", "45 min", "2 jours"
    let (mut d, mut h, mut m, mut sec) = (0, 0, 0, 0);
    let mut num = String::new();
    let mut word = String::new();
    let mut last_unit = ' ';
    let mut any = false;
    let flush = |num: &mut String, word: &mut String, last: &mut char, d: &mut u64, h: &mut u64, m: &mut u64, sec: &mut u64, any: &mut bool| -> bool {
        if num.is_empty() {
            word.clear();
            return true;
        }
        let n: u64 = num.parse().unwrap_or(0);
        let w = word.trim();
        let unit = if w.is_empty() {
            if *last == 'h' { 'm' } else { return false }
        } else if ["h", "hr", "hrs", "hour", "hours", "heure", "heures"].contains(&w) {
            'h'
        } else if ["m", "mn", "min", "mins", "minute", "minutes"].contains(&w) {
            'm'
        } else if ["s", "sec", "secs", "second", "seconds", "seconde", "secondes"].contains(&w) {
            's'
        } else if ["d", "day", "days", "j", "jour", "jours"].contains(&w) {
            'd'
        } else {
            return false;
        };
        match unit {
            'h' => *h += n,
            'm' => *m += n,
            's' => *sec += n,
            _ => *d += n,
        }
        *last = unit;
        *any = true;
        num.clear();
        word.clear();
        true
    };
    for ch in l.chars().chain([' ']) {
        if ch.is_ascii_digit() {
            if !word.trim().is_empty() && !flush(&mut num, &mut word, &mut last_unit, &mut d, &mut h, &mut m, &mut sec, &mut any) {
                return None;
            }
            word.clear();
            num.push(ch);
        } else if ch.is_alphabetic() {
            word.push(ch);
        } else if ch.is_whitespace() || ch == ',' {
            if !word.is_empty() || (ch != ' ' && !num.is_empty()) {
                if !flush(&mut num, &mut word, &mut last_unit, &mut d, &mut h, &mut m, &mut sec, &mut any) {
                    return None;
                }
            }
        } else {
            return None;
        }
    }
    if !num.is_empty() && !flush(&mut num, &mut word, &mut last_unit, &mut d, &mut h, &mut m, &mut sec, &mut any) {
        return None;
    }
    if any { build(d, h, m, sec) } else { None }
}

fn check_duration(s: &mut String, path: &str, out: &mut Out) {
    let t = s.trim().to_string();
    if duration_ok(&t) {
        return;
    }
    match fix_duration(&t) {
        Some(f) => {
            out.add(Severity::Error, path, tf!("\"{t}\" isn't an ISO 8601 duration.", "« {t} » n'est pas une durée ISO 8601."), tf!("Write it as \"{f}\".", "Écrivez-la \"{f}\"."));
            *s = f;
            out.changes.push(t!("Rewrote durations in ISO 8601.", "Durées réécrites en ISO 8601.").into());
        }
        None if t.bytes().all(|b| b.is_ascii_digit()) && !t.is_empty() => out.add(
            Severity::Error,
            path,
            tf!("\"{t}\" has no unit.", "« {t} » n'a pas d'unité."),
            tf!("Durations are ISO 8601: \"PT{t}M\" for {t} minutes, \"PT{t}H\" for hours.", "Les durées sont en ISO 8601 : \"PT{t}M\" pour {t} minutes, \"PT{t}H\" pour des heures."),
        ),
        None => out.add(
            Severity::Error,
            path,
            tf!("\"{}\" isn't an ISO 8601 duration.", "« {} » n'est pas une durée ISO 8601.", clip(&t, 40)),
            t!("Write durations like \"PT1H30M\" (1 h 30) or \"PT45M\".", "Écrivez les durées comme \"PT1H30M\" (1 h 30) ou \"PT45M\"."),
        ),
    }
}

fn duration_minutes(v: Option<&Value>) -> Option<f64> {
    let s = v?.as_str()?;
    if !duration_ok(s) {
        return None;
    }
    let mut total = 0.0;
    let mut num = String::new();
    let mut in_time = false;
    for c in s[1..].chars() {
        match c {
            'T' => in_time = true,
            '0'..='9' | '.' => num.push(c),
            _ => {
                let n: f64 = num.parse().unwrap_or(0.0);
                num.clear();
                total += n * match (in_time, c) {
                    (false, 'D') => 1440.0,
                    (false, 'W') => 10080.0,
                    (true, 'H') => 60.0,
                    (true, 'M') => 1.0,
                    (true, 'S') => 1.0 / 60.0,
                    _ => 0.0,
                };
            }
        }
    }
    Some(total)
}

// ---- prices and numbers -------------------------------------------------------------------

const SYMBOLS: &[(&str, &str)] = &[("€", "EUR"), ("£", "GBP"), ("¥", "JPY"), ("₹", "INR"), ("₩", "KRW"), ("₽", "RUB"), ("₺", "TRY"), ("₪", "ILS"), ("₫", "VND"), ("฿", "THB"), ("zł", "PLN"), ("kr", ""), ("R$", "BRL"), ("C$", "CAD"), ("A$", "AUD"), ("US$", "USD"), ("$", "")];

/// "€1.299,00" → ("1299.00", Some("EUR")).
fn parse_price(s: &str) -> Option<(String, Option<String>)> {
    let mut t = s.trim().replace(['\u{a0}', '\u{202f}', ' '], "");
    let lower = t.to_lowercase();
    if ["free", "gratuit", "gratis", "kostenlos"].contains(&lower.as_str()) {
        return Some(("0".into(), None));
    }
    let mut currency = None;
    for (sym, code) in SYMBOLS {
        if t.contains(sym) {
            t = t.replace(sym, "");
            if !code.is_empty() {
                currency = Some(code.to_string());
            }
            break;
        }
    }
    let letters: String = t.chars().filter(|c| c.is_ascii_alphabetic()).collect();
    if letters.len() == 3 {
        currency = Some(letters.to_uppercase());
        t.retain(|c| !c.is_ascii_alphabetic());
    } else if !letters.is_empty() {
        return None;
    }
    if t.is_empty() || !t.chars().all(|c| c.is_ascii_digit() || c == '.' || c == ',') {
        return None;
    }
    let last_dot = t.rfind('.');
    let last_comma = t.rfind(',');
    let number = match (last_dot, last_comma) {
        (Some(d), Some(c)) if d > c => t.replace(',', ""),
        (Some(_), Some(_)) => t.replace('.', "").replace(',', "."),
        (None, Some(c)) => {
            let after = t.len() - c - 1;
            if after == 3 && t.matches(',').count() >= 1 && t.len() > 4 { t.replace(',', "") } else { t.replace(',', ".") }
        }
        (Some(_), None) if t.matches('.').count() > 1 => t.replace('.', ""),
        _ => t,
    };
    number.parse::<f64>().ok().filter(|n| n.is_finite() && *n >= 0.0).map(|_| (number, currency))
}

fn check_price(v: &mut Value, path: &str, out: &mut Out) {
    match v {
        Value::Number(n) => {
            if n.as_f64().is_some_and(|f| f < 0.0) {
                out.add(Severity::Error, path, t!("The price is negative.", "Le prix est négatif."), t!("Use the actual selling price (0 for free).", "Utilisez le prix de vente réel (0 si gratuit)."));
            }
        }
        Value::String(s) => {
            let t = s.trim().to_string();
            if !t.is_empty() && t.parse::<f64>().is_ok_and(|f| f >= 0.0) && !t.contains(',') {
                return;
            }
            match parse_price(&t) {
                Some((number, currency)) => {
                    out.add(
                        Severity::Error,
                        path,
                        tf!("Price \"{t}\" isn't a plain number.", "Le prix « {t} » n'est pas un nombre simple."),
                        match &currency {
                            Some(c) => tf!("Write \"{number}\" here and put \"{c}\" in priceCurrency.", "Écrivez \"{number}\" ici et mettez \"{c}\" dans priceCurrency."),
                            None => tf!("Write \"{number}\": digits with a dot for decimals, no symbols or thousands separators.", "Écrivez \"{number}\" : des chiffres avec un point pour les décimales, sans symbole ni séparateur de milliers."),
                        },
                    );
                    out.currency_hint = currency;
                    *s = number;
                    out.changes.push(t!("Rewrote prices as plain numbers.", "Prix réécrits en nombres simples.").into());
                }
                None => out.add(
                    Severity::Error,
                    path,
                    tf!("Price \"{}\" isn't a number.", "Le prix « {} » n'est pas un nombre.", clip(&t, 40)),
                    t!("Give one number, such as \"19.99\" (use lowPrice/highPrice in an AggregateOffer for ranges).", "Indiquez un seul nombre, comme \"19.99\" (pour une fourchette, lowPrice/highPrice dans un AggregateOffer)."),
                ),
            }
        }
        _ => out.add(Severity::Error, path, t!("The price must be a number.", "Le prix doit être un nombre."), t!("Write it like \"19.99\".", "Écrivez-le comme \"19.99\".")),
    }
}

const CURRENCIES: &[&str] = &[
    "EUR", "USD", "GBP", "JPY", "CHF", "CAD", "AUD", "NZD", "CNY", "HKD", "SGD", "SEK", "NOK", "DKK", "PLN", "CZK", "HUF", "RON", "BGN", "TRY", "RUB", "UAH", "INR", "IDR", "MYR",
    "THB", "PHP", "VND", "KRW", "TWD", "ILS", "AED", "SAR", "QAR", "KWD", "BHD", "OMR", "EGP", "MAD", "TND", "DZD", "ZAR", "NGN", "KES", "GHS", "XOF", "XAF", "BRL", "MXN",
    "ARS", "CLP", "COP", "PEN", "UYU", "ISK", "RSD", "BAM", "MKD", "ALL", "GEL", "AMD", "AZN", "KZT", "PKR", "BDT", "LKR", "NPR", "MUR", "XPF", "BTC",
];

fn check_currency(s: &mut String, path: &str, out: &mut Out) {
    let t = s.trim().to_string();
    if CURRENCIES.contains(&t.as_str()) {
        return;
    }
    let up = t.to_uppercase();
    let named = match up.as_str() {
        "€" | "EURO" | "EUROS" => Some("EUR"),
        "£" | "POUND" | "POUNDS" | "GBP£" => Some("GBP"),
        "US$" | "USD$" | "DOLLAR" | "DOLLARS" | "US DOLLAR" => Some("USD"),
        "¥" | "YEN" => Some("JPY"),
        "₹" | "RUPEE" | "RUPEES" => Some("INR"),
        "CA$" | "C$" => Some("CAD"),
        "A$" | "AU$" => Some("AUD"),
        "R$" => Some("BRL"),
        "FR" | "CHF." => Some("CHF"),
        _ if up.len() == 3 && up.chars().all(|c| c.is_ascii_uppercase()) => CURRENCIES.iter().copied().find(|c| *c == up),
        _ => None,
    };
    match named {
        Some(code) => {
            out.add(Severity::Error, path, tf!("\"{t}\" isn't an ISO 4217 currency code.", "« {t} » n'est pas un code de devise ISO 4217."), tf!("Write \"{code}\".", "Écrivez \"{code}\"."));
            *s = code.to_string();
            out.changes.push(t!("Rewrote currencies as ISO 4217 codes.", "Devises réécrites en codes ISO 4217.").into());
        }
        None if t == "$" => out.add(
            Severity::Error,
            path,
            t!("\"$\" is a symbol, and several currencies use it.", "« $ » est un symbole, utilisé par plusieurs devises."),
            t!("Write the three-letter code: \"USD\", \"CAD\", \"AUD\"…", "Écrivez le code à trois lettres : \"USD\", \"CAD\", \"AUD\"…"),
        ),
        None if up.len() == 3 && up.chars().all(|c| c.is_ascii_alphabetic()) => {
            if t != up {
                out.add(Severity::Error, path, tf!("\"{t}\" should be uppercase.", "« {t} » doit être en majuscules."), tf!("Write \"{up}\".", "Écrivez \"{up}\"."));
                *s = up;
                out.changes.push(t!("Rewrote currencies as ISO 4217 codes.", "Devises réécrites en codes ISO 4217.").into());
            }
        }
        None => out.add(
            Severity::Error,
            path,
            tf!("\"{}\" isn't an ISO 4217 currency code.", "« {} » n'est pas un code de devise ISO 4217.", clip(&t, 30)),
            t!("Use the three-letter code, such as \"EUR\" or \"USD\".", "Utilisez le code à trois lettres, comme \"EUR\" ou \"USD\"."),
        ),
    }
}

fn as_number(v: &Value) -> Option<f64> {
    match v {
        Value::Number(n) => n.as_f64(),
        Value::String(s) => s.trim().parse().ok(),
        _ => None,
    }
}

fn number_check(v: &mut Value, path: &str, whole: bool, out: &mut Out) {
    let Value::String(s) = v else {
        if whole && v.as_f64().is_some_and(|f| f < 0.0) {
            out.add(Severity::Error, path, t!("The count is negative.", "Le nombre est négatif."), t!("Use a positive whole number.", "Utilisez un nombre entier positif."));
        }
        return;
    };
    let t = s.trim().to_string();
    if t.parse::<f64>().is_ok() && !(whole && t.contains('.')) {
        return;
    }
    let cleaned: String = if whole {
        t.chars().filter(char::is_ascii_digit).collect()
    } else {
        let first = t.split(['/', ' ']).next().unwrap_or("").replace(',', ".");
        first.chars().filter(|c| c.is_ascii_digit() || *c == '.').collect()
    };
    if cleaned.parse::<f64>().is_ok() && !cleaned.is_empty() {
        out.add(Severity::Error, path, tf!("\"{t}\" isn't a plain number.", "« {t} » n'est pas un nombre simple."), tf!("Write {cleaned}.", "Écrivez {cleaned}."));
        *v = if whole { json!(cleaned.parse::<u64>().unwrap_or(0)) } else { json!(cleaned.parse::<f64>().unwrap_or(0.0)) };
        out.changes.push(t!("Rewrote ratings and counts as numbers.", "Notes et nombres réécrits en nombres.").into());
    } else {
        out.add(Severity::Error, path, tf!("\"{}\" isn't a number.", "« {} » n'est pas un nombre.", clip(&t, 30)), t!("Write a number, such as 4.5 or 120.", "Écrivez un nombre, comme 4.5 ou 120."));
    }
}

fn check_coordinate(key: &str, v: &mut Value, path: &str, out: &mut Out) {
    let Some(n) = as_number(v).or_else(|| v.as_str().and_then(|s| s.trim().replace(',', ".").parse().ok())) else {
        out.add(Severity::Error, path, tf!("{key} isn't a number.", "{key} n'est pas un nombre."), t!("Write decimal degrees, such as 48.85837.", "Écrivez des degrés décimaux, comme 48.85837."));
        return;
    };
    let limit = if key == "latitude" { 90.0 } else { 180.0 };
    if n.abs() > limit {
        out.add(Severity::Error, path, tf!("{key} {n} is out of range.", "{key} {n} est hors limites."), tf!("{key} is between -{limit} and {limit}; check latitude and longitude aren't swapped.", "{key} est entre -{limit} et {limit} ; vérifiez que latitude et longitude ne sont pas inversées."));
        return;
    }
    let text = match v {
        Value::String(s) => s.trim().replace(',', "."),
        other => other.to_string(),
    };
    let decimals = text.split('.').nth(1).map_or(0, str::len);
    if decimals < 5 {
        out.add(Severity::Info, path, tf!("{key} has {decimals} decimal places.", "{key} a {decimals} décimales."), t!("Google recommends at least 5 decimal places for an exact position.", "Google recommande au moins 5 décimales pour une position précise."));
    }
}

fn check_gtin(s: &str, path: &str, out: &mut Out) {
    let d: String = s.chars().filter(|c| !c.is_whitespace() && *c != '-').collect();
    if !d.bytes().all(|b| b.is_ascii_digit()) || ![8, 12, 13, 14].contains(&d.len()) {
        out.add(Severity::Error, path, tf!("\"{s}\" isn't a GTIN (8, 12, 13 or 14 digits).", "« {s} » n'est pas un GTIN (8, 12, 13 ou 14 chiffres)."), t!("Use the barcode number exactly, digits only.", "Utilisez le numéro du code-barres tel quel, chiffres uniquement."));
        return;
    }
    let padded = format!("{d:0>14}");
    let nums: Vec<u32> = padded.bytes().map(|b| u32::from(b - b'0')).collect();
    let sum: u32 = nums[..13].iter().enumerate().map(|(i, n)| if i % 2 == 0 { n * 3 } else { *n }).sum();
    if (10 - sum % 10) % 10 != nums[13] {
        out.add(Severity::Error, path, tf!("GTIN {d} has a wrong check digit, so it isn't a real barcode.", "Le GTIN {d} a une mauvaise clé de contrôle : ce n'est pas un vrai code-barres."), t!("Copy the number from the product's barcode again.", "Recopiez le numéro depuis le code-barres du produit."));
    }
}

// ---- enumerations -----------------------------------------------------------------------

const AVAILABILITY: &[&str] = &["InStock", "OutOfStock", "PreOrder", "BackOrder", "Discontinued", "InStoreOnly", "LimitedAvailability", "OnlineOnly", "PreSale", "SoldOut", "MadeToOrder", "Reserved"];
const CONDITION: &[&str] = &["NewCondition", "UsedCondition", "RefurbishedCondition", "DamagedCondition"];
const EVENT_STATUS: &[&str] = &["EventScheduled", "EventCancelled", "EventMovedOnline", "EventPostponed", "EventRescheduled"];
const ATTENDANCE: &[&str] = &["OfflineEventAttendanceMode", "OnlineEventAttendanceMode", "MixedEventAttendanceMode"];
const DAYS: &[&str] = &["Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday", "Sunday", "PublicHolidays"];
const RETURN_POLICY: &[&str] = &["MerchantReturnFiniteReturnWindow", "MerchantReturnNotPermitted", "MerchantReturnUnlimitedWindow", "MerchantReturnUnspecified"];
const EMPLOYMENT: &[&str] = &["FULL_TIME", "PART_TIME", "CONTRACTOR", "TEMPORARY", "INTERN", "VOLUNTEER", "PER_DIEM", "OTHER"];

fn synonym(v: &str) -> Option<&'static str> {
    Some(match v {
        "available" | "instock" | "enstock" | "disponible" | "yes" | "true" | "1" => "InStock",
        "outofstock" | "unavailable" | "rupture" | "rupturedestock" | "indisponible" | "epuise" | "épuisé" | "no" | "false" | "0" => "OutOfStock",
        "preorder" | "precommande" | "précommande" => "PreOrder",
        "backorder" => "BackOrder",
        "new" | "neuf" | "nouveau" => "NewCondition",
        "used" | "occasion" | "secondhand" => "UsedCondition",
        "refurbished" | "reconditionne" | "reconditionné" => "RefurbishedCondition",
        "damaged" => "DamagedCondition",
        "scheduled" => "EventScheduled",
        "cancelled" | "canceled" | "eventcanceled" | "annule" | "annulé" => "EventCancelled",
        "postponed" | "reporte" | "reporté" => "EventPostponed",
        "rescheduled" => "EventRescheduled",
        "movedonline" => "EventMovedOnline",
        "online" | "virtual" | "enligne" => "OnlineEventAttendanceMode",
        "offline" | "inperson" | "presentiel" | "présentiel" => "OfflineEventAttendanceMode",
        "mixed" | "hybrid" | "hybride" => "MixedEventAttendanceMode",
        "fulltime" | "cdi" | "tempsplein" => "FULL_TIME",
        "parttime" | "tempspartiel" => "PART_TIME",
        "contract" | "contractor" | "freelance" => "CONTRACTOR",
        "temporary" | "cdd" | "interim" => "TEMPORARY",
        "intern" | "internship" | "stage" | "stagiaire" => "INTERN",
        "mon" | "mo" | "lundi" => "Monday",
        "tue" | "tu" | "mardi" => "Tuesday",
        "wed" | "we" | "mercredi" => "Wednesday",
        "thu" | "th" | "jeudi" => "Thursday",
        "fri" | "fr" | "vendredi" => "Friday",
        "sat" | "sa" | "samedi" => "Saturday",
        "sun" | "su" | "dimanche" => "Sunday",
        _ => return None,
    })
}

/// `full_url`: schema.org enumerations, written as https://schema.org/Name.
fn enum_check(v: &mut Value, path: &str, allowed: &[&str], full_url: bool, out: &mut Out) {
    for s in strings_mut(v) {
        let t = s.trim().to_string();
        let bare = t
            .trim_start_matches("https://schema.org/")
            .trim_start_matches("http://schema.org/")
            .trim_start_matches("https://www.schema.org/")
            .trim_start_matches("http://www.schema.org/")
            .trim_start_matches("schema:")
            .to_string();
        let full = |name: &str| if full_url { format!("https://schema.org/{name}") } else { name.to_string() };
        if allowed.contains(&bare.as_str()) {
            if full_url && !t.contains("schema.org/") {
                out.add(Severity::Info, path, tf!("\"{t}\" works, but the full schema.org URL is the documented form.", "« {t} » fonctionne, mais la forme documentée est l'URL schema.org complète."), tf!("Write \"{}\".", "Écrivez \"{}\".", full(&bare)));
                *s = full(&bare);
                out.changes.push(t!("Wrote enumeration values as full schema.org URLs.", "Valeurs d'énumération écrites en URL schema.org complètes.").into());
            }
            continue;
        }
        let squashed: String = bare.to_lowercase().chars().filter(|c| c.is_alphanumeric()).collect();
        let hit = allowed.iter().copied().find(|a| a.to_lowercase().replace('_', "") == squashed).or_else(|| synonym(&squashed).filter(|s| allowed.contains(s)));
        match hit {
            Some(name) => {
                out.add(Severity::Error, path, tf!("\"{t}\" isn't one of the allowed values.", "« {t} » ne fait pas partie des valeurs autorisées."), tf!("Write \"{}\".", "Écrivez \"{}\".", full(name)));
                *s = full(name);
                out.changes.push(t!("Corrected enumeration values.", "Valeurs d'énumération corrigées.").into());
            }
            None => out.add(
                Severity::Error,
                path,
                tf!("\"{}\" isn't one of the allowed values.", "« {} » ne fait pas partie des valeurs autorisées.", clip(&t, 40)),
                tf!("Use one of: {}.", "Utilisez l'une de ces valeurs : {}.", allowed.iter().map(|a| full(a)).collect::<Vec<_>>().join(", ")),
            ),
        }
    }
}

// ---- text, places, languages -------------------------------------------------------------

fn check_text(types: &[String], key: &str, v: &mut Value, path: &str, out: &mut Out) {
    match v {
        Value::Object(_) if matches!(key, "name" | "headline" | "title") => {
            out.add(Severity::Warning, path, tf!("{key} is an object.", "{key} est un objet."), t!("Write it as plain text.", "Écrivez-le en texte simple."));
        }
        Value::Array(a) if matches!(key, "headline" | "title") && a.len() > 1 => {
            out.add(Severity::Warning, path, tf!("{key} has several values.", "{key} a plusieurs valeurs."), t!("Give one; search engines pick one at random otherwise.", "N'en donnez qu'une ; sinon les moteurs en choisissent une au hasard."));
        }
        _ => {}
    }
    let html_ok = key == "description" && types.iter().any(|t| t == "JobPosting") || key == "text" && types.iter().any(|t| matches!(t.as_str(), "Answer" | "Question" | "Comment"));
    for s in strings_mut(v) {
        let t = s.trim().to_string();
        let t = t.as_str();
        if t.is_empty() {
            out.add(Severity::Warning, path, tf!("{key} is empty.", "{key} est vide."), t!("Fill it in, or remove the property.", "Remplissez-le, ou retirez la propriété."));
            continue;
        }
        if !html_ok && has_tags(t) {
            out.add(Severity::Warning, path, tf!("{key} contains HTML tags.", "{key} contient des balises HTML."), t!("Use plain text: tags show up literally in search results.", "Utilisez du texte simple : les balises apparaissent telles quelles dans les résultats."));
            let plain = strip_tags(t);
            *s = plain;
            out.changes.push(t!("Removed HTML tags from text.", "Balises HTML retirées du texte.").into());
            continue;
        }
        if t.contains('&') && crate::fetch::html::decode(t) != t {
            out.add(Severity::Info, path, tf!("{key} contains HTML entities such as &amp;.", "{key} contient des entités HTML comme &amp;."), t!("JSON is plain text: write the characters themselves (&, ', é).", "Le JSON est du texte brut : écrivez les caractères eux-mêmes (&, ', é)."));
            *s = crate::fetch::html::decode(t);
            out.changes.push(t!("Decoded HTML entities in text.", "Entités HTML décodées dans le texte.").into());
        }
    }
}

fn has_tags(s: &str) -> bool {
    let l = s.to_lowercase();
    ["<p>", "<p ", "<br", "<div", "<span", "<a ", "<strong", "<b>", "<em>", "<i>", "<ul", "<li", "<h1", "<h2", "<h3", "<img", "</"].iter().any(|t| l.contains(t))
}

fn strip_tags(s: &str) -> String {
    let mut out = String::new();
    let mut in_tag = false;
    for c in s.chars() {
        match c {
            '<' => {
                in_tag = true;
                out.push(' ');
            }
            '>' if in_tag => in_tag = false,
            _ if !in_tag => out.push(c),
            _ => {}
        }
    }
    crate::fetch::html::decode(&out.split_whitespace().collect::<Vec<_>>().join(" "))
}

fn check_country(s: &mut String, path: &str, out: &mut Out) {
    let t = s.trim().to_string();
    if t.len() == 2 && t.chars().all(|c| c.is_ascii_uppercase()) && t != "UK" {
        return;
    }
    let code = match t.to_lowercase().as_str() {
        "uk" | "united kingdom" | "great britain" | "royaume-uni" | "england" => Some("GB"),
        "france" => Some("FR"),
        "usa" | "us" | "united states" | "united states of america" | "états-unis" | "etats-unis" => Some("US"),
        "germany" | "allemagne" | "deutschland" => Some("DE"),
        "spain" | "espagne" | "españa" => Some("ES"),
        "italy" | "italie" | "italia" => Some("IT"),
        "belgium" | "belgique" | "belgië" => Some("BE"),
        "switzerland" | "suisse" | "schweiz" => Some("CH"),
        "canada" => Some("CA"),
        "luxembourg" => Some("LU"),
        "netherlands" | "pays-bas" | "nederland" => Some("NL"),
        "portugal" => Some("PT"),
        "ireland" | "irlande" => Some("IE"),
        "australia" | "australie" => Some("AU"),
        "morocco" | "maroc" => Some("MA"),
        "japan" | "japon" => Some("JP"),
        "china" | "chine" => Some("CN"),
        "india" | "inde" => Some("IN"),
        "brazil" | "brésil" | "brasil" => Some("BR"),
        "mexico" | "mexique" => Some("MX"),
        "sweden" | "suède" => Some("SE"),
        "norway" | "norvège" => Some("NO"),
        "denmark" | "danemark" => Some("DK"),
        "poland" | "pologne" => Some("PL"),
        "austria" | "autriche" => Some("AT"),
        _ => None,
    };
    match code {
        Some(c) => {
            out.add(Severity::Warning, path, tf!("\"{t}\" isn't a two-letter country code.", "« {t} » n'est pas un code pays à deux lettres."), tf!("Write \"{c}\" (ISO 3166-1 alpha-2).", "Écrivez \"{c}\" (ISO 3166-1 alpha-2)."));
            *s = c.into();
            out.changes.push(t!("Wrote countries as ISO 3166 codes.", "Pays écrits en codes ISO 3166.").into());
        }
        None if t.len() == 2 => {
            let up = t.to_uppercase();
            out.add(Severity::Info, path, tf!("\"{t}\" should be uppercase.", "« {t} » doit être en majuscules."), tf!("Write \"{up}\".", "Écrivez \"{up}\"."));
            *s = up;
            out.changes.push(t!("Wrote countries as ISO 3166 codes.", "Pays écrits en codes ISO 3166.").into());
        }
        None => out.add(Severity::Info, path, tf!("\"{}\" isn't a two-letter country code.", "« {} » n'est pas un code pays à deux lettres.", clip(&t, 30)), t!("Use the ISO 3166-1 alpha-2 code, such as \"FR\" or \"US\".", "Utilisez le code ISO 3166-1 alpha-2, comme \"FR\" ou \"US\".")),
    }
}

fn check_language(s: &mut String, path: &str, out: &mut Out) {
    let t = s.trim().to_string();
    let ok = {
        let parts: Vec<&str> = t.split('-').collect();
        parts[0].len() >= 2 && parts[0].len() <= 3 && parts[0].chars().all(|c| c.is_ascii_alphabetic()) && parts[1..].iter().all(|p| (2..=8).contains(&p.len()) && p.chars().all(|c| c.is_ascii_alphanumeric()))
    };
    if ok {
        return;
    }
    let fixed = if t.contains('_') {
        Some(t.replace('_', "-"))
    } else {
        match t.to_lowercase().as_str() {
            "english" | "anglais" => Some("en".into()),
            "french" | "français" | "francais" => Some("fr".into()),
            "german" | "allemand" | "deutsch" => Some("de".into()),
            "spanish" | "espagnol" | "español" => Some("es".into()),
            "italian" | "italien" | "italiano" => Some("it".into()),
            "portuguese" | "portugais" => Some("pt".into()),
            "dutch" | "néerlandais" => Some("nl".into()),
            _ => None,
        }
    };
    match fixed {
        Some(f) => {
            out.add(Severity::Warning, path, tf!("\"{t}\" isn't a language code.", "« {t} » n'est pas un code de langue."), tf!("Write \"{f}\" (BCP 47).", "Écrivez \"{f}\" (BCP 47)."));
            *s = f;
            out.changes.push(t!("Wrote languages as BCP 47 codes.", "Langues écrites en codes BCP 47.").into());
        }
        None => out.add(Severity::Warning, path, tf!("\"{}\" isn't a language code.", "« {} » n'est pas un code de langue.", clip(&t, 30)), t!("Use a BCP 47 code such as \"en\", \"fr\" or \"fr-CA\".", "Utilisez un code BCP 47 comme \"en\", \"fr\" ou \"fr-CA\".")),
    }
}

fn time_ok(s: &str) -> bool {
    let c: Vec<&str> = s.trim().split(':').collect();
    (2..=3).contains(&c.len()) && digits(c[0], 2).is_some_and(|h| h <= 24) && digits(c[1], 2).is_some_and(|m| m < 60) && c.get(2).is_none_or(|sec| digits(&sec[..sec.len().min(2)], 2).is_some())
}

fn opening_hours_ok(s: &str) -> bool {
    let days = ["Mo", "Tu", "We", "Th", "Fr", "Sa", "Su"];
    let t = s.trim();
    let (d, hours) = match t.split_once(' ') {
        Some(x) => x,
        None => return days.iter().any(|x| t.starts_with(x)),
    };
    let days_ok = d.split(',').all(|part| part.split('-').all(|x| days.contains(&x)));
    let hours_ok = hours.split(',').all(|range| range.trim().split('-').count() == 2 && range.trim().split('-').all(time_ok));
    days_ok && hours_ok
}

// ---- type rules -----------------------------------------------------------------------------

fn present(node: &Map<String, Value>, key: &str) -> bool {
    match node.get(key) {
        None | Some(Value::Null) => false,
        Some(Value::String(s)) => !s.trim().is_empty(),
        Some(Value::Array(a)) => !a.is_empty(),
        Some(Value::Object(o)) => !o.is_empty(),
        _ => true,
    }
}

fn objects<'a>(node: &'a Map<String, Value>, key: &str) -> Vec<&'a Map<String, Value>> {
    match node.get(key) {
        Some(Value::Object(o)) => vec![o],
        Some(Value::Array(a)) => a.iter().filter_map(Value::as_object).collect(),
        _ => vec![],
    }
}

fn is_a(types: &[String], family: &[&str]) -> bool {
    types.iter().any(|t| family.contains(&t.as_str()))
}

/// What a missing property is, for the fix text.
fn about(key: &str) -> &'static str {
    match key {
        "name" => t!("the item's name", "le nom de l'élément"),
        "headline" => t!("the article title", "le titre de l'article"),
        "image" => t!("one or more full image URLs (Google prefers 16:9, 4:3 and 1:1 versions, at least 1200 px wide)", "une ou plusieurs URL d'image complètes (Google préfère des versions 16:9, 4:3 et 1:1, d'au moins 1200 px de large)"),
        "datePublished" => t!("the first publication date, ISO 8601", "la date de première publication, en ISO 8601"),
        "dateModified" => t!("the date of the last meaningful change, ISO 8601", "la date de la dernière modification importante, en ISO 8601"),
        "author" => t!("a Person or Organization with its name and url", "une Person ou Organization avec son nom et son url"),
        "offers" => t!("an Offer with price, priceCurrency and availability", "une Offer avec price, priceCurrency et availability"),
        "price" => t!("the price as a number, such as \"19.99\"", "le prix sous forme de nombre, comme \"19.99\""),
        "priceCurrency" => t!("the ISO 4217 currency code, such as \"EUR\"", "le code de devise ISO 4217, comme \"EUR\""),
        "availability" => t!("https://schema.org/InStock, OutOfStock, PreOrder…", "https://schema.org/InStock, OutOfStock, PreOrder…"),
        "ratingValue" => t!("the average rating, a number", "la note moyenne, un nombre"),
        "ratingCount" => t!("how many ratings the average is based on", "le nombre de notes sur lequel la moyenne repose"),
        "reviewRating" => t!("a Rating with ratingValue", "une Rating avec ratingValue"),
        "itemReviewed" => t!("the thing being reviewed (a Product, LocalBusiness…)", "l'objet évalué (Product, LocalBusiness…)"),
        "address" => t!("a PostalAddress with streetAddress, addressLocality, postalCode and addressCountry", "une PostalAddress avec streetAddress, addressLocality, postalCode et addressCountry"),
        "telephone" => t!("the phone number with country code", "le numéro de téléphone avec indicatif"),
        "url" => t!("the item's full URL", "l'URL complète de l'élément"),
        "logo" => t!("the full URL of a logo image, at least 112×112 px", "l'URL complète d'un logo, d'au moins 112×112 px"),
        "startDate" => t!("the start date and time with time zone, ISO 8601", "la date et l'heure de début avec fuseau, en ISO 8601"),
        "location" => t!("a Place with an address, or a VirtualLocation with a url", "un Place avec une adresse, ou une VirtualLocation avec une url"),
        "description" => t!("a short plain-text description", "une courte description en texte simple"),
        "thumbnailUrl" => t!("the full URL of a thumbnail image", "l'URL complète d'une vignette"),
        "uploadDate" => t!("the upload date with time zone, ISO 8601", "la date de mise en ligne avec fuseau, en ISO 8601"),
        "itemListElement" => t!("the list of ListItem entries", "la liste des entrées ListItem"),
        "mainEntity" => t!("the main item of the page", "l'élément principal de la page"),
        "acceptedAnswer" => t!("an Answer with the answer text", "une Answer avec le texte de la réponse"),
        "recipeIngredient" => t!("the list of ingredients, one string each", "la liste des ingrédients, une chaîne par ingrédient"),
        "recipeInstructions" => t!("the steps, as HowToStep items", "les étapes, sous forme de HowToStep"),
        "hiringOrganization" => t!("the employer, an Organization with name", "l'employeur, une Organization avec name"),
        "jobLocation" => t!("a Place with the job's address", "un Place avec l'adresse du poste"),
        "datePosted" => t!("the posting date, ISO 8601", "la date de publication de l'offre, en ISO 8601"),
        "contentUrl" => t!("the full URL of the image or media file", "l'URL complète du fichier image ou média"),
        "itemCondition" => t!("https://schema.org/NewCondition, UsedCondition or RefurbishedCondition", "https://schema.org/NewCondition, UsedCondition ou RefurbishedCondition"),
        "shippingDetails" => t!("an OfferShippingDetails with shippingRate and shippingDestination", "un OfferShippingDetails avec shippingRate et shippingDestination"),
        "hasMerchantReturnPolicy" => t!("a MerchantReturnPolicy with applicableCountry, returnPolicyCategory and merchantReturnDays", "une MerchantReturnPolicy avec applicableCountry, returnPolicyCategory et merchantReturnDays"),
        "priceValidUntil" => t!("the date the price ends, YYYY-MM-DD", "la date de fin du prix, AAAA-MM-JJ"),
        "brand" => t!("a Brand with its name", "une Brand avec son nom"),
        "gtin" => t!("the barcode number (GTIN), or the manufacturer part number (mpn)", "le numéro du code-barres (GTIN), ou la référence fabricant (mpn)"),
        "sameAs" => t!("the URLs of official profiles (LinkedIn, Instagram, Wikipedia…)", "les URL des profils officiels (LinkedIn, Instagram, Wikipédia…)"),
        "contactPoint" => t!("a ContactPoint with telephone or email and contactType", "un ContactPoint avec telephone ou email et contactType"),
        "geo" => t!("GeoCoordinates with latitude and longitude (5 decimals)", "des GeoCoordinates avec latitude et longitude (5 décimales)"),
        "openingHoursSpecification" => t!("OpeningHoursSpecification items with dayOfWeek, opens and closes", "des OpeningHoursSpecification avec dayOfWeek, opens et closes"),
        "priceRange" => t!("a short price indication such as \"€€\"", "une courte indication de prix comme \"€€\""),
        "endDate" => t!("the end date and time with time zone, ISO 8601", "la date et l'heure de fin avec fuseau, en ISO 8601"),
        "eventStatus" => t!("https://schema.org/EventScheduled, EventCancelled, EventPostponed…", "https://schema.org/EventScheduled, EventCancelled, EventPostponed…"),
        "organizer" => t!("the Organization or Person running the event", "l'Organization ou la Person qui organise l'événement"),
        "performer" => t!("who performs (a Person or PerformingGroup)", "qui se produit (une Person ou un PerformingGroup)"),
        "validThrough" => t!("the date the posting expires, ISO 8601", "la date d'expiration de l'offre, en ISO 8601"),
        "employmentType" => t!("FULL_TIME, PART_TIME, CONTRACTOR, TEMPORARY, INTERN…", "FULL_TIME, PART_TIME, CONTRACTOR, TEMPORARY, INTERN…"),
        "baseSalary" => t!("a MonetaryAmount with currency and a QuantitativeValue (value or min/max, unitText)", "un MonetaryAmount avec currency et une QuantitativeValue (value ou min/max, unitText)"),
        "duration" => t!("the length in ISO 8601, such as PT2M30S", "la durée en ISO 8601, comme PT2M30S"),
        "embedUrl" => t!("the URL of the video player or file", "l'URL du lecteur ou du fichier vidéo"),
        "applicationCategory" => t!("such as GameApplication or BusinessApplication", "par exemple GameApplication ou BusinessApplication"),
        "operatingSystem" => t!("such as \"iOS, Android\" or \"Windows 11\"", "par exemple \"iOS, Android\" ou \"Windows 11\""),
        "license" => t!("the URL of the licence page", "l'URL de la page de licence"),
        "acquireLicensePage" => t!("the URL where users can get a licence", "l'URL où obtenir une licence"),
        "recipeYield" => t!("how many servings, such as \"4\"", "le nombre de portions, comme \"4\""),
        "nutrition" => t!("a NutritionInformation with calories", "une NutritionInformation avec calories"),
        "provider" => t!("the Organization offering it", "l'Organization qui le propose"),
        "step" => t!("HowToStep items with text", "des HowToStep avec text"),
        "alternateName" => t!("another name the site is known by", "un autre nom sous lequel le site est connu"),
        "totalTime" => t!("the total time in ISO 8601, such as PT45M", "la durée totale en ISO 8601, comme PT45M"),
        "applicantLocationRequirements" => t!("the Country where applicants must live", "le Country où les candidats doivent résider"),
        _ => t!("see its page on schema.org", "voir sa page sur schema.org"),
    }
}

/// A sensible placeholder for a missing property in the corrected block.
fn placeholder(key: &str, currency: Option<&str>) -> Value {
    match key {
        "author" => json!({ "@type": "Person", "name": "TODO", "url": "TODO" }),
        "offers" => json!({ "@type": "Offer", "price": "TODO", "priceCurrency": currency.unwrap_or("TODO"), "availability": "https://schema.org/InStock" }),
        "address" => json!({ "@type": "PostalAddress", "streetAddress": "TODO", "addressLocality": "TODO", "postalCode": "TODO", "addressCountry": "TODO" }),
        "reviewRating" => json!({ "@type": "Rating", "ratingValue": "TODO" }),
        "location" => json!({ "@type": "Place", "name": "TODO", "address": { "@type": "PostalAddress", "streetAddress": "TODO", "addressLocality": "TODO", "postalCode": "TODO", "addressCountry": "TODO" } }),
        "hiringOrganization" => json!({ "@type": "Organization", "name": "TODO", "sameAs": "TODO" }),
        "jobLocation" => json!({ "@type": "Place", "address": { "@type": "PostalAddress", "addressLocality": "TODO", "addressCountry": "TODO" } }),
        "acceptedAnswer" => json!({ "@type": "Answer", "text": "TODO" }),
        "priceCurrency" => json!(currency.unwrap_or("TODO")),
        "availability" => json!("https://schema.org/InStock"),
        "brand" => json!({ "@type": "Brand", "name": "TODO" }),
        "image" | "recipeIngredient" => json!(["TODO"]),
        _ => json!("TODO"),
    }
}

struct Need<'a> {
    cx: &'a mut Out,
    add: &'a mut Vec<(String, Value)>,
    node: &'a Map<String, Value>,
    path: &'a str,
}

impl Need<'_> {
    /// Requires one of `keys` (Error) or recommends it (Warning/Info); placeholders go into
    /// the corrected block for errors and warnings.
    fn one(&mut self, keys: &[&str], severity: Severity, why: &str) {
        if keys.iter().any(|k| present(self.node, k)) {
            return;
        }
        let list = keys.iter().map(|k| format!("`{k}`")).collect::<Vec<_>>().join(t!(" or ", " ou "));
        let message = match severity {
            Severity::Error => tf!("Missing {list}, which {why} requires.", "{list} manquant, obligatoire pour {why}."),
            Severity::Warning => tf!("Missing {list}, recommended for {why}.", "{list} manquant, recommandé pour {why}."),
            Severity::Info => tf!("Could add {list} ({why}).", "Vous pourriez ajouter {list} ({why})."),
        };
        let fix = match (keys[0], &self.cx.currency_hint) {
            ("priceCurrency", Some(c)) => tf!("Add \"priceCurrency\": \"{c}\" (the price was written in {c}).", "Ajoutez \"priceCurrency\": \"{c}\" (le prix était écrit en {c})."),
            (k, _) => tf!("Add `{}`: {}.", "Ajoutez `{}` : {}.", k, about(k)),
        };
        self.cx.add(severity, self.path, message, fix);
        if severity != Severity::Info {
            let currency = self.cx.currency_hint.clone();
            self.add.push((keys[0].to_string(), placeholder(keys[0], currency.as_deref())));
        }
    }
    fn req(&mut self, keys: &[&str], why: &str) {
        self.one(keys, Severity::Error, why);
    }
    fn rec(&mut self, keys: &[&str], why: &str) {
        self.one(keys, Severity::Warning, why);
    }
    fn opt(&mut self, keys: &[&str], why: &str) {
        self.one(keys, Severity::Info, why);
    }
}

const ARTICLES: &[&str] = &[
    "Article", "NewsArticle", "BlogPosting", "Report", "ScholarlyArticle", "TechArticle", "AnalysisNewsArticle", "OpinionNewsArticle", "ReviewNewsArticle", "BackgroundNewsArticle",
    "ReportageNewsArticle", "LiveBlogPosting", "SatiricalArticle", "AdvertiserContentArticle", "AskPublicNewsArticle",
];
const PRODUCTS: &[&str] = &["Product", "IndividualProduct", "ProductModel", "SomeProducts", "ProductGroup", "Car", "Motorcycle", "Vehicle"];
const SOFTWARE: &[&str] = &["SoftwareApplication", "MobileApplication", "WebApplication", "VideoGame"];
const FORUM: &[&str] = &["DiscussionForumPosting", "SocialMediaPosting"];

fn is_local_business(t: &str) -> bool {
    t == "LocalBusiness" || LOCAL_BUSINESS.contains(&t)
}

#[allow(clippy::too_many_arguments)]
fn rules(cx: &Ctx, types: &[String], node: &Map<String, Value>, path: &str, depth: usize, parent: Option<&[String]>, out: &mut Out, add: &mut Vec<(String, Value)>) {
    let top = depth == 0;
    let mut n = Need { cx: out, add, node, path };
    let parent_is = |family: &[&str]| parent.is_some_and(|p| is_a(p, family));

    if is_a(types, ARTICLES) {
        let why = t!("Article rich results", "les résultats enrichis Article");
        n.rec(&["headline"], why);
        n.rec(&["image"], why);
        n.rec(&["datePublished"], why);
        n.rec(&["dateModified"], why);
        n.rec(&["author"], why);
        if let Some(h) = node.get("headline").and_then(Value::as_str)
            && h.chars().count() > 110
        {
            n.cx.add(Severity::Info, &child_path(path, "headline", None), tf!("The headline is {} characters long.", "Le titre fait {} caractères.", h.chars().count()), t!("Long headlines get cut off in results; aim for 110 characters or fewer.", "Les titres longs sont coupés dans les résultats ; visez 110 caractères au plus."));
        }
        if let (Some(p), Some(m)) = (date_day(node.get("datePublished")), date_day(node.get("dateModified")))
            && m < p
        {
            n.cx.add(Severity::Warning, &child_path(path, "dateModified", None), tf!("dateModified ({m}) is before datePublished ({p}).", "dateModified ({m}) est antérieure à datePublished ({p})."), t!("dateModified is the latest change, so it's on or after datePublished.", "dateModified est la dernière modification : elle est égale ou postérieure à datePublished."));
        }
        author_checks(node, path, n.cx);
        if top {
            headline_matches(cx, node, path, n.cx);
        }
    }

    // Items of a list (category pages, carousels) don't get their own rich result: only real
    // errors count there, not recommendations.
    let listed = path.contains("itemListElement");
    if is_a(types, PRODUCTS) && listed {
        n.req(&["name"], t!("products", "les produits"));
    }
    if is_a(types, PRODUCTS) && !listed {
        let why = t!("Product rich results", "les résultats enrichis Produit");
        n.req(&["name"], why);
        if !["offers", "review", "aggregateRating"].iter().any(|k| present(node, k)) {
            n.cx.add(
                Severity::Error,
                path,
                t!("A product needs offers, review or aggregateRating to appear as a rich result.", "Un produit a besoin de offers, review ou aggregateRating pour apparaître en résultat enrichi."),
                t!("Add an Offer (price, priceCurrency, availability); add aggregateRating if the page shows real customer ratings.", "Ajoutez une Offer (price, priceCurrency, availability) ; ajoutez aggregateRating si la page affiche de vraies notes clients."),
            );
            let currency = n.cx.currency_hint.clone();
            n.add.push(("offers".into(), placeholder("offers", currency.as_deref())));
        }
        n.rec(&["image"], why);
        n.rec(&["description"], why);
        n.rec(&["brand"], why);
        n.rec(&["gtin", "gtin13", "gtin12", "gtin8", "gtin14", "mpn", "sku", "isbn"], t!("matching the product across shops (gtin, mpn or sku)", "rapprocher le produit entre boutiques (gtin, mpn ou sku)"));
        if types.iter().any(|t| t == "ProductGroup") {
            n.rec(&["hasVariant"], t!("product variants", "les variantes de produit"));
            n.rec(&["variesBy"], t!("product variants", "les variantes de produit"));
            n.opt(&["productGroupID"], t!("product variants", "les variantes de produit"));
        }
        if top {
            name_matches(cx, node, path, n.cx);
            price_visible(cx, node, path, n.cx);
        }
    }

    let commercial = top || parent_is(PRODUCTS) || parent_is(EVENTS) || parent_is(SOFTWARE) || parent_is(&["Course", "Book", "Movie", "Recipe", "Trip", "TouristTrip"]);
    if types.iter().any(|t| t == "Offer") && !parent_is(&["AggregateOffer"]) {
        let why = t!("offers", "les offres");
        if !present(node, "priceSpecification") {
            if commercial {
                n.req(&["price"], why);
                n.req(&["priceCurrency"], why);
            } else {
                n.opt(&["price"], why);
            }
        }
        if !listed {
            n.rec(&["availability"], why);
        }
        if (parent_is(PRODUCTS) || top) && !listed {
            let missing: Vec<&str> = ["itemCondition", "shippingDetails", "hasMerchantReturnPolicy", "priceValidUntil"].into_iter().filter(|k| !present(node, k)).collect();
            if !missing.is_empty() {
                let list = missing.iter().map(|k| format!("`{k}`")).collect::<Vec<_>>().join(", ");
                n.cx.add(
                    Severity::Info,
                    path,
                    tf!("Google's merchant listings (Shopping) also use {list}.", "Les fiches marchandes de Google (Shopping) utilisent aussi {list}."),
                    t!("Add them if you sell online: condition, shipping costs, return policy and how long the price holds.", "Ajoutez-les si vous vendez en ligne : état, frais de port, politique de retour et durée de validité du prix."),
                );
            }
        }
        if let Some(until) = date_day(node.get("priceValidUntil"))
            && until < cx.today
        {
            n.cx.add(Severity::Warning, &child_path(path, "priceValidUntil", None), tf!("The price expired on {until}.", "Le prix a expiré le {until}."), t!("Update priceValidUntil or remove it; Google may drop expired offers.", "Mettez à jour priceValidUntil ou retirez-le ; Google peut ignorer les offres expirées."));
        }
    }
    if types.iter().any(|t| t == "AggregateOffer") {
        let why = t!("price ranges (AggregateOffer)", "les fourchettes de prix (AggregateOffer)");
        n.req(&["lowPrice"], why);
        n.req(&["priceCurrency"], why);
        n.rec(&["highPrice"], why);
        n.opt(&["offerCount"], why);
    }

    if types.iter().any(|t| matches!(t.as_str(), "AggregateRating" | "EmployerAggregateRating")) {
        let why = t!("review snippets", "les extraits d'avis");
        n.req(&["ratingValue"], why);
        n.req(&["ratingCount", "reviewCount"], why);
        rating_range(node, path, n.cx);
        for k in ["ratingCount", "reviewCount"] {
            if node.get(k).and_then(as_number).is_some_and(|c| c <= 0.0) {
                n.cx.add(Severity::Error, &child_path(path, k, None), tf!("{k} is 0.", "{k} vaut 0."), t!("Only mark up ratings that exist: remove aggregateRating until there's at least one.", "Ne balisez que des notes existantes : retirez aggregateRating tant qu'il n'y en a aucune."));
            }
        }
        if top {
            n.req(&["itemReviewed"], why);
        }
    }
    if types.iter().any(|t| t == "Rating") {
        n.req(&["ratingValue"], t!("ratings", "les notes"));
        rating_range(node, path, n.cx);
    }
    if is_a(types, &["Review", "CriticReview", "UserReview", "EmployerReview"]) {
        let why = t!("review snippets", "les extraits d'avis");
        n.req(&["author"], why);
        n.req(&["reviewRating"], why);
        n.opt(&["datePublished"], why);
        if top {
            n.req(&["itemReviewed"], why);
        }
        author_checks(node, path, n.cx);
    }

    if types.iter().any(|t| t == "BreadcrumbList") {
        breadcrumb_checks(cx, node, path, &mut n);
    }

    if types.iter().any(|t| is_local_business(t)) {
        let why = t!("local business results", "les résultats d'établissement local");
        n.req(&["name"], why);
        n.req(&["address"], why);
        if let Some(Value::String(a)) = node.get("address") {
            n.cx.add(Severity::Error, &child_path(path, "address", None), tf!("address is plain text (\"{}\").", "address est du texte simple (« {} »).", clip(a, 50)), t!("Use a PostalAddress with streetAddress, addressLocality, postalCode and addressCountry.", "Utilisez une PostalAddress avec streetAddress, addressLocality, postalCode et addressCountry."));
        }
        n.rec(&["telephone"], why);
        n.rec(&["url"], why);
        n.rec(&["image"], why);
        n.rec(&["openingHoursSpecification", "openingHours"], why);
        n.rec(&["geo"], why);
        n.opt(&["priceRange"], why);
    } else if is_a(types, ORGANIZATIONS) && top {
        let why = t!("the organization's logo and knowledge panel", "le logo et le panneau d'informations de l'organisation");
        n.rec(&["name"], why);
        n.rec(&["url"], why);
        n.rec(&["logo"], why);
        n.opt(&["sameAs"], t!("linking social profiles", "relier les profils sociaux"));
        n.opt(&["contactPoint", "telephone", "email"], t!("contact details", "les coordonnées"));
    }
    if types.iter().any(|t| t == "PostalAddress") && (parent.is_some_and(|p| p.iter().any(|t| is_local_business(t))) || parent_is(&["Place"])) {
        let why = t!("addresses", "les adresses");
        n.rec(&["streetAddress"], why);
        n.rec(&["addressLocality"], why);
        n.rec(&["postalCode"], why);
        n.rec(&["addressCountry"], why);
    }
    if types.iter().any(|t| t == "GeoCoordinates") {
        n.req(&["latitude"], t!("coordinates", "les coordonnées"));
        n.req(&["longitude"], t!("coordinates", "les coordonnées"));
    }
    if types.iter().any(|t| t == "OpeningHoursSpecification") {
        let why = t!("opening hours", "les horaires");
        n.req(&["dayOfWeek"], why);
        n.req(&["opens"], why);
        n.req(&["closes"], why);
    }

    if types.iter().any(|t| t == "WebSite") && top {
        let why = t!("the site name in results", "le nom du site dans les résultats");
        n.rec(&["name"], why);
        n.rec(&["url"], why);
        n.opt(&["alternateName"], why);
        for action in objects(node, "potentialAction").into_iter().filter(|a| type_list(a).iter().any(|t| t == "SearchAction")) {
            n.cx.add(
                Severity::Info,
                &child_path(path, "potentialAction", None),
                t!("Google retired the sitelinks search box in November 2024.", "Google a retiré le champ de recherche dans les liens annexes en novembre 2024."),
                t!("The SearchAction is harmless but no longer shown; you can remove it.", "La SearchAction est sans danger mais n'est plus affichée ; vous pouvez la retirer."),
            );
            let template = action.get("target").and_then(|t| t.as_str().map(String::from).or_else(|| t.get("urlTemplate").and_then(Value::as_str).map(String::from))).unwrap_or_default();
            let input = action.get("query-input").and_then(|q| q.as_str().map(String::from).or_else(|| q.get("valueName").and_then(Value::as_str).map(String::from))).unwrap_or_default();
            let name = input.rsplit("name=").next().unwrap_or("").trim().to_string();
            if !name.is_empty() && !template.contains(&format!("{{{name}}}")) {
                n.cx.add(Severity::Warning, &child_path(path, "potentialAction", None), tf!("The target doesn't contain {{{name}}}, the name in query-input.", "La cible ne contient pas {{{name}}}, le nom indiqué dans query-input."), t!("Use the same placeholder in both, e.g. {search_term_string}.", "Utilisez le même nom dans les deux, par ex. {search_term_string}."));
            }
        }
    }

    if types.iter().any(|t| t == "FAQPage") {
        let why = t!("FAQ results", "les résultats FAQ");
        n.req(&["mainEntity"], why);
        let questions = objects(node, "mainEntity");
        let mut hidden = 0;
        for (i, q) in questions.iter().enumerate() {
            let qp = child_path(path, "mainEntity", (questions.len() > 1).then_some(i));
            if !type_list(q).iter().any(|t| t == "Question") {
                n.cx.add(Severity::Error, &qp, t!("Each FAQ entry must be a Question.", "Chaque entrée de FAQ doit être une Question."), t!("Set \"@type\": \"Question\".", "Indiquez \"@type\": \"Question\"."));
            }
            if !present(q, "name") {
                n.cx.add(Severity::Error, &qp, t!("The question has no name (its text).", "La question n'a pas de name (son texte)."), t!("Put the question in `name`.", "Mettez la question dans `name`."));
            }
            let answer = objects(q, "acceptedAnswer");
            if answer.is_empty() {
                n.cx.add(Severity::Error, &qp, t!("The question has no acceptedAnswer.", "La question n'a pas d'acceptedAnswer."), t!("Add \"acceptedAnswer\": { \"@type\": \"Answer\", \"text\": \"…\" }.", "Ajoutez \"acceptedAnswer\": { \"@type\": \"Answer\", \"text\": \"…\" }."));
            } else if !answer.iter().any(|a| present(a, "text")) {
                n.cx.add(Severity::Error, &qp, t!("The answer has no text.", "La réponse n'a pas de text."), t!("Put the full answer in acceptedAnswer.text.", "Mettez la réponse complète dans acceptedAnswer.text."));
            }
            if let Some(name) = q.get("name").and_then(Value::as_str)
                && !visible(cx, name)
            {
                hidden += 1;
            }
        }
        if hidden > 0 {
            n.cx.add(
                Severity::Warning,
                path,
                tf!("{hidden} of {} questions don't appear in the page's visible text.", "{hidden} question(s) sur {} n'apparaissent pas dans le texte visible de la page.", questions.len()),
                t!("Google requires FAQ content to be visible on the page; mark up only questions users can read.", "Google exige que le contenu de la FAQ soit visible sur la page ; ne balisez que les questions lisibles par les visiteurs."),
            );
        }
    }
    if types.iter().any(|t| t == "QAPage") {
        let why = t!("Q&A results", "les résultats Questions-réponses");
        n.req(&["mainEntity"], why);
        for q in objects(node, "mainEntity") {
            let qp = child_path(path, "mainEntity", None);
            if !present(q, "name") {
                n.cx.add(Severity::Error, &qp, t!("The question has no name.", "La question n'a pas de name."), t!("Put the question's title in `name`.", "Mettez le titre de la question dans `name`."));
            }
            if !present(q, "answerCount") {
                n.cx.add(Severity::Error, &qp, t!("Missing answerCount.", "answerCount manquant."), t!("Add the number of answers.", "Ajoutez le nombre de réponses."));
            }
            if !present(q, "acceptedAnswer") && !present(q, "suggestedAnswer") {
                n.cx.add(Severity::Error, &qp, t!("The question has no acceptedAnswer or suggestedAnswer.", "La question n'a ni acceptedAnswer ni suggestedAnswer."), t!("Add the answers as Answer items with text.", "Ajoutez les réponses comme Answer avec text."));
            }
        }
    }
    if types.iter().any(|t| t == "Answer") && parent_is(&["Question"]) {
        n.req(&["text"], t!("answers", "les réponses"));
    }
    if types.iter().any(|t| t == "HowTo") {
        n.rec(&["name"], "HowTo");
        n.rec(&["step"], "HowTo");
    }

    if types.iter().any(|t| t == "Recipe") {
        let why = t!("recipe results", "les résultats Recette");
        n.req(&["name"], why);
        n.req(&["image"], why);
        n.rec(&["recipeIngredient"], why);
        n.rec(&["recipeInstructions"], why);
        n.rec(&["totalTime", "cookTime"], why);
        n.rec(&["author"], why);
        n.opt(&["recipeYield"], why);
        n.opt(&["nutrition"], why);
        n.opt(&["aggregateRating"], why);
        n.opt(&["recipeCategory"], why);
        n.opt(&["recipeCuisine"], why);
        if let Some(Value::String(_)) = node.get("recipeInstructions") {
            n.cx.add(Severity::Info, &child_path(path, "recipeInstructions", None), t!("The instructions are one block of text.", "Les instructions sont un seul bloc de texte."), t!("Split them into HowToStep items so Google can show the steps.", "Découpez-les en HowToStep pour que Google puisse afficher les étapes."));
        }
        if let (Some(p), Some(c), Some(total)) = (duration_minutes(node.get("prepTime")), duration_minutes(node.get("cookTime")), duration_minutes(node.get("totalTime")))
            && (p + c - total).abs() > 1.0
        {
            n.cx.add(Severity::Info, &child_path(path, "totalTime", None), tf!("totalTime ({total:.0} min) isn't prepTime + cookTime ({:.0} min).", "totalTime ({total:.0} min) n'est pas prepTime + cookTime ({:.0} min).", p + c), t!("Check the durations add up.", "Vérifiez que les durées concordent."));
        }
    }

    if is_a(types, EVENTS) {
        let why = t!("event results", "les résultats Événement");
        n.req(&["name"], why);
        n.req(&["startDate"], why);
        n.req(&["location"], why);
        n.rec(&["endDate"], why);
        n.rec(&["image"], why);
        n.rec(&["description"], why);
        n.rec(&["offers"], why);
        n.opt(&["eventStatus"], why);
        n.opt(&["organizer"], why);
        n.opt(&["performer"], why);
        if let (Some(s), Some(e)) = (date_day(node.get("startDate")), date_day(node.get("endDate"))) {
            if e < s {
                n.cx.add(Severity::Error, &child_path(path, "endDate", None), tf!("endDate ({e}) is before startDate ({s}).", "endDate ({e}) est antérieure à startDate ({s})."), t!("Fix the dates; the event can't end before it starts.", "Corrigez les dates : l'événement ne peut pas finir avant de commencer."));
            } else if e < cx.today {
                n.cx.add(Severity::Info, path, tf!("The event ended on {e}.", "L'événement s'est terminé le {e}."), t!("Past events don't get rich results; update or remove the markup.", "Les événements passés n'ont pas de résultats enrichis ; mettez à jour ou retirez le balisage."));
            }
        }
        for loc in objects(node, "location") {
            let lt = type_list(loc);
            if lt.iter().any(|t| t == "VirtualLocation") {
                if !present(loc, "url") {
                    n.cx.add(Severity::Error, &child_path(path, "location", None), t!("The VirtualLocation has no url.", "La VirtualLocation n'a pas d'url."), t!("Add the URL where people join the event.", "Ajoutez l'URL où l'on rejoint l'événement."));
                }
            } else if !present(loc, "address") {
                n.cx.add(Severity::Error, &child_path(path, "location", None), t!("The location has no address.", "Le lieu n'a pas d'adresse."), t!("Add a PostalAddress to the Place.", "Ajoutez une PostalAddress au Place."));
            }
        }
        let mode = node.get("eventAttendanceMode").and_then(Value::as_str).unwrap_or("");
        let has_virtual = objects(node, "location").iter().any(|l| type_list(l).iter().any(|t| t == "VirtualLocation"));
        if mode.ends_with("OnlineEventAttendanceMode") && !has_virtual {
            n.cx.add(Severity::Warning, &child_path(path, "location", None), t!("The event is online but its location isn't a VirtualLocation.", "L'événement est en ligne mais son lieu n'est pas une VirtualLocation."), t!("Use { \"@type\": \"VirtualLocation\", \"url\": \"…\" }.", "Utilisez { \"@type\": \"VirtualLocation\", \"url\": \"…\" }."));
        }
    }

    if types.iter().any(|t| t == "JobPosting") {
        let why = t!("job posting results", "les résultats Offre d'emploi");
        n.req(&["title"], why);
        n.req(&["description"], why);
        n.req(&["datePosted"], why);
        n.req(&["hiringOrganization"], why);
        let remote = node.get("jobLocationType").and_then(Value::as_str) == Some("TELECOMMUTE");
        if remote {
            n.req(&["applicantLocationRequirements"], t!("remote jobs", "les postes en télétravail"));
        } else {
            n.req(&["jobLocation"], why);
        }
        n.rec(&["validThrough"], why);
        n.rec(&["employmentType"], why);
        n.rec(&["baseSalary"], why);
        n.opt(&["identifier"], why);
        n.opt(&["directApply"], why);
        if let Some(until) = date_day(node.get("validThrough"))
            && until < cx.today
        {
            n.cx.add(Severity::Warning, &child_path(path, "validThrough", None), tf!("The posting expired on {until}.", "L'offre a expiré le {until}."), t!("Remove the markup (or the page) for filled jobs, or extend validThrough.", "Retirez le balisage (ou la page) des postes pourvus, ou prolongez validThrough."));
        }
        if let Some(d) = node.get("description").and_then(Value::as_str)
            && strip_tags(d).chars().count() < 100
        {
            n.cx.add(Severity::Warning, &child_path(path, "description", None), t!("The job description is very short.", "La description du poste est très courte."), t!("Google wants the full description (duties, qualifications), in HTML if you like.", "Google veut la description complète (missions, qualifications), en HTML si vous voulez."));
        }
    }

    if types.iter().any(|t| t == "VideoObject") {
        let why = t!("video results", "les résultats Vidéo");
        n.req(&["name"], why);
        n.req(&["thumbnailUrl"], why);
        n.req(&["uploadDate"], why);
        n.rec(&["description"], why);
        n.rec(&["contentUrl", "embedUrl"], why);
        n.rec(&["duration"], why);
    }

    if is_a(types, SOFTWARE) {
        let why = t!("software app results", "les résultats Application");
        n.req(&["name"], why);
        n.req(&["offers"], why);
        if !present(node, "aggregateRating") && !present(node, "review") {
            n.cx.add(Severity::Error, path, t!("An app needs aggregateRating or review to show as a rich result.", "Une application a besoin de aggregateRating ou review pour apparaître en résultat enrichi."), t!("Add the app's real rating (ratingValue and ratingCount).", "Ajoutez la vraie note de l'application (ratingValue et ratingCount)."));
        }
        n.rec(&["applicationCategory"], why);
        n.rec(&["operatingSystem"], why);
    }

    if types.iter().any(|t| t == "Person") && (top || parent_is(&["ProfilePage"])) {
        n.rec(&["name"], t!("people", "les personnes"));
        n.opt(&["url", "sameAs"], t!("linking profiles", "relier les profils"));
    }
    if types.iter().any(|t| t == "ProfilePage") {
        n.req(&["mainEntity"], t!("profile pages", "les pages de profil"));
    }
    if types.iter().any(|t| t == "ImageObject") && top {
        let why = t!("image metadata in Google Images", "les métadonnées d'image dans Google Images");
        n.req(&["contentUrl"], why);
        n.opt(&["license"], why);
        n.opt(&["acquireLicensePage"], why);
        n.opt(&["creditText", "creator", "copyrightNotice"], why);
    }
    if types.iter().any(|t| t == "Dataset") {
        let why = t!("dataset search", "la recherche de jeux de données");
        n.req(&["name"], why);
        n.req(&["description"], why);
        if let Some(d) = node.get("description").and_then(Value::as_str) {
            let len = d.chars().count();
            if !(50..=5000).contains(&len) {
                n.cx.add(Severity::Error, &child_path(path, "description", None), tf!("The description is {len} characters.", "La description fait {len} caractères."), t!("Dataset descriptions are 50 to 5000 characters.", "Les descriptions de jeux de données font de 50 à 5000 caractères."));
            }
        }
        n.rec(&["license"], why);
        n.rec(&["creator"], why);
    }
    if is_a(types, FORUM) && top {
        let why = t!("discussion forum results", "les résultats Forum");
        n.req(&["author"], why);
        n.req(&["datePublished"], why);
        if !["text", "image", "video"].iter().any(|k| present(node, k)) {
            n.cx.add(Severity::Error, path, t!("A post needs text, image or video.", "Une publication a besoin de text, image ou video."), t!("Add the post's text.", "Ajoutez le texte de la publication."));
        }
        n.rec(&["url"], why);
    }
    if types.iter().any(|t| t == "ItemList") && top {
        n.req(&["itemListElement"], t!("carousels", "les carrousels"));
        let items = objects(node, "itemListElement");
        for (i, it) in items.iter().enumerate() {
            if !present(it, "position") {
                n.cx.add(Severity::Error, &child_path(path, "itemListElement", Some(i)), t!("A list item has no position.", "Un élément de liste n'a pas de position."), t!("Number the items from 1.", "Numérotez les éléments à partir de 1."));
            }
        }
    }
    if types.iter().any(|t| t == "Course") {
        n.req(&["name"], t!("courses", "les cours"));
        n.req(&["description"], t!("courses", "les cours"));
        n.rec(&["provider"], t!("courses", "les cours"));
    }
    if types.iter().any(|t| t == "Movie") {
        n.req(&["name"], t!("movie carousels", "les carrousels de films"));
        n.req(&["image"], t!("movie carousels", "les carrousels de films"));
    }
    if is_a(types, WEB_PAGES) && top {
        same_page(cx, node, path, n.cx);
    }
}

fn author_checks(node: &Map<String, Value>, path: &str, out: &mut Out) {
    match node.get("author") {
        Some(Value::String(a)) => out.add(
            Severity::Warning,
            &child_path(path, "author", None),
            tf!("author is plain text (\"{}\").", "author est du texte simple (« {} »).", clip(a, 40)),
            t!("Use { \"@type\": \"Person\", \"name\": \"…\", \"url\": \"…\" } (or Organization) so Google can identify the author.", "Utilisez { \"@type\": \"Person\", \"name\": \"…\", \"url\": \"…\" } (ou Organization) pour que Google identifie l'auteur."),
        ),
        Some(v) => {
            let list: Vec<&Map<String, Value>> = match v {
                Value::Object(o) => vec![o],
                Value::Array(a) => a.iter().filter_map(Value::as_object).collect(),
                _ => vec![],
            };
            for a in list {
                match a.get("name").and_then(Value::as_str) {
                    None if !a.contains_key("@id") => out.add(Severity::Warning, &child_path(path, "author", None), t!("The author has no name.", "L'auteur n'a pas de name."), t!("Add the author's name.", "Ajoutez le nom de l'auteur.")),
                    Some(name) => {
                        let l = name.to_lowercase();
                        if l.starts_with("by ") || l.starts_with("par ") || l.starts_with("posted by") || name.contains(" and ") || name.contains(" et ") || name.contains(',') {
                            out.add(Severity::Warning, &child_path(path, "author", None), tf!("The author name \"{}\" looks like a byline or several people.", "Le nom d'auteur « {} » ressemble à une signature ou à plusieurs personnes.", clip(name, 40)), t!("Put only the name, and list several authors as separate objects.", "Ne mettez que le nom, et listez plusieurs auteurs comme objets séparés."));
                        }
                        if name.chars().count() > 100 {
                            out.add(Severity::Warning, &child_path(path, "author", None), t!("The author name is over 100 characters.", "Le nom de l'auteur dépasse 100 caractères."), t!("Use just the name.", "N'indiquez que le nom."));
                        }
                    }
                    None => {}
                }
            }
        }
        None => {}
    }
}

fn rating_range(node: &Map<String, Value>, path: &str, out: &mut Out) {
    let Some(value) = node.get("ratingValue").and_then(as_number) else { return };
    let best = node.get("bestRating").and_then(as_number);
    let worst = node.get("worstRating").and_then(as_number).unwrap_or(1.0);
    let top = best.unwrap_or(5.0);
    if value > top || value < worst.min(top) {
        let fix = if best.is_none() && value > 5.0 {
            tf!("Ratings are out of 5 unless you say otherwise: add \"bestRating\": {} (or the real maximum).", "Les notes sont sur 5 sauf indication contraire : ajoutez \"bestRating\": {} (ou le vrai maximum).", if value <= 10.0 { 10 } else { 100 })
        } else {
            t!("Make ratingValue fit between worstRating and bestRating.", "Faites tenir ratingValue entre worstRating et bestRating.").into()
        };
        out.add(Severity::Error, &child_path(path, "ratingValue", None), tf!("ratingValue {value} is outside the scale ({worst} to {top}).", "ratingValue {value} est hors de l'échelle ({worst} à {top})."), fix);
    }
}

fn breadcrumb_checks(cx: &Ctx, node: &Map<String, Value>, path: &str, n: &mut Need) {
    n.req(&["itemListElement"], t!("breadcrumbs", "les fils d'Ariane"));
    let items = objects(node, "itemListElement");
    if items.len() == 1 {
        n.cx.add(Severity::Info, path, t!("The breadcrumb has a single level.", "Le fil d'Ariane n'a qu'un niveau."), t!("Breadcrumbs show the path to the page; list at least two levels (home › page).", "Le fil d'Ariane montre le chemin jusqu'à la page ; indiquez au moins deux niveaux (accueil › page)."));
    }
    let mut positions = Vec::new();
    for (i, it) in items.iter().enumerate() {
        let ip = child_path(path, "itemListElement", Some(i));
        if !type_list(it).iter().any(|t| t == "ListItem") {
            n.cx.add(Severity::Error, &ip, t!("Each breadcrumb entry must be a ListItem.", "Chaque entrée du fil d'Ariane doit être un ListItem."), t!("Set \"@type\": \"ListItem\".", "Indiquez \"@type\": \"ListItem\"."));
        }
        match it.get("position").and_then(as_number) {
            Some(p) => positions.push(p),
            None => n.cx.add(Severity::Error, &ip, t!("The entry has no position.", "L'entrée n'a pas de position."), t!("Number the entries 1, 2, 3… from the home page.", "Numérotez les entrées 1, 2, 3… depuis l'accueil.")),
        }
        let item = it.get("item");
        let item_obj = item.and_then(Value::as_object);
        let has_name = present(it, "name") || item_obj.is_some_and(|o| present(o, "name"));
        if !has_name {
            n.cx.add(Severity::Error, &ip, t!("The entry has no name.", "L'entrée n'a pas de name."), t!("Add the label shown for this level.", "Ajoutez le libellé affiché pour ce niveau."));
        }
        let url = item.and_then(Value::as_str).map(String::from).or_else(|| item_obj.and_then(|o| o.get("@id").or_else(|| o.get("url"))).and_then(Value::as_str).map(String::from));
        let last = i + 1 == items.len();
        match url {
            None if !last => n.cx.add(Severity::Error, &ip, t!("The entry has no item (its URL).", "L'entrée n'a pas d'item (son URL)."), t!("Every level except the last needs \"item\": \"https://…\".", "Chaque niveau sauf le dernier a besoin de \"item\": \"https://…\".")),
            Some(u) => {
                if let Ok(parsed) = Url::parse(&u) {
                    let host = parsed.host_str().unwrap_or("").trim_start_matches("www.").to_lowercase();
                    if !cx.host.is_empty() && host != cx.host {
                        n.cx.add(Severity::Warning, &ip, tf!("This level links to another site ({host}).", "Ce niveau pointe vers un autre site ({host})."), t!("Breadcrumbs describe this site's hierarchy; use this site's URLs.", "Le fil d'Ariane décrit la hiérarchie de ce site ; utilisez ses URL."));
                    }
                }
            }
            None => {}
        }
    }
    if !positions.is_empty() {
        let mut sorted = positions.clone();
        sorted.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
        let expected: Vec<f64> = (1..=sorted.len()).map(|n| n as f64).collect();
        if sorted != expected {
            let list = positions.iter().map(|p| format!("{p}")).collect::<Vec<_>>().join(", ");
            n.cx.add(Severity::Error, path, tf!("Positions are {list}.", "Les positions sont {list}."), t!("Number the levels 1, 2, 3… with no gaps or repeats, starting at the home page.", "Numérotez les niveaux 1, 2, 3… sans trou ni doublon, en partant de l'accueil."));
        }
    }
}

// ---- cross-checks with the page ------------------------------------------------------------

fn normalize_text(s: &str) -> String {
    s.to_lowercase().split_whitespace().collect::<Vec<_>>().join(" ")
}

fn visible(cx: &Ctx, needle: &str) -> bool {
    if cx.text.is_empty() {
        return true;
    }
    let n = normalize_text(&strip_tags(needle));
    let n: String = n.chars().take(60).collect();
    n.is_empty() || cx.text.contains(n.trim())
}

fn words(s: &str) -> HashSet<String> {
    s.to_lowercase().split(|c: char| !c.is_alphanumeric()).filter(|w| w.chars().count() >= 3).map(String::from).collect()
}

fn overlap(a: &str, b: &str) -> f64 {
    let (a, b) = (words(a), words(b));
    if a.is_empty() || b.is_empty() {
        return 1.0;
    }
    a.intersection(&b).count() as f64 / a.len().min(b.len()) as f64
}

fn headline_matches(cx: &Ctx, node: &Map<String, Value>, path: &str, out: &mut Out) {
    let Some(h) = node.get("headline").and_then(Value::as_str) else { return };
    let best = std::iter::once(cx.title.as_str()).chain(cx.h1.iter().map(String::as_str)).map(|t| overlap(h, t)).fold(0.0, f64::max);
    if best < 0.3 && (!cx.title.is_empty() || !cx.h1.is_empty()) {
        out.add(Severity::Warning, &child_path(path, "headline", None), tf!("The headline \"{}\" doesn't match the page's title or h1.", "Le titre « {} » ne correspond ni au title ni au h1 de la page.", clip(h, 60)), t!("Structured data must describe this page: use the article's real headline.", "Les données structurées doivent décrire cette page : utilisez le vrai titre de l'article."));
    }
}

fn name_matches(cx: &Ctx, node: &Map<String, Value>, path: &str, out: &mut Out) {
    let Some(name) = node.get("name").and_then(Value::as_str) else { return };
    let best = std::iter::once(cx.title.as_str()).chain(cx.h1.iter().map(String::as_str)).map(|t| overlap(name, t)).fold(0.0, f64::max);
    if best < 0.3 && (!cx.title.is_empty() || !cx.h1.is_empty()) {
        out.add(Severity::Info, &child_path(path, "name", None), tf!("\"{}\" doesn't match the page's title or h1.", "« {} » ne correspond ni au title ni au h1 de la page.", clip(name, 60)), t!("If this page is about one product, its name should match what the page shows.", "Si la page porte sur un seul produit, son nom doit correspondre à ce que la page affiche."));
    }
}

fn price_visible(cx: &Ctx, node: &Map<String, Value>, path: &str, out: &mut Out) {
    if cx.text.is_empty() {
        return;
    }
    for offer in objects(node, "offers") {
        let Some(price) = offer.get("price").and_then(as_number) else { continue };
        if price == 0.0 {
            continue;
        }
        let forms = [format!("{price:.2}"), format!("{price:.2}").replace('.', ","), format!("{price}"), format!("{price}").replace('.', ","), format!("{}", price.trunc() as i64)];
        if !forms.iter().any(|f| cx.text.contains(f.as_str())) {
            out.add(Severity::Warning, &child_path(path, "offers › price", None), tf!("The price {price} doesn't appear in the page's visible text.", "Le prix {price} n'apparaît pas dans le texte visible de la page."), t!("The marked-up price must match the price shown to visitors.", "Le prix balisé doit correspondre au prix affiché aux visiteurs."));
        }
    }
}

fn same_page(cx: &Ctx, node: &Map<String, Value>, path: &str, out: &mut Out) {
    let Some(url) = node.get("url").and_then(Value::as_str) else { return };
    let canon = if cx.canonical.is_empty() { cx.url.as_ref().map(Url::to_string).unwrap_or_default() } else { cx.canonical.clone() };
    let norm = |s: &str| s.trim().trim_end_matches('/').to_lowercase().replace("://www.", "://");
    if !canon.is_empty() && norm(url) != norm(&canon) {
        out.add(Severity::Info, &child_path(path, "url", None), tf!("url ({}) isn't the page's canonical URL ({}).", "url ({}) n'est pas l'URL canonique de la page ({}).", clip(url, 60), clip(&canon, 60)), t!("The WebPage's url should be this page's canonical address.", "L'url de la WebPage doit être l'adresse canonique de cette page."));
    }
}

fn feature_status(types: &[String], findings: &[Finding]) -> (Option<String>, Status, String) {
    let errors = findings.iter().filter(|f| f.severity == Severity::Error).count();
    let has = |family: &[&str]| is_a(types, family);
    let limited = |name: &str, note: String| (Some(name.to_string()), Status::Limited, note);
    if has(&["HowTo"]) {
        return limited("How-to", t!("Google stopped showing how-to rich results in 2023.", "Google n'affiche plus les résultats enrichis Guide pratique depuis 2023.").into());
    }
    if has(&["ClaimReview", "SpecialAnnouncement", "Book", "Occupation"]) || (has(&["Vehicle", "Car", "Motorcycle"]) && !has(&["Product"])) {
        return limited(types.first().map(String::as_str).unwrap_or(""), t!("Google stopped showing this rich result in 2025; the markup still describes the page.", "Google n'affiche plus ce résultat enrichi depuis 2025 ; le balisage décrit toujours la page.").into());
    }
    let feature = if has(ARTICLES) {
        Some("Article")
    } else if has(PRODUCTS) {
        Some(t!("Product snippet", "Extrait de produit"))
    } else if has(&["BreadcrumbList"]) {
        Some(t!("Breadcrumb", "Fil d'Ariane"))
    } else if has(&["FAQPage"]) {
        Some("FAQ")
    } else if has(&["QAPage"]) {
        Some(t!("Q&A", "Questions-réponses"))
    } else if has(&["Recipe"]) {
        Some(t!("Recipe", "Recette"))
    } else if has(EVENTS) {
        Some(t!("Event", "Événement"))
    } else if has(&["JobPosting"]) {
        Some(t!("Job posting", "Offre d'emploi"))
    } else if has(&["VideoObject"]) {
        Some(t!("Video", "Vidéo"))
    } else if types.iter().any(|t| is_local_business(t)) {
        Some(t!("Local business", "Établissement local"))
    } else if has(ORGANIZATIONS) {
        Some(t!("Organization logo", "Logo de l'organisation"))
    } else if has(&["WebSite"]) {
        Some(t!("Site name", "Nom du site"))
    } else if has(SOFTWARE) {
        Some(t!("Software app", "Application"))
    } else if has(&["Review", "AggregateRating", "CriticReview", "UserReview"]) {
        Some(t!("Review snippet", "Extrait d'avis"))
    } else if has(&["ProfilePage"]) {
        Some(t!("Profile page", "Page de profil"))
    } else if has(FORUM) {
        Some(t!("Discussion forum", "Forum de discussion"))
    } else if has(&["Dataset"]) {
        Some(t!("Dataset", "Jeu de données"))
    } else if has(&["ImageObject"]) {
        Some(t!("Image metadata", "Métadonnées d'image"))
    } else if has(&["ItemList"]) {
        Some(t!("Carousel", "Carrousel"))
    } else if has(&["Course"]) {
        Some(t!("Course", "Cours"))
    } else if has(&["Movie"]) {
        Some(t!("Movie", "Film"))
    } else {
        None
    };
    match feature {
        None => (None, Status::NoFeature, t!("No rich result for this type; it still helps search engines understand the page.", "Pas de résultat enrichi pour ce type ; il aide quand même les moteurs à comprendre la page.").into()),
        Some(f) if has(&["FAQPage"]) && errors == 0 => (Some(f.into()), Status::Limited, t!("Valid. Since 2023 Google shows FAQ results only for well-known government and health sites.", "Valide. Depuis 2023, Google n'affiche les résultats FAQ que pour des sites gouvernementaux et de santé reconnus.").into()),
        Some(f) if errors == 0 => (Some(f.into()), Status::Eligible, tf!("Eligible for {f} results.", "Éligible aux résultats {f}.")),
        Some(f) => (Some(f.into()), Status::Blocked, tf!("{errors} error(s) keep it out of {f} results.", "{errors} erreur(s) l'empêchent d'apparaître en résultat {f}.")),
    }
}

// ---- page level -----------------------------------------------------------------------------

fn page_checks(cx: &Ctx, audit: &Value, page: &Value, r: &mut Report, ids: &HashMap<String, Vec<String>>, refs: &[(String, String)], counts: &HashMap<String, Vec<(usize, String)>>) {
    let push = |r: &mut Report, severity, path: &str, message: String, fix: String| r.page.push(Finding { severity, path: path.into(), message, fix });
    let page_label = t!("Page", "Page");
    if r.blocks == 0 {
        push(
            r,
            Severity::Info,
            page_label,
            t!("The page has no JSON-LD structured data.", "La page n'a pas de données structurées JSON-LD.").into(),
            t!("Add the blocks suggested below to describe the page to search engines and AI agents.", "Ajoutez les blocs suggérés ci-dessous pour décrire la page aux moteurs de recherche et aux agents IA.").into(),
        );
    }
    if audit.get("noindex").and_then(Value::as_bool) == Some(true) && r.blocks > 0 {
        push(r, Severity::Info, page_label, t!("The page is noindex, so its structured data won't be used.", "La page est en noindex : ses données structurées ne seront pas utilisées.").into(), t!("Remove noindex if the page should appear in search.", "Retirez noindex si la page doit apparaître dans les résultats.").into());
    }
    for (ty, found) in counts {
        let names: HashSet<&str> = found.iter().map(|(_, n)| n.as_str()).filter(|n| !n.is_empty()).collect();
        match ty.as_str() {
            "BreadcrumbList" | "WebSite" | "FAQPage" if found.len() > 1 => push(
                r,
                Severity::Warning,
                page_label,
                tf!("{} {ty} items on one page.", "{} éléments {ty} sur une même page.", found.len()),
                tf!("Keep one {ty}; duplicates (often from a theme and a plugin) can contradict each other.", "Gardez un seul {ty} ; les doublons (souvent un thème et une extension) peuvent se contredire."),
            ),
            "Organization" if names.len() > 1 => push(
                r,
                Severity::Warning,
                page_label,
                tf!("Several Organization items with different names: {}.", "Plusieurs Organization avec des noms différents : {}.", names.iter().copied().collect::<Vec<_>>().join(", ")),
                t!("Describe the site's organization once, with one name, and reference it by @id elsewhere.", "Décrivez l'organisation du site une seule fois, avec un seul nom, et référencez-la ailleurs par @id.").into(),
            ),
            t if PRODUCTS.contains(&t) && names.len() > 1 => push(
                r,
                Severity::Info,
                page_label,
                tf!("{} different products are marked up.", "{} produits différents sont balisés.", names.len()),
                t!("Product rich results are for pages about one product; on category pages, use an ItemList instead.", "Les résultats enrichis Produit visent les pages d'un seul produit ; sur une page de catégorie, utilisez plutôt une ItemList.").into(),
            ),
            _ => {}
        }
    }
    let mut missing: Vec<&str> = refs.iter().map(|(id, _)| id.as_str()).filter(|id| !ids.contains_key(*id) && (id.starts_with('#') || cx.url.as_ref().is_some_and(|u| id.starts_with(&format!("{}#", u.as_str().trim_end_matches('/')))) || id.contains("/#"))).collect();
    missing.sort_unstable();
    missing.dedup();
    for id in missing.into_iter().take(10) {
        push(r, Severity::Warning, page_label, tf!("\"{id}\" is referenced by @id but defined nowhere on the page.", "« {id} » est référencé par @id mais défini nulle part sur la page."), t!("Define the item with that @id (often the site's Organization or WebSite), or fix the reference.", "Définissez l'élément avec cet @id (souvent l'Organization ou le WebSite du site), ou corrigez la référence.").into());
    }
    for (id, tys) in ids {
        let set: HashSet<&String> = tys.iter().collect();
        if set.len() > 1 && !tys.iter().all(|t| is_a(std::slice::from_ref(t), ORGANIZATIONS) || is_local_business(t)) {
            let list = set.iter().map(|s| s.as_str()).collect::<Vec<_>>().join(", ");
            push(r, Severity::Info, page_label, tf!("\"{id}\" is given several types: {list}.", "« {id} » reçoit plusieurs types : {list}."), t!("Make sure one @id always means the same thing.", "Vérifiez qu'un même @id désigne toujours la même chose.").into());
        }
    }
    if !r.microdata.is_empty() {
        push(
            r,
            Severity::Info,
            page_label,
            tf!("The page also has microdata ({}).", "La page contient aussi des microdonnées ({}).", r.microdata.join(", ")),
            t!("Mixing formats is allowed, but the same item described twice can conflict; prefer JSON-LD only.", "Mélanger les formats est permis, mais un même élément décrit deux fois peut se contredire ; préférez le JSON-LD seul.").into(),
        );
    }
    let _ = page;
    if !cx.lang.is_empty() {
        let page_lang = cx.lang.split('-').next().unwrap_or("").to_lowercase();
        let declared: HashSet<String> = r.items.iter().flat_map(|i| i.fields.iter()).filter(|(k, _)| k == "inLanguage").map(|(_, v)| v.split('-').next().unwrap_or("").to_lowercase()).collect();
        if !declared.is_empty() && !declared.contains(&page_lang) {
            push(r, Severity::Info, page_label, tf!("inLanguage differs from the page language ({}).", "inLanguage diffère de la langue de la page ({}).", cx.lang), t!("Use the same language code as <html lang>.", "Utilisez le même code de langue que <html lang>.").into());
        }
    }
}

// ---- suggestions ----------------------------------------------------------------------------

fn suggestions(cx: &Ctx, audit: &Value, page: &Value, counts: &HashMap<String, Vec<(usize, String)>>) -> Vec<Suggestion> {
    let mut out = Vec::new();
    let Some(url) = cx.url.clone() else { return out };
    let has = |family: &[&str]| counts.keys().any(|k| family.contains(&k.as_str()));
    let s = |k: &str| page.get(k).and_then(Value::as_str).unwrap_or("").trim().to_string();
    let origin = format!("{}://{}/", url.scheme(), url.host_str().unwrap_or(""));
    let title = audit.get("title").and_then(Value::as_str).unwrap_or("").trim().to_string();
    // The home page title usually starts with the site name: "Shop – Running gear".
    let site_name = {
        let og = s("ogSiteName");
        if !og.is_empty() {
            og
        } else {
            let cut = [" | ", " – ", " — ", " · ", " - ", " : "].iter().filter_map(|sep| title.find(sep)).min().unwrap_or(title.len());
            title[..cut].trim().to_string()
        }
    };
    let script = |v: Value| format!("<script type=\"application/ld+json\">\n{}\n</script>", serde_json::to_string_pretty(&v).unwrap_or_default());
    let segments: Vec<String> = url.path_segments().map(|p| p.filter(|s| !s.is_empty()).map(String::from).collect()).unwrap_or_default();
    let home = segments.is_empty();
    let og_type = s("ogType").to_lowercase();

    if home && !has(ORGANIZATIONS) && !counts.keys().any(|k| is_local_business(k)) && !has(&["Person"]) {
        let mut org = json!({ "@context": "https://schema.org", "@type": "Organization", "@id": format!("{origin}#organization"), "name": site_name, "url": origin });
        let logo = s("icon");
        org["logo"] = json!(if logo.is_empty() { "TODO: full URL of the logo (at least 112×112 px)".into() } else { logo });
        org["sameAs"] = json!(["TODO: https://www.linkedin.com/company/…", "TODO: https://www.instagram.com/…"]);
        out.push(Suggestion {
            title: t!("Organization", "Organization").into(),
            why: t!("The home page doesn't say who runs the site. Organization markup feeds the logo and knowledge panel in Google. (A local shop should use LocalBusiness with its address instead.)", "La page d'accueil ne dit pas qui édite le site. Le balisage Organization alimente le logo et le panneau d'informations dans Google. (Un commerce local utilisera plutôt LocalBusiness avec son adresse.)").into(),
            json: script(org),
        });
    }
    if home && !has(&["WebSite"]) {
        out.push(Suggestion {
            title: "WebSite".into(),
            why: t!("Google uses WebSite markup to pick the site name shown above results.", "Google utilise le balisage WebSite pour choisir le nom du site affiché au-dessus des résultats.").into(),
            json: script(json!({ "@context": "https://schema.org", "@type": "WebSite", "@id": format!("{origin}#website"), "name": site_name, "url": origin })),
        });
    }
    let breadcrumb_nav = page.get("breadcrumbNav").and_then(Value::as_bool) == Some(true);
    if !home && !has(&["BreadcrumbList"]) && (breadcrumb_nav || segments.len() >= 2) {
        let mut items = vec![json!({ "@type": "ListItem", "position": 1, "name": t!("Home", "Accueil"), "item": origin })];
        let mut acc = origin.clone();
        for (i, seg) in segments.iter().enumerate() {
            acc = format!("{acc}{seg}/");
            let last = i + 1 == segments.len();
            let name = if last && !cx.h1.is_empty() {
                cx.h1[0].clone()
            } else {
                let decoded = seg.replace(['-', '_'], " ");
                let decoded = decoded.trim_end_matches(".html").trim_end_matches(".php").to_string();
                let mut c = decoded.chars();
                c.next().map(|f| f.to_uppercase().collect::<String>() + c.as_str()).unwrap_or_default()
            };
            let mut item = json!({ "@type": "ListItem", "position": i + 2, "name": name });
            if !last {
                item["item"] = json!(acc);
            } else {
                item["item"] = json!(url.to_string());
            }
            items.push(item);
        }
        out.push(Suggestion {
            title: "BreadcrumbList".into(),
            why: if breadcrumb_nav {
                t!("The page shows a breadcrumb but doesn't mark it up. This version is built from the URL: check the names match the visible trail.", "La page affiche un fil d'Ariane sans le baliser. Cette version est construite depuis l'URL : vérifiez que les noms correspondent au fil visible.").into()
            } else {
                t!("A nested page without breadcrumb markup. Google shows breadcrumbs instead of the raw URL. Built from the URL: adjust the names.", "Une page imbriquée sans fil d'Ariane balisé. Google affiche le fil d'Ariane à la place de l'URL brute. Construit depuis l'URL : ajustez les noms.").into()
            },
            json: script(json!({ "@context": "https://schema.org", "@type": "BreadcrumbList", "itemListElement": items })),
        });
    }
    let published = s("published");
    let article_like = og_type == "article" || !published.is_empty();
    if article_like && !has(ARTICLES) {
        let headline = cx.h1.first().cloned().unwrap_or_else(|| s("ogTitle")).trim().to_string();
        let headline = if headline.is_empty() { title.clone() } else { headline };
        let image = s("ogImage");
        let modified = Some(s("modified")).filter(|m| !m.is_empty()).unwrap_or_else(|| "TODO".into());
        out.push(Suggestion {
            title: "Article".into(),
            why: t!("The page looks like an article (Open Graph type or publication date) but has no Article markup, which gives Google the headline, image, dates and author.", "La page ressemble à un article (type Open Graph ou date de publication) mais n'a pas de balisage Article, qui donne à Google le titre, l'image, les dates et l'auteur.").into(),
            json: script(json!({
                "@context": "https://schema.org",
                "@type": "Article",
                "headline": headline,
                "image": [if image.is_empty() { "TODO: full URL of the main image".to_string() } else { image }],
                "datePublished": if published.is_empty() { "TODO: 2025-01-31T09:00:00+01:00".to_string() } else { published },
                "dateModified": modified,
                "author": [{ "@type": "Person", "name": "TODO", "url": "TODO" }],
            })),
        });
    }
    let price = s("price");
    if (og_type.contains("product") || !price.is_empty()) && !has(PRODUCTS) {
        let image = s("ogImage");
        let currency = s("currency");
        out.push(Suggestion {
            title: "Product".into(),
            why: t!("The page looks like a product page (Open Graph product data) but has no Product markup, so it can't get price and availability in results.", "La page ressemble à une fiche produit (données produit Open Graph) mais n'a pas de balisage Product : elle ne peut pas afficher prix et disponibilité dans les résultats.").into(),
            json: script(json!({
                "@context": "https://schema.org",
                "@type": "Product",
                "name": cx.h1.first().cloned().unwrap_or(title.clone()),
                "image": [if image.is_empty() { "TODO".to_string() } else { image }],
                "description": audit.get("description").and_then(Value::as_str).unwrap_or("TODO"),
                "sku": "TODO",
                "brand": { "@type": "Brand", "name": "TODO" },
                "offers": {
                    "@type": "Offer",
                    "url": url.to_string(),
                    "price": if price.is_empty() { "TODO".to_string() } else { price },
                    "priceCurrency": if currency.is_empty() { "TODO".to_string() } else { currency.to_uppercase() },
                    "availability": "https://schema.org/InStock",
                },
            })),
        });
    }
    out
}

// ---- syntax --------------------------------------------------------------------------------

fn syntax_problem(block: usize, raw: &str, e: &serde_json::Error, repaired: Option<String>) -> SyntaxProblem {
    let (line, column) = (e.line().max(1), e.column().max(1));
    let text_line = raw.lines().nth(line - 1).unwrap_or("");
    let chars: Vec<char> = text_line.chars().collect();
    let col = (column - 1).min(chars.len());
    let start = col.saturating_sub(60);
    let end = (col + 40).min(chars.len());
    let snippet: String = chars[start..end].iter().collect();
    let before: Vec<String> = raw
        .lines()
        .take(line - 1)
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .filter(|l| !l.trim().is_empty())
        .take(2)
        .map(|l| l.chars().skip(start).take(100).collect())
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .collect();
    let mut excerpt = before.join("\n");
    if !excerpt.is_empty() {
        excerpt.push('\n');
    }
    excerpt += &format!("{}\n{}^", snippet, " ".repeat(col - start));
    let at = chars.get(col.saturating_sub(1)).copied().or_else(|| chars.get(col).copied()).unwrap_or(' ');
    let msg = e.to_string();
    let msg = msg.split(" at line ").next().unwrap_or(&msg).to_string();
    let lower = raw.trim_start().to_lowercase();
    let (message, fix): (String, String) = if lower.starts_with("<!--") || raw.contains("<![CDATA[") {
        (t!("The JSON is wrapped in an HTML comment or CDATA section.", "Le JSON est entouré d'un commentaire HTML ou d'une section CDATA.").into(), t!("Remove <!-- --> or <![CDATA[ ]]> around the JSON; the script tag needs nothing else.", "Retirez <!-- --> ou <![CDATA[ ]]> autour du JSON ; la balise script n'a besoin de rien d'autre.").into())
    } else if msg.contains("trailing comma") {
        (t!("A comma comes right before a closing } or ].", "Une virgule précède directement un } ou ] fermant.").into(), t!("Delete the comma after the last property or item.", "Supprimez la virgule après la dernière propriété ou le dernier élément.").into())
    } else if msg.contains("control character") {
        (t!("A raw line break or tab sits inside a quoted string.", "Un retour à la ligne ou une tabulation brute se trouve dans une chaîne.").into(), t!("Write line breaks as \\n, or keep the text on one line.", "Écrivez les retours à la ligne \\n, ou gardez le texte sur une ligne.").into())
    } else if msg.contains("invalid escape") {
        (t!("A backslash starts an escape JSON doesn't allow (such as \\' or a Windows path).", "Une barre oblique inverse commence un échappement interdit en JSON (comme \\' ou un chemin Windows).").into(), t!("Write a literal backslash as \\\\, and apostrophes without a backslash.", "Écrivez une barre oblique inverse \\\\, et les apostrophes sans barre.").into())
    } else if msg.contains("EOF while parsing") {
        let opens = raw.matches('{').count() as i64 - raw.matches('}').count() as i64;
        let brackets = raw.matches('[').count() as i64 - raw.matches(']').count() as i64;
        (
            t!("The block ends before the JSON is complete.", "Le bloc se termine avant la fin du JSON.").into(),
            if opens > 0 || brackets > 0 {
                tf!("Close what's still open: {} × }} and {} × ].", "Fermez ce qui reste ouvert : {} × }} et {} × ].", opens.max(0), brackets.max(0))
            } else {
                t!("A closing quote, } or ] is missing.", "Il manque un guillemet, un } ou un ] fermant.").into()
            },
        )
    } else if msg.contains("trailing characters") {
        (
            t!("There's more after the JSON ends.", "Il y a du contenu après la fin du JSON.").into(),
            if at == ';' {
                t!("Remove the semicolon: JSON-LD isn't JavaScript.", "Retirez le point-virgule : le JSON-LD n'est pas du JavaScript.").into()
            } else {
                t!("Two objects back to back: wrap them in [ … , … ] or give each its own script tag.", "Deux objets à la suite : entourez-les de [ … , … ] ou donnez à chacun sa balise script.").into()
            },
        )
    } else if msg.contains("key must be a string") || (msg.contains("expected value") && at == '\'') {
        (t!("A name or value uses single quotes or none.", "Un nom ou une valeur utilise des apostrophes ou pas de guillemets.").into(), t!("JSON needs double quotes: \"name\": \"value\".", "Le JSON exige des guillemets droits doubles : \"name\": \"value\".").into())
    } else if "“”„«»‘’".contains(at) {
        (t!("Curly quotes (“ ”) are used instead of straight ones.", "Des guillemets typographiques (“ ” « ») sont utilisés au lieu de guillemets droits.").into(), t!("Replace them with straight double quotes \"; word processors and some CMS editors add curly ones.", "Remplacez-les par des guillemets droits \" ; les traitements de texte et certains CMS les ajoutent.").into())
    } else if msg.contains("expected `,` or `}`") {
        (t!("A comma is missing between two properties.", "Il manque une virgule entre deux propriétés.").into(), t!("Add a comma at the end of the previous property.", "Ajoutez une virgule à la fin de la propriété précédente.").into())
    } else if msg.contains("expected `,` or `]`") {
        (t!("A comma is missing between two list items.", "Il manque une virgule entre deux éléments de liste.").into(), t!("Add a comma between the items.", "Ajoutez une virgule entre les éléments.").into())
    } else if msg.contains("expected `:`") {
        (t!("A colon is missing after a property name.", "Il manque deux-points après un nom de propriété.").into(), t!("Write \"name\": value.", "Écrivez \"name\": valeur.").into())
    } else if msg.contains("number") {
        (t!("A number is malformed (leading zero, comma or trailing dot).", "Un nombre est mal formé (zéro initial, virgule ou point final).").into(), t!("Write numbers like 19.99, or put the value in quotes.", "Écrivez les nombres comme 19.99, ou mettez la valeur entre guillemets.").into())
    } else if msg.contains("expected value") && (at == '}' || at == ']') {
        (t!("A comma comes right before a closing } or ].", "Une virgule précède directement un } ou ] fermant.").into(), t!("Delete the comma after the last property or item.", "Supprimez la virgule après la dernière propriété ou le dernier élément.").into())
    } else {
        (tf!("JSON syntax error: {msg}.", "Erreur de syntaxe JSON : {msg}."), t!("Check the character at the caret and the one before it.", "Vérifiez le caractère sous le curseur et celui qui le précède.").into())
    };
    SyntaxProblem { block, line, column, message, fix, excerpt, repaired }
}

/// Fixes the usual hand-editing mistakes so the rest can still be checked.
fn repair(raw: &str) -> Option<String> {
    let mut s = raw.trim().to_string();
    for (a, b) in [("<!--", ""), ("-->", ""), ("//<![CDATA[", ""), ("//]]>", ""), ("<![CDATA[", ""), ("]]>", "")] {
        s = s.replace(a, b);
    }
    s = s.trim().trim_end_matches(';').to_string();
    let mut out = String::with_capacity(s.len());
    let mut in_str = false;
    let mut escape = false;
    let chars: Vec<char> = s.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        if in_str {
            if escape {
                escape = false;
                if !"\"\\/bfnrtu".contains(c) {
                    out.pop();
                }
                out.push(c);
            } else if c == '\\' {
                escape = true;
                out.push(c);
            } else if c == '"' || (matches!(c, '”' | '“') && matches!(chars[i + 1..].iter().find(|x| !x.is_whitespace()), Some(':' | ',' | '}' | ']') | None)) {
                in_str = false;
                out.push('"');
            } else if c == '\n' {
                out.push_str("\\n");
            } else if c == '\t' {
                out.push_str("\\t");
            } else if c != '\r' {
                out.push(c);
            }
        } else {
            match c {
                '"' | '“' | '”' | '„' => {
                    in_str = true;
                    out.push('"');
                }
                ',' => {
                    let next = chars[i + 1..].iter().find(|x| !x.is_whitespace());
                    if !matches!(next, Some('}' | ']')) {
                        out.push(',');
                    }
                }
                _ => out.push(c),
            }
        }
        i += 1;
    }
    serde_json::from_str::<Value>(&out).ok().map(|_| out)
}

/// Keys repeated inside one object, with the line of the repeat.
fn duplicate_keys(raw: &str) -> Vec<(String, usize)> {
    enum Frame {
        Obj(HashSet<String>, bool),
        Arr,
    }
    let mut found = Vec::new();
    let mut stack: Vec<Frame> = Vec::new();
    let mut line = 1;
    let mut chars = raw.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\n' => line += 1,
            '{' => stack.push(Frame::Obj(HashSet::new(), true)),
            '[' => stack.push(Frame::Arr),
            '}' | ']' => {
                stack.pop();
            }
            ',' => {
                if let Some(Frame::Obj(_, expect)) = stack.last_mut() {
                    *expect = true;
                }
            }
            ':' => {
                if let Some(Frame::Obj(_, expect)) = stack.last_mut() {
                    *expect = false;
                }
            }
            '"' => {
                let mut s = String::new();
                while let Some(x) = chars.next() {
                    match x {
                        '\\' => {
                            if let Some(n) = chars.next() {
                                s.push(n);
                            }
                        }
                        '"' => break,
                        '\n' => {
                            line += 1;
                            s.push(x);
                        }
                        _ => s.push(x),
                    }
                }
                if let Some(Frame::Obj(keys, true)) = stack.last_mut()
                    && !keys.insert(s.clone())
                {
                    found.push((s, line));
                }
            }
            _ => {}
        }
    }
    found
}

fn levenshtein(a: &str, b: &str) -> usize {
    let a: Vec<char> = a.chars().collect();
    let b: Vec<char> = b.chars().collect();
    if a.len().abs_diff(b.len()) > 3 {
        return 99;
    }
    let mut prev: Vec<usize> = (0..=b.len()).collect();
    for (i, ca) in a.iter().enumerate() {
        let mut cur = vec![i + 1];
        for (j, cb) in b.iter().enumerate() {
            cur.push((prev[j] + usize::from(ca != cb)).min(prev[j + 1] + 1).min(cur[j] + 1));
        }
        prev = cur;
    }
    prev[b.len()]
}

// ---- vocabulary -------------------------------------------------------------------------------

const ORGANIZATIONS: &[&str] = &[
    "Organization", "Corporation", "NGO", "EducationalOrganization", "CollegeOrUniversity", "School", "HighSchool", "ElementarySchool", "MiddleSchool", "Preschool", "GovernmentOrganization",
    "NewsMediaOrganization", "MedicalOrganization", "SportsOrganization", "SportsTeam", "PerformingGroup", "MusicGroup", "LibrarySystem", "Airline", "Consortium", "OnlineBusiness", "OnlineStore",
    "ResearchOrganization", "WorkersUnion", "FundingScheme", "Project",
];
const EVENTS: &[&str] = &[
    "Event", "BusinessEvent", "ChildrensEvent", "ComedyEvent", "CourseInstance", "DanceEvent", "DeliveryEvent", "EducationEvent", "ExhibitionEvent", "Festival", "FoodEvent", "Hackathon",
    "LiteraryEvent", "MusicEvent", "PublicationEvent", "SaleEvent", "ScreeningEvent", "SocialEvent", "SportsEvent", "TheaterEvent", "VisualArtsEvent", "EventSeries",
];
const WEB_PAGES: &[&str] = &["WebPage", "AboutPage", "CheckoutPage", "CollectionPage", "ContactPage", "ItemPage", "MedicalWebPage", "SearchResultsPage", "RealEstateListing"];
const LOCAL_BUSINESS: &[&str] = &[
    "AnimalShelter", "ArchiveOrganization", "AutomotiveBusiness", "AutoBodyShop", "AutoDealer", "AutoPartsStore", "AutoRental", "AutoRepair", "AutoWash", "GasStation", "MotorcycleDealer",
    "MotorcycleRepair", "ChildCare", "Dentist", "DryCleaningOrLaundry", "EmergencyService", "FireStation", "Hospital", "PoliceStation", "EmploymentAgency", "EntertainmentBusiness",
    "AdultEntertainment", "AmusementPark", "ArtGallery", "Casino", "ComedyClub", "MovieTheater", "NightClub", "FinancialService", "AccountingService", "AutomatedTeller", "BankOrCreditUnion",
    "InsuranceAgency", "FoodEstablishment", "Bakery", "BarOrPub", "Brewery", "CafeOrCoffeeShop", "Distillery", "FastFoodRestaurant", "IceCreamShop", "Restaurant", "Winery",
    "GovernmentOffice", "PostOffice", "HealthAndBeautyBusiness", "BeautySalon", "DaySpa", "HairSalon", "HealthClub", "NailSalon", "TattooParlor", "HomeAndConstructionBusiness",
    "Electrician", "GeneralContractor", "HVACBusiness", "HousePainter", "Locksmith", "MovingCompany", "Plumber", "RoofingContractor", "InternetCafe", "LegalService", "Attorney", "Notary",
    "Library", "LodgingBusiness", "BedAndBreakfast", "Campground", "Hostel", "Hotel", "Motel", "Resort", "VacationRental", "MedicalBusiness", "MedicalClinic", "Optician", "Pharmacy",
    "Physician", "ProfessionalService", "RadioStation", "RealEstateAgent", "RecyclingCenter", "SelfStorage", "ShoppingCenter", "SportsActivityLocation", "BowlingAlley", "ExerciseGym",
    "GolfCourse", "PublicSwimmingPool", "SkiResort", "SportsClub", "StadiumOrArena", "TennisComplex", "Store", "BikeStore", "BookStore", "ClothingStore", "ComputerStore",
    "ConvenienceStore", "DepartmentStore", "ElectronicsStore", "Florist", "FurnitureStore", "GardenStore", "GroceryStore", "HardwareStore", "HobbyShop", "HomeGoodsStore", "JewelryStore",
    "LiquorStore", "MensClothingStore", "MobilePhoneStore", "MovieRentalStore", "MusicStore", "OfficeEquipmentStore", "OutletStore", "PawnShop", "PetStore", "ShoeStore",
    "SportingGoodsStore", "TireShop", "ToyStore", "WholesaleStore", "TelevisionStation", "TouristInformationCenter", "TravelAgency", "Dermatology", "Veterinary",
];



use crate::schema_vocab as vocab;

/// Property names Google documents that aren't schema.org properties.
const EXTRA_PROPS: &[&str] = &["query-input", "target-input", "actionPlatform"];

fn is_type(name: &str) -> bool {
    vocab::TYPES.binary_search_by(|(t, _)| t.cmp(&name)).is_ok()
}
fn type_names() -> impl Iterator<Item = &'static str> {
    vocab::TYPES.iter().map(|(t, _)| *t)
}
fn property(name: &str) -> Option<&'static [&'static str]> {
    vocab::PROPERTIES.binary_search_by(|(p, _)| p.cmp(&name)).ok().map(|i| vocab::PROPERTIES[i].1)
}
fn is_property(name: &str) -> bool {
    property(name).is_some() || EXTRA_PROPS.contains(&name)
}
fn property_names() -> impl Iterator<Item = &'static str> {
    vocab::PROPERTIES.iter().map(|(p, _)| *p)
}
/// The type and all its ancestors (Thing last).
fn lineage(name: &str) -> Vec<&'static str> {
    let mut out: Vec<&'static str> = Vec::new();
    let mut todo: Vec<&str> = vec![name];
    while let Some(t) = todo.pop() {
        if let Ok(i) = vocab::TYPES.binary_search_by(|(k, _)| k.cmp(&t)) {
            let (k, parents) = vocab::TYPES[i];
            if !out.contains(&k) {
                out.push(k);
                todo.extend(parents.iter().copied());
            }
        }
    }
    out
}
/// Whether schema.org defines `prop` on any of `types` (or their ancestors). Unknown → true.
fn defined_on(prop: &str, types: &[String]) -> bool {
    let Some(domain) = property(prop) else { return true };
    let known: Vec<&String> = types.iter().filter(|t| is_type(t)).collect();
    if known.is_empty() || domain.is_empty() {
        return true;
    }
    known.iter().any(|t| lineage(t).iter().any(|a| domain.contains(a)))
}


#[cfg(test)]
mod tests {
    use super::*;

    fn report(blocks: &[&str]) -> Report {
        crate::i18n::set(crate::i18n::Lang::English);
        analyze(&json!({
            "url": "https://shop.example.org/shoes/runner-x/",
            "title": "Runner X running shoe | Shop",
            "h1": ["Runner X running shoe"],
            "jsonLd": { "blocks": blocks.iter().map(|b| json!({ "text": b })).collect::<Vec<_>>(), "page": { "text": "Runner X running shoe 89,90 € in stock" } },
        }))
    }

    #[test]
    fn reads_iso_dates_and_fixes_others() {
        assert!(parse_date("2024-05-03").is_some());
        assert!(parse_date("2024-05-03T10:00:00+02:00").is_some_and(|d| d.zone));
        assert!(parse_date("2024-02-30").is_none());
        assert_eq!(fix_date("2024-05-03 10:00:00").unwrap(), "2024-05-03T10:00:00");
        assert_eq!(fix_date("May 5, 2024").unwrap(), "2024-05-05");
        assert_eq!(fix_date("5 mai 2024").unwrap(), "2024-05-05");
        assert_eq!(fix_date("25/12/2024").unwrap(), "2024-12-25");
        assert_eq!(fix_date("03/04/2024"), Err("ambiguous"));
        assert_eq!(fix_date("1700000000").unwrap(), "2023-11-14T22:13:20Z");
    }

    #[test]
    fn reads_and_fixes_durations() {
        assert!(duration_ok("PT1H30M"));
        assert!(duration_ok("P1DT2H"));
        assert!(!duration_ok("PT"));
        assert!(!duration_ok("PT30"));
        assert_eq!(fix_duration("1 hour 30 minutes").as_deref(), Some("PT1H30M"));
        assert_eq!(fix_duration("1h30").as_deref(), Some("PT1H30M"));
        assert_eq!(fix_duration("45 min").as_deref(), Some("PT45M"));
        assert_eq!(fix_duration("1:30").as_deref(), Some("PT1H30M"));
        assert_eq!(fix_duration("pt20m").as_deref(), Some("PT20M"));
        assert_eq!(fix_duration("90"), None);
    }

    #[test]
    fn reads_prices() {
        assert_eq!(parse_price("€1.299,00"), Some(("1299.00".into(), Some("EUR".into()))));
        assert_eq!(parse_price("$19.99"), Some(("19.99".into(), None)));
        assert_eq!(parse_price("19,99 EUR"), Some(("19.99".into(), Some("EUR".into()))));
        assert_eq!(parse_price("1,299"), Some(("1299".into(), None)));
        assert_eq!(parse_price("from 10"), None);
    }

    #[test]
    fn checks_gtin_digits() {
        let mut out = Out::default();
        check_gtin("4006381333931", "p", &mut out);
        assert!(out.findings.is_empty());
        check_gtin("4006381333932", "p", &mut out);
        assert_eq!(out.findings.len(), 1);
    }

    #[test]
    fn explains_syntax_errors_and_repairs_them() {
        let r = report(&["{\n  \"@context\": \"https://schema.org\",\n  \"@type\": \"Organization\",\n  \"name\": \"Shop\",\n}"]);
        assert_eq!(r.syntax.len(), 1);
        assert!(r.syntax[0].message.contains("comma"));
        assert!(r.syntax[0].repaired.is_some());
        assert_eq!(r.items.len(), 1, "the repaired block is still analysed");
    }

    #[test]
    fn finds_product_problems_and_fixes_them() {
        let r = report(&[r#"{"@context":"http://schema.org","@type":"product","name":"Runner X running shoe","image":"/img/x.jpg",
            "offers":{"@type":"Offer","price":"89,90 €","availability":"in stock"},
            "aggregateRating":{"@type":"AggregateRating","ratingValue":"4,5","reviewCount":0}}"#]);
        let item = &r.items[0];
        assert_eq!(item.types, vec!["Product"]);
        let text: Vec<String> = item.findings.iter().map(|f| format!("{} {}", f.path, f.message)).collect();
        let has = |s: &str| text.iter().any(|t| t.contains(s));
        assert!(has("case-sensitive"), "{text:#?}");
        assert!(has("relative URL"), "{text:#?}");
        assert!(has("isn't a plain number"), "{text:#?}");
        assert!(has("allowed values"), "{text:#?}");
        assert!(has("reviewCount is 0"), "{text:#?}");
        let (fixed, _) = r.fixed[0].as_ref().unwrap();
        assert!(fixed.contains("\"price\": \"89.90\""), "{fixed}");
        assert!(fixed.contains("\"priceCurrency\": \"EUR\""), "{fixed}");
        assert!(fixed.contains("https://schema.org/InStock"), "{fixed}");
        assert!(fixed.contains("https://shop.example.org/img/x.jpg"), "{fixed}");
        assert!(fixed.contains("\"@type\": \"Product\""), "{fixed}");
        assert_eq!(item.status, Status::Blocked);
    }

    #[test]
    fn checks_breadcrumbs_and_references() {
        let r = report(&[r##"{"@context":"https://schema.org","@graph":[
            {"@type":"BreadcrumbList","itemListElement":[
                {"@type":"ListItem","position":1,"name":"Home","item":"https://shop.example.org/"},
                {"@type":"ListItem","position":3,"name":"Shoes"},
                {"@type":"ListItem","position":4,"name":"Runner X"}]},
            {"@type":"WebPage","url":"https://shop.example.org/shoes/runner-x/","publisher":{"@id":"https://shop.example.org/#org"}}]}"##]);
        let all: Vec<String> = r.items.iter().flat_map(|i| i.findings.iter()).chain(r.page.iter()).map(|f| f.message.clone()).collect();
        assert!(all.iter().any(|m| m.contains("Positions are 1, 3, 4")), "{all:#?}");
        assert!(all.iter().any(|m| m.contains("no item")), "{all:#?}");
        assert!(all.iter().any(|m| m.contains("defined nowhere")), "{all:#?}");
    }

    #[test]
    fn suggests_missing_markup() {
        crate::i18n::set(crate::i18n::Lang::English);
        let r = analyze(&json!({
            "url": "https://shop.example.org/",
            "title": "Shop – Running gear",
            "jsonLd": { "blocks": [], "page": { "ogSiteName": "Shop", "icon": "https://shop.example.org/icon.png" } },
        }));
        let titles: Vec<&str> = r.suggestions.iter().map(|s| s.title.as_str()).collect();
        assert_eq!(titles, vec!["Organization", "WebSite"]);
        assert!(r.suggestions[0].json.contains("\"name\": \"Shop\""));
    }

    #[test]
    fn vocabulary_is_sorted_and_known() {
        assert!(vocab::TYPES.windows(2).all(|w| w[0].0 < w[1].0));
        assert!(vocab::PROPERTIES.windows(2).all(|w| w[0].0 < w[1].0));
        assert!(is_type("CommentAction") && is_type("LocalBusiness") && !is_type("InStock"));
        assert!(lineage("Restaurant").contains(&"LocalBusiness") && lineage("Restaurant").contains(&"Thing"));
        assert!(defined_on("servesCuisine", &["Restaurant".into()]));
        assert!(!defined_on("servesCuisine", &["Product".into()]));
    }

    #[test]
    fn merges_nodes_by_id_and_quietens_lists() {
        let r = report(&[
            r#"{"@context":"https://schema.org","@type":"Recipe","@id":"https://shop.example.org/r#recipe","name":"Pancakes","image":"https://shop.example.org/p.jpg"}"#,
            r#"{"@context":"https://schema.org","@id":"https://shop.example.org/r#recipe","aggregateRating":{"@type":"AggregateRating","ratingValue":4,"reviewCount":9}}"#,
            r#"{"@context":"https://schema.org","@type":"ItemList","itemListElement":[
                {"@type":"ListItem","position":1,"item":{"@type":"Product","name":"A","offers":{"@type":"Offer","price":"1","priceCurrency":"EUR"}}},
                {"@type":"ListItem","position":2,"item":{"@type":"Product","name":"B","offers":{"@type":"Offer","price":"x","priceCurrency":"EUR"}}},
                {"@type":"ListItem","position":3,"item":{"@type":"Product","name":"C","offers":{"@type":"Offer","price":"y","priceCurrency":"EUR"}}}]}"#,
        ]);
        let recipe = &r.items[0];
        assert!(!recipe.findings.iter().any(|f| f.message.contains("aggregateRating")), "{:#?}", recipe.findings);
        assert_eq!(r.items[1].status_note, "Adds properties to the Recipe in block 1 (same @id).");
        let list = &r.items[2];
        assert!(!list.findings.iter().any(|f| f.message.contains("recommended")), "{:#?}", list.findings);
        assert_eq!(list.findings.iter().filter(|f| f.message.contains("isn't a number")).count(), 2, "different values stay apart: {:#?}", list.findings);
    }

    #[test]
    fn flags_duplicate_keys() {
        assert_eq!(duplicate_keys("{\"a\":1,\n\"b\":{\"a\":2},\n\"a\":3}"), vec![("a".to_string(), 3)]);
    }
}
#[cfg(test)]
mod dump {
    #[test]
    #[ignore]
    fn dump_page() {
        use crate::fetch::html::Doc;
        crate::i18n::set(crate::i18n::Lang::English);
        let html = std::fs::read_to_string(std::env::var("LD_PAGE").unwrap()).unwrap();
        let url = std::env::var("LD_URL").unwrap_or_else(|_| "https://shop.example.org/shoes/runner/".into());
        let d = Doc::parse(&html);
        let blocks: Vec<serde_json::Value> = d.tagged(&["script"]).filter(|&s| d.attr(s, "type").is_some_and(|t| t.eq_ignore_ascii_case("application/ld+json"))).map(|s| serde_json::json!({ "text": d.text_content(s) })).collect();
        let title = d.first("title").map(|t| d.text_content(t)).unwrap_or_default();
        let h1: Vec<String> = d.tagged(&["h1"]).map(|h| d.text_content(h).trim().to_string()).collect();
        let text = d.inner_text(d.first("body").unwrap_or(0)).split_whitespace().collect::<Vec<_>>().join(" ");
        let r = super::analyze(&serde_json::json!({ "url": url, "title": title.trim(), "h1": h1, "jsonLd": { "blocks": blocks, "page": { "text": text } } }));
        println!("{}", r.text(&url));
    }
}
