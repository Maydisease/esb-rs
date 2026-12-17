//! Port of esbuild's "internal/css_parser/css_decls_gradient.go".

use arena::{Alloc, CloneIn};
use compat::{COLOR_FUNCTIONS, GRADIENT_DOUBLE_POSITION, GRADIENT_INTERPOLATION, GRADIENT_MIDPOINTS};
use css_ast::{Token, WHITESPACE_AFTER, WHITESPACE_BEFORE};
use css_lexer::{
    TComma, TDelimPlus, TDelimSlash, TDimension, TEndOfFile, TFunction, THash, TIdent, TNumber, TPercentage,
};
use go_std::{
    math,
    strings::{equal_fold, to_lower},
};
use logger::Loc;

use crate::css_color_spaces::*;
use crate::css_decls_color::{
    degrees_for_angle, hex_a, hex_b, hex_g, hex_r, looks_like_color, parse_color, parse_float,
    try_to_convert_to_hex_without_clipping,
};
use crate::css_parser::Parser;

#[derive(Clone, Copy, PartialEq, Eq)]
#[allow(clippy::enum_variant_names)]
enum GradientKind {
    LinearGradient,
    RadialGradient,
    ConicGradient,
}

// Note: These temporary lists aren't in the AST. Generated tokens and their
// children go back into the file arena in generate_gradient.
struct ParsedGradient<'a> {
    leading_tokens: Vec<Token<'a>>,
    color_stops: Vec<ColorStop<'a>>,
    kind: GradientKind,
    #[allow(dead_code)] // Go records this field but doesn't read it.
    repeating: bool,
}

#[derive(Default)]
struct ColorStop<'a> {
    positions: Vec<Token<'a>>,
    color: Token<'a>,
    midpoint: Token<'a>, // Absent if "midpoint.kind == TEndOfFile"
}

