use ratatui::style::Color;

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Theme {
    #[default]
    OneHalfDark,
    OneHalfLight,
    Ocean,
    Paper,
    Plum,
    Amber,
}
#[derive(Clone, Copy)]
pub struct Palette {
    pub base: Color,
    pub bar: Color,
    pub panel: Color,
    pub ink: Color,
    pub dim: Color,
    pub accent: Color,
    pub sel: Color,
    pub gold: Color,
    pub hot: Color,
    pub green: Color,
    pub purple: Color,
    pub cyan: Color,
}
impl Theme {
    pub const ALL: [Self; 6] = [
        Self::OneHalfDark,
        Self::OneHalfLight,
        Self::Ocean,
        Self::Paper,
        Self::Plum,
        Self::Amber,
    ];
    pub fn name(self) -> &'static str {
        match self {
            Self::OneHalfDark => "One Half Dark",
            Self::OneHalfLight => "One Half Light",
            Self::Ocean => "Ocean",
            Self::Paper => "Paper",
            Self::Plum => "Plum",
            Self::Amber => "Amber",
        }
    }
    pub fn parse(s: &str) -> anyhow::Result<Self> {
        if s == "light" {
            return Ok(Self::Paper);
        }
        let normalized = s.to_ascii_lowercase().replace(['-', '_', ' '], "");
        Self::ALL
            .into_iter()
            .find(|t| t.name().to_ascii_lowercase().replace(' ', "") == normalized)
            .ok_or_else(|| anyhow::anyhow!("Unknown theme {s} · run tdesk --themes"))
    }
    #[cfg(target_arch = "wasm32")]
    pub fn next(self) -> Self {
        Self::ALL[(self as usize + 1) % Self::ALL.len()]
    }
    pub fn light(self) -> bool {
        matches!(self, Self::Paper | Self::OneHalfLight)
    }
    pub fn palette(self) -> Palette {
        // One Half's foreground, background and ANSI colors follow sonph/onehalf.
        let [
            base,
            bar,
            panel,
            ink,
            dim,
            accent,
            sel,
            gold,
            hot,
            green,
            purple,
            cyan,
        ] = match self {
            Self::OneHalfDark => [
                0x1b1f26, 0x343a46, 0x282c34, 0xdcdfe4, 0x939dad, 0x61afef, 0x414e65, 0xe5c07b,
                0xe06c75, 0x98c379, 0xc678dd, 0x56b6c2,
            ],
            Self::OneHalfLight => [
                0xdde2e9, 0xeaeef3, 0xfafafa, 0x383a42, 0x686f7c, 0x0184bc, 0xc5e4f8, 0xc18401,
                0xe45649, 0x50a14f, 0xa626a4, 0x0997b3,
            ],
            Self::Ocean => [
                0x0b1523, 0x1d3045, 0x122236, 0xe5edf6, 0x97adc6, 0x67e5c4, 0x214858, 0xffcb78,
                0xff8f8c, 0x99de8a, 0xc99aff, 0x6ebbee,
            ],
            Self::Paper => [
                0xc3d7dc, 0xdce9eb, 0xf6faf9, 0x132a36, 0x4d6572, 0x00665c, 0xb7e6dd, 0x975208,
                0xb03142, 0x327139, 0x7b3491, 0x106a9a,
            ],
            Self::Plum => [
                0x191621, 0x392f4b, 0x292236, 0xf5eefa, 0xb7a8c9, 0xd3a7ff, 0x55436d, 0xffca83,
                0xff8aa8, 0xaae4a9, 0xf396ea, 0x7bdef0,
            ],
            Self::Amber => [
                0x14130f, 0x372e21, 0x211e19, 0xf5e4c5, 0xb9a88c, 0xffb85c, 0x5c452b, 0xffda7b,
                0xff8974, 0xb4ce82, 0xe69db7, 0x82c8c1,
            ],
        }
        .map(Color::from_u32);
        Palette {
            base,
            bar,
            panel,
            ink,
            dim,
            accent,
            sel,
            gold,
            hot,
            green,
            purple,
            cyan,
        }
    }
}
