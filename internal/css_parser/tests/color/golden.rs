//! Direct tests of the declaration helpers, independent of process_declarations.
//! Regenerate with tools/run_oracle.sh css_parser. tools/oracle/css_parser/color_transcript.sh N prints
//! the full Go transcript for line N of color.tsv.

use std::fmt::Write as _;

use arena::Arena;
use css_ast::Token;
use go_std::strconv;
use logger::{new_defer_log, DeferLogNoVerboseOrDebug, Loc, Msg, OutputOptions, TerminalInfo};

use crate::css_color_spaces::*;
use crate::css_decls_color as color;
use crate::css_parser::{Options, Parser};

const CASES: &str = include_str!("../golden/color.tsv");

fn check_rows(kind: &str, run: impl Fn(&[&str]) -> String) {
    let mut count = 0;
    for (index, row) in CASES.lines().enumerate() {
        let mut fields: Vec<_> = row.split('\t').collect();
        if fields[0] != kind {
            continue;
        }
        let expected = fields.pop().unwrap();
        let transcript = run(&fields[1..]);
        count += 1;
        if let Some(sample) = expected.strip_prefix('=') {
            assert_eq!(transcript, format!("{sample} "), "color.tsv:{} {row}", index + 1);
            continue;
        }
        let hash = u64::from_str_radix(expected, 16).unwrap();
        let actual =
            transcript.bytes().fold(0xcbf29ce484222325u64, |h, b| (h ^ u64::from(b)).wrapping_mul(0x100000001b3));
        assert_eq!(actual, hash, "color.tsv:{} {row}\n{transcript}", index + 1);
    }
    assert!(count > 0, "missing {kind} rows");
}

fn number(s: &str) -> F64 {
    new_f64(f64::from_bits(u64::from_str_radix(s, 16).unwrap()))
}

fn bits(v: F64) -> u64 {
    v.value().to_bits()
}

#[test]
fn color_spaces() {
    check_rows("space", |args| {
        let (x, y, z) = (number(args[0]), number(args[1]), number(args[2]));
        let mut s = String::new();
        let mut push = |(r, g, b)| {
            write!(s, "{:016x}{:016x}{:016x} ", bits(r), bits(g), bits(b)).unwrap();
        };
        for f in [
            lin_srgb,
            gam_srgb,
            lin_srgb_to_xyz,
            xyz_to_lin_srgb,
            lin_p3,
            gam_p3,
            lin_p3_to_xyz,
            xyz_to_lin_p3,
            lin_prophoto,
            gam_prophoto,
            lin_prophoto_to_xyz,
            xyz_to_lin_prophoto,
            lin_a98rgb,
            gam_a98rgb,
            lin_a98rgb_to_xyz,
            xyz_to_lin_a98rgb,
            lin_2020,
            gam_2020,
            lin_2020_to_xyz,
            xyz_to_lin_2020,
            d65_to_d50,
            d50_to_d65,
            xyz_to_lab,
            lab_to_xyz,
            lab_to_lch,
            lch_to_lab,
            xyz_to_oklab,
            oklab_to_xyz,
            oklab_to_oklch,
            oklch_to_oklab,
            gamut_mapping_xyz_to_srgb,
            rgb_to_hsl,
            rgb_to_hwb,
        ] {
            push(f(x, y, z));
        }
        for space in SPACES {
            push(xyz_to_color_space(x, y, z, space));
            push(color_space_to_xyz(x, y, z, space));
        }
        s
    });
}

use ColorSpace::*;
const SPACES: [ColorSpace; 15] =
    [A98Rgb, DisplayP3, Hsl, Hwb, Lab, Lch, Oklab, Oklch, ProphotoRgb, Rec2020, Srgb, SrgbLinear, Xyz, XyzD50, XyzD65];

fn unhex(s: &str) -> Vec<u8> {
    assert_eq!(s.len() % 2, 0);
    (0..s.len() / 2).map(|i| u8::from_str_radix(&s[2 * i..2 * i + 2], 16).unwrap()).collect()
}

fn serialize_logs(msgs: &[Msg]) -> String {
    let mut sb = String::new();
    for msg in msgs {
        let _ = write!(&mut sb, "[id={} kind={}", msg.id.0, msg.kind as u8);
        if let Some(loc) = &msg.data.location {
            if !loc.suggestion.is_empty() {
                let _ = write!(&mut sb, " sug={}", strconv::quote_str(&loc.suggestion));
            }
        }
        sb.push_str("]\n");
        sb.push_str(&msg.string(&OutputOptions::default(), TerminalInfo::default()));
    }
    sb
}

// Match the token fields (including nil vs. empty children) in the shared Go serializer.
fn bytes(s: &mut String, b: &[u8]) {
    s.push('x');
    for byte in b {
        write!(s, "{byte:02x}").unwrap();
    }
    s.push(' ');
}

fn token_text(s: &mut String, token: &Token<'_>) {
    if let Some(children) = &token.children {
        write!(s, "+ {} ", children.len()).unwrap();
        for child in &**children {
            token_text(s, child);
        }
    } else {
        s.push_str("- ");
    }
    bytes(s, token.text);
    write!(
        s,
        "{} {} {} {} {} ",
        token.loc.start, token.payload_index, token.unit_offset, token.kind as u8, token.whitespace.0
    )
    .unwrap();
}

const SYNTAX: u16 = 1 << 13;
const WHITESPACE: u16 = 1 << 14;
const PROBE: u16 = 1 << 15;