fn parse_gradient<'a>(alloc: Alloc<'a>, token: &Token<'a>) -> Option<ParsedGradient<'a>> {
    if token.kind != TFunction {
        return None;
    }

    let (kind, repeating) = match to_lower(std::str::from_utf8(token.text).ok()?).as_str() {
        "linear-gradient" => (GradientKind::LinearGradient, false),
        "radial-gradient" => (GradientKind::RadialGradient, false),
        "conic-gradient" => (GradientKind::ConicGradient, false),
        "repeating-linear-gradient" => (GradientKind::LinearGradient, true),
        "repeating-radial-gradient" => (GradientKind::RadialGradient, true),
        "repeating-conic-gradient" => (GradientKind::ConicGradient, true),
        _ => return None,
    };
    let mut gradient = ParsedGradient { leading_tokens: Vec::new(), color_stops: Vec::new(), kind, repeating };

    // Bail if any token is a "var()" since it may introduce commas
    let mut tokens: &[Token<'a>] = token.children.as_deref()?;
    for t in tokens {
        if t.kind == TFunction && t.text.eq_ignore_ascii_case(b"var") {
            return None;
        }
    }

    // Try to strip the initial tokens
    // Note: Go copies token headers. Keep the original intact on parse failure
    // and give the gradient its own children for subsequent transformations.
    if !tokens.is_empty() && !looks_like_color(&tokens[0]) {
        let mut i = 0;
        while i < tokens.len() && tokens[i].kind != TComma {
            i += 1;
        }
        gradient.leading_tokens = tokens[..i].iter().map(|t| t.clone_in(alloc)).collect();
        tokens = if i < tokens.len() { &tokens[i + 1..] } else { &[] };
    }

    // Try to parse the color stops
    while !tokens.is_empty() {
        // Parse the color
        let color = &tokens[0];
        if !looks_like_color(color) {
            return None;
        }
        tokens = &tokens[1..];

        // Parse up to two positions
        let mut positions = Vec::new();
        while positions.len() < 2 && !tokens.is_empty() {
            let position = &tokens[0];
            if position.kind.is_numeric() || (position.kind == TFunction && position.text.eq_ignore_ascii_case(b"calc"))
            {
                positions.push(position.clone_in(alloc));
            } else {
                break;
            }
            tokens = &tokens[1..];
        }

        // Parse the comma
        let mut midpoint = Token::default();
        if !tokens.is_empty() {
            if tokens[0].kind != TComma {
                return None;
            }
            tokens = &tokens[1..];
            if tokens.is_empty() {
                return None;
            }

            // Parse the midpoint, if any
            if tokens[0].kind.is_numeric() {
                midpoint = tokens[0].clone_in(alloc);
                tokens = &tokens[1..];

                // Followed by a mandatory comma
                if tokens.is_empty() || tokens[0].kind != TComma {
                    return None;
                }
                tokens = &tokens[1..];
            }
        }

        // Add the color stop
        gradient.color_stops.push(ColorStop { color: color.clone_in(alloc), positions, midpoint });
    }

    Some(gradient)
}

impl<'a> Parser<'a, '_> {
    fn generate_gradient(&self, mut token: Token<'a>, gradient: ParsedGradient<'a>) -> Token<'a> {
        let mut children = self.alloc.new_vec();
        let comma_token = self.comma_token(token.loc);

        children.extend(self.alloc, gradient.leading_tokens);
        for mut stop in gradient.color_stops {
            if !children.is_empty() {
                // Note: Each occurrence of Go's shared comma owns its own token.
                children.push(self.alloc, comma_token.clone_in(self.alloc));
            }
            if stop.positions.is_empty() && stop.midpoint.kind == TEndOfFile {
                stop.color.whitespace &= !WHITESPACE_AFTER;
            }
            children.push(self.alloc, stop.color);
            children.extend(self.alloc, stop.positions);
            if stop.midpoint.kind != TEndOfFile {
                children.push(self.alloc, comma_token.clone_in(self.alloc));
                children.push(self.alloc, stop.midpoint);
            }
        }

        token.children = Some(self.alloc.new_box(children));
        token
    }

    pub(crate) fn lower_and_minify_gradient(
        &mut self,
        token: Token<'a>,
        mut would_clip_color: Option<&mut bool>,
    ) -> Token<'a> {
        let Some(mut gradient) = parse_gradient(self.alloc, &token) else {
            return token;
        };

        let lower_midpoints = self.options.unsupported_css_features.has(GRADIENT_MIDPOINTS);
        let mut lower_color_spaces = self.options.unsupported_css_features.has(COLOR_FUNCTIONS);
        let lower_interpolation = self.options.unsupported_css_features.has(GRADIENT_INTERPOLATION);

        // Assume that if the browser doesn't support color spaces in gradients, then
        // it doesn't correctly interpolate non-sRGB colors even when a color space
        // is not specified. This is the case for Firefox 120, for example, which has
        // support for the "color()" syntax but not for color spaces in gradients.
        // There is no entry in our feature support matrix for this edge case so we
        // make this assumption instead.
        //
        // Note that this edge case means we have to _replace_ the original gradient
        // with the expanded one instead of inserting a fallback before it. Otherwise
        // Firefox 120 would use the original gradient instead of the fallback because
        // it supports the syntax, but just renders it incorrectly.
        if lower_interpolation {
            lower_color_spaces = true;
        }

        // Potentially expand the gradient to handle unsupported features
        let mut did_expand = false;
        if lower_midpoints || lower_color_spaces || lower_interpolation {
            if let Some(color_stops) = try_to_parse_color_stops(&gradient) {
                let mut has_color_space = false;
                let mut has_midpoint = false;
                for stop in &color_stops {
                    if stop.has_color_space {
                        has_color_space = true;
                    }
                    if stop.midpoint.is_some() {
                        has_midpoint = true;
                    }
                }
                let interpolation = remove_color_interpolation(self.alloc, &gradient.leading_tokens);
                if (interpolation.is_some() && lower_interpolation)
                    || (has_color_space && lower_color_spaces)
                    || (has_midpoint && lower_midpoints)
                {
                    if let Some((remaining, color_space, hue_method)) = interpolation {
                        try_to_expand_gradient(
                            self.alloc,
                            token.loc,
                            &mut gradient,
                            color_stops,
                            remaining,
                            color_space,
                            hue_method,
                        );
                    } else {
                        let color_space = if has_color_space { ColorSpace::Oklab } else { ColorSpace::Srgb };
                        let leading_tokens = std::mem::take(&mut gradient.leading_tokens);
                        try_to_expand_gradient(
                            self.alloc,
                            token.loc,
                            &mut gradient,
                            color_stops,
                            leading_tokens,
                            color_space,
                            HueMethod::ShorterHue,
                        );
                    }
                    did_expand = true;
                }
            }
        }

        // Lower all colors in the gradient stop
        for stop in &mut gradient.color_stops {
            stop.color = self.lower_and_minify_color(std::mem::take(&mut stop.color), would_clip_color.as_deref_mut());
        }

        if self.options.unsupported_css_features.has(GRADIENT_DOUBLE_POSITION) {
            // Replace double positions with duplicated single positions
            for stop in &gradient.color_stops {
                if stop.positions.len() > 1 {
                    gradient.color_stops = switch_to_single_positions(self.alloc, gradient.color_stops);
                    break;
                }
            }
        } else if self.options.minify_syntax {
            // Replace duplicated single positions with double positions
            for (i, stop) in gradient.color_stops.iter().enumerate() {
                if i > 0 && stop.positions.len() == 1 {
                    let prev = &gradient.color_stops[i - 1];
                    if prev.positions.len() == 1
                        && prev.midpoint.kind == TEndOfFile
                        && prev.color.equal(&stop.color, None)
                    {
                        gradient.color_stops = switch_to_double_positions(gradient.color_stops);
                        break;
                    }
                }
            }
        }

        if self.options.minify_syntax || did_expand {
            gradient.color_stops = remove_implied_positions(gradient.kind, gradient.color_stops);
        }

        self.generate_gradient(token, gradient)
    }
}

