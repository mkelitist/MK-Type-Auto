//! Color themes for the popup. Pure data, no Windows types.

/// 0x00RRGGBB
#[derive(Clone, Copy, Debug)]
pub struct Theme {
    pub id: &'static str,
    pub name_fa: &'static str,
    pub bg: u32,
    pub band: u32,   // selected item band (pre-blended)
    pub border: u32,
    pub text: u32,
    pub sel_text: u32,
    pub muted: u32,
    pub accent: u32,
    pub sep: u32,
    pub danger: u32,
    #[allow(dead_code)]
    pub ok: u32,
    pub shadow: u8, // max shadow alpha
}

fn blend(a: u32, b: u32, t: f32) -> u32 {
    let ch = |x: u32, s: u32| -> u32 {
        let v = ((x >> s) & 0xFF) as f32;
        let w = ((b >> s) & 0xFF) as f32;
        (v + (w - v) * t).round() as u32
    };
    (ch(a, 16) << 16) | (ch(a, 8) << 8) | ch(a, 0)
}

pub const THEMES: &[Theme] = &[
    Theme {
        id: "dark",
        name_fa: "تاریک",
        bg: 0x1E1F29,
        band: 0, // computed below
        border: 0x2E3040,
        text: 0xE9EAF2,
        sel_text: 0xFFFFFF,
        muted: 0x8A8DA3,
        accent: 0x7C5CFC,
        sep: 0x2E3040,
        danger: 0xE4586B,
        ok: 0x4CC38A,
        shadow: 120,
    },
    Theme {
        id: "light",
        name_fa: "روشن",
        bg: 0xFDFDFE,
        band: 0,
        border: 0xE2E4EA,
        text: 0x23252E,
        sel_text: 0x000000,
        muted: 0x7A7E8C,
        accent: 0x6C5CE7,
        sep: 0xE2E4EA,
        danger: 0xD93848,
        ok: 0x1D9E6D,
        shadow: 70,
    },
    Theme {
        id: "midnight",
        name_fa: "نیمه‌شب",
        bg: 0x101828,
        band: 0,
        border: 0x233150,
        text: 0xD9E2F1,
        sel_text: 0xFFFFFF,
        muted: 0x7488AB,
        accent: 0x38BDF8,
        sep: 0x233150,
        danger: 0xF26D7D,
        ok: 0x34D399,
        shadow: 140,
    },
    Theme {
        id: "sepia",
        name_fa: "سپیا",
        bg: 0xF6EEDD,
        band: 0,
        border: 0xE3D5BA,
        text: 0x43371F,
        sel_text: 0x1F1A0D,
        muted: 0x8A7957,
        accent: 0xB0782A,
        sep: 0xE3D5BA,
        danger: 0xB3452C,
        ok: 0x5F7A34,
        shadow: 70,
    },
    Theme {
        id: "nord",
        name_fa: "نورد",
        bg: 0x2E3440,
        band: 0,
        border: 0x3B4252,
        text: 0xECEFF4,
        sel_text: 0xFFFFFF,
        muted: 0x7B88A1,
        accent: 0x88C0D0,
        sep: 0x3B4252,
        danger: 0xBF616A,
        ok: 0xA3BE8C,
        shadow: 120,
    },
];

impl Theme {
    pub fn band(&self) -> u32 {
        if self.band != 0 {
            self.band
        } else {
            blend(self.bg, self.accent, 0.18)
        }
    }
}

pub fn by_id(id: &str) -> &'static Theme {
    THEMES
        .iter()
        .find(|t| t.id.eq_ignore_ascii_case(id))
        .unwrap_or(&THEMES[0])
}

/// Extract (r, g, b) from 0xRRGGBB.
pub fn rgb(c: u32) -> (u8, u8, u8) {
    (
        ((c >> 16) & 0xFF) as u8,
        ((c >> 8) & 0xFF) as u8,
        (c & 0xFF) as u8,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lookup() {
        assert_eq!(by_id("light").id, "light");
        assert_eq!(by_id("bogus").id, "dark");
        assert_eq!(by_id("MIDNIGHT").id, "midnight");
    }

    #[test]
    fn blend_channels() {
        assert_eq!(blend(0x000000, 0xFFFFFF, 0.0), 0x000000);
        assert_eq!(blend(0x000000, 0xFFFFFF, 1.0), 0xFFFFFF);
        assert_eq!(blend(0x101010, 0x202020, 0.5), 0x181818);
    }
}
