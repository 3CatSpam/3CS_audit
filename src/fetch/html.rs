//! A small, forgiving HTML parser: just enough tree for the static audit.
//! Handles raw-text elements (script/style), void elements, entities and the common implied
//! end tags (p, li, td…). It's not a spec-complete HTML5 parser, and doesn't need to be:
//! every measurement here only needs tags, attributes, ancestry and text.

#[derive(Debug)]
pub struct El {
    pub tag: String,
    pub attrs: Vec<(String, String)>,
    pub parent: usize,
    pub kids: Vec<Kid>,
    /// Inside <head>, or before any body content when the page has no <head> tag.
    pub in_head: bool,
}

#[derive(Debug)]
pub enum Kid {
    El(usize),
    Text(String),
}

/// Element 0 is the document; every other element follows in document's order.
pub struct Doc {
    pub els: Vec<El>,
}

const VOID: &[&str] = &[
    "area", "base", "br", "col", "embed", "hr", "img", "input", "keygen", "link", "meta", "param", "source", "track", "wbr",
];
const RAW: &[&str] = &["script", "style", "xmp", "iframe", "noembed", "noframes"];
const RCDATA: &[&str] = &["title", "textarea"];
/// Start tags that close an open <p>.
const CLOSES_P: &[&str] = &[
    "address", "article", "aside", "blockquote", "details", "dialog", "div", "dl", "fieldset", "figcaption", "figure",
    "footer", "form", "h1", "h2", "h3", "h4", "h5", "h6", "header", "hgroup", "hr", "main", "menu", "nav", "ol", "p",
    "pre", "section", "table", "ul",
];
const HEAD_TAGS: &[&str] = &["html", "head", "meta", "link", "script", "style", "title", "base", "noscript", "template"];

impl Doc {
    pub fn parse(src: &str) -> Doc {
        let mut b = Builder { els: vec![El { tag: "#document".into(), attrs: vec![], parent: 0, kids: vec![], in_head: false }], stack: vec![0], has_head_tag: false, body_started: false };
        b.has_head_tag = find_ci(src, "<head").is_some_and(|i| src[i + 5..].starts_with(['>', ' ', '\t', '\n', '\r']));
        let bytes = src.as_bytes();
        let mut i = 0;
        let mut text_start = 0;
        while i < bytes.len() {
            if bytes[i] != b'<' {
                i += 1;
                continue;
            }
            let rest = &src[i..];
            let kind = rest.as_bytes().get(1).copied().unwrap_or(0);
            let tag_end = if rest.starts_with("<!--") {
                Some(rest.find("-->").map(|e| e + 3).unwrap_or(rest.len()))
            } else if kind == b'!' || kind == b'?' {
                Some(rest.find('>').map(|e| e + 1).unwrap_or(rest.len()))
            } else if kind == b'/' && rest.as_bytes().get(2).is_some_and(u8::is_ascii_alphabetic) {
                Some(rest.find('>').map(|e| e + 1).unwrap_or(rest.len()))
            } else if kind.is_ascii_alphabetic() {
                tag_close(rest)
            } else {
                None
            };
            let Some(len) = tag_end else {
                i += 1;
                continue;
            };
            b.text(&src[text_start..i]);
            let token = &rest[..len];
            i += len;
            if token.starts_with("<!") || token.starts_with("<?") {
                // comment / doctype
            } else if let Some(name) = token.strip_prefix("</") {
                let name = name.trim_end_matches('>').split(|c: char| c.is_whitespace() || c == '/').next().unwrap_or("").to_ascii_lowercase();
                b.end(&name);
            } else {
                let (name, attrs, self_closing) = parse_start(token);
                let raw = RAW.contains(&name.as_str());
                let rcdata = RCDATA.contains(&name.as_str());
                let id = b.start(name.clone(), attrs);
                if raw || rcdata {
                    // Everything up to the matching end tag is text.
                    let close = format!("</{name}");
                    let end = find_ci(&src[i..], &close).map(|e| i + e).unwrap_or(src.len());
                    let body = &src[i..end];
                    if !body.is_empty() {
                        b.els[id].kids.push(Kid::Text(if raw { body.to_string() } else { decode(body) }));
                    }
                    i = src[end..].find('>').map(|e| end + e + 1).unwrap_or(src.len());
                    b.pop_to(id);
                } else if self_closing || VOID.contains(&name.as_str()) {
                    b.pop_to(id);
                }
            }
            text_start = i;
        }
        b.text(&src[text_start.min(src.len())..]);
        Doc { els: b.els }
    }

