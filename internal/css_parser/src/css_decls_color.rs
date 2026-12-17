//! Port of esbuild's "internal/css_parser/css_decls_color.go".

use arena::Alloc;
use compat::{COLOR_FUNCTIONS, HEX_RGBA, HWB, MODERN_RGB_HSL, REBECCA_PURPLE};
use css_ast::{PercentageFlags, Token, WhitespaceFlags, ALLOW_ANY_PERCENTAGE, ALLOW_PERCENTAGE_ABOVE_100};
use css_lexer::{TComma, TDelimSlash, TDimension, TEndOfFile, TFunction, THash, TIdent, TNumber, TPercentage};
use go_std::{
    math,
    strings::{equal_fold, to_lower},
    utf8,
};

use crate::css_color_spaces::*;
use crate::css_parser::Parser;

// These names are shorter than their hex codes
fn short_color_name(hex: u32) -> Option<&'static [u8]> {
    Some(match hex {
        0x000080ff => b"navy",
        0x008000ff => b"green",
        0x008080ff => b"teal",
        0x4b0082ff => b"indigo",
        0x800000ff => b"maroon",
        0x800080ff => b"purple",
        0x808000ff => b"olive",
        0x808080ff => b"gray",
        0xa0522dff => b"sienna",
        0xa52a2aff => b"brown",
        0xc0c0c0ff => b"silver",
        0xcd853fff => b"peru",
        0xd2b48cff => b"tan",
        0xda70d6ff => b"orchid",
        0xdda0ddff => b"plum",
        0xee82eeff => b"violet",
        0xf0e68cff => b"khaki",
        0xf0ffffff => b"azure",
        0xf5deb3ff => b"wheat",
        0xf5f5dcff => b"beige",
        0xfa8072ff => b"salmon",
        0xfaf0e6ff => b"linen",
        0xff0000ff => b"red",
        0xff6347ff => b"tomato",
        0xff7f50ff => b"coral",
        0xffa500ff => b"orange",
        0xffc0cbff => b"pink",
        0xffd700ff => b"gold",
        0xffe4c4ff => b"bisque",
        0xfffafaff => b"snow",
        0xfffff0ff => b"ivory",
        _ => return None,
    })
}

