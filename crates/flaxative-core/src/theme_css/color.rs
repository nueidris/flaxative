//! CSS colours: hex, names, `rgb()`, `hsl()` and `color-mix()`.

use super::syntax::{Component, split_commas, split_spaces, trim};
use super::value::{Quantity, Reject, Units, calc};

/// An sRGB colour, not premultiplied, each part from 0 to 1.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Color {
    pub r: f32,
    pub g: f32,
    pub b: f32,
    pub a: f32,
}

impl Color {
    pub const TRANSPARENT: Self = Self {
        r: 0.0,
        g: 0.0,
        b: 0.0,
        a: 0.0,
    };

    #[must_use]
    pub fn from_rgba8([r, g, b, a]: [u8; 4]) -> Self {
        let part = |value: u8| f32::from(value) / 255.0;
        Self {
            r: part(r),
            g: part(g),
            b: part(b),
            a: part(a),
        }
    }

    /// What lies `at` of the way to `to`, mixed as CSS does: by the premultiplied channels.
    #[must_use]
    pub fn mixed(self, to: Self, at: f32) -> Self {
        let a = self.a + (to.a - self.a) * at;
        if a <= 0.0 {
            return Self::TRANSPARENT;
        }
        let part = |from: f32, into: f32| (from * self.a * (1.0 - at) + into * to.a * at) / a;
        Self {
            r: part(self.r, to.r),
            g: part(self.g, to.g),
            b: part(self.b, to.b),
            a,
        }
    }

    #[must_use]
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "the value is clamped to 0..=255 and rounded"
    )]
    pub fn to_rgba8(self) -> [u8; 4] {
        [self.r, self.g, self.b, self.a].map(|part| (part.clamp(0.0, 1.0) * 255.0).round() as u8)
    }
}

/// Reads one colour. `current` is what `currentcolor` stands for.
pub fn color(items: &[Component], units: &Units, current: Color) -> Result<Color, Reject> {
    match trim(items) {
        [Component::Hash(digits)] => hex(digits).ok_or(Reject::Invalid),
        [Component::Ident(name)] if name.eq_ignore_ascii_case("currentcolor") => Ok(current),
        [Component::Ident(name)] => named(name).ok_or(Reject::Invalid),
        [Component::Function(name, args)] => match name.to_ascii_lowercase().as_str() {
            "rgb" | "rgba" => rgb(args, units),
            "hsl" | "hsla" => hsl(args, units),
            "color-mix" => mix(args, units, current),
            "hwb" | "lab" | "lch" | "oklab" | "oklch" | "color" | "light-dark" => {
                Err(Reject::Unsupported("this colour function"))
            }
            _ => Err(Reject::Invalid),
        },
        _ => Err(Reject::Invalid),
    }
}

fn hex(digits: &str) -> Option<Color> {
    let value = |text: &str| u8::from_str_radix(text, 16).ok();
    if !digits.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let part = |index: usize| match digits.len() {
        3 | 4 => digits
            .get(index..=index)
            .map_or(Some(255), |digit| value(digit).map(|v| v * 17)),
        6 | 8 => digits
            .get(index * 2..index * 2 + 2)
            .map_or(Some(255), value),
        _ => None,
    };
    Some(Color::from_rgba8([part(0)?, part(1)?, part(2)?, part(3)?]))
}

/// The three channels of a colour function and its alpha.
type Channels<'a> = ([&'a [Component]; 3], Option<&'a [Component]>);

/// Splits the arguments of a colour function, in either syntax.
fn channels(args: &[Component]) -> Result<Channels<'_>, Reject> {
    if args.contains(&Component::Comma) {
        let parts: Vec<_> = split_commas(args).collect();
        return match parts[..] {
            [a, b, c] => Ok(([a, b, c], None)),
            [a, b, c, alpha] => Ok(([a, b, c], Some(alpha))),
            _ => Err(Reject::Invalid),
        };
    }
    let mut halves = args.split(|item| *item == Component::Delim('/'));
    let parts = split_spaces(halves.next().unwrap_or_default());
    let alpha = halves.next().map(trim);
    match (parts[..].try_into(), halves.next()) {
        (Ok(channels), None) => Ok((channels, alpha)),
        _ => Err(Reject::Invalid),
    }
}