    pub fn attr(&self, id: usize, name: &str) -> Option<&str> {
        self.els[id].attrs.iter().find(|(k, _)| k == name).map(|(_, v)| v.as_str())
    }
    pub fn has(&self, id: usize, name: &str) -> bool {
        self.attr(id, name).is_some()
    }
    /// Non-empty, trimmed attribute value.
    pub fn val(&self, id: usize, name: &str) -> Option<&str> {
        self.attr(id, name).map(str::trim).filter(|v| !v.is_empty())
    }
    pub fn is(&self, id: usize, tags: &[&str]) -> bool {
        tags.contains(&self.els[id].tag.as_str())
    }
    pub fn role(&self, id: usize) -> &str {
        self.attr(id, "role").map(str::trim).unwrap_or("")
    }
    /// Every element in document order.
    pub fn all(&self) -> impl Iterator<Item = usize> + '_ {
        1..self.els.len()
    }
    pub fn tagged<'a>(&'a self, tags: &'a [&'a str]) -> impl Iterator<Item = usize> + 'a {
        self.all().filter(move |&e| self.is(e, tags))
    }
    pub fn first(&self, tag: &str) -> Option<usize> {
        self.all().find(|&e| self.els[e].tag == tag)
    }
    pub fn ancestors(&self, id: usize) -> impl Iterator<Item = usize> + '_ {
        let mut cur = id;
        std::iter::from_fn(move || {
            if cur == 0 {
                return None;
            }
            cur = self.els[cur].parent;
            (cur != 0).then_some(cur)
        })
    }
    pub fn closest(&self, id: usize, pred: impl Fn(usize) -> bool) -> Option<usize> {
        std::iter::once(id).chain(self.ancestors(id)).find(|&e| pred(e))
    }
    pub fn descendants(&self, id: usize) -> Vec<usize> {
        let mut out = Vec::new();
        let mut todo: Vec<usize> = self.els[id].kids.iter().rev().filter_map(|k| if let Kid::El(e) = k { Some(*e) } else { None }).collect();
        while let Some(e) = todo.pop() {
            out.push(e);
            todo.extend(self.els[e].kids.iter().rev().filter_map(|k| if let Kid::El(c) = k { Some(*c) } else { None }));
        }
        out
    }
    pub fn has_descendant(&self, id: usize, pred: impl Fn(usize) -> bool) -> bool {
        self.descendants(id).into_iter().any(pred)
    }
    /// Copies the visible part of `other` (its body, plus its stylesheets and external
    /// scripts) under `parent`. Addresses are made absolute with `base`, `other`'s own.
    pub fn graft(&mut self, parent: usize, other: &Doc, base: &url::Url) {
        for e in other.all().filter(|&e| other.els[e].in_head) {
            if other.is(e, &["style", "link"]) || (other.is(e, &["script"]) && other.has(e, "src")) {
                self.copy(parent, other, e, base);
            }
        }
        self.copy_kids(parent, other, other.first("body").or(other.first("html")).unwrap_or(0), base);
    }
    fn copy_kids(&mut self, parent: usize, other: &Doc, from: usize, base: &url::Url) {
        for kid in &other.els[from].kids {
            match kid {
                Kid::Text(t) => self.els[parent].kids.push(Kid::Text(t.clone())),
                Kid::El(e) if other.els[*e].in_head || other.is(*e, &["head"]) => {}
                Kid::El(e) => self.copy(parent, other, *e, base),
            }
        }
    }
    fn copy(&mut self, parent: usize, other: &Doc, e: usize, base: &url::Url) {
        let mut attrs = other.els[e].attrs.clone();
        for (k, v) in &mut attrs {
            if matches!(k.as_str(), "href" | "src" | "action")
                && !v.trim().is_empty()
                && !v.trim().starts_with('#')
                && let Ok(u) = base.join(v.trim())
            {
                *v = u.to_string();
            }
        }
        let id = self.els.len();
        self.els.push(El { tag: other.els[e].tag.clone(), attrs, parent, kids: vec![], in_head: false });
        self.els[parent].kids.push(Kid::El(id));
        self.copy_kids(id, other, e, base);
    }
    /// DOM `textContent`.
    pub fn text_content(&self, id: usize) -> String {
        let mut out = String::new();
        self.collect_text(id, false, &mut out);
        out
    }
    /// Close to `innerText`: skips script, style, templates and `hidden` subtrees.
    pub fn inner_text(&self, id: usize) -> String {
        let mut out = String::new();
        self.collect_text(id, true, &mut out);
        out
    }
    fn collect_text(&self, id: usize, visible: bool, out: &mut String) {
        for kid in &self.els[id].kids {
            match kid {
                Kid::Text(t) => out.push_str(t),
                Kid::El(e) => {
                    let el = &self.els[*e];
                    if visible && (matches!(el.tag.as_str(), "script" | "style" | "noscript" | "template" | "head" | "title") || self.has(*e, "hidden")) {
                        continue;
                    }
                    if visible && matches!(el.tag.as_str(), "br" | "p" | "div" | "li" | "td" | "th" | "tr" | "h1" | "h2" | "h3" | "h4" | "h5" | "h6" | "section" | "article") {
                        out.push('\n');
                    }
                    self.collect_text(*e, visible, out);
                    if visible && !matches!(el.tag.as_str(), "a" | "span" | "b" | "i" | "em" | "strong" | "code" | "small" | "label" | "abbr" | "sup" | "sub" | "mark") {
                        out.push(' ');
                    }
                }
            }
        }
    }
}