fn color_name_to_hex(name: &str) -> Option<u32> {
    Some(match name {
        "black" => 0x000000ff,
        "silver" => 0xc0c0c0ff,
        "gray" => 0x808080ff,
        "white" => 0xffffffff,
        "maroon" => 0x800000ff,
        "red" => 0xff0000ff,
        "purple" => 0x800080ff,
        "fuchsia" => 0xff00ffff,
        "green" => 0x008000ff,
        "lime" => 0x00ff00ff,
        "olive" => 0x808000ff,
        "yellow" => 0xffff00ff,
        "navy" => 0x000080ff,
        "blue" => 0x0000ffff,
        "teal" => 0x008080ff,
        "aqua" => 0x00ffffff,
        "orange" => 0xffa500ff,
        "aliceblue" => 0xf0f8ffff,
        "antiquewhite" => 0xfaebd7ff,
        "aquamarine" => 0x7fffd4ff,
        "azure" => 0xf0ffffff,
        "beige" => 0xf5f5dcff,
        "bisque" => 0xffe4c4ff,
        "blanchedalmond" => 0xffebcdff,
        "blueviolet" => 0x8a2be2ff,
        "brown" => 0xa52a2aff,
        "burlywood" => 0xdeb887ff,
        "cadetblue" => 0x5f9ea0ff,
        "chartreuse" => 0x7fff00ff,
        "chocolate" => 0xd2691eff,
        "coral" => 0xff7f50ff,
        "cornflowerblue" => 0x6495edff,
        "cornsilk" => 0xfff8dcff,
        "crimson" => 0xdc143cff,
        "cyan" => 0x00ffffff,
        "darkblue" => 0x00008bff,
        "darkcyan" => 0x008b8bff,
        "darkgoldenrod" => 0xb8860bff,
        "darkgray" => 0xa9a9a9ff,
        "darkgreen" => 0x006400ff,
        "darkgrey" => 0xa9a9a9ff,
        "darkkhaki" => 0xbdb76bff,
        "darkmagenta" => 0x8b008bff,
        "darkolivegreen" => 0x556b2fff,
        "darkorange" => 0xff8c00ff,
        "darkorchid" => 0x9932ccff,
        "darkred" => 0x8b0000ff,
        "darksalmon" => 0xe9967aff,
        "darkseagreen" => 0x8fbc8fff,
        "darkslateblue" => 0x483d8bff,
        "darkslategray" => 0x2f4f4fff,
        "darkslategrey" => 0x2f4f4fff,
        "darkturquoise" => 0x00ced1ff,
        "darkviolet" => 0x9400d3ff,
        "deeppink" => 0xff1493ff,
        "deepskyblue" => 0x00bfffff,
        "dimgray" => 0x696969ff,
        "dimgrey" => 0x696969ff,
        "dodgerblue" => 0x1e90ffff,
        "firebrick" => 0xb22222ff,
        "floralwhite" => 0xfffaf0ff,
        "forestgreen" => 0x228b22ff,
        "gainsboro" => 0xdcdcdcff,
        "ghostwhite" => 0xf8f8ffff,
        "gold" => 0xffd700ff,
        "goldenrod" => 0xdaa520ff,
        "greenyellow" => 0xadff2fff,
        "grey" => 0x808080ff,
        "honeydew" => 0xf0fff0ff,
        "hotpink" => 0xff69b4ff,
        "indianred" => 0xcd5c5cff,
        "indigo" => 0x4b0082ff,
        "ivory" => 0xfffff0ff,
        "khaki" => 0xf0e68cff,
        "lavender" => 0xe6e6faff,
        "lavenderblush" => 0xfff0f5ff,
        "lawngreen" => 0x7cfc00ff,
        "lemonchiffon" => 0xfffacdff,
        "lightblue" => 0xadd8e6ff,
        "lightcoral" => 0xf08080ff,
        "lightcyan" => 0xe0ffffff,
        "lightgoldenrodyellow" => 0xfafad2ff,
        "lightgray" => 0xd3d3d3ff,
        "lightgreen" => 0x90ee90ff,
        "lightgrey" => 0xd3d3d3ff,
        "lightpink" => 0xffb6c1ff,
        "lightsalmon" => 0xffa07aff,
        "lightseagreen" => 0x20b2aaff,
        "lightskyblue" => 0x87cefaff,
        "lightslategray" => 0x778899ff,
        "lightslategrey" => 0x778899ff,
        "lightsteelblue" => 0xb0c4deff,
        "lightyellow" => 0xffffe0ff,
        "limegreen" => 0x32cd32ff,
        "linen" => 0xfaf0e6ff,
        "magenta" => 0xff00ffff,
        "mediumaquamarine" => 0x66cdaaff,
        "mediumblue" => 0x0000cdff,
        "mediumorchid" => 0xba55d3ff,
        "mediumpurple" => 0x9370dbff,
        "mediumseagreen" => 0x3cb371ff,
        "mediumslateblue" => 0x7b68eeff,
        "mediumspringgreen" => 0x00fa9aff,
        "mediumturquoise" => 0x48d1ccff,
        "mediumvioletred" => 0xc71585ff,
        "midnightblue" => 0x191970ff,
        "mintcream" => 0xf5fffaff,
        "mistyrose" => 0xffe4e1ff,
        "moccasin" => 0xffe4b5ff,
        "navajowhite" => 0xffdeadff,
        "oldlace" => 0xfdf5e6ff,
        "olivedrab" => 0x6b8e23ff,
        "orangered" => 0xff4500ff,
        "orchid" => 0xda70d6ff,
        "palegoldenrod" => 0xeee8aaff,
        "palegreen" => 0x98fb98ff,
        "paleturquoise" => 0xafeeeeff,
        "palevioletred" => 0xdb7093ff,
        "papayawhip" => 0xffefd5ff,
        "peachpuff" => 0xffdab9ff,
        "peru" => 0xcd853fff,
        "pink" => 0xffc0cbff,
        "plum" => 0xdda0ddff,
        "powderblue" => 0xb0e0e6ff,
        "rosybrown" => 0xbc8f8fff,
        "royalblue" => 0x4169e1ff,
        "saddlebrown" => 0x8b4513ff,
        "salmon" => 0xfa8072ff,
        "sandybrown" => 0xf4a460ff,
        "seagreen" => 0x2e8b57ff,
        "seashell" => 0xfff5eeff,
        "sienna" => 0xa0522dff,
        "skyblue" => 0x87ceebff,
        "slateblue" => 0x6a5acdff,
        "slategray" => 0x708090ff,
        "slategrey" => 0x708090ff,
        "snow" => 0xfffafaff,
        "springgreen" => 0x00ff7fff,
        "steelblue" => 0x4682b4ff,
        "tan" => 0xd2b48cff,
        "thistle" => 0xd8bfd8ff,
        "tomato" => 0xff6347ff,
        "turquoise" => 0x40e0d0ff,
        "violet" => 0xee82eeff,
        "wheat" => 0xf5deb3ff,
        "whitesmoke" => 0xf5f5f5ff,
        "yellowgreen" => 0x9acd32ff,
        "rebeccapurple" => 0x663399ff,
        _ => return None,
    })
}