fn remove_implied_positions(kind: GradientKind, mut color_stops: Vec<ColorStop<'_>>) -> Vec<ColorStop<'_>> {
    if color_stops.is_empty() {
        return color_stops;
    }

    let mut positions = vec![ValueWithUnit::default(); color_stops.len()];
    for (i, stop) in color_stops.iter().enumerate() {
        if stop.positions.len() == 1 {
            if let Some(pos) = try_to_parse_value(&stop.positions[0], kind) {
                positions[i] = pos;
                continue;
            }
        }
        positions[i].value = new_f64(math::NAN);
    }

    let mut start = 0;
    while start < color_stops.len() {
        let start_pos = positions[start];
        if !start_pos.value.is_nan() {
            let mut end = start + 1;
            'run: while color_stops[end - 1].midpoint.kind == TEndOfFile && end < color_stops.len() {
                let end_pos = positions[end];
                if end_pos.value.is_nan() || end_pos.unit != start_pos.unit {
                    break;
                }

                // Check that all values in this run are implied. Interpolation is done
                // using the start and end positions instead of the first and second
                // positions because it's more accurate.
                for (i, position) in positions.iter().enumerate().take(end).skip(start + 1) {
                    let t = new_f64((i - start) as f64).div_const((end - start) as f64);
                    let implied_value = lerp(start_pos.value, end_pos.value, t);
                    if position.value.sub(implied_value).abs().value() > 0.01 {
                        break 'run;
                    }
                }
                end += 1;
            }

            // Clear out all implied values
            if end - start > 1 {
                for stop in &mut color_stops[start + 1..end - 1] {
                    stop.positions.clear();
                }
                start = end - 1;
                continue;
            }
        }
        start += 1;
    }

    let first = &mut color_stops[0].positions;
    if first.len() == 1
        && ((first[0].kind == TPercentage && first[0].percentage_value() == b"0")
            || (first[0].kind == TDimension && first[0].dimension_value() == b"0"))
    {
        first.clear();
    }

    let last = &mut color_stops.last_mut().unwrap().positions;
    if last.len() == 1 && last[0].kind == TPercentage && last[0].percentage_value() == b"100" {
        last.clear();
    }

    color_stops
}

fn switch_to_single_positions<'a>(alloc: Alloc<'a>, double: Vec<ColorStop<'a>>) -> Vec<ColorStop<'a>> {
    let mut single = Vec::new();
    for mut stop in double {
        for position in &mut stop.positions {
            position.whitespace = WHITESPACE_BEFORE;
        }
        while stop.positions.len() > 1 {
            // Note: Go shares the color's children between both single stops.
            single.push(ColorStop {
                color: stop.color.clone_in(alloc),
                positions: vec![stop.positions.remove(0)],
                midpoint: Token::default(),
            });
        }
        single.push(stop);
    }
    single
}