struct Builder {
    els: Vec<El>,
    stack: Vec<usize>,
    has_head_tag: bool,
    body_started: bool,
}

impl Builder {
    fn cur(&self) -> usize {
        *self.stack.last().unwrap_or(&0)
    }
    fn open(&self, tags: &[&str]) -> Option<usize> {
        self.stack.iter().rposition(|&e| tags.contains(&self.els[e].tag.as_str()))
    }
    fn text(&mut self, raw: &str) {
        if raw.is_empty() {
            return;
        }
        if !raw.trim().is_empty() {
            self.body_started = true;
        }
        let cur = self.cur();
        self.els[cur].kids.push(Kid::Text(decode(raw)));
    }
    fn start(&mut self, tag: String, attrs: Vec<(String, String)>) -> usize {
        // Implied end tags.
        let close_within = |b: &Self, target: &[&str], scope: &[&str]| -> Option<usize> {
            for (pos, &e) in b.stack.iter().enumerate().rev() {
                let t = b.els[e].tag.as_str();
                if target.contains(&t) {
                    return Some(pos);
                }
                if scope.contains(&t) {
                    return None;
                }
            }
            None
        };
        let t = tag.as_str();
        let cut = if CLOSES_P.contains(&t) {
            close_within(self, &["p"], &["button", "table", "td", "th", "div", "section", "article", "li", "body", "html"])
        } else if t == "li" {
            close_within(self, &["li"], &["ul", "ol", "menu"])
        } else if t == "dt" || t == "dd" {
            close_within(self, &["dt", "dd"], &["dl"])
        } else if t == "option" {
            close_within(self, &["option"], &["select", "datalist"])
        } else if t == "tr" {
            close_within(self, &["tr"], &["table", "tbody", "thead", "tfoot"])
        } else if t == "td" || t == "th" {
            close_within(self, &["td", "th"], &["tr", "table"])
        } else if matches!(t, "tbody" | "thead" | "tfoot") {
            close_within(self, &["tbody", "thead", "tfoot"], &["table"])
        } else if t == "body" {
            self.open(&["head"])
        } else {
            None
        };
        if let Some(pos) = cut {
            self.stack.truncate(pos);
        }
        if !HEAD_TAGS.contains(&t) && t != "body" {
            self.body_started = true;
        }
        if t == "body" {
            self.body_started = true;
        }
        let parent = self.cur();
        let in_head = self.open(&["head"]).is_some() || (!self.has_head_tag && !self.body_started);
        let id = self.els.len();
        self.els.push(El { tag, attrs, parent, kids: vec![], in_head });
        self.els[parent].kids.push(Kid::El(id));
        self.stack.push(id);
        id
    }
    fn end(&mut self, tag: &str) {
        if let Some(pos) = self.open(&[tag]) {
            self.stack.truncate(pos);
        }
    }
    fn pop_to(&mut self, id: usize) {
        if let Some(pos) = self.stack.iter().rposition(|&e| e == id) {
            self.stack.truncate(pos);
        }
    }
}

