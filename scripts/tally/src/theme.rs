//! Phosphor palettes. Every colour the panel draws comes from a [`Theme`],
//! so a second phosphor is a second constant, not a second renderer.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rgb(pub u8, pub u8, pub u8);

/// One band of a gauge: `lit` for filled cells, `dim` for the empty cells
/// that pre-paint the band, `glow` for the leading edge of the fill.
#[derive(Clone, Copy, Debug)]
pub struct Zone {
    pub lit: Rgb,
    pub dim: Rgb,
    pub glow: Rgb,
}

#[derive(Debug)]
pub struct Theme {
    pub name: &'static str,
    pub calm: Zone,
    pub warn: Zone,
    pub alert: Zone,
    /// Gauges where high is good (the cache) never enter warn or alert.
    pub steady: Zone,
    /// Values: percentages, details, skill names.
    pub bright: Rgb,
    /// Separators, blanks, dark lamps.
    pub faint: Rgb,
    pub stripe: [Rgb; 3],
    pub ink: Rgb,
}

/// Amber phosphor on black, with the brown-orange-mustard of a 1970s stripe.
pub const AMBER: Theme = Theme {
    name: "amber",
    calm: Zone {
        lit: Rgb(255, 176, 0),
        dim: Rgb(110, 74, 20),
        glow: Rgb(255, 226, 160),
    },
    warn: Zone {
        lit: Rgb(240, 112, 32),
        dim: Rgb(104, 46, 14),
        glow: Rgb(255, 172, 112),
    },
    alert: Zone {
        lit: Rgb(232, 60, 36),
        dim: Rgb(100, 28, 18),
        glow: Rgb(255, 132, 110),
    },
    steady: Zone {
        lit: Rgb(212, 160, 23),
        dim: Rgb(110, 74, 20),
        glow: Rgb(255, 222, 120),
    },
    bright: Rgb(255, 216, 150),
    faint: Rgb(110, 74, 20),
    stripe: [Rgb(128, 64, 24), Rgb(240, 112, 32), Rgb(212, 160, 23)],
    ink: Rgb(0, 0, 0),
};

/// P1 green phosphor, the terminal-room glow of a 1970s mainframe.
pub const GREEN: Theme = Theme {
    name: "green",
    calm: Zone {
        lit: Rgb(64, 255, 112),
        dim: Rgb(22, 84, 40),
        glow: Rgb(200, 255, 214),
    },
    warn: Zone {
        lit: Rgb(236, 214, 48),
        dim: Rgb(86, 78, 18),
        glow: Rgb(255, 244, 150),
    },
    alert: Zone {
        lit: Rgb(255, 72, 52),
        dim: Rgb(96, 28, 20),
        glow: Rgb(255, 150, 130),
    },
    steady: Zone {
        lit: Rgb(70, 220, 180),
        dim: Rgb(22, 84, 40),
        glow: Rgb(190, 255, 235),
    },
    bright: Rgb(190, 255, 205),
    faint: Rgb(22, 84, 40),
    stripe: [Rgb(22, 84, 40), Rgb(40, 160, 70), Rgb(120, 255, 150)],
    ink: Rgb(0, 0, 0),
};

/// Catppuccin Macchiato, so the panel shares the terminal's own palette.
/// <https://catppuccin.com/palette>
mod macchiato {
    use super::Rgb;

    pub const RED: Rgb = Rgb(237, 135, 150);
    pub const PEACH: Rgb = Rgb(245, 169, 127);
    pub const YELLOW: Rgb = Rgb(238, 212, 159);
    pub const TEAL: Rgb = Rgb(139, 213, 202);
    pub const TEXT: Rgb = Rgb(202, 211, 245);
    pub const OVERLAY0: Rgb = Rgb(110, 115, 141);
    pub const SURFACE1: Rgb = Rgb(73, 77, 100);
    pub const CRUST: Rgb = Rgb(24, 25, 38);
}

/// A band's unlit cells: its colour at 35% over Macchiato's `base`, so the
/// redline reads on the terminal's background without competing with the
/// fill. Its glow: the colour 45% of the way to white.
const MACCHIATO_PEACH_DIM: Rgb = Rgb(109, 85, 82);
const MACCHIATO_RED_DIM: Rgb = Rgb(106, 73, 90);

pub const MACCHIATO: Theme = Theme {
    name: "macchiato",
    calm: Zone {
        lit: macchiato::YELLOW,
        dim: macchiato::SURFACE1,
        glow: Rgb(246, 231, 202),
    },
    warn: Zone {
        lit: macchiato::PEACH,
        dim: MACCHIATO_PEACH_DIM,
        glow: Rgb(250, 208, 185),
    },
    alert: Zone {
        lit: macchiato::RED,
        dim: MACCHIATO_RED_DIM,
        glow: Rgb(245, 189, 197),
    },
    steady: Zone {
        lit: macchiato::TEAL,
        dim: macchiato::SURFACE1,
        glow: Rgb(191, 232, 226),
    },
    bright: macchiato::TEXT,
    faint: macchiato::OVERLAY0,
    stripe: [macchiato::RED, macchiato::PEACH, macchiato::YELLOW],
    ink: macchiato::CRUST,
};

pub const DEFAULT: &Theme = &MACCHIATO;

pub const THEMES: [&Theme; 3] = [&MACCHIATO, &AMBER, &GREEN];

pub fn by_name(name: &str) -> Option<&'static Theme> {
    THEMES
        .into_iter()
        .find(|t| t.name.eq_ignore_ascii_case(name))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn macchiato_is_the_default_and_every_theme_is_named() {
        assert_eq!(DEFAULT.name, "macchiato");
        for theme in THEMES {
            let found = by_name(&theme.name.to_uppercase()).unwrap();
            assert_eq!(found.name, theme.name);
        }
    }

    #[test]
    fn every_theme_paints_a_visible_redline() {
        // The bands' unlit cells must differ from each other, or the warn
        // and alert zones vanish until the fill reaches them.
        for t in THEMES {
            assert_ne!(t.calm.dim, t.warn.dim, "{}", t.name);
            assert_ne!(t.warn.dim, t.alert.dim, "{}", t.name);
            assert_ne!(t.calm.dim, t.alert.dim, "{}", t.name);
        }
    }
}