pub(crate) fn parse_hex(text: &[u8]) -> Option<u32> {
    let mut hex = 0u32;
    for (_, c) in utf8::runes(text) {
        hex <<= 4;
        hex |= match c {
            '0'..='9' => c as u32 - '0' as u32,
            'a'..='f' => c as u32 - ('a' as u32 - 10),
            'A'..='F' => c as u32 - ('A' as u32 - 10),
            _ => return None,
        };
    }
    Some(hex)
}

// 0xAABBCCDD => 0xABCD
pub(crate) fn compact_hex(v: u32) -> u32 {
    ((v & 0x0FF00000) >> 12) | ((v & 0x00000FF0) >> 4)
}

// 0xABCD => 0xAABBCCDD
pub(crate) fn expand_hex(v: u32) -> u32 {
    ((v & 0xF000) << 16) | ((v & 0xFF00) << 12) | ((v & 0x0FF0) << 8) | ((v & 0x00FF) << 4) | (v & 0x000F)
}

pub(crate) fn hex_r(v: u32) -> usize {
    (v >> 24) as usize
}
pub(crate) fn hex_g(v: u32) -> usize {
    ((v >> 16) & 255) as usize
}
pub(crate) fn hex_b(v: u32) -> usize {
    ((v >> 8) & 255) as usize
}
pub(crate) fn hex_a(v: u32) -> usize {
    (v & 255) as usize
}

pub(crate) fn float_to_string_for_color(a: f64) -> String {
    // Note: Go's %.03f uses fixed precision and spells infinities with a sign.
    if a.is_infinite() {
        return if a.is_sign_negative() { "-Inf" } else { "+Inf" }.to_owned();
    }
    let mut text = format!("{a:.3}");
    while text.ends_with('0') {
        text.pop();
    }
    if text.ends_with('.') {
        text.pop();
    }
    text
}

// Note: Use the CSS AST's strconv.ParseFloat implementation, including
// Go's rejection of overflow and the NaN payload used by Go.
pub(crate) fn parse_float(text: &[u8]) -> Option<f64> {
    Token { kind: TNumber, text, ..Default::default() }.number_or_fraction_for_percentage(1.0, PercentageFlags(0))
}

pub(crate) fn degrees_for_angle(token: &Token<'_>) -> Option<f64> {
    match token.kind {
        TNumber => parse_float(token.text),
        TDimension => {
            let value = parse_float(token.dimension_value())?;
            match token.dimension_unit() {
                b"deg" => Some(value),
                b"grad" => Some(value * (360.0 / 400.0)),
                b"rad" => Some(value * (180.0 / std::f64::consts::PI)),
                b"turn" => Some(value * 360.0),
                _ => None,
            }
        }
        _ => None,
    }
}

fn lower_alpha_percentage_to_number<'a>(alloc: Alloc<'a>, token: &mut Token<'a>) {
    if token.kind == TPercentage {
        if let Some(value) = parse_float(token.percentage_value()) {
            token.kind = TNumber;
            token.text = alloc.slice(float_to_string_for_color(value / 100.0).as_bytes());
        }
    }
}

