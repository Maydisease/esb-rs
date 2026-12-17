//! Replay the golden cases from tools/oracle/css_parser/oracle_test.go
//! (`tools/run_oracle.sh css_parser`).

use std::fmt::Write as _;

use arena::Arena;
use ast::{LocRef, Ref, SymbolMap};
use compat::{
    css_prefix_data, CSSFeature, Chrome, Edge, Firefox, Opera, Safari, Semver, IE, INSET_PROPERTY, IOS,
    IS_PSEUDO_CLASS, MEDIA_RANGE, MOZ_PREFIX, NESTING, WEBKIT_PREFIX,
};
use config::{LoaderCSS, LoaderGlobalCSS, LoaderLocalCSS};
use css_ast::{
    ComplexSelector, Composes, CompoundSelector, DAppearance, DHeight, DUserSelect, DWidth, ImportConditions,
    MediaQuery, NameToken, NamespacedName, NthIndex, Rule, SubclassSelector, Token, MQ, R, SS,
};
use esbuild_css_parser::{make_dead_rule_mangler, options_from_config, parse, Options};
use go_std::strconv;
use logger::{new_defer_log, DeferLogNoVerboseOrDebug, Loc, Msg, OutputOptions, Range, TerminalInfo};

const DATA: &str = include_str!("golden/css_parser.tsv");

const FLAG_MINIFY_SYNTAX: u32 = 1 << 0;
const FLAG_MINIFY_WHITESPACE: u32 = 1 << 1;
const FLAG_MINIFY_IDENTIFIERS: u32 = 1 << 2;
const FLAG_COMPAT_NESTING: u32 = 1 << 3;
const FLAG_COMPAT_MEDIA_RANGE: u32 = 1 << 4;
const FLAG_COMPAT_IS_PSEUDO: u32 = 1 << 5;
const FLAG_COMPAT_INSET_PROPERTY: u32 = 1 << 6;
const FLAG_ALL_PREFIXES: u32 = 1 << 7;
const FLAG_CUSTOM_MOZ_WIDTH: u32 = 1 << 8;

fn unhex(s: &str) -> Vec<u8> {
    assert_eq!(s.len() % 2, 0);
    (0..s.len() / 2).map(|i| u8::from_str_radix(&s[2 * i..2 * i + 2], 16).unwrap()).collect()
}

fn loader_from_num(n: u32) -> config::Loader {
    match n {
        1 => LoaderGlobalCSS,
        2 => LoaderLocalCSS,
        _ => LoaderCSS,
    }
}

fn options_from_flags(loader: config::Loader, flags: u32, target_env: String) -> Options {
    let mut unsupported_css_features = CSSFeature(0);
    if (flags & FLAG_COMPAT_NESTING) != 0 {
        unsupported_css_features |= NESTING;
    }
    if (flags & FLAG_COMPAT_MEDIA_RANGE) != 0 {
        unsupported_css_features |= MEDIA_RANGE;
    }
    if (flags & FLAG_COMPAT_IS_PSEUDO) != 0 {
        unsupported_css_features |= IS_PSEUDO_CLASS;
    }
    if (flags & FLAG_COMPAT_INSET_PROPERTY) != 0 {
        unsupported_css_features |= INSET_PROPERTY;
    }
    let mut prefix_data = if (flags & FLAG_ALL_PREFIXES) != 0 {
        css_prefix_data(
            &[Chrome, Edge, Firefox, IE, IOS, Opera, Safari]
                .into_iter()
                .map(|e| (e, Semver { parts: vec![0], ..Default::default() }))
                .collect(),
        )
    } else {
        std::collections::HashMap::new()
    };
    if (flags & FLAG_CUSTOM_MOZ_WIDTH) != 0 {
        prefix_data.insert(DWidth, WEBKIT_PREFIX | MOZ_PREFIX);
        prefix_data.insert(DHeight, MOZ_PREFIX);
    }
    let opts = config::Options {
        minify_syntax: (flags & FLAG_MINIFY_SYNTAX) != 0,
        minify_whitespace: (flags & FLAG_MINIFY_WHITESPACE) != 0,
        minify_identifiers: (flags & FLAG_MINIFY_IDENTIFIERS) != 0,
        unsupported_css_features,
        original_target_env: target_env,
        css_prefix_data: prefix_data,
        ..Default::default()
    };
    options_from_config(loader, &opts)
}

