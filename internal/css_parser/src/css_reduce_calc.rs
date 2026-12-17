//! Port of esbuild's "internal/css_parser/css_reduce_calc.go".

use std::vec::Vec as StdVec;

use arena::{Alloc, CloneIn};
use css_ast::{Token, WhitespaceFlags, WHITESPACE_AFTER, WHITESPACE_BEFORE};
use css_lexer::{
    TDelimAsterisk, TDelimMinus, TDelimPlus, TDelimSlash, TDimension, TFunction, TIdent, TNumber, TOpenParen,
    TPercentage,
};
use go_std::{math, strings::equal_fold, utf8::to_string_like_go};
use logger::Loc;

use crate::css_parser::Parser;

impl<'a> Parser<'a, '_> {
    pub(crate) fn try_to_reduce_calc_expression(&self, token: Token<'a>) -> Token<'a> {
        let children = token.children.as_deref().map_or(&[][..], |v| &v[..]);
        if let Some(term) = try_to_parse_calc_term(children) {
            let whitespace =
                if self.options.minify_whitespace { WhitespaceFlags(0) } else { WHITESPACE_BEFORE | WHITESPACE_AFTER };
            let term = term.partially_simplify();
            if let Some(mut result) = term.convert_to_token(self.alloc, whitespace) {
                if result.kind == TOpenParen {
                    result.kind = TFunction;
                    result.text = b"calc";
                }
                result.loc = token.loc;
                result.whitespace = WHITESPACE_BEFORE | WHITESPACE_AFTER;
                return result;
            }
        }
        token
    }
}

struct CalcTermWithOp<'t, 'a> {
    data: CalcTerm<'t, 'a>,
    op_loc: Loc,
}

// See: https://www.w3.org/TR/css-values-4/#calc-internal
enum CalcTerm<'t, 'a> {
    Sum(CalcSum<'t, 'a>),
    Product(CalcProduct<'t, 'a>),
    Negate(Box<CalcTermWithOp<'t, 'a>>),
    Invert(Box<CalcTermWithOp<'t, 'a>>),
    Numeric(CalcNumeric<'a>),
    Value(CalcValue<'t, 'a>),
}

struct CalcSum<'t, 'a> {
    terms: StdVec<CalcTermWithOp<'t, 'a>>,
}

struct CalcProduct<'t, 'a> {
    terms: StdVec<CalcTermWithOp<'t, 'a>>,
}

#[derive(Clone, Copy)]
struct CalcNumeric<'a> {
    unit: &'a [u8],
    number: f64,
    loc: Loc,
}

struct CalcValue<'t, 'a> {
    token: &'t Token<'a>,
    is_invalid_plus_or_minus: bool,
}

fn parse_finite_float(text: &[u8]) -> Option<f64> {
    // Go's strconv.ParseFloat returns ErrRange on overflow to ±Inf, while underflow
    // to ±0 succeeds. CSS numeric tokens never spell "Inf" or "NaN".
    std::str::from_utf8(text).ok()?.parse::<f64>().ok().filter(|v| v.is_finite())
}

fn float_to_string_for_calc(a: f64) -> Option<String> {
    // Handle non-finite cases
    if a.is_nan() || a.is_infinite() {
        return None;
    }

    // Print the number as a string
    // Note: Rust's "{:.5}" uses exact round-half-to-even, matching Go's fmt.Sprintf("%.05f", a).
    let formatted = format!("{a:.5}");
    let mut text = formatted.as_str();
    while let Some(stripped) = text.strip_suffix('0') {
        text = stripped;
    }
    if let Some(stripped) = text.strip_suffix('.') {
        text = stripped;
    }
    let text = if let Some(stripped) = text.strip_prefix("0.") {
        format!(".{stripped}")
    } else if let Some(stripped) = text.strip_prefix("-0.") {
        format!("-.{stripped}")
    } else {
        text.to_owned()
    };

    // Bail if the number is not exactly represented
    let number = parse_finite_float(text.as_bytes())?;
    if number != a {
        return None;
    }

    Some(text)
}