/// One channel as a number, a percentage counting for `whole` hundredths.
fn channel(items: &[Component], units: &Units, whole: f32) -> Result<f32, Reject> {
    match items {
        [Component::Ident(name)] if name.eq_ignore_ascii_case("none") => Ok(0.0),
        _ => match calc(items, units)? {
            Quantity::Number(value) => Ok(value),
            Quantity::Length(length) if length.px == 0.0 => Ok(length.percent * whole),
            _ => Err(Reject::Invalid),
        },
    }
}

fn alpha(items: Option<&[Component]>, units: &Units) -> Result<f32, Reject> {
    items.map_or(Ok(1.0), |items| {
        channel(items, units, 1.0).map(|value| value.clamp(0.0, 1.0))
    })
}

fn rgb(args: &[Component], units: &Units) -> Result<Color, Reject> {
    let ([r, g, b], a) = channels(args)?;
    let part = |items| channel(items, units, 255.0).map(|v| (v / 255.0).clamp(0.0, 1.0));
    Ok(Color {
        r: part(r)?,
        g: part(g)?,
        b: part(b)?,
        a: alpha(a, units)?,
    })
}

fn hsl(args: &[Component], units: &Units) -> Result<Color, Reject> {
    let ([hue, saturation, lightness], a) = channels(args)?;
    let hue = match calc(hue, units)? {
        Quantity::Number(value) | Quantity::Angle(value) => value.rem_euclid(360.0),
        _ => return Err(Reject::Invalid),
    };
    let part = |items| channel(items, units, 100.0).map(|v| (v / 100.0).clamp(0.0, 1.0));
    let (saturation, lightness) = (part(saturation)?, part(lightness)?);
    let channel = |offset: f32| {
        let k = (offset + hue / 30.0) % 12.0;
        let reach = saturation * lightness.min(1.0 - lightness);
        lightness - reach * (k - 3.0).min(9.0 - k).clamp(-1.0, 1.0)
    };
    Ok(Color {
        r: channel(0.0),
        g: channel(8.0),
        b: channel(4.0),
        a: alpha(a, units)?,
    })
}

#[derive(Clone, Copy)]
enum MixSpace {
    Srgb,
    LinearSrgb,
    Oklab,
}

fn mix(args: &[Component], units: &Units, current: Color) -> Result<Color, Reject> {
    let parts: Vec<_> = split_commas(args).collect();
    let [space, first, second] = parts[..] else {
        return Err(Reject::Invalid);
    };
    let space = match split_spaces(space)[..] {
        [[Component::Ident(keyword)], [Component::Ident(space)], ..]
            if keyword.eq_ignore_ascii_case("in") =>
        {
            match space.to_ascii_lowercase().as_str() {
                "srgb" => MixSpace::Srgb,
                "srgb-linear" => MixSpace::LinearSrgb,
                "oklab" => MixSpace::Oklab,
                _ => return Err(Reject::Unsupported("this colour space")),
            }
        }
        _ => return Err(Reject::Invalid),
    };
    let (first, first_share) = mix_part(first, units, current)?;
    let (second, second_share) = mix_part(second, units, current)?;
    let (p1, p2) = match (first_share, second_share) {
        (None, None) => (0.5, 0.5),
        (Some(p), None) => (p, 1.0 - p),
        (None, Some(p)) => (1.0 - p, p),
        (Some(p), Some(q)) => (p, q),
    };
    let sum = p1 + p2;
    if sum <= 0.0 {
        return Err(Reject::Invalid);
    }
    let (p1, p2) = (p1 / sum, p2 / sum);
    let alpha = first.a * p1 + second.a * p2;
    let mixed = if alpha == 0.0 {
        [0.0; 3]
    } else {
        let (a, b) = (space.encode(first), space.encode(second));
        std::array::from_fn(|i| (a[i] * first.a * p1 + b[i] * second.a * p2) / alpha)
    };
    let [r, g, b] = space.decode(mixed).map(|part| part.clamp(0.0, 1.0));
    Ok(Color {
        r,
        g,
        b,
        a: alpha * sum.min(1.0),
    })
}

