//! Updates from the app's GitHub releases.
//!
//! The only request this makes is to GitHub, and only when the user checks for updates (or
//! turned on "Check Automatically"). A release must attach the platform asset below; its
//! SHA-256 (from GitHub's asset `digest`) is verified before anything is replaced.
//!
//! Release layout: tag `v1.2.3` (semver), assets `3CS-Audit-macOS.dmg` (the installer disk
//! image, see dmg.sh) and `3CS-Audit-Windows.exe`. `.github/workflows/release.yml` builds
//! exactly these. Releases up to 0.6.0 shipped a zipped .app, which still installs.

use std::{
    io::Read as _,
    path::{Path, PathBuf},
    time::Duration,
};

use serde_json::Value;
use sha2::{Digest, Sha256};

use crate::net::{VERSION, agent};

/// `owner/repo`. Override at build time with `THREECS_AUDIT_REPO=owner/repo cargo build`.
pub const REPO: &str = match option_env!("THREECS_AUDIT_REPO") {
    Some(r) => r,
    None => "3CatSpam/3CS_audit",
};

#[cfg(target_os = "macos")]
pub const ASSET: &str = "3CS-Audit-macOS.dmg";
#[cfg(not(target_os = "macos"))]
pub const ASSET: &str = "3CS-Audit-Windows.exe";

#[derive(Clone, Debug)]
pub struct Release {
    pub version: semver::Version,
    pub notes: String,
    pub page: String,
    pub asset_url: String,
    /// The matched asset's file name (its extension says how to unpack it).
    pub asset_name: String,
    pub size: u64,
    /// Lowercase hex SHA-256, when GitHub provides it.
    pub sha256: Option<String>,
}

/// `v1.2.3`, `1.2.3`, and the short `v1.2` / `v1` forms (missing parts count as 0).
fn parse_version(tag: &str) -> Option<semver::Version> {
    let t = tag.trim().trim_start_matches(['v', 'V']);
    semver::Version::parse(t).ok().or_else(|| {
        let parts: Vec<u64> = t.split('.').map(|p| p.parse().ok()).collect::<Option<_>>()?;
        match parts[..] {
            [major] => Some(semver::Version::new(major, 0, 0)),
            [major, minor] => Some(semver::Version::new(major, minor, 0)),
            _ => None,
        }
    })
}

/// Hand-uploaded assets keep their file name, except that GitHub turns spaces into dots.
#[cfg(target_os = "macos")]
const ASSET_ALIASES: &[&str] = &[ASSET, "3CS-Audit-macOS.zip", "3CS.Audit.app.zip", "3CS-Audit.app.zip"];
#[cfg(not(target_os = "macos"))]
const ASSET_ALIASES: &[&str] = &[ASSET, "3CS.Audit.exe", "3CS-Audit.exe", "threecs-audit.exe"];

/// The newest release if it's newer than this build; `Ok(None)` when up to date.
pub fn check() -> Result<Option<Release>, String> {
    let url = format!("https://api.github.com/repos/{REPO}/releases/latest");
    let mut resp = agent(Duration::from_secs(15))
        .get(&url)
        .header("Accept", "application/vnd.github+json")
        .header("X-GitHub-Api-Version", "2022-11-28")
        .call()
        .map_err(|e| tf!("Couldn't reach GitHub: {e}", "Impossible de joindre GitHub : {e}"))?;
    match resp.status().as_u16() {
        200 => {}
        404 => return Err(tf!("No published releases yet at github.com/{REPO}.", "Aucune version publiée pour l'instant sur github.com/{REPO}.")),
        403 | 429 => return Err(t!("GitHub's rate limit was hit; try again in a while.", "Limite de requêtes GitHub atteinte ; réessayez plus tard.").into()),
        s => return Err(tf!("GitHub answered with status {s}.", "GitHub a répondu avec le statut {s}.")),
    }
    let body = resp.body_mut().read_to_string().map_err(|e| e.to_string())?;
    let v: Value = serde_json::from_str(&body).map_err(|e| tf!("Unreadable release info: {e}", "Informations de version illisibles : {e}"))?;
    parse_release(&v)
}

