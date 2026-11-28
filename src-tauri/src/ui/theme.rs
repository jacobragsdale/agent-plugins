//! The window's colours and sizes: a dark canvas, slate greys, a blue accent,
//! and one hue per meaning. The steps follow the Radix dark scales (3 for a
//! tinted background, 9 for a solid one, 11 for text on the canvas).

use gpui::{px, rgb, rgba, Hsla, Pixels, Rgba};

pub(crate) const CANVAS: u32 = 0x08090a;
pub(crate) const SURFACE: u32 = 0x101315;
pub(crate) const SURFACE_RAISED: u32 = 0x171b1e;
pub(crate) const CARD: u32 = 0x111518;
pub(crate) const PANEL: u32 = 0x16191c;
pub(crate) const TEXT: u32 = 0xf5f7f8;
pub(crate) const MUTED: u32 = 0x9ba7ad;
/// A hairline between surfaces, and the same line when the pointer is over a card.
pub(crate) const BORDER: u32 = 0xa8be_c929;
pub(crate) const BORDER_STRONG: u32 = 0xa8be_c947;
pub(crate) const FIELD: u32 = 0x0c0e10;
pub(crate) const BACKDROP: u32 = 0x0000_0099;
pub(crate) const SELECTION: u32 = 0x0090_ff55;

pub(crate) const RADIUS: Pixels = px(6.);
pub(crate) const RADIUS_LARGE: Pixels = px(12.);

pub(crate) const TEXT_XS: Pixels = px(12.);
pub(crate) const TEXT_SM: Pixels = px(14.);
pub(crate) const TEXT_MD: Pixels = px(16.);
pub(crate) const TEXT_LG: Pixels = px(18.);
pub(crate) const TEXT_TITLE: Pixels = px(28.);

pub(crate) fn text() -> Rgba {
    rgb(TEXT)
}

pub(crate) fn muted() -> Rgba {
    rgb(MUTED)
}

pub(crate) fn border() -> Rgba {
    rgba(BORDER)
}

/// What a colour says. Every badge, button, and notice picks one.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Tone {
    /// The accent: the default action and plain information.
    Blue,
    Gray,
    Green,
    Amber,
    Red,
    Violet,
    Teal,
    Orange,
}

struct Scale {
    /// A tinted background on the canvas.
    soft: u32,
    /// The same, under the pointer.
    soft_hover: u32,
    /// A border around a tinted background.
    line: u32,
    solid: u32,
    solid_hover: u32,
    /// Text on the canvas or on a tinted background.
    text: u32,
    /// Text on the solid background.
    on_solid: u32,
}

impl Tone {
    const fn scale(self) -> Scale {
        match self {
            Self::Blue => Scale {
                soft: 0x0d2847,
                soft_hover: 0x003362,
                line: 0x205d9e,
                solid: 0x0090ff,
                solid_hover: 0x3b9eff,
                text: 0x70b8ff,
                on_solid: 0xffffff,
            },
            Self::Gray => Scale {
                soft: 0x212225,
                soft_hover: 0x272a2d,
                line: 0x43484e,
                solid: 0x696e77,
                solid_hover: 0x777b84,
                text: 0xb0b4ba,
                on_solid: 0xffffff,
            },
            Self::Green => Scale {
                soft: 0x132d21,
                soft_hover: 0x113b29,
                line: 0x28684a,
                solid: 0x30a46c,
                solid_hover: 0x33b074,
                text: 0x3dd68c,
                on_solid: 0xffffff,
            },
            Self::Amber => Scale {
                soft: 0x302008,
                soft_hover: 0x3f2700,
                line: 0x714f19,
                solid: 0xffc53d,
                solid_hover: 0xffd60a,
                text: 0xffca16,
                on_solid: 0x21201c,
            },
            Self::Red => Scale {
                soft: 0x3b1219,
                soft_hover: 0x500f1c,
                line: 0x8c333a,
                solid: 0xe5484d,
                solid_hover: 0xec5d5e,
                text: 0xff9592,
                on_solid: 0xffffff,
            },
            Self::Violet => Scale {
                soft: 0x291f43,
                soft_hover: 0x33255b,
                line: 0x473876,
                solid: 0x6e56cf,
                solid_hover: 0x7d66d9,
                text: 0xbaa7ff,
                on_solid: 0xffffff,
            },
            Self::Teal => Scale {
                soft: 0x0d2d2a,
                soft_hover: 0x023b37,
                line: 0x1c6961,
                solid: 0x12a594,
                solid_hover: 0x0eb39e,
                text: 0x0bd8b6,
                on_solid: 0xffffff,
            },
            Self::Orange => Scale {
                soft: 0x331e0b,
                soft_hover: 0x462100,
                line: 0x7e451d,
                solid: 0xf76b15,
                solid_hover: 0xff801f,
                text: 0xffa057,
                on_solid: 0xffffff,
            },
        }
    }

    pub(crate) fn soft(self) -> Rgba {
        rgb(self.scale().soft)
    }

    pub(crate) fn soft_hover(self) -> Rgba {
        rgb(self.scale().soft_hover)
    }

    pub(crate) fn line(self) -> Rgba {
        rgb(self.scale().line)
    }

    pub(crate) fn solid(self) -> Rgba {
        rgb(self.scale().solid)
    }

    pub(crate) fn solid_hover(self) -> Rgba {
        rgb(self.scale().solid_hover)
    }

    pub(crate) fn text(self) -> Rgba {
        rgb(self.scale().text)
    }

    pub(crate) fn on_solid(self) -> Rgba {
        rgb(self.scale().on_solid)
    }

    /// A notice's background: a trace of the tone over the surface.
    pub(crate) fn wash(self) -> Hsla {
        let tone: Hsla = self.text().into();
        let surface: Hsla = rgb(SURFACE).into();
        surface.blend(tone.opacity(0.06))
    }

    /// A notice's border: the tone, mostly transparent.
    pub(crate) fn wash_line(self) -> Hsla {
        let tone: Hsla = self.text().into();
        tone.opacity(0.24)
    }
}