impl<'a> CalcSum<'_, 'a> {
    fn convert_to_token(&self, alloc: Alloc<'a>, whitespace: WhitespaceFlags) -> Option<Token<'a>> {
        // Specification: https://www.w3.org/TR/css-values-4/#calc-serialize
        let mut tokens = alloc.vec_with_capacity(self.terms.len() * 2);

        // ALGORITHM DEVIATION: Avoid parenthesizing product nodes inside sum nodes
        if let CalcTerm::Product(product) = &self.terms[0].data {
            let token = product.convert_to_token(alloc, whitespace)?;
            if let Some(children) = token.children {
                for child in children.into_inner() {
                    tokens.push(alloc, child);
                }
            }
        } else {
            let token = self.terms[0].data.convert_to_token(alloc, whitespace)?;
            tokens.push(alloc, token);
        }

        for term in &self.terms[1..] {
            // If child is a Negate node, append " - " to s, then serialize the Negate’s child and append the result to s.
            if let CalcTerm::Negate(negate) = &term.data {
                let token = negate.data.convert_to_token(alloc, whitespace)?;
                tokens.push(
                    alloc,
                    Token {
                        loc: term.op_loc,
                        kind: TDelimMinus,
                        text: b"-",
                        whitespace: WHITESPACE_BEFORE | WHITESPACE_AFTER,
                        ..Default::default()
                    },
                );
                tokens.push(alloc, token);
                continue;
            }

            // If child is a negative numeric value, append " - " to s, then serialize the negation of child as normal and append the result to s.
            if let CalcTerm::Numeric(numeric) = &term.data {
                if numeric.number < 0.0 {
                    let mut clone = *numeric;
                    clone.number = -clone.number;
                    let token = clone.convert_to_token(alloc)?;
                    tokens.push(
                        alloc,
                        Token {
                            loc: term.op_loc,
                            kind: TDelimMinus,
                            text: b"-",
                            whitespace: WHITESPACE_BEFORE | WHITESPACE_AFTER,
                            ..Default::default()
                        },
                    );
                    tokens.push(alloc, token);
                    continue;
                }
            }

            // Otherwise, append " + " to s, then serialize child and append the result to s.
            tokens.push(
                alloc,
                Token {
                    loc: term.op_loc,
                    kind: TDelimPlus,
                    text: b"+",
                    whitespace: WHITESPACE_BEFORE | WHITESPACE_AFTER,
                    ..Default::default()
                },
            );

            // ALGORITHM DEVIATION: Avoid parenthesizing product nodes inside sum nodes
            if let CalcTerm::Product(product) = &term.data {
                let token = product.convert_to_token(alloc, whitespace)?;
                if let Some(children) = token.children {
                    for child in children.into_inner() {
                        tokens.push(alloc, child);
                    }
                }
            } else {
                let token = term.data.convert_to_token(alloc, whitespace)?;
                tokens.push(alloc, token);
            }
        }

        let loc = tokens[0].loc;
        Some(Token { loc, kind: TOpenParen, text: b"(", children: Some(alloc.new_box(tokens)), ..Default::default() })
    }
}

impl<'a> CalcProduct<'_, 'a> {
    fn convert_to_token(&self, alloc: Alloc<'a>, whitespace: WhitespaceFlags) -> Option<Token<'a>> {
        // Specification: https://www.w3.org/TR/css-values-4/#calc-serialize
        let mut tokens = alloc.vec_with_capacity(self.terms.len() * 2);
        let token = self.terms[0].data.convert_to_token(alloc, whitespace)?;
        tokens.push(alloc, token);

        for term in &self.terms[1..] {
            // If child is an Invert node, append " / " to s, then serialize the Invert’s child and append the result to s.
            if let CalcTerm::Invert(invert) = &term.data {
                let token = invert.data.convert_to_token(alloc, whitespace)?;
                tokens.push(
                    alloc,
                    Token { loc: term.op_loc, kind: TDelimSlash, text: b"/", whitespace, ..Default::default() },
                );
                tokens.push(alloc, token);
                continue;
            }

            // Otherwise, append " * " to s, then serialize child and append the result to s.
            let token = term.data.convert_to_token(alloc, whitespace)?;
            tokens.push(
                alloc,
                Token { loc: term.op_loc, kind: TDelimAsterisk, text: b"*", whitespace, ..Default::default() },
            );
            tokens.push(alloc, token);
        }

        let loc = tokens[0].loc;
        Some(Token { loc, kind: TOpenParen, text: b"(", children: Some(alloc.new_box(tokens)), ..Default::default() })
    }
}

