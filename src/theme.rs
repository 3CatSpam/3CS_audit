//! The look of the 3CS Browser's built-in audit dashboard (`SEOAuditDashboard.swift`):
//! warm paper colours, Georgia headings, rounded cards and pill buttons. One fixed look.

use gpui::{BoxShadow, Div, Hsla, Styled, point, px, rgb, rgba};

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
    /// Body text: the system UI face.
    pub font: &'static str,
    /// Headings and numbers: Georgia, as in the browser (ships with macOS and Windows).
    pub display: &'static str,
    pub radius: f32,
    pub control_radius: f32,
}

impl Theme {
    pub fn get() -> Self {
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
            font: if cfg!(target_os = "macos") { ".SystemUIFont" } else { "Segoe UI" },
            display: "Georgia",
            radius: 20.0,
            control_radius: 999.0,
        }
    }

    pub fn tone(&self, score: i64) -> Hsla {
        if score >= 90 { self.good } else if score >= 60 { self.warn } else { self.bad }
    }

    /// Window background.
    pub fn page(&self, el: Div) -> Div {
        el.bg(self.ground).text_color(self.ink).font_family(self.font)
    }

    pub fn shadow(y: f32, blur: f32, alpha: f32) -> BoxShadow {
        BoxShadow {
            color: rgba(0x2C241600 | (alpha * 255.0) as u32).into(),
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