/// Length of a start tag beginning at `s[0] == '<'`, honouring quoted attribute values.
fn tag_close(s: &str) -> Option<usize> {
    let b = s.as_bytes();
    let mut quote = 0u8;
    for (i, &c) in b.iter().enumerate().skip(1) {
        if quote != 0 {
            if c == quote {
                quote = 0;
            }
        } else if c == b'"' || c == b'\'' {
            // Quotes only open a value right after `=` (possibly with spaces).
            let before = s[..i].trim_end();
            if before.ends_with('=') {
                quote = c;
            }
        } else if c == b'>' {
            return Some(i + 1);
        }
    }
    None
}

fn parse_start(token: &str) -> (String, Vec<(String, String)>, bool) {
    let inner = token.trim_start_matches('<').trim_end_matches('>');
    let self_closing = inner.ends_with('/');
    let inner = inner.trim_end_matches('/');
    let name_end = inner.find(|c: char| c.is_whitespace() || c == '/').unwrap_or(inner.len());
    let name = inner[..name_end].to_ascii_lowercase();
    let mut attrs: Vec<(String, String)> = Vec::new();
    let s = &inner[name_end..];
    let b = s.as_bytes();
    let mut i = 0;
    while i < b.len() {
        while i < b.len() && (b[i].is_ascii_whitespace() || b[i] == b'/') {
            i += 1;
        }
        let start = i;
        while i < b.len() && !b[i].is_ascii_whitespace() && b[i] != b'=' && b[i] != b'/' {
            i += 1;
        }
        if start == i {
            i += 1;
            continue;
        }
        let key = s[start..i].to_ascii_lowercase();
        while i < b.len() && b[i].is_ascii_whitespace() {
            i += 1;
        }
        let mut value = String::new();
        if i < b.len() && b[i] == b'=' {
            i += 1;
            while i < b.len() && b[i].is_ascii_whitespace() {
                i += 1;
            }
            if i < b.len() && (b[i] == b'"' || b[i] == b'\'') {
                let q = b[i];
                let vs = i + 1;
                i = vs;
                while i < b.len() && b[i] != q {
                    i += 1;
                }
                value = decode(&s[vs..i.min(s.len())]);
                i += 1;
            } else {
                let vs = i;
                while i < b.len() && !b[i].is_ascii_whitespace() {
                    i += 1;
                }
                value = decode(&s[vs..i]);
            }
        }
        // The first occurrence wins, as in browsers.
        if !attrs.iter().any(|(k, _)| *k == key) {
            attrs.push((key, value));
        }
    }
    (name, attrs, self_closing)
}

fn find_ci(hay: &str, needle: &str) -> Option<usize> {
    let h = hay.as_bytes();
    let n = needle.as_bytes();
    if n.len() > h.len() {
        return None;
    }
    (0..=h.len() - n.len()).find(|&i| h[i..i + n.len()].eq_ignore_ascii_case(n))
}

