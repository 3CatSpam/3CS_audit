//! The look of the 3CS Browser's built-in audit dashboard (`SEOAuditDashboard.swift`):
//! warm paper colours, Georgia headings, rounded cards and pill buttons. The dark look keeps
//! the same warm hues on dark brown paper.

use std::sync::atomic::{AtomicBool, Ordering};

use gpui::{BoxShadow, Div, Hsla, Styled, point, px, rgb, rgba};

/// Whether windows currently draw dark; set from the window's appearance each frame
/// (`app::theme_for`), read by `Theme::get` where no window is at hand.
static DARK: AtomicBool = AtomicBool::new(false);

pub fn set_dark(dark: bool) {
    DARK.store(dark, Ordering::Relaxed);
}

/// The look the user chose; `None` follows the system.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Appearance {
    Light,
    Dark,
}

impl Appearance {
    pub fn code(self) -> &'static str {
        match self {
            Appearance::Light => "light",
            Appearance::Dark => "dark",
        }
    }

    pub fn from_code(code: &str) -> Option<Self> {
        match code {
            "light" => Some(Appearance::Light),
            "dark" => Some(Appearance::Dark),
            _ => None,
        }
    }
}

fn hx(c: u32) -> Hsla {
    rgb(c).into()
}

/// The browser dashboard's CSS variables, under the names the views use.
pub struct Theme {
    /// `--text`
    pub ink: Hsla,
    /// `--bg`
    pub ground: Hsla,
    /// `--card`
    pub card: Hsla,
    /// `--accent`
    pub accent: Hsla,
    /// `--accent-light`
    pub accent_light: Hsla,
    /// Text drawn on top of the accent.
    pub on_accent: Hsla,
    /// `--muted`
    pub muted: Hsla,
    /// `--faint`
    pub faint: Hsla,
    /// `--line`
    pub line: Hsla,
    /// `--soft`
    pub soft: Hsla,
    /// `--track`
    pub track: Hsla,
    /// `--green` / `--amber` / `--red`
    pub good: Hsla,
    pub warn: Hsla,
    pub bad: Hsla,
    /// Background of a critical issue's badge.
    pub bad_soft: Hsla,
    /// Warning text that must stay readable on cards (darker than `warn` in light mode).
    pub warn_text: Hsla,
    /// Focus ring of the address field.
    pub focus: Hsla,
    /// Body text: the system UI face.
    pub font: &'static str,
    /// Headings and numbers: Georgia, as in the browser (ships with macOS and Windows).
    pub display: &'static str,
    pub radius: f32,
    pub control_radius: f32,
}

impl Theme {
    /// The current look (see `set_dark`).
    pub fn get() -> Self {
        if DARK.load(Ordering::Relaxed) { Self::dark() } else { Self::light() }
    }

    pub fn light() -> Self {
        Theme {
            ink: hx(0x2C2416),
            ground: hx(0xE8E0D4),
            card: hx(0xFFFBF5),
            accent: hx(0xD4896B),
            accent_light: hx(0xF0E4DC),
            on_accent: hx(0xFFFFFF),
            muted: hx(0x6B5D4D),
            faint: hx(0x9A8B78),
            line: hx(0xE0D6C8),
            soft: hx(0xF4ECE2),
            track: hx(0xEADFD2),
            good: hx(0x5F9B72),
            warn: hx(0xD79A45),
            bad: hx(0xC75B60),
            bad_soft: hx(0xF6DEDD),
            warn_text: hx(0xA8701F),
            focus: hx(0xDB333D),
            font: if cfg!(target_os = "macos") { ".SystemUIFont" } else { "Segoe UI" },
            display: "Georgia",
            radius: 20.0,
            control_radius: 999.0,
        }
    }

    pub fn dark() -> Self {
        Theme {
            ink: hx(0xEDE4D6),
            ground: hx(0x1A1611),
            card: hx(0x25201A),
            accent: hx(0xE09A7C),
            accent_light: hx(0x3D2C24),
            on_accent: hx(0x1A1611),
            muted: hx(0xB4A693),
            faint: hx(0x877A68),
            line: hx(0x3A3229),
            soft: hx(0x2E2821),
            track: hx(0x363028),
            good: hx(0x7DB78F),
            warn: hx(0xE2AA5C),
            bad: hx(0xDE777C),
            bad_soft: hx(0x45282A),
            warn_text: hx(0xE2AA5C),
            focus: hx(0xE0646B),
            ..Self::light()
        }
    }

    pub fn tone(&self, score: i64) -> Hsla {
        if score >= 90 { self.good } else if score >= 60 { self.warn } else { self.bad }
    }

    /// Window background.
    pub fn page(&self, el: Div) -> Div {
        el.bg(self.ground).text_color(self.ink).font_family(self.font)
    }

    /// A soft drop shadow (deeper on dark paper, where a faint one wouldn't show).
    pub fn shadow(y: f32, blur: f32, alpha: f32) -> BoxShadow {
        let (base, alpha) = if DARK.load(Ordering::Relaxed) { (0x00000000, (alpha * 4.0).min(0.5)) } else { (0x2C241600, alpha) };
        BoxShadow {
            color: rgba(base | (alpha * 255.0) as u32).into(),
            offset: point(px(0.), px(y)),
            blur_radius: px(blur),
            spread_radius: px(0.),
            inset: false,
        }
    }

    /// `.card`
    pub fn surface(&self, el: Div) -> Div {
        el.text_color(self.ink)
            .bg(self.card.opacity(0.94))
            .rounded(px(self.radius))
            .border_1()
            .border_color(self.line)
            .shadow(vec![Self::shadow(14., 34., 0.05)])
    }

    /// Inputs and secondary controls (`.search`).
    pub fn control(&self, el: Div) -> Div {
        el.text_color(self.ink).bg(self.card).rounded(px(self.control_radius)).border_1().border_color(self.line)
    }
}
