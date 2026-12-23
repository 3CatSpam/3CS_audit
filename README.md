# 3CS Audit

The 3CS Browser's site audit as a standalone native app, written in Rust with
[GPUI](https://crates.io/crates/gpui). No web UI, no accounts, no third-party services.

- **macOS** (`.app`): pages load privately in an offscreen WebKit view and run the browser's
  own audit script, for the same results as the 3CS Browser.
- **Windows** (`.exe`): a lightweight engine fetches the page over HTTP and reads the HTML
  itself, with no web view. It reproduces the same report. Checks that need a rendered page
  (paint timings, contrast, tap-target sizes) are shown as *not measured* and left out of
  the score.

The only hosts contacted are the audited site (page, robots.txt, sitemap, internal links),
GitHub (only when you check for updates) and, while you type a site's name in the address
field, Clearbit's autocomplete (only the name typed is sent). Turn that off under
**Suggest Sites Online** in the app menu to keep everything else local.

Comparing with Lighthouse is optional and starts only when you press its button. It runs on your
computer, in your own Chrome, which loads the audited page. If Lighthouse isn't installed, it is
downloaded from npm the first time.

## Features

- Five weighted categories: Performance, Accessibility, Best Practices, SEO, Agentic Browsing
- Issues with fixes, crawlability (robots.txt, sitemap, broken links), accessibility
  (with a screenshot of each failing element on macOS), keywords, link structure,
  trackers and third parties
- Address autocompletion as you type, from your Recent audits, a built-in list of
  well-known sites, and (unless turned off) online suggestions: `inst` completes to
  `instagram.com`. Tab, → or End takes it, Esc drops it
- Paste and run: the clipboard button next to the address field (or ⌘⇧V / Ctrl+Shift+V)
  audits the copied address straight away
- Save audits (`.3csaudit`) and reopen them offline; recent audits are kept automatically,
  up to the age or total size set in File ▸ Saved Audits (1 GB by default)
- Compare with Google's Lighthouse: run it from the app and see both results side by side, check
  by check (needs Node.js 22.19 or later and Google Chrome). The Scoring Guide lists which 3CS
  check matches which Lighthouse audit
- Old `<frameset>` pages are read through their frames
- Export a text report; copy the report or upgrade tips
- The look of the 3CS Browser's built-in audit dashboard
- Updates from GitHub releases (manual, or opt-in daily check), checksum-verified

## Build

```sh
cargo run --release -- example.com      # run directly
./bundle.sh                              # macOS: dist/3CS Audit.app
./icons.sh                               # regenerate icons after changing logo.png
```

Windows: `cargo build --release` produces `target/release/threecs-audit.exe` with the icon
embedded.

Useful switches:

- `--fetch-audit <url>` prints the lightweight engine's raw report (any OS)
- `THREECS_ENGINE=fetch` runs the macOS app with the Windows engine
- `THREECS_INAPP_MENU=1` shows the Windows in-window menu bar on macOS
- `--print-script > assets/seo_audit.js` refreshes the bundled audit script

## Releases and updates

1. Bump `version` in `Cargo.toml`, add a `## <version>` section to `CHANGELOG.md` and `CHANGELOG.fr.md`, and commit.
   That section becomes the release notes and the app's "What's new" card.
2. Tag and push: `git tag v0.6.0 && git push origin v0.6.0` (the tag must match `Cargo.toml`, or the workflow stops).
3. `.github/workflows/release.yml` builds a universal macOS app and the Windows exe, then
   publishes the release with `3CS-Audit-macOS.dmg` (the installer), `3CS-Audit-Windows.exe`,
   and `3CS-Audit-macOS.zip` (only for installs up to 0.6.0, whose updater needs it).

The installer DMG comes from `./dmg.sh` (after `./bundle.sh`), which needs `pip install dmgbuild`.
Its window is set in `assets/dmg/settings.py` and its background is drawn by
`assets/dmg/make_background.swift`.

The app checks `github.com/<THREECS_AUDIT_REPO>/releases/latest`. The workflow sets this to
the repository it runs in. Local builds default to `3CatSpam/3CS_audit` (see
`src/updater.rs`).

Builds aren't code-signed yet. On first launch macOS Gatekeeper asks you to confirm
(right-click › Open), and Windows SmartScreen shows "More info › Run anyway".

## Layout

| Path | What |
| --- | --- |
| `src/app.rs` | the window: sidebar, dashboard views |
| `src/evaluator.rs` | scoring, a port of the browser's `SEOAuditEvaluator.swift` |
| `src/webkit.rs` | macOS engine (offscreen WKWebView) |
| `src/fetch/` | Windows engine: HTTP + a small HTML parser |
| `src/history.rs` | saved audits: files, size, automatic clearing, outdated scores |
| `src/lighthouse.rs` | runs Lighthouse, and the table pairing its audits with ours |
| `src/menubar.rs` | in-window menus for Windows |
| `src/updater.rs` | GitHub release checks and self-update |
| `src/theme.rs` | the browser audit dashboard's colours and fonts |
| `assets/seo_audit.js` | the audit script (shared with the browser) |
| `assets/frames.js` | merges a `<frameset>` page's frames before the audit script runs |

## Credits

Text input adapted from GPUI's `input` example
(Apache-2.0).