impl<'a> Parser<'a, '_> {
    // Convert newer color syntax to older color syntax for older browsers
    pub(crate) fn lower_and_minify_color(
        &mut self,
        mut token: Token<'a>,
        would_clip_color: Option<&mut bool>,
    ) -> Token<'a> {
        let text = token.text;
        let unsupported = self.options.unsupported_css_features;
        match token.kind {
            THash => {
                if unsupported.has(HEX_RGBA) {
                    match text.len() {
                        4 => {
                            // "#1234" => "rgba(1, 2, 3, 0.004)"
                            if let Some(hex) = parse_hex(text) {
                                let hex = expand_hex(hex);
                                return self.try_to_generate_color(
                                    token,
                                    ParsedColor { hex, ..Default::default() },
                                    None,
                                );
                            }
                        }
                        8 => {
                            // "#12345678" => "rgba(18, 52, 86, 0.47)"
                            if let Some(hex) = parse_hex(text) {
                                return self.try_to_generate_color(
                                    token,
                                    ParsedColor { hex, ..Default::default() },
                                    None,
                                );
                            }
                        }
                        _ => {}
                    }
                }
            }
            TIdent => {
                if unsupported.has(REBECCA_PURPLE) && equal_fold(&utf8::to_string_like_go(text), "rebeccapurple") {
                    token.kind = THash;
                    token.text = b"663399";
                }
            }
            TFunction => {
                let text = utf8::to_string_like_go(text);
                match to_lower(&text).as_str() {
                    "rgb" | "rgba" | "hsl" | "hsla" => {
                        if unsupported.has(MODERN_RGB_HSL) {
                            let args = token.children.as_deref_mut().unwrap();
                            let mut remove_alpha = false;
                            let mut add_alpha = false;

                            // "hsl(1deg, 2%, 3%)" => "hsl(1, 2%, 3%)"
                            if (text == "hsl" || text == "hsla") && !args.is_empty() {
                                if let Some(degrees) = degrees_for_angle(&args[0]) {
                                    args[0].kind = TNumber;
                                    args[0].text = self.alloc.slice(float_to_string_for_color(degrees).as_bytes());
                                }
                            }

                            // These check for "IsNumeric" to reject "var()" since a single "var()"
                            // can substitute for multiple tokens and that messes up pattern matching
                            match args.len() {
                                3 => {
                                    // "rgba(1 2 3)" => "rgb(1, 2, 3)"
                                    // "hsla(1 2% 3%)" => "hsl(1, 2%, 3%)"
                                    if args[0].kind.is_numeric()
                                        && args[1].kind.is_numeric()
                                        && args[2].kind.is_numeric()
                                    {
                                        remove_alpha = true;
                                        args[0].whitespace = WhitespaceFlags(0);
                                        args[1].whitespace = WhitespaceFlags(0);
                                        // Note: Insert the commas in reverse order to move the
                                        // existing arguments instead of copying arena-owned trees.
                                        args.insert(self.alloc, 2, self.comma_token(token.loc));
                                        args.insert(self.alloc, 1, self.comma_token(token.loc));
                                    }
                                }
                                5 => {
                                    // "rgba(1, 2, 3)" => "rgb(1, 2, 3)"
                                    // "hsla(1, 2%, 3%)" => "hsl(1%, 2%, 3%)"
                                    if args[0].kind.is_numeric()
                                        && args[1].kind == TComma
                                        && args[2].kind.is_numeric()
                                        && args[3].kind == TComma
                                        && args[4].kind.is_numeric()
                                    {
                                        remove_alpha = true;
                                    }
                                    // "rgb(1 2 3 / 4%)" => "rgba(1, 2, 3, 0.04)"
                                    // "hsl(1 2% 3% / 4%)" => "hsla(1, 2%, 3%, 0.04)"
                                    else if args[0].kind.is_numeric()
                                        && args[1].kind.is_numeric()
                                        && args[2].kind.is_numeric()
                                        && args[3].kind == TDelimSlash
                                        && args[4].kind.is_numeric()
                                    {
                                        add_alpha = true;
                                        args[0].whitespace = WhitespaceFlags(0);
                                        args[1].whitespace = WhitespaceFlags(0);
                                        args[2].whitespace = WhitespaceFlags(0);
                                        lower_alpha_percentage_to_number(self.alloc, &mut args[4]);
                                        args[3] = self.comma_token(token.loc);
                                        args.insert(self.alloc, 2, self.comma_token(token.loc));
                                        args.insert(self.alloc, 1, self.comma_token(token.loc));
                                    }
                                }
                                7 => {
                                    // "rgb(1%, 2%, 3%, 4%)" => "rgba(1%, 2%, 3%, 0.04)"
                                    // "hsl(1, 2%, 3%, 4%)" => "hsla(1, 2%, 3%, 0.04)"
                                    if args[0].kind.is_numeric()
                                        && args[1].kind == TComma
                                        && args[2].kind.is_numeric()
                                        && args[3].kind == TComma
                                        && args[4].kind.is_numeric()
                                        && args[5].kind == TComma
                                        && args[6].kind.is_numeric()
                                    {
                                        add_alpha = true;
                                        lower_alpha_percentage_to_number(self.alloc, &mut args[6]);
                                    }
                                }
                                _ => {}
                            }
                            if remove_alpha {
                                if equal_fold(&text, "rgba") {
                                    token.text = b"rgb";
                                } else if equal_fold(&text, "hsla") {
                                    token.text = b"hsl";
                                }
                            } else if add_alpha {
                                if equal_fold(&text, "rgb") {
                                    token.text = b"rgba";
                                } else if equal_fold(&text, "hsl") {
                                    token.text = b"hsla";
                                }
                            }
                        }
                    }
                    "hwb" => {
                        if unsupported.has(HWB) {
                            if let Some(color) = parse_color(&token) {
                                return self.try_to_generate_color(token, color, would_clip_color);
                            }
                        }
                    }
                    "color" | "lab" | "lch" | "oklab" | "oklch" => {
                        if unsupported.has(COLOR_FUNCTIONS) {
                            if let Some(color) = parse_color(&token) {
                                return self.try_to_generate_color(token, color, would_clip_color);
                            }
                        }
                    }
                    _ => {}
                }
            }
            _ => {}
        }

        // When minifying, try to parse the color and print it back out. This minifies
        // the color because we always print it out using the shortest encoding.
        if self.options.minify_syntax {
            if let Some(hex) = parse_color(&token) {
                token = self.try_to_generate_color(token, hex, would_clip_color);
            }
        }
        token
    }
}