fn parse_release(v: &Value) -> Result<Option<Release>, String> {
    let tag = v["tag_name"].as_str().unwrap_or("");
    let latest = parse_version(tag).ok_or_else(|| tf!("The latest release tag ({tag}) isn't a version number.", "La dernière version publiée ({tag}) n'a pas un numéro de version valide."))?;
    let current = parse_version(VERSION).expect("Cargo version is semver");
    if latest <= current || v["draft"].as_bool() == Some(true) || v["prerelease"].as_bool() == Some(true) {
        return Ok(None);
    }
    let asset = v["assets"]
        .as_array()
        .and_then(|a| ASSET_ALIASES.iter().find_map(|name| a.iter().find(|a| a["name"].as_str() == Some(name))))
        .ok_or_else(|| tf!("Version {latest} is out, but it has no {ASSET} download yet.", "La version {latest} est sortie, mais n'a pas encore de téléchargement {ASSET}."))?;
    Ok(Some(Release {
        version: latest,
        notes: v["body"].as_str().unwrap_or("").trim().to_string(),
        page: v["html_url"].as_str().unwrap_or("").to_string(),
        asset_url: asset["browser_download_url"].as_str().unwrap_or("").to_string(),
        asset_name: asset["name"].as_str().unwrap_or(ASSET).to_string(),
        size: asset["size"].as_u64().unwrap_or(0),
        sha256: asset["digest"].as_str().and_then(|d| d.strip_prefix("sha256:")).map(str::to_lowercase),
    }))
}

fn download(rel: &Release, to: &Path) -> Result<(), String> {
    if !rel.asset_url.starts_with("https://github.com/") && !rel.asset_url.starts_with("https://objects.githubusercontent.com/") {
        return Err(t!("The download isn't hosted on GitHub; refusing it.", "Le téléchargement n'est pas hébergé sur GitHub ; il est refusé.").into());
    }
    let mut resp = agent(Duration::from_secs(600)).get(&rel.asset_url).call().map_err(|e| tf!("Download failed: {e}", "Échec du téléchargement : {e}"))?;
    if resp.status().as_u16() != 200 {
        return Err(tf!("Download failed (status {}).", "Échec du téléchargement (statut {}).", resp.status().as_u16()));
    }
    let mut bytes = Vec::with_capacity(rel.size as usize);
    resp.body_mut()
        .with_config()
        .limit(500 << 20)
        .reader()
        .read_to_end(&mut bytes)
        .map_err(|e| tf!("Download failed: {e}", "Échec du téléchargement : {e}"))?;
    if rel.size > 0 && bytes.len() as u64 != rel.size {
        return Err(t!("The download is incomplete.", "Le téléchargement est incomplet.").into());
    }
    if let Some(expected) = &rel.sha256 {
        let actual: String = Sha256::digest(&bytes).iter().map(|b| format!("{b:02x}")).collect();
        if &actual != expected {
            return Err(t!("The download doesn't match the release's checksum; nothing was changed.", "Le téléchargement ne correspond pas à la somme de contrôle de la version ; rien n'a été modifié.").into());
        }
    }
    std::fs::write(to, bytes).map_err(|e| tf!("Couldn't save the update: {e}", "Impossible d'enregistrer la mise à jour : {e}"))
}

/// What gets replaced: the .app bundle on macOS, the .exe on Windows.
pub fn install_target() -> Result<PathBuf, String> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let exe = exe.canonicalize().unwrap_or(exe);
    #[cfg(target_os = "macos")]
    {
        // …/3CS Audit.app/Contents/MacOS/3CS Audit
        let bundle = exe.ancestors().nth(3).map(Path::to_path_buf).filter(|p| p.extension().is_some_and(|e| e == "app"));
        bundle.ok_or_else(|| t!("This copy isn't running from a .app bundle (a development build), so it can't update itself.", "Cette copie ne tourne pas depuis un paquet .app (version de développement) : elle ne peut pas se mettre à jour.").into())
    }
    #[cfg(not(target_os = "macos"))]
    Ok(exe)
}