/// A colour of `color-mix()` and its share, which may stand on either side.
fn mix_part(
    items: &[Component],
    units: &Units,
    current: Color,
) -> Result<(Color, Option<f32>), Reject> {
    let parts = split_spaces(items);
    let (value, share) = match parts[..] {
        [value] => (value, None),
        [[Component::Percentage(share)], value] | [value, [Component::Percentage(share)]] => {
            (value, Some(*share / 100.0))
        }
        [value, share] => match channel(share, units, 1.0) {
            Ok(share) => (value, Some(share)),
            Err(_) => return Err(Reject::Invalid),
        },
        _ => return Err(Reject::Invalid),
    };
    if share.is_some_and(|share| !(0.0..=1.0).contains(&share)) {
        return Err(Reject::Invalid);
    }
    Ok((color(value, units, current)?, share))
}

fn to_linear(value: f32) -> f32 {
    if value <= 0.040_45 {
        value / 12.92
    } else {
        ((value + 0.055) / 1.055).powf(2.4)
    }
}

fn from_linear(value: f32) -> f32 {
    if value <= 0.003_130_8 {
        value * 12.92
    } else {
        1.055 * value.powf(1.0 / 2.4) - 0.055
    }
}

fn multiply(matrix: [[f32; 3]; 3], [x, y, z]: [f32; 3]) -> [f32; 3] {
    matrix.map(|[a, b, c]| a * x + b * y + c * z)
}

impl MixSpace {
    fn encode(self, color: Color) -> [f32; 3] {
        let srgb = [color.r, color.g, color.b];
        match self {
            Self::Srgb => srgb,
            Self::LinearSrgb => srgb.map(to_linear),
            Self::Oklab => multiply(
                [
                    [0.210_454_26, 0.793_617_8, -0.004_072_047],
                    [1.977_998_5, -2.428_592_2, 0.450_593_7],
                    [0.025_904_037, 0.782_771_77, -0.808_675_77],
                ],
                multiply(
                    [
                        [0.412_221_46, 0.536_332_55, 0.051_445_995],
                        [0.211_903_5, 0.680_699_5, 0.107_396_96],
                        [0.088_302_46, 0.281_718_85, 0.629_978_7],
                    ],
                    srgb.map(to_linear),
                )
                .map(f32::cbrt),
            ),
        }
    }

    fn decode(self, parts: [f32; 3]) -> [f32; 3] {
        match self {
            Self::Srgb => parts,
            Self::LinearSrgb => parts.map(from_linear),
            Self::Oklab => multiply(
                [
                    [4.076_741_7, -3.307_711_6, 0.230_969_94],
                    [-1.268_438, 2.609_757_4, -0.341_319_38],
                    [-0.004_196_086, -0.703_418_6, 1.707_614_7],
                ],
                multiply(
                    [
                        [1.0, 0.396_337_78, 0.215_803_76],
                        [1.0, -0.105_561_346, -0.063_854_17],
                        [1.0, -0.089_484_18, -1.291_485_5],
                    ],
                    parts,
                )
                .map(|part| part.powi(3)),
            )
            .map(from_linear),
        }
    }
}

fn named(name: &str) -> Option<Color> {
    if name.eq_ignore_ascii_case("transparent") {
        return Some(Color::TRANSPARENT);
    }
    let name = name.to_ascii_lowercase();
    let (_, value) = NAMES.iter().find(|(known, _)| *known == name)?;
    let [_, r, g, b] = value.to_be_bytes();
    Some(Color::from_rgba8([r, g, b, 255]))
}