#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct ParsedColor {
    // Color if hasColorSpace == true
    pub(crate) x: F64,
    pub(crate) y: F64,
    pub(crate) z: F64,
    pub(crate) hex: u32, // color and alpha if hasColorSpace == false, alpha if hasColorSpace == true
    pub(crate) has_color_space: bool,
}

pub(crate) fn looks_like_color(token: &Token<'_>) -> bool {
    match token.kind {
        TIdent => color_name_to_hex(&to_lower(&utf8::to_string_like_go(token.text))).is_some(),
        THash => matches!(token.text.len(), 3 | 4 | 6 | 8) && parse_hex(token.text).is_some(),
        TFunction => matches!(
            to_lower(&utf8::to_string_like_go(token.text)).as_str(),
            "color-mix" | "color" | "hsl" | "hsla" | "hwb" | "lab" | "lch" | "oklab" | "oklch" | "rgb" | "rgba"
        ),
        _ => false,
    }
}

pub(crate) fn parse_color(token: &Token<'_>) -> Option<ParsedColor> {
    let text = token.text;
    match token.kind {
        TIdent => {
            let hex = color_name_to_hex(&to_lower(&utf8::to_string_like_go(text)))?;
            Some(ParsedColor { hex, ..Default::default() })
        }
        THash => {
            let hex = match text.len() {
                // "#123"
                3 => (expand_hex(parse_hex(text)?) << 8) | 0xFF,
                // "#1234"
                4 => expand_hex(parse_hex(text)?),
                // "#112233"
                6 => (parse_hex(text)? << 8) | 0xFF,
                // "#11223344"
                8 => parse_hex(text)?,
                _ => return None,
            };
            Some(ParsedColor { hex, ..Default::default() })
        }
        TFunction => {
            let lower_text = to_lower(&utf8::to_string_like_go(text));
            let args = token.children.as_ref()?;
            let no_alpha = Token::default();
            match lower_text.as_str() {
                "rgb" | "rgba" => {
                    let (r, g, b, a) = match args.len() {
                        // "rgb(1 2 3)"
                        3 => (&args[0], &args[1], &args[2], &no_alpha),
                        // "rgba(1, 2, 3)"
                        5 if args[1].kind == TComma && args[3].kind == TComma => {
                            (&args[0], &args[2], &args[4], &no_alpha)
                        }
                        // "rgb(1 2 3 / 4%)"
                        5 if args[3].kind == TDelimSlash => (&args[0], &args[1], &args[2], &args[4]),
                        // "rgb(1%, 2%, 3%, 4%)"
                        7 if args[1].kind == TComma && args[3].kind == TComma && args[5].kind == TComma => {
                            (&args[0], &args[2], &args[4], &args[6])
                        }
                        _ => return None,
                    };
                    let r = parse_color_byte(r, 1.0)?;
                    let g = parse_color_byte(g, 1.0)?;
                    let b = parse_color_byte(b, 1.0)?;
                    let a = parse_alpha_byte(a)?;
                    Some(ParsedColor { hex: (r << 24) | (g << 16) | (b << 8) | a, ..Default::default() })
                }
                "hsl" | "hsla" => {
                    let (h, s, l, a) = match args.len() {
                        // "hsl(1 2 3)"
                        3 => (&args[0], &args[1], &args[2], &no_alpha),
                        // "hsla(1, 2, 3)"
                        5 if args[1].kind == TComma && args[3].kind == TComma => {
                            (&args[0], &args[2], &args[4], &no_alpha)
                        }
                        // "hsl(1 2 3 / 4%)"
                        5 if args[3].kind == TDelimSlash => (&args[0], &args[1], &args[2], &args[4]),
                        // "hsl(1%, 2%, 3%, 4%)"
                        7 if args[1].kind == TComma && args[3].kind == TComma && args[5].kind == TComma => {
                            (&args[0], &args[2], &args[4], &args[6])
                        }
                        _ => return None,
                    };
                    // HSL => RGB
                    let h = degrees_for_angle(h)?;
                    let s = s.clamped_fraction_for_percentage()?;
                    let l = l.clamped_fraction_for_percentage()?;
                    let a = parse_alpha_byte(a)?;
                    let (r, g, b) = hsl_to_rgb(new_f64(h), new_f64(s), new_f64(l));
                    Some(ParsedColor { hex: pack_rgba(r, g, b, a), ..Default::default() })
                }
                "hwb" => {
                    let (h, s, l, a) = match args.len() {
                        // "hwb(1 2 3)"
                        3 => (&args[0], &args[1], &args[2], &no_alpha),
                        // "hwb(1 2 3 / 4%)"
                        5 if args[3].kind == TDelimSlash => (&args[0], &args[1], &args[2], &args[4]),
                        _ => return None,
                    };
                    // HWB => RGB
                    let h = degrees_for_angle(h)?;
                    let white = s.clamped_fraction_for_percentage()?;
                    let black = l.clamped_fraction_for_percentage()?;
                    let a = parse_alpha_byte(a)?;
                    let (r, g, b) = hwb_to_rgb(new_f64(h), new_f64(white), new_f64(black));
                    Some(ParsedColor { hex: pack_rgba(r, g, b, a), ..Default::default() })
                }
                "color" => {
                    let (color_space, alpha) = match args.len() {
                        // "color(xyz 1 2 3)"
                        4 => (&args[0], &no_alpha),
                        // "color(xyz 1 2 3 / 50%)"
                        6 if args[4].kind == TDelimSlash => (&args[0], &args[5]),
                        _ => return None,
                    };
                    if color_space.kind != TIdent {
                        return None;
                    }
                    let v0 = new_f64(args[1].number_or_fraction_for_percentage(1.0, PercentageFlags(0))?);
                    let v1 = new_f64(args[2].number_or_fraction_for_percentage(1.0, PercentageFlags(0))?);
                    let v2 = new_f64(args[3].number_or_fraction_for_percentage(1.0, PercentageFlags(0))?);
                    let a = parse_alpha_byte(alpha)?;
                    let (x, y, z) = match to_lower(&utf8::to_string_like_go(color_space.text)).as_str() {
                        "a98-rgb" => {
                            let (r, g, b) = lin_a98rgb(v0, v1, v2);
                            lin_a98rgb_to_xyz(r, g, b)
                        }
                        "display-p3" => {
                            let (r, g, b) = lin_p3(v0, v1, v2);
                            lin_p3_to_xyz(r, g, b)
                        }
                        "prophoto-rgb" => {
                            let (r, g, b) = lin_prophoto(v0, v1, v2);
                            let (x, y, z) = lin_prophoto_to_xyz(r, g, b);
                            d50_to_d65(x, y, z)
                        }
                        "rec2020" => {
                            let (r, g, b) = lin_2020(v0, v1, v2);
                            lin_2020_to_xyz(r, g, b)
                        }
                        "srgb" => {
                            let (r, g, b) = lin_srgb(v0, v1, v2);
                            lin_srgb_to_xyz(r, g, b)
                        }
                        "srgb-linear" => lin_srgb_to_xyz(v0, v1, v2),
                        "xyz" | "xyz-d65" => (v0, v1, v2),
                        "xyz-d50" => d50_to_d65(v0, v1, v2),
                        _ => return None,
                    };
                    Some(ParsedColor { has_color_space: true, x, y, z, hex: a })
                }
                "lab" | "lch" | "oklab" | "oklch" => {
                    let (v0, v1, v2, alpha) = match args.len() {
                        // "lab(1 2 3)"
                        3 => (&args[0], &args[1], &args[2], &no_alpha),
                        // "lab(1 2 3 / 50%)"
                        5 if args[3].kind == TDelimSlash => (&args[0], &args[1], &args[2], &args[4]),
                        _ => return None,
                    };
                    if v0.kind == TEndOfFile {
                        return None;
                    }
                    let alpha = parse_alpha_byte(alpha)?;
                    let (x, y, z) = match lower_text.as_str() {
                        "lab" => {
                            let v0 = new_f64(v0.number_or_fraction_for_percentage(100.0, PercentageFlags(0))?);
                            let v1 = new_f64(v1.number_or_fraction_for_percentage(125.0, ALLOW_ANY_PERCENTAGE)?);
                            let v2 = new_f64(v2.number_or_fraction_for_percentage(125.0, ALLOW_ANY_PERCENTAGE)?);
                            let (x, y, z) = lab_to_xyz(v0, v1, v2);
                            d50_to_d65(x, y, z)
                        }
                        "lch" => {
                            let v0 = new_f64(v0.number_or_fraction_for_percentage(100.0, PercentageFlags(0))?);
                            let v1 = new_f64(v1.number_or_fraction_for_percentage(125.0, ALLOW_PERCENTAGE_ABOVE_100)?);
                            let v2 = new_f64(degrees_for_angle(v2)?);
                            let (l, a, b) = lch_to_lab(v0, v1, v2);
                            let (x, y, z) = lab_to_xyz(l, a, b);
                            d50_to_d65(x, y, z)
                        }
                        "oklab" => {
                            let v0 = new_f64(v0.number_or_fraction_for_percentage(1.0, PercentageFlags(0))?);
                            let v1 = new_f64(v1.number_or_fraction_for_percentage(0.4, ALLOW_ANY_PERCENTAGE)?);
                            let v2 = new_f64(v2.number_or_fraction_for_percentage(0.4, ALLOW_ANY_PERCENTAGE)?);
                            oklab_to_xyz(v0, v1, v2)
                        }
                        "oklch" => {
                            let v0 = new_f64(v0.number_or_fraction_for_percentage(1.0, PercentageFlags(0))?);
                            let v1 = new_f64(v1.number_or_fraction_for_percentage(0.4, ALLOW_PERCENTAGE_ABOVE_100)?);
                            let v2 = new_f64(degrees_for_angle(v2)?);
                            let (l, a, b) = oklch_to_oklab(v0, v1, v2);
                            oklab_to_xyz(l, a, b)
                        }
                        _ => unreachable!(),
                    };
                    Some(ParsedColor { has_color_space: true, x, y, z, hex: alpha })
                }
                _ => None,
            }
        }
        _ => None,
    }
}

