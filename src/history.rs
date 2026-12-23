//! The audits the app keeps by itself (File ▸ Open Recent): their files, their total size,
//! when old ones are cleared, and whether a listed score still holds.

use std::{
    collections::HashSet,
    fs,
    io::{self, Write as _},
    path::{Path, PathBuf},
    time::Duration,
};

use serde_json::Value;
use sha2::{Digest, Sha256};

use crate::{
    evaluator::{self, Evaluation},
    net::VERSION,
};

/// A past audit, kept for File ▸ Open Recent.
#[derive(Clone, Debug, PartialEq)]
pub struct Recent {
    pub url: String,
    pub score: i64,
    /// Local copy of the audit, so it reopens offline.
    pub file: Option<PathBuf>,
    /// Size of `file` (0: no copy).
    pub bytes: u64,
    /// Unix seconds when the audit ran (0: unknown).
    pub at: u64,
    pub critical: usize,
    pub warnings: usize,
    /// Page load time, when the engine measured it.
    pub load_ms: Option<i64>,
    /// The app version the score was last checked with (`None`: before 0.6.5).
    pub scored_by: Option<String>,
    /// This version scores the audit differently from the score listed here.
    pub outdated: bool,
}

impl Recent {
    pub fn new(url: &str, file: Option<PathBuf>, audit: &Value, eval: &Evaluation, at: u64) -> Self {
        Self {
            url: url.to_string(),
            score: eval.score,
            bytes: file.as_deref().map_or(0, size_of),
            file,
            at,
            critical: eval.critical.len(),
            warnings: eval.warnings.len(),
            load_ms: evaluator::int(audit, "loadMS").filter(|&ms| ms > 0),
            scored_by: Some(VERSION.to_string()),
            outdated: false,
        }
    }

    /// After an app update: scores the saved copy again to see whether the listed score still
    /// holds. The listed score stays, marked as outdated, until the audit is opened or re-run.
    fn recheck(&mut self) {
        if self.scored_by.as_deref() == Some(VERSION) {
            return;
        }
        // Before 0.6.5 two addresses could share a file: it belongs to the last one saved.
        let copy = self.file.as_deref().and_then(read_copy).filter(|c| c.url == self.url);
        match copy {
            Some(c) => {
                let now = Recent::new(&self.url, self.file.clone(), &c.audit, &evaluator::evaluate(&c.audit), if self.at > 0 { self.at } else { c.at });
                *self = if now.score == self.score { now } else { Recent { score: self.score, critical: self.critical, warnings: self.warnings, outdated: true, ..now } };
            }
            None => {
                self.file = None;
                self.bytes = 0;
                self.scored_by = Some(VERSION.to_string());
                self.outdated = true;
            }
        }
    }
}

// ---- files --------------------------------------------------------------------------

struct Copy {
    url: String,
    at: u64,
    audit: Value,
}

fn read_copy(path: &Path) -> Option<Copy> {
    let mut doc: Value = serde_json::from_slice(&fs::read(path).ok()?).ok()?;
    let at = doc.get("savedAt").and_then(Value::as_u64).unwrap_or(0);
    let audit = doc.get_mut("audit")?.take();
    let url = audit.get("url")?.as_str().filter(|u| !u.is_empty())?.to_string();
    Some(Copy { url, at, audit })
}

/// Whether the saved audit in `path` is of `url`.
pub fn holds(path: &Path, url: &str) -> bool {
    read_copy(path).is_some_and(|c| c.url == url)
}

pub fn size_of(path: &Path) -> u64 {
    fs::metadata(path).map_or(0, |m| m.len())
}

/// The app's own copy of `url`'s audit. `stem` keeps the name readable; the hash of the whole
/// address keeps `/a/b` and `/a-b` (the same stem) apart.
pub fn copy_name(stem: &str, url: &str) -> String {
    let hash: String = Sha256::digest(url.as_bytes()).iter().take(8).map(|b| format!("{b:02x}")).collect();
    format!("{stem}-{hash}.3csaudit")
}

/// Replaces `path` in one step: an interrupted save leaves the previous file as it was.
pub fn write_atomic(path: &Path, contents: &[u8]) -> io::Result<()> {
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    // The process id: a second copy of the app may be saving the same file.
    let temp = path.with_file_name(format!(".{name}.{}.tmp", std::process::id()));
    let written = fs::File::create(&temp).and_then(|mut f| {
        f.write_all(contents)?;
        f.sync_all()
    });
    let done = written.and_then(|()| fs::rename(&temp, path));
    if done.is_err() {
        let _ = fs::remove_file(&temp);
    }
    done
}