const NAMES: [(&str, u32); 148] = [
    ("aliceblue", 0xf0f8ff),
    ("antiquewhite", 0xfaebd7),
    ("aqua", 0x00ffff),
    ("aquamarine", 0x7fffd4),
    ("azure", 0xf0ffff),
    ("beige", 0xf5f5dc),
    ("bisque", 0xffe4c4),
    ("black", 0x000000),
    ("blanchedalmond", 0xffebcd),
    ("blue", 0x0000ff),
    ("blueviolet", 0x8a2be2),
    ("brown", 0xa52a2a),
    ("burlywood", 0xdeb887),
    ("cadetblue", 0x5f9ea0),
    ("chartreuse", 0x7fff00),
    ("chocolate", 0xd2691e),
    ("coral", 0xff7f50),
    ("cornflowerblue", 0x6495ed),
    ("cornsilk", 0xfff8dc),
    ("crimson", 0xdc143c),
    ("cyan", 0x00ffff),
    ("darkblue", 0x00008b),
    ("darkcyan", 0x008b8b),
    ("darkgoldenrod", 0xb8860b),
    ("darkgray", 0xa9a9a9),
    ("darkgreen", 0x006400),
    ("darkgrey", 0xa9a9a9),
    ("darkkhaki", 0xbdb76b),
    ("darkmagenta", 0x8b008b),
    ("darkolivegreen", 0x556b2f),
    ("darkorange", 0xff8c00),
    ("darkorchid", 0x9932cc),
    ("darkred", 0x8b0000),
    ("darksalmon", 0xe9967a),
    ("darkseagreen", 0x8fbc8f),
    ("darkslateblue", 0x483d8b),
    ("darkslategray", 0x2f4f4f),
    ("darkslategrey", 0x2f4f4f),
    ("darkturquoise", 0x00ced1),
    ("darkviolet", 0x9400d3),
    ("deeppink", 0xff1493),
    ("deepskyblue", 0x00bfff),
    ("dimgray", 0x696969),
    ("dimgrey", 0x696969),
    ("dodgerblue", 0x1e90ff),
    ("firebrick", 0xb22222),
    ("floralwhite", 0xfffaf0),
    ("forestgreen", 0x228b22),
    ("fuchsia", 0xff00ff),
    ("gainsboro", 0xdcdcdc),
    ("ghostwhite", 0xf8f8ff),
    ("gold", 0xffd700),
    ("goldenrod", 0xdaa520),
    ("gray", 0x808080),
    ("green", 0x008000),
    ("greenyellow", 0xadff2f),
    ("grey", 0x808080),
    ("honeydew", 0xf0fff0),
    ("hotpink", 0xff69b4),
    ("indianred", 0xcd5c5c),
    ("indigo", 0x4b0082),
    ("ivory", 0xfffff0),
    ("khaki", 0xf0e68c),
    ("lavender", 0xe6e6fa),
    ("lavenderblush", 0xfff0f5),
    ("lawngreen", 0x7cfc00),
    ("lemonchiffon", 0xfffacd),
    ("lightblue", 0xadd8e6),
    ("lightcoral", 0xf08080),
    ("lightcyan", 0xe0ffff),
    ("lightgoldenrodyellow", 0xfafad2),
    ("lightgray", 0xd3d3d3),
    ("lightgreen", 0x90ee90),
    ("lightgrey", 0xd3d3d3),
    ("lightpink", 0xffb6c1),
    ("lightsalmon", 0xffa07a),
    ("lightseagreen", 0x20b2aa),
    ("lightskyblue", 0x87cefa),
    ("lightslategray", 0x778899),
    ("lightslategrey", 0x778899),
    ("lightsteelblue", 0xb0c4de),
    ("lightyellow", 0xffffe0),
    ("lime", 0x00ff00),
    ("limegreen", 0x32cd32),
    ("linen", 0xfaf0e6),
    ("magenta", 0xff00ff),
    ("maroon", 0x800000),
    ("mediumaquamarine", 0x66cdaa),
    ("mediumblue", 0x0000cd),
    ("mediumorchid", 0xba55d3),
    ("mediumpurple", 0x9370db),
    ("mediumseagreen", 0x3cb371),
    ("mediumslateblue", 0x7b68ee),
    ("mediumspringgreen", 0x00fa9a),
    ("mediumturquoise", 0x48d1cc),
    ("mediumvioletred", 0xc71585),
    ("midnightblue", 0x191970),
    ("mintcream", 0xf5fffa),
    ("mistyrose", 0xffe4e1),
    ("moccasin", 0xffe4b5),
    ("navajowhite", 0xffdead),
    ("navy", 0x000080),
    ("oldlace", 0xfdf5e6),
    ("olive", 0x808000),
    ("olivedrab", 0x6b8e23),
    ("orange", 0xffa500),
    ("orangered", 0xff4500),
    ("orchid", 0xda70d6),
    ("palegoldenrod", 0xeee8aa),
    ("palegreen", 0x98fb98),
    ("paleturquoise", 0xafeeee),
    ("palevioletred", 0xdb7093),
    ("papayawhip", 0xffefd5),
    ("peachpuff", 0xffdab9),
    ("peru", 0xcd853f),
    ("pink", 0xffc0cb),
    ("plum", 0xdda0dd),
    ("powderblue", 0xb0e0e6),
    ("purple", 0x800080),
    ("rebeccapurple", 0x663399),
    ("red", 0xff0000),
    ("rosybrown", 0xbc8f8f),
    ("royalblue", 0x4169e1),
    ("saddlebrown", 0x8b4513),
    ("salmon", 0xfa8072),
    ("sandybrown", 0xf4a460),
    ("seagreen", 0x2e8b57),
    ("seashell", 0xfff5ee),
    ("sienna", 0xa0522d),
    ("silver", 0xc0c0c0),
    ("skyblue", 0x87ceeb),
    ("slateblue", 0x6a5acd),
    ("slategray", 0x708090),
    ("slategrey", 0x708090),
    ("snow", 0xfffafa),
    ("springgreen", 0x00ff7f),
    ("steelblue", 0x4682b4),
    ("tan", 0xd2b48c),
    ("teal", 0x008080),
    ("thistle", 0xd8bfd8),
    ("tomato", 0xff6347),
    ("turquoise", 0x40e0d0),
    ("violet", 0xee82ee),
    ("wheat", 0xf5deb3),
    ("white", 0xffffff),
    ("whitesmoke", 0xf5f5f5),
    ("yellow", 0xffff00),
    ("yellowgreen", 0x9acd32),
];