fn switch_to_double_positions(single: Vec<ColorStop<'_>>) -> Vec<ColorStop<'_>> {
    let mut double = Vec::new();
    let mut single = single.into_iter().peekable();
    while let Some(mut stop) = single.next() {
        if stop.positions.len() == 1 && stop.midpoint.kind == TEndOfFile {
            if let Some(next) = single.peek() {
                if next.positions.len() == 1 && stop.color.equal(&next.color, None) {
                    let next = single.next().unwrap();
                    stop.positions.extend(next.positions);
                    stop.midpoint = next.midpoint;
                }
            }
        }
        double.push(stop);
    }
    double
}

fn remove_color_interpolation<'a>(
    alloc: Alloc<'a>,
    tokens: &[Token<'a>],
) -> Option<(Vec<Token<'a>>, ColorSpace, HueMethod)> {
    for (i, pair) in tokens.windows(2).enumerate() {
        if pair[0].kind == TIdent && equal_fold(std::str::from_utf8(pair[0].text).unwrap_or_default(), "in") {
            let space = &pair[1];
            if space.kind == TIdent {
                let mut hue_method = HueMethod::ShorterHue;
                let start = i;
                let mut end = i + 2;

                // Parse the color space
                let color_space = match to_lower(std::str::from_utf8(space.text).ok()?).as_str() {
                    "a98-rgb" => ColorSpace::A98Rgb,
                    "display-p3" => ColorSpace::DisplayP3,
                    "hsl" => ColorSpace::Hsl,
                    "hwb" => ColorSpace::Hwb,
                    "lab" => ColorSpace::Lab,
                    "lch" => ColorSpace::Lch,
                    "oklab" => ColorSpace::Oklab,
                    "oklch" => ColorSpace::Oklch,
                    "prophoto-rgb" => ColorSpace::ProphotoRgb,
                    "rec2020" => ColorSpace::Rec2020,
                    "srgb" => ColorSpace::Srgb,
                    "srgb-linear" => ColorSpace::SrgbLinear,
                    "xyz" => ColorSpace::Xyz,
                    "xyz-d50" => ColorSpace::XyzD50,
                    "xyz-d65" => ColorSpace::XyzD65,
                    _ => return None,
                };

                // Parse the optional hue mode for polar color spaces
                if color_space.is_polar() && i + 3 < tokens.len() {
                    let hue = &tokens[i + 3];
                    if hue.kind == TIdent && hue.text.eq_ignore_ascii_case(b"hue") {
                        let method = &tokens[i + 2];
                        if method.kind == TIdent {
                            hue_method = match to_lower(std::str::from_utf8(method.text).ok()?).as_str() {
                                "shorter" => HueMethod::ShorterHue,
                                "longer" => HueMethod::LongerHue,
                                "increasing" => HueMethod::IncreasingHue,
                                "decreasing" => HueMethod::DecreasingHue,
                                _ => return None,
                            };
                            end = i + 4;
                        }
                    }
                }

                // Remove all parsed tokens
                // Note: Clone the retained children so failure to expand doesn't
                // mutate the original leading tokens.
                let mut remaining: Vec<_> =
                    tokens[..start].iter().chain(&tokens[end..]).map(|t| t.clone_in(alloc)).collect();
                let n = remaining.len();
                if n > 0 {
                    remaining[0].whitespace &= !WHITESPACE_BEFORE;
                    remaining[n - 1].whitespace &= !WHITESPACE_AFTER;
                }
                return Some((remaining, color_space, hue_method));
            }
        }
    }

    None
}

#[derive(Clone, Copy, Default)]
struct ValueWithUnit<'a> {
    unit: &'a [u8],
    value: F64,
}

#[derive(Clone, Default)]
struct ParsedColorStop<'a> {
    // Position information (may be a sum of two different units)
    position_terms: Vec<ValueWithUnit<'a>>,

    // Color midpoint (a.k.a. transition hint) information
    midpoint: Option<ValueWithUnit<'a>>,

    // Non-premultiplied color information in XYZ space
    x: F64,
    y: F64,
    z: F64,
    alpha: F64,

    // Non-premultiplied color information in sRGB space
    r: F64,
    g: F64,
    b: F64,

    // Premultiplied color information in the interpolation color space
    v0: F64,
    v1: F64,
    v2: F64,

    // True if the original color has a color space
    has_color_space: bool,
}