/// The settings file (`Null` when there is none). One that can't be read is set aside as
/// `settings.damaged.json`, so saving the defaults doesn't erase what it still holds.
pub fn read_settings(path: &Path) -> Value {
    let Ok(bytes) = fs::read(path) else { return Value::Null };
    serde_json::from_slice(&bytes).ok().filter(Value::is_object).unwrap_or_else(|| {
        let _ = fs::rename(path, path.with_file_name("settings.damaged.json"));
        Value::Null
    })
}

/// Deletes `row`'s copy, unless another row uses it or it isn't one the app saved in `dir`.
pub fn delete_copy(row: &Recent, others: &[Recent], dir: &Path) {
    if let Some(file) = row.file.as_ref().filter(|f| f.starts_with(dir) && !others.iter().any(|o| o.file.as_ref() == Some(f))) {
        let _ = fs::remove_file(file);
    }
}

// ---- upkeep -------------------------------------------------------------------------

/// Goes through the list and the `dir` of saved audits: rechecks scores after an app update,
/// and lists again the saved audits no row shows (up to 0.6.4, only 12 rows were kept but
/// their files stayed). Reads files, so it runs in the background; see `merge`.
pub fn tidy(mut rows: Vec<Recent>, dir: &Path) -> Vec<Recent> {
    rows.iter_mut().for_each(Recent::recheck);
    let known: HashSet<PathBuf> = rows.iter().filter_map(|r| r.file.clone()).collect();
    for path in fs::read_dir(dir).into_iter().flatten().flatten().map(|e| e.path()) {
        match path.extension().and_then(|e| e.to_str()) {
            Some("3csaudit") if !known.contains(&path) => {}
            // Left by a save that was cut short; a recent one may still be in progress.
            Some("tmp") => {
                let age = fs::metadata(&path).and_then(|m| m.modified()).ok().and_then(|t| t.elapsed().ok());
                if age.is_some_and(|a| a > Duration::from_secs(3600)) {
                    let _ = fs::remove_file(&path);
                }
                continue;
            }
            _ => continue,
        }
        let Some(c) = read_copy(&path) else { continue };
        let found = Recent::new(&c.url, Some(path), &c.audit, &evaluator::evaluate(&c.audit), c.at);
        match rows.iter_mut().find(|r| r.url == found.url) {
            None => rows.push(found),
            // One audit per address: the row's own copy wins unless this one is newer.
            Some(row) if row.file.is_none() && found.at >= row.at || found.at > row.at => *row = found,
            Some(_) => {}
        }
    }
    newest_first(&mut rows);
    rows
}

/// Applies `tidied` (made from `before`) to `rows`, which may have changed since.
pub fn merge(rows: &mut Vec<Recent>, before: &[Recent], tidied: Vec<Recent>) {
    for new in tidied {
        let was = before.iter().find(|b| b.url == new.url);
        match rows.iter_mut().find(|r| r.url == new.url) {
            Some(row) if was == Some(&*row) => *row = new,
            // Audited or opened again meanwhile: that is more recent.
            Some(_) => {}
            // Removed meanwhile.
            None if was.is_some() => {}
            None if new.file.as_ref().is_some_and(|f| f.is_file()) => rows.push(new),
            None => {}
        }
    }
    newest_first(rows);
}

fn newest_first(rows: &mut [Recent]) {
    rows.sort_by_key(|r| std::cmp::Reverse(r.at));
}

/// When saved audits are cleared by themselves. `None`: never.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Limits {
    pub days: Option<u64>,
    pub megabytes: Option<u64>,
}

impl Limits {
    pub const DAYS: [Option<u64>; 4] = [Some(30), Some(90), Some(365), None];
    pub const MEGABYTES: [Option<u64>; 5] = [Some(100), Some(500), Some(1000), Some(5000), None];

    pub fn from_settings(v: &Value) -> Self {
        // A missing key is an older settings file; `null` is a choice.
        Self {
            days: v.get("historyDays").and_then(Value::as_u64),
            megabytes: v.get("historyMB").map_or(Some(1000), Value::as_u64),
        }
    }

    /// Takes the audits over the limits out of `rows` (newest first) and returns them.
    /// The size limit always leaves the newest one.
    pub fn expire(&self, rows: &mut Vec<Recent>, now: u64) -> Vec<Recent> {
        let mut gone = Vec::new();
        if let Some(days) = self.days {
            gone.extend(rows.extract_if(.., |r| r.at > 0 && now.saturating_sub(r.at) > days * 86_400));
        }
        if let Some(mb) = self.megabytes {
            while total_bytes(rows) > mb * 1_000_000 {
                let Some(oldest) = rows.iter().rposition(|r| r.bytes > 0).filter(|&i| i > 0) else { break };
                gone.push(rows.remove(oldest));
            }
        }
        gone
    }
}