struct Serializer {
    b: String,
}

impl Serializer {
    fn new() -> Self {
        Self { b: String::new() }
    }

    fn finish(mut self) -> String {
        if self.b.ends_with(' ') {
            self.b.pop();
        }
        self.b
    }

    fn bytes(&mut self, v: &[u8]) {
        self.b.push('x');
        for &byte in v {
            let _ = write!(&mut self.b, "{byte:02x}");
        }
        self.b.push(' ');
    }

    fn str(&mut self, v: &str) {
        self.bytes(v.as_bytes());
    }

    fn num(&mut self, v: i64) {
        let _ = write!(&mut self.b, "{v} ");
    }

    fn unum(&mut self, v: u64) {
        let _ = write!(&mut self.b, "{v} ");
    }

    fn flag(&mut self, v: bool) {
        self.b.push_str(if v { "1 " } else { "0 " });
    }

    fn loc(&mut self, v: Loc) {
        self.num(i64::from(v.start));
    }

    fn rng(&mut self, v: Range) {
        self.loc(v.loc);
        self.num(i64::from(v.len));
    }

    fn ref_(&mut self, v: Ref) {
        self.unum(u64::from(v.source_index));
        self.unum(u64::from(v.inner_index));
    }

    fn loc_ref(&mut self, v: LocRef) {
        self.loc(v.loc);
        self.ref_(v.r#ref);
    }

    fn token(&mut self, t: &Token<'_>) {
        match &t.children {
            None => self.b.push_str("- "),
            Some(children) => {
                self.b.push_str("+ ");
                self.tokens(children);
            }
        }
        self.bytes(t.text);
        self.loc(t.loc);
        self.unum(u64::from(t.payload_index));
        self.unum(u64::from(t.unit_offset));
        self.unum(t.kind as u64);
        self.unum(u64::from(t.whitespace.0));
    }

    fn tokens(&mut self, ts: &[Token<'_>]) {
        self.num(ts.len() as i64);
        for t in ts {
            self.token(t);
        }
    }

    fn opt_tokens(&mut self, ts: Option<&[Token<'_>]>) {
        match ts {
            None => self.b.push_str("- "),
            Some(ts) => self.tokens(ts),
        }
    }

    fn name_token(&mut self, t: &NameToken<'_>) {
        self.str(t.text);
        self.rng(t.range);
        self.unum(t.kind as u64);
    }

    fn namespaced_name(&mut self, n: &NamespacedName<'_>) {
        match &n.namespace_prefix {
            None => self.b.push_str("- "),
            Some(prefix) => {
                self.b.push_str("+ ");
                self.name_token(prefix);
            }
        }
        self.name_token(&n.name);
    }

    fn nth(&mut self, n: &NthIndex<'_>) {
        self.str(n.a);
        self.str(n.b);
    }

    fn subclass(&mut self, ss: &SubclassSelector<'_>) {
        match &ss.data {
            SS::None => self.b.push_str("- "),
            SS::SSHash(d) => {
                self.b.push_str("SSHash ");
                self.loc_ref(d.name);
            }
            SS::SSClass(d) => {
                self.b.push_str("SSClass ");
                self.loc_ref(d.name);
            }
            SS::SSAttribute(d) => {
                self.b.push_str("SSAttribute ");
                self.str(d.matcher_op);
                self.str(d.matcher_value);
                self.namespaced_name(&d.namespaced_name);
                self.unum(u64::from(d.matcher_modifier));
            }
            SS::SSPseudoClass(d) => {
                self.b.push_str("SSPseudoClass ");
                self.str(d.name);
                self.opt_tokens(d.args.as_deref());
                self.flag(d.is_element);
            }
            SS::SSPseudoClassWithSelectorList(d) => {
                self.b.push_str("SSPseudoClassWithSelectorList ");
                self.selectors(&d.selectors);
                self.nth(&d.index);
                self.unum(d.kind as u64);
            }
        }
        self.rng(ss.range);
    }

    fn compound(&mut self, c: &CompoundSelector<'_>) {
        match &c.type_selector {
            None => self.b.push_str("- "),
            Some(t) => {
                self.b.push_str("+ ");
                self.namespaced_name(t);
            }
        }
        self.num(c.subclass_selectors.len() as i64);
        for ss in &c.subclass_selectors {
            self.subclass(ss);
        }
        self.num(c.nesting_selector_locs.len() as i64);
        for &loc in &c.nesting_selector_locs {
            self.loc(loc);
        }
        self.loc(c.combinator.loc);
        self.unum(u64::from(c.combinator.byte));
        self.flag(c.was_empty_from_local_or_global);
    }

    fn complex(&mut self, c: &ComplexSelector<'_>) {
        self.num(c.selectors.len() as i64);
        for sel in &c.selectors {
            self.compound(sel);
        }
    }

    fn selectors(&mut self, sels: &[ComplexSelector<'_>]) {
        self.num(sels.len() as i64);
        for sel in sels {
            self.complex(sel);
        }
    }

    fn query(&mut self, q: &MediaQuery<'_>) {
        self.loc(q.loc);
        match &q.data {
            MQ::None => self.b.push_str("- "),
            MQ::MQType(d) => {
                self.b.push_str("MQType ");
                self.unum(d.op as u64);
                self.str(d.r#type);
                self.query(&d.and_or_null);
            }
            MQ::MQNot(d) => {
                self.b.push_str("MQNot ");
                self.query(&d.inner);
            }
            MQ::MQBinary(d) => {
                self.b.push_str("MQBinary ");
                self.unum(d.op as u64);
                self.queries(&d.terms);
            }
            MQ::MQArbitraryTokens(d) => {
                self.b.push_str("MQArbitraryTokens ");
                self.tokens(&d.tokens);
            }
            MQ::MQPlainOrBoolean(d) => {
                self.b.push_str("MQPlainOrBoolean ");
                self.str(d.name);
                self.opt_tokens(d.value_or_nil.as_deref());
            }
            MQ::MQRange(d) => {
                self.b.push_str("MQRange ");
                self.tokens(&d.before);
                self.str(d.name);
                self.tokens(&d.after);
                self.loc(d.name_loc);
                self.unum(d.before_cmp as u64);
                self.unum(d.after_cmp as u64);
            }
        }
    }

    fn queries(&mut self, qs: &[MediaQuery<'_>]) {
        self.num(qs.len() as i64);
        for q in qs {
            self.query(q);
        }
    }

    fn conditions(&mut self, c: &ImportConditions<'_>) {
        self.queries(&c.queries);
        self.tokens(&c.layers);
        self.tokens(&c.supports);
    }

    fn rule(&mut self, r: &Rule<'_>) {
        match &r.data {
            R::None => self.b.push_str("- "),
            R::RAtImport(d) => {
                self.b.push_str("RAtImport ");
                match &d.import_conditions {
                    None => self.b.push_str("- "),
                    Some(c) => {
                        self.b.push_str("+ ");
                        self.conditions(c);
                    }
                }
                self.unum(u64::from(d.import_record_index));
            }
            R::RAtMedia(d) => {
                self.b.push_str("RAtMedia ");
                self.queries(&d.queries);
                self.rules(&d.rules);
                self.loc(d.close_brace_loc);
            }
            R::RSelector(d) => {
                self.b.push_str("RSelector ");
                self.selectors(&d.selectors);
                self.rules(&d.rules);
                self.loc(d.close_brace_loc);
            }
            R::RAtScope(d) => {
                self.b.push_str("RAtScope ");
                self.selectors(&d.start);
                self.selectors(&d.end);
                self.rules(&d.rules);
                self.loc(d.close_brace_loc);
            }
            R::RAtCharset(d) => {
                self.b.push_str("RAtCharset ");
                self.str(d.encoding);
            }
            R::RAtKeyframes(d) => {
                self.b.push_str("RAtKeyframes ");
                self.str(d.at_token);
                self.loc_ref(d.name);
                self.num(d.blocks.len() as i64);
                for b in &d.blocks {
                    self.num(b.selectors.len() as i64);
                    for sel in &b.selectors {
                        self.str(sel);
                    }
                    self.rules(&b.rules);
                    self.loc(b.loc);
                    self.loc(b.close_brace_loc);
                }
                self.loc(d.close_brace_loc);
            }
            R::RKnownAt(d) => {
                self.b.push_str("RKnownAt ");
                self.str(d.at_token);
                self.tokens(&d.prelude);
                self.opt_rules(d.rules.as_deref());
                self.loc(d.close_brace_loc);
            }
            R::RUnknownAt(d) => {
                self.b.push_str("RUnknownAt ");
                self.str(d.at_token);
                self.tokens(&d.prelude);
                self.tokens(&d.block);
            }
            R::RQualified(d) => {
                self.b.push_str("RQualified ");
                self.tokens(&d.prelude);
                self.rules(&d.rules);
                self.loc(d.close_brace_loc);
            }
            R::RDeclaration(d) => {
                self.b.push_str("RDeclaration ");
                self.str(d.key_text);
                self.tokens(&d.value);
                self.rng(d.key_range);
                self.unum(d.key as u64);
                self.flag(d.important);
            }
            R::RBadDeclaration(d) => {
                self.b.push_str("RBadDeclaration ");
                self.tokens(&d.tokens);
            }
            R::RComment(d) => {
                self.b.push_str("RComment ");
                self.bytes(d.text);
            }
            R::RAtLayer(d) => {
                self.b.push_str("RAtLayer ");
                self.num(d.names.len() as i64);
                for parts in &d.names {
                    self.num(parts.len() as i64);
                    for part in parts {
                        self.str(part);
                    }
                }
                self.opt_rules(d.rules.as_deref());
                self.loc(d.close_brace_loc);
            }
        }
        self.loc(r.loc);
    }

    fn rules(&mut self, rs: &[Rule<'_>]) {
        self.num(rs.len() as i64);
        for r in rs {
            self.rule(r);
        }
    }

    fn opt_rules(&mut self, rs: Option<&[Rule<'_>]>) {
        match rs {
            None => self.b.push_str("- "),
            Some(rs) => self.rules(rs),
        }
    }

    fn scope(&mut self, m: &std::collections::HashMap<&str, LocRef>) {
        let mut keys: Vec<&str> = m.keys().copied().collect();
        keys.sort_unstable();
        self.num(keys.len() as i64);
        for k in keys {
            self.str(k);
            self.loc_ref(m[k]);
        }
    }

    fn layers(&mut self, ls: &[Vec<&str>]) {
        self.num(ls.len() as i64);
        for parts in ls {
            self.num(parts.len() as i64);
            for part in parts {
                self.str(part);
            }
        }
    }

    fn composes(&mut self, m: &std::collections::HashMap<Ref, Composes<'_>>) {
        let mut refs: Vec<Ref> = m.keys().copied().collect();
        refs.sort_unstable_by_key(|r| (r.source_index, r.inner_index));
        self.num(refs.len() as i64);
        for r in refs {
            self.ref_(r);
            let c = &m[&r];
            self.num(c.names.len() as i64);
            for &name in &c.names {
                self.loc_ref(name);
            }
            self.num(c.imported_names.len() as i64);
            for imp in &c.imported_names {
                self.str(imp.alias);
                self.loc(imp.alias_loc);
                self.unum(u64::from(imp.import_record_index));
            }
            let mut props: Vec<&str> = c.properties.keys().copied().collect();
            props.sort_unstable();
            self.num(props.len() as i64);
            for k in props {
                self.str(k);
                self.loc(c.properties[k]);
            }
        }
    }
}

fn serialize_ast(tree: &css_ast::AST<'_>) -> String {
    let mut s = Serializer::new();
    s.rules(&tree.rules);
    s.num(tree.symbols.len() as i64);
    for sym in &tree.symbols {
        s.unum(sym.kind as u64);
        s.str(std::str::from_utf8(sym.original_name).unwrap());
        s.unum(u64::from(sym.use_count_estimate));
        s.ref_(sym.link());
    }
    s.num(tree.import_records.len() as i64);
    for rec in &tree.import_records {
        s.unum(rec.kind as u64);
        s.str(&rec.path.text);
        s.rng(rec.range);
        s.unum(u64::from(rec.flags.0));
    }
    s.num(tree.local_symbols.len() as i64);
    for &lr in &tree.local_symbols {
        s.loc_ref(lr);
    }
    s.scope(&tree.local_scope);
    s.scope(&tree.global_scope);
    s.composes(&tree.composes);
    s.layers(&tree.layers_pre_import);
    s.layers(&tree.layers_post_import);
    s.num(i64::from(tree.approximate_line_count));
    s.str(&tree.source_map_comment.text);
    s.rng(tree.source_map_comment.range);
    match &tree.char_freq {
        None => s.b.push_str("- "),
        Some(cf) => {
            s.b.push_str("+ ");
            for &c in &cf.0 {
                s.num(i64::from(c));
            }
        }
    }
    s.finish()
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

#[test]
fn golden_parse() {
    let mut verified = 0;
    let mut skipped_color_seam = 0;
    for (line_no, line) in DATA.lines().enumerate() {
        let cols: Vec<&str> = line.split('\t').collect();
        if cols[0] != "parse" {
            continue;
        }
        let color_seam = cols[7] == "1";
        if color_seam {
            skipped_color_seam += 1;
            continue;
        }
        verified += 1;
        let input = unhex(cols[1]);
        let loader = loader_from_num(cols[2].parse().unwrap());
        let flags: u32 = cols[3].parse().unwrap();
        let target_env = String::from_utf8(unhex(cols[4])).unwrap();
        let expected_tree = cols[5];
        let expected_logs = String::from_utf8(unhex(cols[6])).unwrap();

        let arena = Arena::new();
        let log = new_defer_log(DeferLogNoVerboseOrDebug, Default::default());
        let source = test_util::source_for_test_bytes(&input);
        let opts = options_from_flags(loader, flags, target_env.clone());
        let tree = parse(arena.alloc(), &log, &source, opts);
        let msgs = log.done();

        let actual_tree = serialize_ast(&tree);
        let actual_logs = serialize_logs(&msgs);
        let input_preview = String::from_utf8_lossy(&input);

        assert_eq!(
            actual_logs,
            expected_logs,
            "logs mismatch at line {} (loader={:?} flags={flags:#x} env={target_env:?})\ninput: {input_preview:?}",
            line_no + 1,
            loader,
        );
        assert_eq!(
            actual_tree,
            expected_tree,
            "tree mismatch at line {} (loader={:?} flags={flags:#x} env={target_env:?})\ninput: {input_preview:?}",
            line_no + 1,
            loader,
        );
    }
    assert!(verified >= 4000, "expected >= 4000 verified parse cases, got {verified}");
    assert!(skipped_color_seam > 0, "expected marked color-seam cases, got 0");
}

#[test]
fn golden_dead_rules() {
    let mut count = 0;
    for (line_no, line) in DATA.lines().enumerate() {
        let cols: Vec<&str> = line.split('\t').collect();
        if cols[0] != "dead_rules" {
            continue;
        }
        count += 1;
        let loader = loader_from_num(cols[1].parse().unwrap());
        let css0 = unhex(cols[2]);
        let css1 = unhex(cols[3]);
        let expected_r0 = cols[4];
        let expected_r1 = cols[5];

        let arena = Arena::new();
        let alloc = arena.alloc();
        let mut s0 = test_util::source_for_test_bytes(&css0);
        s0.index = 0;
        let mut s1 = test_util::source_for_test_bytes(&css1);
        s1.index = 1;

        let log0 = new_defer_log(DeferLogNoVerboseOrDebug, Default::default());
        let a0 = parse(alloc, &log0, &s0, options_from_config(loader, &config::Options::default()));
        let log1 = new_defer_log(DeferLogNoVerboseOrDebug, Default::default());
        let a1 = parse(alloc, &log1, &s1, options_from_config(loader, &config::Options::default()));

        let mut sym_map = SymbolMap { symbols_for_source: vec![Vec::new(), Vec::new()] };
        sym_map.symbols_for_source[0] = a0.symbols;
        sym_map.symbols_for_source[1] = a1.symbols;

        let mut remover = make_dead_rule_mangler(Some(&sym_map));
        let keep1 = remover.find_live_rules(1, &a1.rules, &a1.import_records);
        let keep0 = remover.find_live_rules(0, &a0.rules, &a0.import_records);

        let mut ser0 = Serializer::new();
        ser0.num(keep0.iter().filter(|&&k| k).count() as i64);
        for (rule, &keep) in a0.rules.iter().zip(&keep0) {
            if keep {
                ser0.rule(rule);
            }
        }
        let mut ser1 = Serializer::new();
        ser1.num(keep1.iter().filter(|&&k| k).count() as i64);
        for (rule, &keep) in a1.rules.iter().zip(&keep1) {
            if keep {
                ser1.rule(rule);
            }
        }

        assert_eq!(ser0.finish(), expected_r0, "dead_rules r0 mismatch at line {}", line_no + 1);
        assert_eq!(ser1.finish(), expected_r1, "dead_rules r1 mismatch at line {}", line_no + 1);
    }
    assert!(count >= 15);
}

#[test]
fn golden_options_eq() {
    let opts = [
        options_from_config(LoaderCSS, &config::Options::default()),
        options_from_config(LoaderGlobalCSS, &config::Options::default()),
        options_from_config(LoaderLocalCSS, &config::Options::default()),
        options_from_config(LoaderCSS, &config::Options { minify_syntax: true, ..Default::default() }),
        options_from_config(LoaderCSS, &config::Options { minify_whitespace: true, ..Default::default() }),
        options_from_config(LoaderCSS, &config::Options { minify_identifiers: true, ..Default::default() }),
        options_from_config(LoaderCSS, &config::Options { unsupported_css_features: NESTING, ..Default::default() }),
        options_from_config(
            LoaderCSS,
            &config::Options { original_target_env: "chrome80".to_string(), ..Default::default() },
        ),
        options_from_config(
            LoaderCSS,
            &config::Options {
                css_prefix_data: [(DAppearance, WEBKIT_PREFIX)].into_iter().collect(),
                ..Default::default()
            },
        ),
        options_from_config(
            LoaderCSS,
            &config::Options {
                css_prefix_data: [(DAppearance, MOZ_PREFIX)].into_iter().collect(),
                ..Default::default()
            },
        ),
        options_from_config(
            LoaderCSS,
            &config::Options {
                css_prefix_data: [(DUserSelect, WEBKIT_PREFIX)].into_iter().collect(),
                ..Default::default()
            },
        ),
    ];

    let mut count = 0;
    for line in DATA.lines() {
        let cols: Vec<&str> = line.split('\t').collect();
        if cols[0] != "options_eq" {
            continue;
        }
        count += 1;
        let i: usize = cols[1].parse().unwrap();
        let j: usize = cols[2].parse().unwrap();
        let expected = cols[3] == "true";
        assert_eq!(opts[i].equal(&opts[j]), expected, "options_eq mismatch ({i}, {j})");
    }
    assert_eq!(count, opts.len() * opts.len());
}

#[test]
fn nesting_expansion_limit_boundaries() {
    // 1. Selector count boundary: 255 * 256 = 65280 == 0xFF00 (allowed)
    //    vs 255 * 257 = 65535 > 0xFF00 (error)
    // Build ".a0, .a1, ... { & &, & { display: block } }" — wait, simpler:
    // Use 256 parent selectors with "& &" -> 256 * 256 = 65536 > 0xFF00 (error)
    // vs 255 parent selectors with "& &" -> 255 * 255 = 65025 <= 0xFF00 (ok)
    // Even sharper: exact 0xFF00 = 65280 = 255 * 256 = 16 * 16 * 255!
    // If parent has 255 selectors (a0..a254) and child has 256 single-& selectors (b0..b255),
    // wait: without :is(), each of the 256 child selectors gets duplicated 255 times = 65280 selectors!
    // Wait: let's keep complexity <= 0xFF00 too! Use type selectors (0 subclass selectors -> complexity = 0!).
    let make_css = |parents: usize, children: usize| {
        let mut s = String::new();
        for i in 0..parents {
            if i > 0 {
                s.push(',');
            }
            let _ = write!(&mut s, "a{i}");
        }
        s.push('{');
        for j in 0..children {
            if j > 0 {
                s.push(',');
            }
            let _ = write!(&mut s, "& b{j}");
        }
        s.push_str("{display:block}}");
        s
    };

    let run = |css: &str| {
        let arena = Arena::new();
        let log = new_defer_log(DeferLogNoVerboseOrDebug, Default::default());
        let opts = options_from_config(
            LoaderCSS,
            &config::Options { unsupported_css_features: NESTING | IS_PSEUDO_CLASS, ..Default::default() },
        );
        let ast = parse(arena.alloc(), &log, &test_util::source_for_test(css), opts);
        (ast.rules.len(), log.done())
    };

    // Exact boundary: 255 * 256 = 65280 == 0xFF00 -> allowed!
    let (rules_ok, msgs_ok) = run(&make_css(255, 256));
    assert_eq!(rules_ok, 1);
    assert!(msgs_ok.is_empty(), "unexpected msgs at exact 0xFF00: {msgs_ok:?}");

    // One above boundary: 255 * 256 + 1 = 65281? Use 19 * 3436 = 65284 or 1 * ... wait:
    // 65281 = 97 * 673! Exact 0xFF00 + 1!
    let (rules_over, msgs_over) = run(&make_css(97, 673));
    assert_eq!(rules_over, 0);
    assert_eq!(msgs_over.len(), 1);
    assert_eq!(msgs_over[0].data.text, "CSS nesting is causing too much expansion");
    assert!(msgs_over[0].notes[0].text.contains("65281 selectors"), "got: {}", msgs_over[0].notes[0].text);

    // 2. Complexity (subclass selector term count) boundary:
    //    Use 255 parent class selectors (1 term each) + child with 256 selectors with 1 class each (2 terms each? No, parent `.a0` -> 1 term, child `&` -> 1 term per selector = 65280 terms!).
    //    Wait: if parent has 255 `.a0` (each 1 term) and child has 128 `.b0 &` (each 2 terms after sub: `.b0` + `.a_i`),
    //    total selectors = 255 * 128 = 32640 <= 0xFF00, total terms = 32640 * 2 = 65280 == 0xFF00 (allowed!).
    //    For 65281 terms: 255 parents (1 term each), child has 128 selectors of `.b0 &` plus 1 extra class on one selector?
    //    Actually 128 selectors with 1 class (`2` terms) + 1 class extra on first selector -> 255 * (128 * 2 + 1) = 65535,
    //    or better: 17 parents with 2 classes (`.p{i}.q{i}` -> 2 terms), and wait:
    //    Even simpler: 2 parents (`.a`, `.b`, 1 term each) + 32640 child selectors? No, 32640*2=65280 selectors (hits selector count too if > 65280).
    //    To isolate complexity limit (`complex_selector_term_count > 0xFF00`) while keeping `len(r.selectors) <= 0xFF00`:
    //    2 parents with 3 classes each (`.a.b.c, .d.e.f` -> 3 terms each), child has 10880 selectors (`&` -> 21760 selectors <= 0xFF00, terms = 21760 * 3 = 65280 == 0xFF00!).
    //    And 1 extra class on a child selector gives 21760 * 3 + 2 = 65282 > 0xFF00!
    //    Or with 19 parents (1 term each) and child with 1718 selectors each having `.x &` (2 terms):
    //    Wait: 19 * 1718 = 32642 selectors (<= 65280), terms = 32642 * 2 = 65284 > 65280!
    //    And exact 65280 terms: 255 parents (1 term each) * 128 children (`.x &` -> 2 terms) = 32640 selectors, 65280 terms!
    let make_term_css = |parents: usize, children: usize, extra_class: bool| {
        let mut s = String::new();
        for i in 0..parents {
            if i > 0 {
                s.push(',');
            }
            let _ = write!(&mut s, ".a{i}");
        }
        s.push('{');
        for j in 0..children {
            if j > 0 {
                s.push(',');
            }
            if extra_class && j == 0 {
                s.push_str(".x.y &");
            } else {
                s.push_str(".x &");
            }
        }
        s.push_str("{display:block}}");
        s
    };

    // Exact complexity boundary: 32640 selectors (<= 0xFF00), 65280 terms (== 0xFF00) -> allowed!
    let (rules_ok, msgs_ok) = run(&make_term_css(255, 128, false));
    assert_eq!(rules_ok, 1);
    assert!(msgs_ok.is_empty(), "unexpected msgs at exact 0xFF00 complexity: {msgs_ok:?}");

    // Above complexity boundary: 32640 selectors (<= 0xFF00), 65535 terms (> 0xFF00) -> error!
    let (rules_over, msgs_over) = run(&make_term_css(255, 128, true));
    assert_eq!(rules_over, 0);
    assert_eq!(msgs_over.len(), 1);
    assert_eq!(msgs_over[0].data.text, "CSS nesting is causing too much expansion");
    assert!(msgs_over[0].notes[0].text.contains("65535 selectors"), "got: {}", msgs_over[0].notes[0].text);

    // Exact 0xFF00 + 1 (65281) complexity boundary: 1 parent (.p, 1 term) + 1 child with 65280 classes
    // -> old_selectors_complexity = 65280, expanded = 65281 (> 0xFF00 -> error!)
    let mut exact_term_over = String::from(".p{& ");
    for i in 0..0xFF00 {
        let _ = write!(&mut exact_term_over, ".c{i}");
    }
    exact_term_over.push_str("{display:block}}");
    let (rules_exact_over, msgs_exact_over) = run(&exact_term_over);
    assert_eq!(rules_exact_over, 0);
    assert_eq!(msgs_exact_over.len(), 1);
    assert!(msgs_exact_over[0].notes[0].text.contains("65281 selectors"), "got: {}", msgs_exact_over[0].notes[0].text);

    // Non-expanding rule that already has > 0xFF00 selectors (n == old_selectors_len == 65281): must NOT error
    let (rules_no_expand_len, msgs_no_expand_len) = run(&make_css(1, 0xFF01));
    assert_eq!(rules_no_expand_len, 1);
    assert!(msgs_no_expand_len.is_empty(), "unexpected msgs for non-expanding selectors: {msgs_no_expand_len:?}");

    // Non-expanding rule that already has > 0xFF00 complexity (n == old_selectors_complexity == 65281): must NOT error
    let mut no_expand_term = String::from("a{& ");
    for i in 0..0xFF01 {
        let _ = write!(&mut no_expand_term, ".c{i}");
    }
    no_expand_term.push_str("{display:block}}");
    let (rules_no_expand_term, msgs_no_expand_term) = run(&no_expand_term);
    assert_eq!(rules_no_expand_term, 1);
    assert!(msgs_no_expand_term.is_empty(), "unexpected msgs for non-expanding complexity: {msgs_no_expand_term:?}");
}

#[test]
fn invalid_utf8_in_names_replaced_with_fffd() {
    let arena = Arena::new();
    let log = new_defer_log(DeferLogNoVerboseOrDebug, Default::default());
    // Invalid UTF-8 in class name and declaration key -> replaced with U+FFFD in &str fields
    let input = b".a\xff { b\xff: \"\xff\"; }".to_vec();
    let ast = parse(
        arena.alloc(),
        &log,
        &test_util::source_for_test_bytes(&input),
        options_from_config(LoaderLocalCSS, &config::Options::default()),
    );
    assert_eq!(ast.symbols.len(), 1);
    assert_eq!(ast.symbols[0].original_name, "a\u{FFFD}".as_bytes());
    if let R::RSelector(sel) = &ast.rules[0].data {
        if let R::RDeclaration(decl) = &sel.rules[0].data {
            assert_eq!(decl.key_text, "b\u{FFFD}");
            // Token.text preserves raw arbitrary bytes!
            assert_eq!(decl.value[0].text, b"\xff");
        } else {
            panic!("expected declaration");
        }
    } else {
        panic!("expected selector");
    }

    // Invalid UTF-8 in @charset: encoding field replaces with U+FFFD, while log message quotes raw bytes
    let arena2 = Arena::new();
    let log2 = new_defer_log(DeferLogNoVerboseOrDebug, Default::default());
    let ast2 = parse(
        arena2.alloc(),
        &log2,
        &test_util::source_for_test_bytes(b"@charset \"\xff\";"),
        options_from_config(LoaderCSS, &config::Options::default()),
    );
    let msgs2 = log2.done();
    assert_eq!(msgs2.len(), 1);
    assert_eq!(msgs2[0].data.text, "\"UTF-8\" will be used instead of unsupported charset \"\\xff\"");
    if let R::RAtCharset(cs) = &ast2.rules[0].data {
        assert_eq!(cs.encoding, "\u{FFFD}");
    } else {
        panic!("expected @charset");
    }
}