fn try_to_parse_color_stops<'a>(gradient: &ParsedGradient<'a>) -> Option<Vec<ParsedColorStop<'a>>> {
    let mut color_stops = Vec::new();

    for stop in &gradient.color_stops {
        let mut color = parse_color(&stop.color)?;
        let (r, g, b);
        if !color.has_color_space {
            r = new_f64(hex_r(color.hex) as f64).div_const(255.0);
            g = new_f64(hex_g(color.hex) as f64).div_const(255.0);
            b = new_f64(hex_b(color.hex) as f64).div_const(255.0);
            let (lr, lg, lb) = lin_srgb(r, g, b);
            (color.x, color.y, color.z) = lin_srgb_to_xyz(lr, lg, lb);
        } else {
            let (lr, lg, lb) = xyz_to_lin_srgb(color.x, color.y, color.z);
            (r, g, b) = gam_srgb(lr, lg, lb);
        }
        let mut parsed_stop = ParsedColorStop {
            x: color.x,
            y: color.y,
            z: color.z,
            r,
            g,
            b,
            alpha: new_f64(hex_a(color.hex) as f64).div_const(255.0),
            has_color_space: color.has_color_space,
            ..Default::default()
        };

        for (i, position) in stop.positions.iter().enumerate() {
            parsed_stop.position_terms = vec![try_to_parse_value(position, gradient.kind)?];

            // Expand double positions
            if i + 1 < stop.positions.len() {
                color_stops.push(parsed_stop.clone());
            }
        }

        if stop.midpoint.kind != TEndOfFile {
            parsed_stop.midpoint = Some(try_to_parse_value(&stop.midpoint, gradient.kind)?);
        }

        color_stops.push(parsed_stop);
    }

    // Automatically fill in missing positions
    if !color_stops.is_empty() {
        #[derive(Clone, Copy, Default)]
        struct StopInfo<'a> {
            from_pos: ValueWithUnit<'a>,
            to_pos: ValueWithUnit<'a>,
            from_count: i32,
            to_count: i32,
        }

        // Fill in missing positions for the endpoints first
        let first = &mut color_stops[0];
        if first.position_terms.is_empty() {
            first.position_terms = vec![ValueWithUnit { value: new_f64(0.0), unit: b"%" }];
        }
        let last = color_stops.last_mut().unwrap();
        if last.position_terms.is_empty() {
            last.position_terms = vec![ValueWithUnit { value: new_f64(100.0), unit: b"%" }];
        }

        // Set all positions to be greater than the position before them
        for i in 0..color_stops.len() {
            let mut prev_pos = ValueWithUnit::default();
            for prev in color_stops[..i].iter().rev() {
                if let Some(midpoint) = prev.midpoint {
                    prev_pos = midpoint;
                    break;
                }
                if prev.position_terms.len() == 1 {
                    prev_pos = prev.position_terms[0];
                    break;
                }
            }
            let stop = &mut color_stops[i];
            if stop.position_terms.len() == 1 {
                if prev_pos.unit == stop.position_terms[0].unit {
                    stop.position_terms[0].value = max2(prev_pos.value, stop.position_terms[0].value);
                }
                prev_pos = stop.position_terms[0];
            }
            if let Some(midpoint) = &mut stop.midpoint {
                if prev_pos.unit == midpoint.unit {
                    midpoint.value = max2(prev_pos.value, midpoint.value);
                }
            }
        }

        // Scan over all other stops with missing positions
        let mut infos = vec![StopInfo::default(); color_stops.len()];
        for (i, stop) in color_stops.iter().enumerate() {
            if stop.position_terms.len() == 1 {
                continue;
            }
            let info = &mut infos[i];

            // Scan backward
            for from_stop in color_stops[..i].iter().rev() {
                info.from_count += 1;
                if let Some(midpoint) = from_stop.midpoint {
                    info.from_pos = midpoint;
                    break;
                }
                if from_stop.position_terms.len() == 1 {
                    info.from_pos = from_stop.position_terms[0];
                    break;
                }
            }

            // Scan forward
            for to in i..color_stops.len() {
                info.to_count += 1;
                if let Some(midpoint) = color_stops[to].midpoint {
                    info.to_pos = midpoint;
                    break;
                }
                if to + 1 < color_stops.len() {
                    let to_stop = &color_stops[to + 1];
                    if to_stop.position_terms.len() == 1 {
                        info.to_pos = to_stop.position_terms[0];
                        break;
                    }
                }
            }
        }

        // Then fill in all other missing positions
        for (i, stop) in color_stops.iter_mut().enumerate() {
            if stop.position_terms.len() != 1 {
                let info = infos[i];
                let t = new_f64(info.from_count as f64).div_const((info.from_count + info.to_count) as f64);
                if info.from_pos.unit == info.to_pos.unit {
                    stop.position_terms = vec![ValueWithUnit {
                        value: lerp(info.from_pos.value, info.to_pos.value, t),
                        unit: info.from_pos.unit,
                    }];
                } else {
                    stop.position_terms = vec![
                        ValueWithUnit {
                            value: t.neg().add_const(1.0).mul(info.from_pos.value),
                            unit: info.from_pos.unit,
                        },
                        ValueWithUnit { value: t.mul(info.to_pos.value), unit: info.to_pos.unit },
                    ];
                }
            }
        }

        // Midpoints are only supported if they use the same units as their neighbors
        for (i, stop) in color_stops.iter().enumerate() {
            if let Some(midpoint) = stop.midpoint {
                // Note: Go panics on a terminal hint followed by a trailing comma
                // ("linear-gradient(red,25%,)"). Leave it unexpanded instead.
                let next = color_stops.get(i + 1)?;
                if stop.position_terms.len() != 1
                    || midpoint.unit != stop.position_terms[0].unit
                    || next.position_terms.len() != 1
                    || midpoint.unit != next.position_terms[0].unit
                {
                    return None;
                }
            }
        }
    }

    Some(color_stops)
}

fn try_to_parse_value<'a>(token: &Token<'a>, kind: GradientKind) -> Option<ValueWithUnit<'a>> {
    let mut result = ValueWithUnit::default();
    if kind == GradientKind::ConicGradient {
        // <angle-percentage>
        match token.kind {
            TDimension => {
                let degrees = degrees_for_angle(token)?;
                result.value = new_f64(degrees).mul_const(100.0 / 360.0);
                result.unit = b"%";
            }
            TPercentage => {
                let percent = parse_float(token.percentage_value())?;
                result.value = new_f64(percent);
                result.unit = b"%";
            }
            _ => return None,
        }
    } else {
        // <length-percentage>
        match token.kind {
            TNumber => {
                let zero = parse_float(token.text)?;
                if zero != 0.0 {
                    return None;
                }
                result.value = new_f64(0.0);
                result.unit = b"%";
            }
            TDimension => {
                let dimension_value = parse_float(token.dimension_value())?;
                result.value = new_f64(dimension_value);
                result.unit = token.dimension_unit();
            }
            TPercentage => {
                let percentage_value = parse_float(token.percentage_value())?;
                result.value = new_f64(percentage_value);
                result.unit = b"%";
            }
            _ => return None,
        }
    }

    Some(result)
}