impl<'a> CalcNumeric<'a> {
    fn convert_to_token(&self, alloc: Alloc<'a>) -> Option<Token<'a>> {
        let text = float_to_string_for_calc(self.number)?;
        if self.unit.is_empty() {
            return Some(Token {
                loc: self.loc,
                kind: TNumber,
                text: alloc.slice(text.as_bytes()),
                ..Default::default()
            });
        }
        if self.unit == b"%" {
            let mut buf = StdVec::with_capacity(text.len() + 1);
            buf.extend_from_slice(text.as_bytes());
            buf.push(b'%');
            return Some(Token { loc: self.loc, kind: TPercentage, text: alloc.slice(&buf), ..Default::default() });
        }
        let mut buf = StdVec::with_capacity(text.len() + self.unit.len());
        buf.extend_from_slice(text.as_bytes());
        buf.extend_from_slice(self.unit);
        Some(Token {
            loc: self.loc,
            kind: TDimension,
            text: alloc.slice(&buf),
            unit_offset: text.len() as u16,
            ..Default::default()
        })
    }
}

impl<'t, 'a> CalcTerm<'t, 'a> {
    fn convert_to_token(&self, alloc: Alloc<'a>, whitespace: WhitespaceFlags) -> Option<Token<'a>> {
        match self {
            CalcTerm::Sum(sum) => sum.convert_to_token(alloc, whitespace),
            CalcTerm::Product(product) => product.convert_to_token(alloc, whitespace),
            CalcTerm::Negate(negate) => {
                // Specification: https://www.w3.org/TR/css-values-4/#calc-serialize
                let token = negate.data.convert_to_token(alloc, whitespace)?;
                let mut children = alloc.vec_with_capacity(3);
                children.push(alloc, Token { loc: negate.op_loc, kind: TNumber, text: b"-1", ..Default::default() });
                // Note: Go's calcNegate.convertToToken sets Kind: css_lexer.TDelimSlash with Text: "*".
                children.push(
                    alloc,
                    Token {
                        loc: negate.op_loc,
                        kind: TDelimSlash,
                        text: b"*",
                        whitespace: WHITESPACE_BEFORE | WHITESPACE_AFTER,
                        ..Default::default()
                    },
                );
                children.push(alloc, token);
                Some(Token {
                    kind: TOpenParen,
                    text: b"(",
                    children: Some(alloc.new_box(children)),
                    ..Default::default()
                })
            }
            CalcTerm::Invert(invert) => {
                // Specification: https://www.w3.org/TR/css-values-4/#calc-serialize
                let token = invert.data.convert_to_token(alloc, whitespace)?;
                let mut children = alloc.vec_with_capacity(3);
                children.push(alloc, Token { loc: invert.op_loc, kind: TNumber, text: b"1", ..Default::default() });
                children.push(
                    alloc,
                    Token {
                        loc: invert.op_loc,
                        kind: TDelimSlash,
                        text: b"/",
                        whitespace: WHITESPACE_BEFORE | WHITESPACE_AFTER,
                        ..Default::default()
                    },
                );
                children.push(alloc, token);
                Some(Token {
                    kind: TOpenParen,
                    text: b"(",
                    children: Some(alloc.new_box(children)),
                    ..Default::default()
                })
            }
            CalcTerm::Numeric(numeric) => numeric.convert_to_token(alloc),
            CalcTerm::Value(value) => {
                let mut t = value.token.clone_in(alloc);
                t.whitespace = WhitespaceFlags(0);
                Some(t)
            }
        }
    }

    fn partially_simplify(self) -> CalcTerm<'t, 'a> {
        match self {
            CalcTerm::Sum(mut sum) => {
                // Specification: https://www.w3.org/TR/css-values-4/#calc-simplification

                // For each of root’s children that are Sum nodes, replace them with their children.
                let mut terms = StdVec::with_capacity(sum.terms.len());
                for mut term in sum.terms {
                    term.data = term.data.partially_simplify();
                    if let CalcTerm::Sum(inner_sum) = term.data {
                        terms.extend(inner_sum.terms);
                    } else {
                        terms.push(term);
                    }
                }

                // For each set of root’s children that are numeric values with identical units, remove
                // those children and replace them with a single numeric value containing the sum of the
                // removed nodes, and with the same unit. (E.g. combine numbers, combine percentages,
                // combine px values, etc.)
                let mut i = 0;
                while i < terms.len() {
                    if let CalcTerm::Numeric(mut numeric) = terms[i].data {
                        let mut end = i + 1;
                        let unit_str = to_string_like_go(numeric.unit);
                        for j in (i + 1)..terms.len() {
                            if let CalcTerm::Numeric(numeric2) = terms[j].data {
                                if equal_fold(&to_string_like_go(numeric2.unit), &unit_str) {
                                    numeric.number += numeric2.number;
                                    continue;
                                }
                            }
                            terms.swap(end, j);
                            end += 1;
                        }
                        terms[i].data = CalcTerm::Numeric(numeric);
                        terms.truncate(end);
                    }
                    i += 1;
                }

                // If root has only a single child at this point, return the child.
                if terms.len() == 1 {
                    return terms.pop().unwrap().data;
                }

                // Otherwise, return root.
                sum.terms = terms;
                CalcTerm::Sum(sum)
            }

            CalcTerm::Product(mut product) => {
                // Specification: https://www.w3.org/TR/css-values-4/#calc-simplification

                // For each of root’s children that are Product nodes, replace them with their children.
                let mut terms = StdVec::with_capacity(product.terms.len());
                for mut term in product.terms {
                    term.data = term.data.partially_simplify();
                    if let CalcTerm::Product(inner_product) = term.data {
                        terms.extend(inner_product.terms);
                    } else {
                        terms.push(term);
                    }
                }

                // If root has multiple children that are numbers (not percentages or dimensions), remove
                // them and replace them with a single number containing the product of the removed nodes.
                for i in 0..terms.len() {
                    if let CalcTerm::Numeric(mut numeric) = terms[i].data {
                        if numeric.unit.is_empty() {
                            let mut end = i + 1;
                            for j in (i + 1)..terms.len() {
                                if let CalcTerm::Numeric(numeric2) = terms[j].data {
                                    if numeric2.unit.is_empty() {
                                        numeric.number *= numeric2.number;
                                        continue;
                                    }
                                }
                                terms.swap(end, j);
                                end += 1;
                            }
                            terms[i].data = CalcTerm::Numeric(numeric);
                            terms.truncate(end);
                            break;
                        }
                    }
                }

                // If root contains only numeric values and/or Invert nodes containing numeric values,
                // and multiplying the types of all the children (noting that the type of an Invert
                // node is the inverse of its child’s type) results in a type that matches any of the
                // types that a math function can resolve to, return the result of multiplying all the
                // values of the children (noting that the value of an Invert node is the reciprocal
                // of its child’s value), expressed in the result’s canonical unit.
                if terms.len() == 2 {
                    // Right now, only handle the case of two numbers, one of which has no unit
                    if let (CalcTerm::Numeric(mut first), CalcTerm::Numeric(mut second)) =
                        (&terms[0].data, &terms[1].data)
                    {
                        if first.unit.is_empty() {
                            second.number *= first.number;
                            return CalcTerm::Numeric(second);
                        }
                        if second.unit.is_empty() {
                            first.number *= second.number;
                            return CalcTerm::Numeric(first);
                        }
                    }
                }

                // ALGORITHM DEVIATION: Divide instead of multiply if the reciprocal is shorter
                for term in &mut terms[1..] {
                    if let CalcTerm::Numeric(mut numeric) = term.data {
                        let reciprocal = 1.0 / numeric.number;
                        if let Some(multiply) = float_to_string_for_calc(numeric.number) {
                            if let Some(divide) = float_to_string_for_calc(reciprocal) {
                                if divide.len() < multiply.len() {
                                    numeric.number = reciprocal;
                                    term.data = CalcTerm::Invert(Box::new(CalcTermWithOp {
                                        data: CalcTerm::Numeric(numeric),
                                        op_loc: term.op_loc,
                                    }));
                                }
                            }
                        }
                    }
                }

                // If root has only a single child at this point, return the child.
                if terms.len() == 1 {
                    return terms.pop().unwrap().data;
                }

                // Otherwise, return root.
                product.terms = terms;
                CalcTerm::Product(product)
            }

            CalcTerm::Negate(mut negate) => {
                // Specification: https://www.w3.org/TR/css-values-4/#calc-simplification
                negate.data = negate.data.partially_simplify();

                // If root’s child is a numeric value, return an equivalent numeric value, but with the value negated (0 - value).
                if let CalcTerm::Numeric(mut numeric) = negate.data {
                    numeric.number = -numeric.number;
                    return CalcTerm::Numeric(numeric);
                }

                // If root’s child is a Negate node, return the child’s child.
                if let CalcTerm::Negate(inner) = negate.data {
                    return inner.data;
                }

                CalcTerm::Negate(negate)
            }

            CalcTerm::Invert(mut invert) => {
                // Specification: https://www.w3.org/TR/css-values-4/#calc-simplification
                invert.data = invert.data.partially_simplify();

                // If root’s child is a number (not a percentage or dimension) return the reciprocal of the child’s value.
                if let CalcTerm::Numeric(mut numeric) = invert.data {
                    if numeric.unit.is_empty() {
                        numeric.number = 1.0 / numeric.number;
                        return CalcTerm::Numeric(numeric);
                    }
                }

                // If root’s child is an Invert node, return the child’s child.
                if let CalcTerm::Invert(inner) = invert.data {
                    return inner.data;
                }

                CalcTerm::Invert(invert)
            }

            CalcTerm::Numeric(_) | CalcTerm::Value(_) => self,
        }
    }
}

fn try_to_parse_calc_term<'t, 'a>(tokens: &'t [Token<'a>]) -> Option<CalcTerm<'t, 'a>> {
    // Specification: https://www.w3.org/TR/css-values-4/#calc-internal
    let mut terms = StdVec::with_capacity(tokens.len());

    for (i, token) in tokens.iter().enumerate() {
        let term = if token.kind == TFunction && equal_fold(&to_string_like_go(token.text), "var") {
            // Using "var()" should bail because it can expand to any number of tokens
            return None;
        } else if token.kind == TOpenParen
            || (token.kind == TFunction && equal_fold(&to_string_like_go(token.text), "calc"))
        {
            let children = token.children.as_deref().map_or(&[][..], |v| &v[..]);
            try_to_parse_calc_term(children)?
        } else if token.kind == TNumber {
            if let Some(number) = parse_finite_float(token.text) {
                CalcTerm::Numeric(CalcNumeric { loc: token.loc, number, unit: b"" })
            } else {
                CalcTerm::Value(CalcValue { token, is_invalid_plus_or_minus: false })
            }
        } else if token.kind == TPercentage {
            if let Some(number) = parse_finite_float(token.percentage_value()) {
                CalcTerm::Numeric(CalcNumeric { loc: token.loc, number, unit: b"%" })
            } else {
                CalcTerm::Value(CalcValue { token, is_invalid_plus_or_minus: false })
            }
        } else if token.kind == TDimension {
            if let Some(number) = parse_finite_float(token.dimension_value()) {
                CalcTerm::Numeric(CalcNumeric { loc: token.loc, number, unit: token.dimension_unit() })
            } else {
                CalcTerm::Value(CalcValue { token, is_invalid_plus_or_minus: false })
            }
        } else if token.kind == TIdent && equal_fold(&to_string_like_go(token.text), "Infinity") {
            CalcTerm::Numeric(CalcNumeric { loc: token.loc, number: f64::INFINITY, unit: b"" })
        } else if token.kind == TIdent && equal_fold(&to_string_like_go(token.text), "-Infinity") {
            CalcTerm::Numeric(CalcNumeric { loc: token.loc, number: f64::NEG_INFINITY, unit: b"" })
        } else if token.kind == TIdent && equal_fold(&to_string_like_go(token.text), "NaN") {
            CalcTerm::Numeric(CalcNumeric { loc: token.loc, number: math::NAN, unit: b"" })
        } else {
            CalcTerm::Value(CalcValue {
                token,

                // From the specification: "In addition, whitespace is required on both sides of the
                // + and - operators. (The * and / operators can be used without white space around them.)"
                is_invalid_plus_or_minus: i > 0
                    && i + 1 < tokens.len()
                    && (token.kind == TDelimPlus || token.kind == TDelimMinus)
                    && ((!token.whitespace.has(WHITESPACE_BEFORE) && !tokens[i - 1].whitespace.has(WHITESPACE_AFTER))
                        || (!token.whitespace.has(WHITESPACE_AFTER)
                            && !tokens[i + 1].whitespace.has(WHITESPACE_BEFORE))),
            })
        };
        terms.push(CalcTermWithOp { data: term, op_loc: Loc::default() });
    }

    // Collect children into Product and Invert nodes
    let mut first = 1usize;
    while first + 1 < terms.len() {
        // If this is a "*" or "/" operator
        let is_mul_or_div = |t: &CalcTermWithOp<'_, '_>| matches!(&t.data, CalcTerm::Value(v) if v.token.kind == TDelimAsterisk || v.token.kind == TDelimSlash);
        if is_mul_or_div(&terms[first]) {
            // Scan over the run
            let mut last = first;
            while last + 3 < terms.len() {
                if is_mul_or_div(&terms[last + 2]) {
                    last += 2;
                } else {
                    break;
                }
            }

            // Generate a node for the run
            let count = (last - first) / 2 + 2;
            let mut run = terms.drain(first - 1..last + 2);
            let mut product_terms = StdVec::with_capacity(count);
            product_terms.push(run.next().unwrap());
            for _ in 1..count {
                let op_term = run.next().unwrap();
                let CalcTerm::Value(op_val) = op_term.data else { unreachable!() };
                let op = op_val.token;
                let mut operand = run.next().unwrap();
                operand.op_loc = op.loc;
                if op.kind == TDelimSlash {
                    operand = CalcTermWithOp { data: CalcTerm::Invert(Box::new(operand)), op_loc: op.loc };
                }
                product_terms.push(operand);
            }
            drop(run);

            // Replace the run with a single node
            terms.insert(
                first - 1,
                CalcTermWithOp {
                    data: CalcTerm::Product(CalcProduct { terms: product_terms }),
                    op_loc: Loc::default(),
                },
            );
            continue;
        }

        first += 1;
    }

    // Collect children into Sum and Negate nodes
    let mut first = 1usize;
    while first + 1 < terms.len() {
        // If this is a "+" or "-" operator
        let is_add_or_sub = |t: &CalcTermWithOp<'_, '_>| {
            matches!(
                &t.data,
                CalcTerm::Value(v)
                    if !v.is_invalid_plus_or_minus && (v.token.kind == TDelimPlus || v.token.kind == TDelimMinus)
            )
        };
        if is_add_or_sub(&terms[first]) {
            // Scan over the run
            let mut last = first;
            while last + 3 < terms.len() {
                if is_add_or_sub(&terms[last + 2]) {
                    last += 2;
                } else {
                    break;
                }
            }

            // Generate a node for the run
            let count = (last - first) / 2 + 2;
            let mut run = terms.drain(first - 1..last + 2);
            let mut sum_terms = StdVec::with_capacity(count);
            sum_terms.push(run.next().unwrap());
            for _ in 1..count {
                let op_term = run.next().unwrap();
                let CalcTerm::Value(op_val) = op_term.data else { unreachable!() };
                let op = op_val.token;
                let mut operand = run.next().unwrap();
                operand.op_loc = op.loc;
                if op.kind == TDelimMinus {
                    operand = CalcTermWithOp { data: CalcTerm::Negate(Box::new(operand)), op_loc: op.loc };
                }
                sum_terms.push(operand);
            }
            drop(run);

            // Replace the run with a single node
            terms.insert(
                first - 1,
                CalcTermWithOp { data: CalcTerm::Sum(CalcSum { terms: sum_terms }), op_loc: Loc::default() },
            );
            continue;
        }

        first += 1;
    }

    // This only succeeds if everything reduces to a single term
    if terms.len() == 1 {
        return Some(terms.pop().unwrap().data);
    }
    None
}