// Reference: https://drafts.csswg.org/css-color/#hwb-to-rgb
pub(crate) fn hwb_to_rgb(hue: F64, white: F64, black: F64) -> (F64, F64, F64) {
    if white.add(black).value() >= 1.0 {
        let gray = white.div(white.add(black));
        return (gray, gray, gray);
    }
    let delta = white.add(black).neg().add_const(1.0);
    let (r, g, b) = hsl_to_rgb(hue, new_f64(1.0), new_f64(0.5));
    let r = delta.mul(r).add(white);
    let g = delta.mul(g).add(white);
    let b = delta.mul(b).add(white);
    (r, g, b)
}

// Reference https://drafts.csswg.org/css-color/#hsl-to-rgb
pub(crate) fn hsl_to_rgb(hue: F64, sat: F64, light: F64) -> (F64, F64, F64) {
    let hue = hue.div_const(360.0);
    let t2 = if light.value() <= 0.5 { sat.add_const(1.0).mul(light) } else { light.add(sat).sub(light.mul(sat)) };
    let t1 = light.mul_const(2.0).sub(t2);
    let r = hue_to_rgb(t1, t2, hue.add_const(1.0 / 3.0));
    let g = hue_to_rgb(t1, t2, hue);
    let b = hue_to_rgb(t1, t2, hue.sub_const(1.0 / 3.0));
    (r, g, b)
}

