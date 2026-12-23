# Changes

The app shows the section for its own version once after an update (Help ▸ What's New shows it
again), and the release workflow uses it as the GitHub release notes. Keep `CHANGELOG.fr.md` in step.

## 0.6.5

- Recent audits: pages with similar addresses (`/a/b` and `/a-b`) each keep their own saved copy. Before, the later one replaced the other.
- Recent audits: the start screen shows how much space saved audits take, and can list all of them. Audits that had dropped off the list are back.
- File ▸ Saved Audits: clear saved audits automatically after 30 days, 90 days or a year, or above a maximum size. The oldest go first above 1 GB unless you change it.
- A score that an app update changed is marked Outdated until you open or re-run the audit.
- An interrupted save no longer loses your settings or a saved audit.

## 0.6.4

- Compare with Lighthouse: a new button runs Google's Lighthouse on this computer and shows its scores and checks next to 3CS's. It needs Node.js and Google Chrome.
- The Scoring Guide now lists which 3CS check matches which Lighthouse audit, and what only one of them looks at.
- Old pages built with framesets are now read through their frames. They used to show no words, links or images.
- macOS: a server response time WebKit doesn't know is shown as n/a instead of 0 ms.
- Windows: the app builds again. Version 0.6.3 came out without a Windows download.
- Windows: older pages that aren't in UTF-8 keep their accented letters, so words are counted and compared correctly.

## 0.6.3

- The five score cards on the Overview open the report section that explains them.
- Performance on macOS: the page is loaded three times and the median of the load time and web vitals is kept, so one slow or lucky load no longer sets the score.
- Windows: the quick engine now downloads the files the page references, so transfer size and load time are measured and count in the score. Paint timings, contrast and tap-target sizes still need a rendered page and stay out of the score.
- Render-blocking list: scripts and stylesheets are sorted by size, biggest first. Sizes the browser hides for third-party files are left blank instead of showing 0.0.
- Cards no longer cast a drop shadow, which made the background look uneven around them.

## 0.6.2

- Address autocompletion: as you type, the address field completes from your recent audits, a list of well-known sites and online suggestions (`inst` gives instagram.com), with a list of matches below it. Tab, → or End keeps the completion, ↑/↓ move through the list, Esc closes it. Online suggestions send only the name typed; turn them off in the app menu with Suggest Sites Online.
- The caret blinks in the address field.
- Copy report and Copy tips stay in view in small windows: the sidebar list scrolls instead.

## 0.6.1

- Structured Data: a full JSON-LD check. It points to the exact line of a syntax error and repairs it, checks every type and property against schema.org, checks Google's rich result rules (products, articles, breadcrumbs, recipes, events, jobs, FAQs, local businesses and more), dates, prices, currencies, URLs and ratings, and compares the markup with what the page shows.
- Each problem comes with its fix, a corrected copy of the block to paste back, and ready-made blocks for structured data the page is missing.
- Dark mode: View ▸ Appearance, or follow the system.
- Recent audits: remove one with its × button, or right-click it to open, remove or clear them all.
- Installs from a DMG on mac.

## 0.6.0

- French version: View ▸ Language, or follow the system language.
- Copy buttons in Issues & Fixes: copy one issue with its fix, or a whole section.
- Recent audits on the start screen open with a click and show when they ran, what they found and the load time.
- Click the 3CS logo in the sidebar to go back to the start screen.
- Double-click the top of the window to zoom it, like other Mac apps.
- Address field: Option or Cmd+Backspace delete a word or line, double-click selects a word, triple-click selects everything.
- What's new after each update (this card).

## 0.5.0

- Automatic updates from GitHub releases.