fn token_transcript(s: &mut String, input: &[u8], flags: u16, gradient: bool) {
    let arena = Arena::new();
    let alloc = arena.alloc();
    let log = new_defer_log(DeferLogNoVerboseOrDebug, Default::default());
    let source = test_util::source_for_test_bytes(input);
    let res = css_lexer::tokenize(&log, &source, Default::default());
    let mut p = Parser {
        alloc,
        log: &log,
        source: &source,
        contents: alloc.slice(input),
        tracker: logger::make_line_column_tracker(Some(&source)),
        options: Options {
            // Keep calc() intact when tokenizing, as in the Go oracle.
            minify_syntax: flags & SYNTAX != 0 && !input.windows(5).any(|w| w == b"calc("),
            minify_whitespace: flags & WHITESPACE != 0,
            unsupported_css_features: compat::CSSFeature(flags & !(SYNTAX | WHITESPACE | PROBE)),
            ..Default::default()
        },
        tokens: res.tokens,
        all_comments: res.all_comments,
        legal_comments: res.legal_comments,
        stack: Default::default(),
        import_records: Default::default(),
        symbols: Default::default(),
        composes: Default::default(),
        local_symbols: Default::default(),
        local_scope: Default::default(),
        global_scope: Default::default(),
        nesting_warnings: Default::default(),
        enclosing_at_media: Default::default(),
        layers_pre_import: Default::default(),
        layers_post_import: Default::default(),
        enclosing_layer: Default::default(),
        anon_layer_count: 0,
        index: 0,
        legal_comment_index: 0,
        in_selector_subtree: 0,
        prev_error: Loc { start: -1 },
        nesting_is_present: false,
        make_local_symbols: false,
        has_seen_at_import: false,
    };
    let tokens = p.convert_tokens(0..p.tokens.len());
    p.options.minify_syntax = flags & SYNTAX != 0;
    write!(s, "{flags} ").unwrap();
    let mut clipped = false;
    for token in tokens {
        let probe = (flags & PROBE != 0).then_some(&mut clipped);
        let result = if gradient {
            p.lower_and_minify_gradient(token, probe)
        } else {
            write!(s, "{} ", color::looks_like_color(&token) as u8).unwrap();
            if let Some(c) = color::parse_color(&token) {
                write!(s, "1 {} {} {} {} {} ", c.hex, c.has_color_space as u8, bits(c.x), bits(c.y), bits(c.z))
                    .unwrap();
            } else {
                s.push_str("0 ");
            }
            if let Some(angle) = color::degrees_for_angle(&token) {
                write!(s, "1 {} ", angle.to_bits()).unwrap();
            } else {
                s.push_str("0 ");
            }
            p.lower_and_minify_color(token, probe)
        };
        token_text(s, &result);
    }
    write!(s, "{} ", clipped as u8).unwrap();
    bytes(s, serialize_logs(&log.done()).as_bytes());
}

fn matrix(args: &[&str], gradient: bool) -> String {
    let mask = u16::from_str_radix(args[0], 16).unwrap();
    let input = unhex(args[1]);
    let mut s = String::new();
    let mut flags = mask;
    loop {
        token_transcript(&mut s, &input, flags, gradient);
        if flags == 0 {
            break;
        }
        flags = (flags - 1) & mask;
    }
    s
}

#[test]
fn color_tokens() {
    check_rows("color", |args| matrix(args, false));
}

#[test]
fn random_colors() {
    check_rows("r", |args| {
        let mut s = String::new();
        token_transcript(&mut s, args[1].as_bytes(), u16::from_str_radix(args[0], 16).unwrap(), false);
        s
    });
}

#[test]
fn gradient_tokens() {
    check_rows("gradient", |args| matrix(args, true));
}

#[test]
fn color_math() {
    use crate::css_decls_gradient::{interpolate_hues, premultiply, unpremultiply};
    use HueMethod::*;
    check_rows("math", |args| {
        let (x, y, z) = (number(args[0]), number(args[1]), number(args[2]));
        let mut s = String::new();
        let push = |s: &mut String, (r, g, b)| {
            write!(s, "{:016x}{:016x}{:016x} ", bits(r), bits(g), bits(b)).unwrap();
        };
        push(&mut s, color::hsl_to_rgb(x, y, z));
        push(&mut s, color::hwb_to_rgb(x, y, z));
        write!(
            s,
            "{:016x} {} {} ",
            bits(color::hue_to_rgb(x, y, z)),
            color::float_to_byte(z.value()),
            color::float_to_string_for_color(z.value())
        )
        .unwrap();
        for method in [ShorterHue, LongerHue, IncreasingHue, DecreasingHue] {
            write!(s, "{:016x} ", bits(interpolate_hues(x, y, z, method))).unwrap();
        }
        for space in SPACES {
            push(&mut s, premultiply(x, y, x, z, space));
            push(&mut s, unpremultiply(x, y, x, z, space));
        }
        s
    });
}

#[test]
fn terminal_hint_without_a_following_stop() {
    // Note: Go indexes past the end of the stops during expansion. Compare
    // with the original Go tokens before expansion, keeping all fields intact.
    check_rows("terminal", |args| {
        let mut lowered = String::new();
        token_transcript(&mut lowered, args[0].as_bytes(), compat::GRADIENT_MIDPOINTS.0, true);
        format!("0 {}", lowered.split_once(' ').unwrap().1)
    });
}