pub(crate) fn hue_to_rgb(t1: F64, t2: F64, hue: F64) -> F64 {
    let hue = hue.sub(hue.floor());
    let hue = hue.mul_const(6.0);
    if hue.value() < 1.0 {
        lerp(t1, t2, hue)
    } else if hue.value() < 3.0 {
        t2
    } else if hue.value() < 4.0 {
        lerp(t1, t2, hue.neg().add_const(4.0))
    } else {
        t1
    }
}

pub(crate) fn pack_rgba(rf: F64, gf: F64, bf: F64, a: u32) -> u32 {
    let r = float_to_byte(rf.value());
    let g = float_to_byte(gf.value());
    let b = float_to_byte(bf.value());
    (r << 24) | (g << 16) | (b << 8) | a
}

pub(crate) fn float_to_byte(f: f64) -> u32 {
    let i = math::round(f * 255.0) as isize;
    i.clamp(0, 255) as u32
}

pub(crate) fn parse_alpha_byte(token: &Token<'_>) -> Option<u32> {
    if token.kind == TEndOfFile {
        return Some(255);
    }
    parse_color_byte(token, 255.0)
}

pub(crate) fn parse_color_byte(token: &Token<'_>, scale: f64) -> Option<u32> {
    let i = match token.kind {
        TNumber => math::round(parse_float(token.text)? * scale) as isize,
        TPercentage => math::round(parse_float(token.percentage_value())? * (255.0 / 100.0)) as isize,
        _ => return None,
    };
    Some(i.clamp(0, 255) as u32)
}

pub(crate) fn try_to_convert_to_hex_without_clipping(x: F64, y: F64, z: F64, a: u32) -> Option<u32> {
    let (r, g, b) = xyz_to_lin_srgb(x, y, z);
    let (r, g, b) = gam_srgb(r, g, b);
    if r.value() < -0.5 / 255.0
        || r.value() > 255.5 / 255.0
        || g.value() < -0.5 / 255.0
        || g.value() > 255.5 / 255.0
        || b.value() < -0.5 / 255.0
        || b.value() > 255.5 / 255.0
    {
        return None;
    }
    Some(pack_rgba(r, g, b, a))
}