#[cfg(test)]
mod tests {
    use super::super::syntax::components;
    use super::*;

    fn read(css: &str) -> Result<[u8; 4], Reject> {
        color(
            &components(css).unwrap(),
            &Units::default(),
            Color::TRANSPARENT,
        )
        .map(Color::to_rgba8)
    }

    #[test]
    fn every_syntax_of_the_same_colour_agrees() {
        for css in [
            "#ff0000",
            "#F00",
            "#ff0000ff",
            "red",
            "rgb(255, 0, 0)",
            "rgba(255 0 0 / 100%)",
            "rgb(100%, 0%, 0%)",
            "hsl(0, 100%, 50%)",
            "hsl(1turn 100% 50%)",
        ] {
            assert_eq!(read(css), Ok([255, 0, 0, 255]), "{css}");
        }
    }

    #[test]
    fn hues_reach_every_channel() {
        assert_eq!(read("hsl(120, 100%, 25%)"), Ok([0, 128, 0, 255]));
        assert_eq!(read("hsl(240, 100%, 50%)"), Ok([0, 0, 255, 255]));
        assert_eq!(read("hsla(0, 0%, 50%, .5)"), Ok([128, 128, 128, 128]));
    }

    #[test]
    fn mixing_with_transparent_keeps_the_hue_and_scales_the_alpha() {
        assert_eq!(
            read("color-mix(in srgb, #204060 25%, transparent)"),
            Ok([0x20, 0x40, 0x60, 64])
        );
    }

    #[test]
    fn mix_shares_are_completed_and_normalised() {
        assert_eq!(
            read("color-mix(in srgb, white, black)"),
            Ok([128, 128, 128, 255])
        );
        assert_eq!(
            read("color-mix(in srgb, white 20%, black 20%)"),
            Ok([128, 128, 128, 102])
        );
    }

    #[test]
    fn oklab_round_trips_and_mixes_perceptually() {
        assert_eq!(
            read("color-mix(in oklab, #336699 100%, black)"),
            Ok([0x33, 0x66, 0x99, 255])
        );
        assert_eq!(
            read("color-mix(in oklab, white, black)"),
            Ok([99, 99, 99, 255])
        );
    }

    #[test]
    fn a_colour_inside_rgb_is_invalid() {
        assert_eq!(read("rgba(rgb(1, 2, 3), 0.8)"), Err(Reject::Invalid));
    }

    #[test]
    fn names_are_sorted_and_unique() {
        assert!(NAMES.windows(2).all(|pair| pair[0].0 < pair[1].0));
    }
}