fn try_to_expand_gradient<'a>(
    alloc: Alloc<'a>,
    loc: Loc,
    gradient: &mut ParsedGradient<'a>,
    mut color_stops: Vec<ParsedColorStop<'a>>,
    remaining: Vec<Token<'a>>,
    color_space: ColorSpace,
    hue_method: HueMethod,
) -> bool {
    // Convert color stops into the interpolation color space
    for stop in &mut color_stops {
        let (v0, v1, v2) = xyz_to_color_space(stop.x, stop.y, stop.z, color_space);
        (stop.v0, stop.v1, stop.v2) = premultiply(v0, v1, v2, stop.alpha, color_space);
    }

    let mut new_color_stops = Vec::new();

    // Note: Pass Go's closure captures explicitly for recursion. Group the
    // previous and next samples and omit their unused XYZ parameters.
    #[derive(Clone, Copy)]
    struct Sample {
        r: F64,
        g: F64,
        b: F64,
        a: F64,
        t: F64,
    }

    #[allow(clippy::too_many_arguments)]
    fn generate_color_stops<'a>(
        alloc: Alloc<'a>,
        loc: Loc,
        color_space: ColorSpace,
        hue_method: HueMethod,
        new_color_stops: &mut Vec<ColorStop<'a>>,
        depth: usize,
        from: &ParsedColorStop<'a>,
        to: &ParsedColorStop<'a>,
        prev: Sample,
        next: Sample,
    ) {
        if depth > 4 {
            return;
        }

        let t = prev.t.add(next.t).div_const(2.0);
        let mut position_t = t;

        // Handle midpoints (which we have already checked uses the same units)
        if let Some(midpoint) = from.midpoint {
            let from_pos = from.position_terms[0].value;
            let to_pos = to.position_terms[0].value;
            let stop_pos = lerp(from_pos, to_pos, t);
            let h = midpoint.value.sub(from_pos).div(to_pos.sub(from_pos));
            let p = stop_pos.sub(from_pos).div(to_pos.sub(from_pos));
            if h.value() <= 0.0 {
                position_t = new_f64(1.0);
            } else if h.value() >= 1.0 {
                position_t = new_f64(0.0);
            } else {
                position_t = p.pow(new_f64(-1.0).div(h.log2()));
            }
        }

        let (v0, v1, v2) =
            interpolate_colors(from.v0, from.v1, from.v2, to.v0, to.v1, to.v2, color_space, hue_method, position_t);
        let a = lerp(from.alpha, to.alpha, position_t);
        let (v0, v1, v2) = unpremultiply(v0, v1, v2, a, color_space);
        let (x, y, z) = color_space_to_xyz(v0, v1, v2, color_space);

        // Stop when the color is similar enough to the sRGB midpoint
        // Note: Go rounds the constant (4.0 / 255)² once, after squaring.
        const EPSILON_SQUARED: f64 = (4.0 * 4.0) / (255.0 * 255.0);
        let (lr, lg, lb) = xyz_to_lin_srgb(x, y, z);
        let (r, g, b) = gam_srgb(lr, lg, lb);
        let dr = r.mul(a).sub(prev.r.mul(prev.a).add(next.r.mul(next.a)).div_const(2.0));
        let dg = g.mul(a).sub(prev.g.mul(prev.a).add(next.g.mul(next.a)).div_const(2.0));
        let db = b.mul(a).sub(prev.b.mul(prev.a).add(next.b.mul(next.a)).div_const(2.0));
        let d = dr.squared().add(dg.squared()).add(db.squared());
        if d.value() < EPSILON_SQUARED {
            return;
        }

        // Recursive split before this stop
        let sample = Sample { r, g, b, a, t };
        generate_color_stops(alloc, loc, color_space, hue_method, new_color_stops, depth + 1, from, to, prev, sample);

        // Generate this stop
        let color = make_color_token(alloc, loc, x, y, z, a);
        let position_terms = interpolate_positions(&from.position_terms, &to.position_terms, t);
        let mut position = make_position_token(alloc, loc, &position_terms);
        position.whitespace = WHITESPACE_BEFORE;
        new_color_stops.push(ColorStop { color, positions: vec![position], ..Default::default() });

        // Recursive split after this stop
        generate_color_stops(alloc, loc, color_space, hue_method, new_color_stops, depth + 1, from, to, sample, next);
    }

    for (i, stop) in color_stops.iter().enumerate() {
        let color = make_color_token(alloc, loc, stop.x, stop.y, stop.z, stop.alpha);
        let mut position = make_position_token(alloc, loc, &stop.position_terms);
        position.whitespace = WHITESPACE_BEFORE;
        new_color_stops.push(ColorStop { color, positions: vec![position], ..Default::default() });

        // Generate new color stops in between as needed
        if i + 1 < color_stops.len() {
            let next = &color_stops[i + 1];
            generate_color_stops(
                alloc,
                loc,
                color_space,
                hue_method,
                &mut new_color_stops,
                0,
                stop,
                next,
                Sample { r: stop.r, g: stop.g, b: stop.b, a: stop.alpha, t: new_f64(0.0) },
                Sample { r: next.r, g: next.g, b: next.b, a: next.alpha, t: new_f64(1.0) },
            );
        }
    }

    gradient.leading_tokens = remaining;
    gradient.color_stops = new_color_stops;
    true
}