impl<'a> Parser<'a, '_> {
    pub(crate) fn try_to_generate_color(
        &self,
        mut token: Token<'a>,
        color: ParsedColor,
        would_clip_color: Option<&mut bool>,
    ) -> Token<'a> {
        // Note: Do NOT remove color information from fully transparent colors.
        // Safari behaves differently than other browsers for color interpolation:
        // https://css-tricks.com/thing-know-gradients-transparent-black/

        // Attempt to convert other color spaces to sRGB, and only continue if the
        // result (rounded to the nearest byte) will be in the 0-to-1 sRGB range
        let hex = if !color.has_color_space {
            color.hex
        } else if let Some(result) = try_to_convert_to_hex_without_clipping(color.x, color.y, color.z, color.hex) {
            result
        } else if let Some(would_clip_color) = would_clip_color {
            *would_clip_color = true;
            return token;
        } else {
            let (r, g, b) = gamut_mapping_xyz_to_srgb(color.x, color.y, color.z);
            pack_rgba(r, g, b, color.hex)
        };

        if hex_a(hex) == 255 {
            token.children = None;
            if let Some(name) = short_color_name(hex).filter(|_| self.options.minify_syntax) {
                token.kind = TIdent;
                token.text = name;
            } else {
                token.kind = THash;
                let hex = hex >> 8;
                let compact = compact_hex(hex);
                if self.options.minify_syntax && hex == expand_hex(compact) {
                    token.text = self.alloc.slice(format!("{compact:03x}").as_bytes());
                } else {
                    token.text = self.alloc.slice(format!("{hex:06x}").as_bytes());
                }
            }
        } else if !self.options.unsupported_css_features.has(HEX_RGBA) {
            token.children = None;
            token.kind = THash;
            let compact = compact_hex(hex);
            if self.options.minify_syntax && hex == expand_hex(compact) {
                token.text = self.alloc.slice(format!("{compact:04x}").as_bytes());
            } else {
                token.text = self.alloc.slice(format!("{hex:08x}").as_bytes());
            }
        } else {
            token.kind = TFunction;
            token.text = b"rgba";
            let loc = token.loc;
            let index = hex_a(hex) * 4;
            let alpha = &ALPHA_FRACTION_TABLE[index..index + 4];
            let alpha = alpha.split_once(' ').map_or(alpha, |(s, _)| s);
            let number = |text| Token { loc, kind: TNumber, text, ..Default::default() };
            token.children = Some(self.alloc.new_box(self.alloc.vec_from_iter([
                number(self.alloc.slice(hex_r(hex).to_string().as_bytes())),
                self.comma_token(loc),
                number(self.alloc.slice(hex_g(hex).to_string().as_bytes())),
                self.comma_token(loc),
                number(self.alloc.slice(hex_b(hex).to_string().as_bytes())),
                self.comma_token(loc),
                number(alpha.as_bytes()),
            ])));
        }

        token
    }
}

// Every four characters in this table is the fraction for that index
const ALPHA_FRACTION_TABLE: &str = concat!(
    "0   .004.008.01 .016.02 .024.027.03 .035.04 .043.047.05 .055.06 ",
    ".063.067.07 .075.08 .082.086.09 .094.098.1  .106.11 .114.118.12 ",
    ".125.13 .133.137.14 .145.15 .153.157.16 .165.17 .173.176.18 .184",
    ".19 .192.196.2  .204.208.21 .216.22 .224.227.23 .235.24 .243.247",
    ".25 .255.26 .263.267.27 .275.28 .282.286.29 .294.298.3  .306.31 ",
    ".314.318.32 .325.33 .333.337.34 .345.35 .353.357.36 .365.37 .373",
    ".376.38 .384.39 .392.396.4  .404.408.41 .416.42 .424.427.43 .435",
    ".44 .443.447.45 .455.46 .463.467.47 .475.48 .482.486.49 .494.498",
    ".5  .506.51 .514.518.52 .525.53 .533.537.54 .545.55 .553.557.56 ",
    ".565.57 .573.576.58 .584.59 .592.596.6  .604.608.61 .616.62 .624",
    ".627.63 .635.64 .643.647.65 .655.66 .663.667.67 .675.68 .682.686",
    ".69 .694.698.7  .706.71 .714.718.72 .725.73 .733.737.74 .745.75 ",
    ".753.757.76 .765.77 .773.776.78 .784.79 .792.796.8  .804.808.81 ",
    ".816.82 .824.827.83 .835.84 .843.847.85 .855.86 .863.867.87 .875",
    ".88 .882.886.89 .894.898.9  .906.91 .914.918.92 .925.93 .933.937",
    ".94 .945.95 .953.957.96 .965.97 .973.976.98 .984.99 .992.9961   ",
);