pub fn total_bytes(rows: &[Recent]) -> u64 {
    rows.iter().map(|r| r.bytes).sum()
}

/// `128 MB`, counted like the Finder (1 MB = 1,000,000 bytes).
pub fn size_label(bytes: u64) -> String {
    let b = bytes as f64;
    match bytes {
        0..=999_999 => tf!("{:.0} KB", "{:.0} Ko", (b / 1e3).ceil()),
        1_000_000..=9_949_999 => tf!("{:.1} MB", "{:.1} Mo", b / 1e6),
        9_950_000..=999_499_999 => tf!("{:.0} MB", "{:.0} Mo", b / 1e6),
        _ => tf!("{:.1} GB", "{:.1} Go", b / 1e9),
    }
}

/// `34 saved audits · 128 MB`
pub fn summary(rows: &[Recent]) -> String {
    let n = rows.iter().filter(|r| r.bytes > 0).count();
    let size = size_label(total_bytes(rows));
    if n == 1 { tf!("1 saved audit · {size}", "1 audit enregistré · {size}") } else { tf!("{n} saved audits · {size}", "{n} audits enregistrés · {size}") }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    struct Dir(PathBuf);
    impl Dir {
        fn new(name: &str) -> Self {
            let dir = std::env::temp_dir().join(format!("3cs-history-{name}-{}", std::process::id()));
            let _ = fs::remove_dir_all(&dir);
            fs::create_dir_all(&dir).unwrap();
            Dir(dir)
        }
        fn save(&self, name: &str, url: &str, at: u64) -> PathBuf {
            let path = self.0.join(name);
            write_atomic(&path, json!({ "savedAt": at, "audit": { "url": url } }).to_string().as_bytes()).unwrap();
            path
        }
    }
    impl Drop for Dir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn row(url: &str, file: Option<PathBuf>, at: u64) -> Recent {
        let audit = json!({ "url": url });
        Recent::new(url, file, &audit, &evaluator::evaluate(&audit), at)
    }
    fn sized(url: &str, at: u64, mb: u64) -> Recent {
        Recent { bytes: mb * 1_000_000, ..row(url, None, at) }
    }
    fn urls(rows: &[Recent]) -> Vec<&str> {
        rows.iter().map(|r| r.url.as_str()).collect()
    }

    #[test]
    fn every_address_has_its_own_file() {
        let long = "x".repeat(90);
        let all = ["https://a.com/a/b", "https://a.com/a-b", "https://a.com/a?b", "http://www.a.com/a/b/", &format!("https://a.com/{long}1"), &format!("https://a.com/{long}2")];
        let names: HashSet<String> = all.iter().map(|u| copy_name("same", u)).collect();
        assert_eq!(names.len(), all.len());
        assert_eq!(copy_name("same", all[0]), copy_name("same", all[0]));
    }

    #[test]
    fn saving_replaces_the_file_and_leaves_nothing_behind() {
        let d = Dir::new("atomic");
        let path = d.0.join("settings.json");
        write_atomic(&path, b"{\"a\":1}").unwrap();
        write_atomic(&path, b"{\"a\":2}").unwrap();
        assert_eq!(read_settings(&path), json!({ "a": 2 }));
        assert_eq!(fs::read_dir(&d.0).unwrap().count(), 1);
        // A failed save (here, onto a folder) keeps what was there and cleans up.
        let folder = d.0.join("folder");
        fs::create_dir_all(folder.join("inside")).unwrap();
        assert!(write_atomic(&folder, b"x").is_err());
        assert!(folder.join("inside").is_dir());
        assert_eq!(fs::read_dir(&d.0).unwrap().count(), 2);
    }

    #[test]
    fn damaged_settings_are_set_aside() {
        let d = Dir::new("settings");
        let path = d.0.join("settings.json");
        assert_eq!(read_settings(&path), Value::Null);
        fs::write(&path, "{\"recent\": [{\"url\"").unwrap();
        assert_eq!(read_settings(&path), Value::Null);
        assert!(!path.exists());
        assert_eq!(fs::read_to_string(d.0.join("settings.damaged.json")).unwrap(), "{\"recent\": [{\"url\"");
    }

    #[test]
    fn unlisted_audits_come_back() {
        let d = Dir::new("orphans");
        let kept = d.save("kept", "https://kept.com/", 50);
        d.save("old.3csaudit", "https://old.com/", 10);
        d.save("new.3csaudit", "https://new.com/", 90);
        fs::write(d.0.join("junk.3csaudit"), "nope").unwrap();
        let rows = tidy(vec![row("https://kept.com/", Some(kept), 50)], &d.0);
        assert_eq!(urls(&rows), ["https://new.com/", "https://kept.com/", "https://old.com/"]);
        assert!(rows.iter().all(|r| r.bytes > 0 && !r.outdated));
    }

    #[test]
    fn a_shared_file_goes_to_the_address_it_holds() {
        let d = Dir::new("shared");
        let shared = d.save("a.com-a-b.3csaudit", "https://a.com/a-b", 20);
        let old = |url: &str, at| Recent { scored_by: None, ..row(url, Some(shared.clone()), at) };
        let before = vec![old("https://a.com/a-b", 20), old("https://a.com/a/b", 10)];
        // Removing one row must not take the other's file.
        delete_copy(&before[1], &before[..1], &d.0);
        assert!(shared.is_file());
        let rows = tidy(before, &d.0);
        assert_eq!((rows[0].file.as_ref(), rows[1].file.as_ref()), (Some(&shared), None));
        delete_copy(&rows[0], &rows[1..], &d.0);
        assert!(!shared.exists());
    }

    #[test]
    fn only_deletes_the_apps_own_copies() {
        let (d, mine) = (Dir::new("own"), Dir::new("elsewhere"));
        let file = mine.save("a.3csaudit", "https://a.com/", 1);
        delete_copy(&row("https://a.com/", Some(file.clone()), 1), &[], &d.0);
        assert!(file.is_file());
    }

    #[test]
    fn marks_scores_an_update_changed() {
        let d = Dir::new("outdated");
        let file = d.save("a.3csaudit", "https://a.com/", 5);
        let good = row("https://a.com/", Some(file), 5);
        let old = Recent { scored_by: Some("0.0.1".into()), ..good.clone() };
        assert_eq!(tidy(vec![old.clone()], &d.0), vec![good.clone()]);
        let changed = tidy(vec![Recent { score: good.score + 1, ..old.clone() }], &d.0);
        assert!(changed[0].outdated);
        assert_eq!(changed[0].score, good.score + 1);
        // Checked once per version, and still marked at the next launch.
        assert_eq!(tidy(changed.clone(), &d.0), changed);
        // Nothing to check the score against.
        assert!(tidy(vec![Recent { file: None, url: "https://b.com/".into(), ..old }], &d.0).iter().any(|r| r.url == "https://b.com/" && r.outdated));
    }

    #[test]
    fn merging_keeps_what_changed_meanwhile() {
        let d = Dir::new("merge");
        let orphan = row("https://orphan.com/", Some(d.save("o.3csaudit", "https://orphan.com/", 1)), 1);
        let gone = Recent { file: Some(d.0.join("missing")), ..row("https://gone.com/", None, 1) };
        let before = vec![row("https://a.com/", None, 3), row("https://b.com/", None, 2), row("https://c.com/", None, 1)];
        let mut tidied: Vec<Recent> = before.iter().map(|r| Recent { outdated: true, ..r.clone() }).collect();
        tidied.extend([orphan, gone]);
        // `a` was audited again and `c` removed.
        let mut rows = vec![row("https://a.com/", None, 9), before[1].clone()];
        merge(&mut rows, &before, tidied);
        assert_eq!(urls(&rows), ["https://a.com/", "https://b.com/", "https://orphan.com/"]);
        assert_eq!((rows[0].outdated, rows[1].outdated), (false, true));
    }

    #[test]
    fn limits_clear_the_oldest() {
        const DAY: u64 = 86_400;
        let now = 1000 * DAY;
        let all = || vec![sized("new", now, 80), sized("mid", now - 40 * DAY, 80), sized("old", now - 100 * DAY, 80), sized("undated", 0, 1)];
        let run = |days, megabytes| {
            let mut rows = all();
            let gone = Limits { days, megabytes }.expire(&mut rows, now);
            assert_eq!(rows.len() + gone.len(), 4);
            urls(&rows).join(" ")
        };
        assert_eq!(run(None, None), "new mid old undated");
        assert_eq!(run(Some(90), None), "new mid undated");
        assert_eq!(run(Some(30), None), "new undated");
        assert_eq!(run(None, Some(200)), "new mid");
        assert_eq!(run(None, Some(10)), "new");
    }

    #[test]
    fn limits_from_settings() {
        assert_eq!(Limits::from_settings(&json!({})), Limits { days: None, megabytes: Some(1000) });
        assert_eq!(Limits::from_settings(&json!({ "historyDays": 30, "historyMB": null })), Limits { days: Some(30), megabytes: None });
    }
}