fn format_float(value: F64, decimals: usize) -> String {
    let value = value.value();
    // Note: Fixed decimal precision rounds ties to even in both languages.
    // Go always spells infinity with a sign.
    if value.is_infinite() {
        return if value.is_sign_negative() { "-Inf" } else { "+Inf" }.to_owned();
    }
    let mut text = format!("{value:.decimals$}");
    while text.ends_with('0') {
        text.pop();
    }
    if text.ends_with('.') {
        text.pop();
    }
    text
}

fn make_dimension_or_percent_token<'a>(alloc: Alloc<'a>, loc: Loc, value: F64, unit: &[u8]) -> Token<'a> {
    let mut token = Token { loc, ..Default::default() };
    let mut text = format_float(value, 2).into_bytes();
    if unit == b"%" {
        token.kind = TPercentage;
    } else {
        token.kind = TDimension;
        token.unit_offset = text.len() as u16;
    }
    text.extend_from_slice(unit);
    token.text = alloc.slice(&text);
    token
}

fn make_position_token<'a>(alloc: Alloc<'a>, loc: Loc, position_terms: &[ValueWithUnit]) -> Token<'a> {
    if position_terms.len() == 1 {
        return make_dimension_or_percent_token(alloc, loc, position_terms[0].value, position_terms[0].unit);
    }

    let mut children = alloc.vec_with_capacity(1 + 2 * position_terms.len());
    for (i, term) in position_terms.iter().enumerate() {
        if i > 0 {
            children.push(
                alloc,
                Token {
                    loc,
                    kind: TDelimPlus,
                    text: b"+",
                    whitespace: WHITESPACE_BEFORE | WHITESPACE_AFTER,
                    ..Default::default()
                },
            );
        }
        children.push(alloc, make_dimension_or_percent_token(alloc, loc, term.value, term.unit));
    }

    Token { loc, kind: TFunction, text: b"calc", children: Some(alloc.new_box(children)), ..Default::default() }
}

fn make_color_token<'a>(alloc: Alloc<'a>, loc: Loc, x: F64, y: F64, z: F64, a: F64) -> Token<'a> {
    let mut color = Token { loc, ..Default::default() };
    let alpha = a.mul_const(255.0).round().value() as u32;
    if let Some(hex) = try_to_convert_to_hex_without_clipping(x, y, z, alpha) {
        color.kind = THash;
        if alpha == 255 {
            color.text = alloc.str(&format!("{:06x}", hex >> 8)).as_bytes();
        } else {
            color.text = alloc.str(&format!("{hex:08x}")).as_bytes();
        }
    } else {
        let mut children = alloc.vec_from_iter([
            Token { loc, kind: TIdent, text: b"xyz", whitespace: WHITESPACE_AFTER, ..Default::default() },
            Token {
                loc,
                kind: TNumber,
                text: alloc.str(&format_float(x, 3)).as_bytes(),
                whitespace: WHITESPACE_BEFORE | WHITESPACE_AFTER,
                ..Default::default()
            },
            Token {
                loc,
                kind: TNumber,
                text: alloc.str(&format_float(y, 3)).as_bytes(),
                whitespace: WHITESPACE_BEFORE | WHITESPACE_AFTER,
                ..Default::default()
            },
            Token {
                loc,
                kind: TNumber,
                text: alloc.str(&format_float(z, 3)).as_bytes(),
                whitespace: WHITESPACE_BEFORE,
                ..Default::default()
            },
        ]);
        if a.value() < 1.0 {
            children.extend(
                alloc,
                [
                    Token {
                        loc,
                        kind: TDelimSlash,
                        text: b"/",
                        whitespace: WHITESPACE_BEFORE | WHITESPACE_AFTER,
                        ..Default::default()
                    },
                    Token {
                        loc,
                        kind: TNumber,
                        text: alloc.str(&format_float(a, 3)).as_bytes(),
                        whitespace: WHITESPACE_BEFORE,
                        ..Default::default()
                    },
                ],
            );
        }
        color.kind = TFunction;
        color.text = b"color";
        color.children = Some(alloc.new_box(children));
    }
    color
}