/// Downloads, verifies and swaps in the new version. Returns what to relaunch.
pub fn install(rel: &Release) -> Result<PathBuf, String> {
    let target = install_target()?;
    let dir = target.parent().ok_or(t!("Unknown install folder", "Dossier d'installation inconnu"))?.to_path_buf();
    let stage = dir.join(format!(".3cs-audit-update-{}", rel.version));
    let _ = std::fs::remove_dir_all(&stage);
    std::fs::create_dir_all(&stage).map_err(|e| tf!("Can't write to {}: {e}", "Impossible d'écrire dans {} : {e}", dir.display()))?;
    let result = install_staged(rel, &target, &stage);
    let _ = std::fs::remove_dir_all(&stage);
    result.map(|()| target)
}

#[cfg(target_os = "macos")]
fn install_staged(rel: &Release, bundle: &Path, stage: &Path) -> Result<(), String> {
    let file = stage.join(&rel.asset_name);
    download(rel, &file)?;
    let out = stage.join("unpacked");
    let ok = if rel.asset_name.ends_with(".dmg") { copy_from_dmg(&file, &stage.join("mount"), &out) } else { unzip(&file, &out) };
    if !ok {
        return Err(t!("Couldn't unpack the update.", "Impossible de décompresser la mise à jour.").into());
    }
    let new_app = std::fs::read_dir(&out)
        .map_err(|e| e.to_string())?
        .filter_map(Result::ok)
        .map(|e| e.path())
        .find(|p| p.extension().is_some_and(|e| e == "app"))
        .ok_or(t!("The update doesn't contain an app.", "La mise à jour ne contient pas d'application."))?;
    let old = stage.join("previous.app");
    std::fs::rename(bundle, &old).map_err(|e| tf!("Couldn't move the current app aside: {e}", "Impossible de déplacer l'application actuelle : {e}"))?;
    if let Err(e) = std::fs::rename(&new_app, bundle) {
        let _ = std::fs::rename(&old, bundle);
        return Err(tf!("Couldn't put the new app in place: {e}", "Impossible d'installer la nouvelle application : {e}"));
    }
    Ok(())
}

#[cfg(target_os = "macos")]
fn unzip(zip: &Path, out: &Path) -> bool {
    std::process::Command::new("/usr/bin/ditto").args(["-x", "-k"]).arg(zip).arg(out).status().is_ok_and(|s| s.success())
}

/// Mounts the installer image privately (not shown in Finder), copies its .app out, unmounts.
#[cfg(target_os = "macos")]
fn copy_from_dmg(dmg: &Path, mount: &Path, out: &Path) -> bool {
    use std::process::{Command, Stdio};
    let attached = Command::new("/usr/bin/hdiutil")
        .args(["attach", "-nobrowse", "-readonly", "-noautoopen", "-mountpoint"])
        .arg(mount)
        .arg(dmg)
        .stdout(Stdio::null())
        .status()
        .is_ok_and(|s| s.success());
    if !attached {
        return false;
    }
    let app = std::fs::read_dir(mount)
        .ok()
        .and_then(|d| d.filter_map(Result::ok).map(|e| e.path()).find(|p| p.extension().is_some_and(|e| e == "app") && !p.is_symlink()));
    let copied = app.is_some_and(|app| {
        let _ = std::fs::create_dir_all(out);
        let dest = out.join(app.file_name().unwrap_or_default());
        Command::new("/usr/bin/ditto").arg(&app).arg(dest).status().is_ok_and(|s| s.success())
    });
    let _ = Command::new("/usr/bin/hdiutil").args(["detach", "-force"]).arg(mount).stdout(Stdio::null()).status();
    copied
}

#[cfg(not(target_os = "macos"))]
fn install_staged(rel: &Release, exe: &Path, stage: &Path) -> Result<(), String> {
    let new_exe = stage.join(ASSET);
    download(rel, &new_exe)?;
    // Windows lets a running .exe be renamed but not overwritten.
    let old = old_exe_path(exe);
    let _ = std::fs::remove_file(&old);
    std::fs::rename(exe, &old).map_err(|e| tf!("Couldn't move the current app aside: {e}", "Impossible de déplacer l'application actuelle : {e}"))?;
    if let Err(e) = std::fs::rename(&new_exe, exe).or_else(|_| std::fs::copy(&new_exe, exe).map(|_| ())) {
        let _ = std::fs::rename(&old, exe);
        return Err(tf!("Couldn't put the new app in place: {e}", "Impossible d'installer la nouvelle application : {e}"));
    }
    Ok(())
}