/// Decodes character references: numeric ones and the named ones pages actually use.
pub fn decode(s: &str) -> String {
    if !s.contains('&') {
        return s.to_string();
    }
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(p) = rest.find('&') {
        out.push_str(&rest[..p]);
        rest = &rest[p..];
        let end = rest[1..].find(|c: char| !(c.is_ascii_alphanumeric() || c == '#')).map(|e| e + 1).unwrap_or(rest.len());
        let name = &rest[1..end];
        let consumed = end + usize::from(rest[end..].starts_with(';'));
        let ch: Option<String> = if let Some(num) = name.strip_prefix('#') {
            let code = if let Some(hex) = num.strip_prefix(['x', 'X']) { u32::from_str_radix(hex, 16).ok() } else { num.parse().ok() };
            code.and_then(char::from_u32).map(String::from)
        } else {
            match name {
                "amp" => Some("&"),
                "lt" => Some("<"),
                "gt" => Some(">"),
                "quot" => Some("\""),
                "apos" => Some("'"),
                "nbsp" => Some("\u{a0}"),
                "eacute" => Some("é"),
                "egrave" => Some("è"),
                "ecirc" => Some("ê"),
                "agrave" => Some("à"),
                "acirc" => Some("â"),
                "ccedil" => Some("ç"),
                "ocirc" => Some("ô"),
                "ucirc" => Some("û"),
                "ugrave" => Some("ù"),
                "icirc" => Some("î"),
                "iuml" => Some("ï"),
                "euml" => Some("ë"),
                "rsquo" => Some("’"),
                "lsquo" => Some("‘"),
                "rdquo" => Some("”"),
                "ldquo" => Some("“"),
                "laquo" => Some("«"),
                "raquo" => Some("»"),
                "hellip" => Some("…"),
                "mdash" => Some("\u{2014}"),
                "ndash" => Some("–"),
                "copy" => Some("©"),
                "reg" => Some("®"),
                "trade" => Some("™"),
                "euro" => Some("€"),
                "middot" => Some("·"),
                "bull" => Some("•"),
                _ => None,
            }
            .map(String::from)
        };
        match ch {
            Some(c) if !name.is_empty() => {
                out.push_str(&c);
                rest = &rest[consumed..];
            }
            _ => {
                out.push('&');
                rest = &rest[1..];
            }
        }
    }
    out.push_str(rest);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builds_a_forgiving_tree() {
        let d = Doc::parse(
            "<!doctype html><html lang=en><head><title>A &amp; B</title><script>if (a<b) x='</div>';</script></head>\
             <body><nav><ul><li><a href=/a>One<li><a href='/b' title=\"x > y\">Two</a></ul></nav>\
             <p>Para<p>Next <img src=a.png alt=''> &eacute;t&#233;</body></html>",
        );
        let title = d.first("title").unwrap();
        assert_eq!(d.text_content(title), "A & B");
        let script = d.first("script").unwrap();
        assert!(d.els[script].in_head);
        assert!(d.text_content(script).contains("'</div>'"));
        let links: Vec<_> = d.tagged(&["a"]).collect();
        assert_eq!(links.len(), 2);
        assert_eq!(d.attr(links[1], "title"), Some("x > y"));
        assert!(links.iter().all(|&a| d.closest(a, |e| d.is(e, &["nav"])).is_some()));
        assert_eq!(d.tagged(&["li"]).count(), 2);
        let ps: Vec<_> = d.tagged(&["p"]).collect();
        assert_eq!(d.els[ps[1]].parent, d.els[ps[0]].parent, "a new <p> closes the open one");
        assert_eq!(d.attr(d.first("img").unwrap(), "alt"), Some(""));
        assert!(d.inner_text(d.first("body").unwrap()).contains("été"));
        assert_eq!(d.attr(d.first("html").unwrap(), "lang"), Some("en"));
    }
}
