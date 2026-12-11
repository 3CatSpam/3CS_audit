# Changes

The app shows the section for its own version once after an update (Help ▸ What's New shows it
again), and the release workflow uses it as the GitHub release notes. Keep `CHANGELOG.fr.md` in step.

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