pub(crate) fn interpolate_hues(mut a: F64, mut b: F64, t: F64, hue_method: HueMethod) -> F64 {
    a = a.div_const(360.0);
    b = b.div_const(360.0);
    a = a.sub(a.floor());
    b = b.sub(b.floor());

    match hue_method {
        HueMethod::ShorterHue => {
            let delta = b.sub(a);
            if delta.value() > 0.5 {
                a = a.add_const(1.0);
            }
            if delta.value() < -0.5 {
                b = b.add_const(1.0);
            }
        }

        HueMethod::LongerHue => {
            let delta = b.sub(a);
            if delta.value() > 0.0 && delta.value() < 0.5 {
                a = a.add_const(1.0);
            }
            if delta.value() > -0.5 && delta.value() <= 0.0 {
                b = b.add_const(1.0);
            }
        }

        HueMethod::IncreasingHue => {
            if b.value() < a.value() {
                b = b.add_const(1.0);
            }
        }

        HueMethod::DecreasingHue => {
            if a.value() < b.value() {
                a = a.add_const(1.0);
            }
        }
    }

    lerp(a, b, t).mul_const(360.0)
}

#[allow(clippy::too_many_arguments)]
fn interpolate_colors(
    a0: F64,
    a1: F64,
    a2: F64,
    b0: F64,
    b1: F64,
    b2: F64,
    color_space: ColorSpace,
    hue_method: HueMethod,
    t: F64,
) -> (F64, F64, F64) {
    let v1 = lerp(a1, b1, t);
    let (v0, v2);

    match color_space {
        ColorSpace::Hsl | ColorSpace::Hwb => {
            v2 = lerp(a2, b2, t);
            v0 = interpolate_hues(a0, b0, t, hue_method);
        }
        ColorSpace::Lch | ColorSpace::Oklch => {
            v0 = lerp(a0, b0, t);
            v2 = interpolate_hues(a2, b2, t, hue_method);
        }
        _ => {
            v0 = lerp(a0, b0, t);
            v2 = lerp(a2, b2, t);
        }
    }

    (v0, v1, v2)
}

fn interpolate_positions<'a>(a: &[ValueWithUnit<'a>], b: &[ValueWithUnit<'a>], t: F64) -> Vec<ValueWithUnit<'a>> {
    let mut result = Vec::new();
    fn find_unit<'a>(result: &mut Vec<ValueWithUnit<'a>>, unit: &'a [u8]) -> usize {
        for (i, x) in result.iter().enumerate() {
            if x.unit == unit {
                return i;
            }
        }
        result.push(ValueWithUnit { unit, ..Default::default() });
        result.len() - 1
    }

    // "result += a * (1 - t)"
    for term in a {
        let i = find_unit(&mut result, term.unit);
        let ptr = &mut result[i];
        ptr.value = t.neg().add_const(1.0).mul(term.value).add(ptr.value);
    }

    // "result += b * t"
    for term in b {
        let i = find_unit(&mut result, term.unit);
        let ptr = &mut result[i];
        ptr.value = t.mul(term.value).add(ptr.value);
    }

    // Remove an extra zero value for neatness. We don't remove all
    // of them because it may be important to retain a single zero.
    if result.len() > 1 {
        for (i, term) in result.iter().enumerate() {
            if term.value.value() == 0.0 {
                result.remove(i);
                break;
            }
        }
    }

    result
}

pub(crate) fn premultiply(
    mut v0: F64,
    mut v1: F64,
    mut v2: F64,
    alpha: F64,
    color_space: ColorSpace,
) -> (F64, F64, F64) {
    if alpha.value() < 1.0 {
        match color_space {
            ColorSpace::Hsl | ColorSpace::Hwb => {
                v2 = v2.mul(alpha);
            }
            ColorSpace::Lch | ColorSpace::Oklch => {
                v0 = v0.mul(alpha);
            }
            _ => {
                v0 = v0.mul(alpha);
                v2 = v2.mul(alpha);
            }
        }
        v1 = v1.mul(alpha);
    }
    (v0, v1, v2)
}

pub(crate) fn unpremultiply(
    mut v0: F64,
    mut v1: F64,
    mut v2: F64,
    alpha: F64,
    color_space: ColorSpace,
) -> (F64, F64, F64) {
    if alpha.value() > 0.0 && alpha.value() < 1.0 {
        match color_space {
            ColorSpace::Hsl | ColorSpace::Hwb => {
                v2 = v2.div(alpha);
            }
            ColorSpace::Lch | ColorSpace::Oklch => {
                v0 = v0.div(alpha);
            }
            _ => {
                v0 = v0.div(alpha);
                v2 = v2.div(alpha);
            }
        }
        v1 = v1.div(alpha);
    }
    (v0, v1, v2)
}