#[cfg(not(target_os = "macos"))]
fn old_exe_path(exe: &Path) -> PathBuf {
    exe.with_extension("old.exe")
}

/// Removes what a previous update left behind (the replaced .exe can only go once it exited).
pub fn clean_up() {
    #[cfg(not(target_os = "macos"))]
    if let Ok(exe) = std::env::current_exe() {
        let _ = std::fs::remove_file(old_exe_path(&exe));
    }
}

/// Starts the freshly installed copy once this process has quit.
pub fn relaunch(target: &Path) {
    #[cfg(target_os = "macos")]
    {
        let pid = std::process::id().to_string();
        let script = "while kill -0 \"$1\" 2>/dev/null; do sleep 0.2; done; /usr/bin/open \"$2\"";
        let _ = std::process::Command::new("/bin/sh").args(["-c", script, "sh", &pid]).arg(target).spawn();
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = std::process::Command::new(target).spawn();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn picks_newer_releases_only() {
        let rel = |tag: &str| {
            json!({ "tag_name": tag, "html_url": "https://github.com/x/y/releases/1", "body": "Notes",
                "assets": [{ "name": ASSET, "browser_download_url": "https://github.com/x/y/releases/download/a", "size": 3, "digest": "sha256:ABC" }] })
        };
        assert!(parse_release(&rel("v0.0.1")).unwrap().is_none());
        assert!(parse_release(&rel(&format!("v{VERSION}"))).unwrap().is_none());
        let newer = parse_release(&rel("v99.0.0")).unwrap().unwrap();
        assert_eq!(newer.version, semver::Version::new(99, 0, 0));
        assert_eq!(newer.sha256.as_deref(), Some("abc"));
        let mut missing = rel("v99.0.0");
        missing["assets"] = json!([]);
        assert!(parse_release(&missing).is_err());
        assert!(parse_release(&json!({ "tag_name": "latest" })).is_err());
        assert_eq!(parse_version("v0.5"), Some(semver::Version::new(0, 5, 0)));
        assert_eq!(parse_version("2"), Some(semver::Version::new(2, 0, 0)));
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn prefers_the_dmg_but_takes_an_old_zip() {
        let asset = |name: &str| json!({ "name": name, "browser_download_url": "https://github.com/x/y/releases/download/a", "size": 3 });
        let both = json!({ "tag_name": "v99.0.0", "assets": [asset("3CS-Audit-macOS.zip"), asset(ASSET)] });
        assert_eq!(parse_release(&both).unwrap().unwrap().asset_name, ASSET);
        let zip_only = json!({ "tag_name": "v99.0.0", "assets": [asset("3CS-Audit-macOS.zip")] });
        assert_eq!(parse_release(&zip_only).unwrap().unwrap().asset_name, "3CS-Audit-macOS.zip");
    }

    /// Unpacks the installer that ./dmg.sh builds; skipped when it hasn't been built.
    #[cfg(target_os = "macos")]
    #[test]
    fn copies_the_app_out_of_the_dmg() {
        let dmg = Path::new(env!("CARGO_MANIFEST_DIR")).join("dist/3CS-Audit-macOS.dmg");
        if !dmg.is_file() {
            return;
        }
        let stage = std::env::temp_dir().join(format!("3cs-audit-dmg-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&stage);
        std::fs::create_dir_all(&stage).unwrap();
        assert!(copy_from_dmg(&dmg, &stage.join("mount"), &stage.join("out")));
        assert!(stage.join("out/3CS Audit.app/Contents/MacOS/3CS Audit").is_file());
        assert!(!stage.join("out/Applications").exists());
        let _ = std::fs::remove_dir_all(&stage);
    }
}
