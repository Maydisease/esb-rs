//! Replay the trees in tools/oracle/css_ast/oracle_test.go (tools/run_oracle.sh css_ast).
use arena::{Alloc, Arena, CloneIn};
use ast::{ImportRecord, Ref};
use css_lexer::T;
use esbuild_css_ast::*;
use logger::Loc;

const DATA: &str = include_str!("golden/css_ast.tsv");
fn cases(kind: &str) -> impl Iterator<Item = Vec<&'static str>> + '_ {
    DATA.lines()
        .filter(move |line| line.split_once('\t').unwrap().0 == kind)
        .map(|line| line.split('\t').skip(1).collect())
}

fn records(paths: &[&str]) -> Vec<ImportRecord> {
    paths
        .iter()
        .enumerate()
        .map(|(i, path)| {
            let mut record = ImportRecord::default();
            record.path.text = path.as_bytes().to_vec();
            record.range.len = i as i32 + 1;
            record
        })
        .collect()
}

#[derive(Default)]
struct Fixtures {
    a: Vec<ImportRecord>,
    b: Vec<ImportRecord>,
    symbols: ast::SymbolMap<'static>,
}

impl Fixtures {
    fn new() -> Self {
        let mut symbols = ast::new_symbol_map(2);
        for row in &mut symbols.symbols_for_source {
            for (kind, original_name, link) in [
                (ast::SymbolGlobalCSS, "red", ast::INVALID_REF),
                (ast::SymbolGlobalCSS, "blue", ast::INVALID_REF),
                (ast::SymbolLocalCSS, "red", ast::INVALID_REF),
                (ast::SymbolUnbound, "", Ref { source_index: 0, inner_index: 2 }),
                (ast::SymbolUnbound, "", Ref { source_index: 1, inner_index: 3 }),
            ] {
                let symbol = ast::Symbol { kind, original_name: original_name.as_bytes(), ..Default::default() };
                symbol.set_link(link);
                row.push(symbol);
            }
        }
        Self { a: records(&["a", "b", "c", "d", "e"]), b: records(&["b", "a", "c", "d", "z"]), symbols }
    }
    fn checks(&self) -> [Option<CrossFileEqualityCheck<'_>>; 3] {
        let check = |symbols| CrossFileEqualityCheck {
            import_records_a: &self.a,
            import_records_b: &self.b,
            symbols,
            source_index_a: 0,
            source_index_b: 1,
        };
        [None, Some(check(None)), Some(check(Some(&self.symbols)))]
    }
}

struct Parser<'a> {
    alloc: Alloc<'a>,
    fields: std::str::SplitWhitespace<'static>,
}
impl<'a> Parser<'a> {
    fn read<T>(alloc: Alloc<'a>, text: &'static str, parse: impl FnOnce(&mut Self) -> T) -> T {
        let mut p = Self { alloc, fields: text.split_whitespace() };
        let value = parse(&mut p);
        assert_eq!(p.fields.next(), None, "unconsumed fields in {text}");
        value
    }
    fn field(&mut self) -> &'static str {
        self.fields.next().unwrap()
    }
    fn num<T: std::str::FromStr>(&mut self) -> T {
        self.field().parse().ok().unwrap()
    }
    fn bytes(&mut self) -> &'a [u8] {
        let hex = self.field().strip_prefix('x').unwrap();
        self.alloc.slice_from_iter((0..hex.len() / 2).map(|i| u8::from_str_radix(&hex[2 * i..2 * i + 2], 16).unwrap()))
    }
    fn name(&mut self) -> &'a str {
        std::str::from_utf8(self.bytes()).unwrap()
    }
    fn loc(&mut self) -> Loc {
        Loc { start: self.num() }
    }
    fn reference(&mut self) -> Ref {
        Ref { source_index: self.num(), inner_index: self.num() }
    }
    fn kind(&mut self) -> T {
        use css_lexer::T::*;
        const KINDS: &[T] = &[
            TEndOfFile,
            TAtKeyword,
            TUnterminatedString,
            TBadURL,
            TCDC,
            TCDO,
            TCloseBrace,
            TCloseBracket,
            TCloseParen,
            TColon,
            TComma,
            TDelim,
            TDelimAmpersand,
            TDelimAsterisk,
            TDelimBar,
            TDelimCaret,
            TDelimDollar,
            TDelimDot,
            TDelimEquals,
            TDelimExclamation,
            TDelimGreaterThan,
            TDelimLessThan,
            TDelimMinus,
            TDelimPlus,
            TDelimSlash,
            TDelimTilde,
            TDimension,
            TFunction,
            THash,
            TIdent,
            TNumber,
            TOpenBrace,
            TOpenBracket,
            TOpenParen,
            TPercentage,
            TSemicolon,
            TString,
            TURL,
            TWhitespace,
            TSymbol,
        ];
        KINDS[self.num::<usize>()]
    }
    fn optional<T>(&mut self, parse: impl FnOnce(&mut Self) -> T) -> Option<arena::Box<'a, T>> {
        match self.field() {
            "-" => None,
            "+" => Some(self.alloc.new_box(parse(self))),
            field => panic!("bad pointer {field}"),
        }
    }
    fn optional_list<T>(&mut self, mut parse: impl FnMut(&mut Self) -> T) -> Option<arena::Vec<'a, T>> {
        let n = self.field();
        (n != "-").then(|| self.alloc.vec_from_iter((0..n.parse::<usize>().unwrap()).map(|_| parse(self))))
    }
    fn list<T>(&mut self, parse: impl FnMut(&mut Self) -> T) -> arena::Vec<'a, T> {
        self.optional_list(parse).unwrap_or_default()
    }
    fn token(&mut self) -> Token<'a> {
        Token {
            children: self.optional(Self::tokens),
            text: self.bytes(),
            loc: self.loc(),
            payload_index: self.num(),
            unit_offset: self.num(),
            kind: self.kind(),
            whitespace: WhitespaceFlags(self.num()),
        }
    }
    fn tokens(&mut self) -> arena::Vec<'a, Token<'a>> {
        self.list(Self::token)
    }
}

fn check_imports(alloc: Alloc, records: &[ImportRecord], expected: &'static str) {
    let ids: Vec<String> =
        records.iter().map(|r| format!("{}:{}", String::from_utf8_lossy(&r.path.text), r.range.len)).collect();
    assert_eq!(ids.as_slice(), &*Parser::read(alloc, expected, |p| p.list(Parser::name)));
}

#[test]
fn references() {
    let arena = Arena::new();
    let fixture = Fixtures::new();
    for f in cases("ref") {
        let read = |s| Parser::read(arena.alloc(), s, Parser::reference);
        for (i, c) in fixture.checks().iter().enumerate() {
            assert_eq!(
                CrossFileEqualityCheck::refs_are_equivalent(c.as_ref(), read(f[0]), read(f[1])),
                f[i + 2] == "true",
                "{f:?}"
            );
        }
    }
}

#[test]
fn tokens() {
    let fixture = Fixtures::new();
    for f in cases("tokens") {
        let arena = Arena::new();
        let alloc = arena.alloc();
        let read = |s| Parser::read(alloc, s, Parser::tokens);
        let (a, b) = (read(f[1]), read(f[2]));
        let seed = f[0].parse().unwrap();
        assert_eq!(hash_tokens(seed, &a), f[3].parse::<u32>().unwrap(), "{f:?}");
        assert_eq!(hash_tokens(seed, &b), f[4].parse::<u32>().unwrap(), "{f:?}");
        for (j, c) in fixture.checks().iter().enumerate() {
            assert_eq!(tokens_equal(&a, &b, c.as_ref()), f[5 + j] == "true", "{f:?}");
        }
        assert_eq!(tokens_equal_ignoring_whitespace(&a, &b), f[8] == "true", "{f:?}");
        assert_eq!(tokens_are_comma_separated(&a), f[9] == "true", "{f:?}");
        assert_eq!(tokens_contain_ampersand_recursive(&a), f[10] == "true", "{f:?}");
        assert_eq!(clone_tokens_without_import_records(alloc, &a), read(f[11]));
        let mut out = alloc.new_vec();
        let mut imports = Vec::new();
        if f[14] == "true" {
            out.push(alloc, Token { text: b"kept", loc: Loc { start: 42 }, ..Default::default() });
            imports = records(&["existing"]);
        }
        clone_tokens_with_import_records(alloc, &a, &fixture.a, &mut out, &mut imports);
        assert_eq!(out, read(f[12]), "{f:?}");
        check_imports(alloc, &imports, f[13]);
    }
}

impl<'a> Parser<'a> {
    fn flag(&mut self) -> bool {
        self.field() == "1"
    }
    fn loc_ref(&mut self) -> ast::LocRef {
        ast::LocRef { loc: self.loc(), r#ref: self.reference() }
    }
    fn range(&mut self) -> logger::Range {
        logger::Range { loc: self.loc(), len: self.num() }
    }
    fn rules(&mut self) -> arena::Vec<'a, Rule<'a>> {
        self.list(Self::rule)
    }
    fn rule(&mut self) -> Rule<'a> {
        let alloc = self.alloc;
        let data = match self.field() {
            "RAtImport" => R::RAtImport(alloc.new_box(RAtImport {
                import_conditions: self.optional(Self::conditions),
                import_record_index: self.num(),
            })),
            "RAtMedia" => R::RAtMedia(alloc.new_box(RAtMedia {
                queries: self.queries(),
                rules: self.rules(),
                close_brace_loc: self.loc(),
            })),
            "RSelector" => R::RSelector(alloc.new_box(RSelector {
                selectors: self.selectors(),
                rules: self.rules(),
                close_brace_loc: self.loc(),
            })),
            "RAtScope" => R::RAtScope(alloc.new_box(RAtScope {
                start: self.selectors(),
                end: self.selectors(),
                rules: self.rules(),
                close_brace_loc: self.loc(),
            })),
            "RAtCharset" => R::RAtCharset(alloc.new_box(RAtCharset { encoding: self.bytes() })),
            "RAtKeyframes" => R::RAtKeyframes(alloc.new_box(RAtKeyframes {
                at_token: self.bytes(),
                name: self.loc_ref(),
                blocks: self.list(|p| KeyframeBlock {
                    selectors: p.list(Self::bytes),
                    rules: p.rules(),
                    loc: p.loc(),
                    close_brace_loc: p.loc(),
                }),
                close_brace_loc: self.loc(),
            })),
            "RKnownAt" => R::RKnownAt(alloc.new_box(RKnownAt {
                at_token: self.bytes(),
                prelude: self.tokens(),
                rules: self.optional_list(Self::rule),
                close_brace_loc: self.loc(),
            })),
            "RUnknownAt" => R::RUnknownAt(alloc.new_box(RUnknownAt {
                at_token: self.bytes(),
                prelude: self.tokens(),
                block: self.tokens(),
            })),
            "RQualified" => R::RQualified(alloc.new_box(RQualified {
                prelude: self.tokens(),
                rules: self.rules(),
                close_brace_loc: self.loc(),
            })),
            "RDeclaration" => R::RDeclaration(alloc.new_box(RDeclaration {
                key_text: self.bytes(),
                value: self.tokens(),
                key_range: self.range(),
                key: match self.num::<usize>() {
                    0 => DUnknown,
                    i => KNOWN_DECLARATIONS[i - 1].1,
                },
                important: self.flag(),
            })),
            "RBadDeclaration" => R::RBadDeclaration(alloc.new_box(RBadDeclaration { tokens: self.tokens() })),
            "RComment" => R::RComment(alloc.new_box(RComment { text: self.bytes() })),
            "RAtLayer" => R::RAtLayer(alloc.new_box(RAtLayer {
                names: self.list(|p| p.list(Self::bytes)),
                rules: self.optional_list(Self::rule),
                close_brace_loc: self.loc(),
            })),
            kind => panic!("bad rule {kind}"),
        };
        Rule { data, loc: self.loc() }
    }
}

#[test]
fn rules() {
    let fixture = Fixtures::new();
    for f in cases("rules") {
        let arena = Arena::new();
        let read = |s| Parser::read(arena.alloc(), s, Parser::rules);
        let (a, b) = (read(f[1]), read(f[2]));
        let seed = f[0].parse().unwrap();
        for (i, rules) in [&a, &b].into_iter().enumerate() {
            assert_eq!(hash_rules(seed, rules), f[3 + i].parse::<u32>().unwrap(), "{f:?}");
            if let Some(first) = rules.first() {
                let expected = (f[9 + 2 * i] == "true").then(|| f[8 + 2 * i].parse().unwrap());
                assert_eq!(first.data.hash(), expected, "{f:?}");
            }
        }
        for (j, c) in fixture.checks().iter().enumerate() {
            assert_eq!(rules_equal(&a, &b, c.as_ref()), f[5 + j] == "true", "{f:?}");
        }
    }
}

const CMPS: [MQCmp; 6] = [MQCmpNone, MQCmpEq, MQCmpLt, MQCmpLe, MQCmpGt, MQCmpGe];

impl<'a> Parser<'a> {
    fn conditions(&mut self) -> ImportConditions<'a> {
        ImportConditions { queries: self.queries(), layers: self.tokens(), supports: self.tokens() }
    }
    fn queries(&mut self) -> arena::Vec<'a, MediaQuery<'a>> {
        self.list(Self::query)
    }
    fn query(&mut self) -> MediaQuery<'a> {
        let alloc = self.alloc;
        let loc = self.loc();
        let data = match self.field() {
            "-" => MQ::None,
            "MQType" => MQ::MQType(alloc.new_box(MQType {
                op: [MQTypeOpNone, MQTypeOpNot, MQTypeOpOnly][self.num::<usize>()],
                r#type: self.bytes(),
                and_or_null: self.query(),
            })),
            "MQNot" => MQ::MQNot(alloc.new_box(MQNot { inner: self.query() })),
            "MQBinary" => {
                MQ::MQBinary(alloc.new_box(MQBinary {
                    op: [MQBinaryOpAnd, MQBinaryOpOr][self.num::<usize>()],
                    terms: self.queries(),
                }))
            }
            "MQArbitraryTokens" => MQ::MQArbitraryTokens(alloc.new_box(MQArbitraryTokens { tokens: self.tokens() })),
            "MQPlainOrBoolean" => MQ::MQPlainOrBoolean(
                alloc.new_box(MQPlainOrBoolean { name: self.bytes(), value_or_nil: self.optional_list(Self::token) }),
            ),
            "MQRange" => MQ::MQRange(alloc.new_box(MQRange {
                before: self.tokens(),
                name: self.bytes(),
                after: self.tokens(),
                name_loc: self.loc(),
                before_cmp: CMPS[self.num::<usize>()],
                after_cmp: CMPS[self.num::<usize>()],
            })),
            other => panic!("bad query {other}"),
        };
        MediaQuery { loc, data }
    }
}

#[test]
fn comparisons() {
    for f in cases("cmp") {
        let cmp = CMPS[f[0].parse::<usize>().unwrap()];
        assert_eq!(cmp.string(), f[1]);
        assert_eq!(cmp.dir(), f[2].parse::<isize>().unwrap());
        assert_eq!(cmp.flip() as u8, f[3].parse::<u8>().unwrap());
        assert_eq!(cmp.reverse() as u8, f[4].parse::<u8>().unwrap());
    }
}

#[test]
fn media() {
    let fixture = Fixtures::new();
    for f in cases("media") {
        let arena = Arena::new();
        let alloc = arena.alloc();
        let read = |s| Parser::read(alloc, s, Parser::queries);
        let (a, b) = (read(f[1]), read(f[2]));
        let seed = f[0].parse().unwrap();
        assert_eq!(hash_media_queries(seed, &a), f[3].parse::<u32>().unwrap(), "{f:?}");
        assert_eq!(hash_media_queries(seed, &b), f[4].parse::<u32>().unwrap(), "{f:?}");
        for (j, c) in fixture.checks().iter().enumerate() {
            assert_eq!(media_queries_equal(&a, &b, c.as_ref()), f[5 + j] == "true", "{f:?}");
        }
        assert_eq!(media_queries_equal_ignoring_whitespace(&a, &b), f[8] == "true", "{f:?}");
        let mut out = alloc.vec_from_iter([MediaQuery {
            loc: Loc { start: 21 },
            data: MQ::MQType(alloc.new_box(MQType { r#type: b"kept", ..Default::default() })),
        }]);
        let mut imports = records(&["old"]);
        clone_media_queries_with_import_records(alloc, &a, &fixture.a, &mut out, &mut imports);
        assert_eq!(out, read(f[9]), "{f:?}");
        check_imports(alloc, &imports, f[10]);
    }
}

#[test]
fn imports() {
    let fixture = Fixtures::new();
    for f in cases("imports") {
        let arena = Arena::new();
        let alloc = arena.alloc();
        let read = |s| Parser::read(alloc, s, Parser::conditions);
        let mut imports = records(&["old"]);
        assert_eq!(read(f[0]).clone_with_import_records(alloc, &fixture.a, &mut imports), read(f[1]), "{f:?}");
        check_imports(alloc, &imports, f[2]);
    }
}

const PSEUDOS: [PseudoClassKind; 10] = [
    PseudoClassGlobal,
    PseudoClassHas,
    PseudoClassIs,
    PseudoClassLocal,
    PseudoClassNot,
    PseudoClassNthChild,
    PseudoClassNthLastChild,
    PseudoClassNthLastOfType,
    PseudoClassNthOfType,
    PseudoClassWhere,
];

impl<'a> Parser<'a> {
    fn nth(&mut self) -> NthIndex<'a> {
        NthIndex { a: self.bytes(), b: self.bytes() }
    }
    fn selectors(&mut self) -> arena::Vec<'a, ComplexSelector<'a>> {
        self.list(Self::complex)
    }
    fn complex(&mut self) -> ComplexSelector<'a> {
        ComplexSelector { selectors: self.list(Self::compound) }
    }
    fn compound(&mut self) -> CompoundSelector<'a> {
        CompoundSelector {
            type_selector: self.optional(Self::namespaced),
            subclass_selectors: self.list(Self::subclass),
            nesting_selector_locs: self.list(Self::loc),
            combinator: Combinator { loc: self.loc(), byte: self.num() },
            was_empty_from_local_or_global: self.flag(),
        }
    }
    fn name_token(&mut self) -> NameToken<'a> {
        NameToken { text: self.bytes(), range: self.range(), kind: self.kind() }
    }
    fn namespaced(&mut self) -> NamespacedName<'a> {
        NamespacedName { namespace_prefix: self.optional(Self::name_token), name: self.name_token() }
    }
    fn subclass(&mut self) -> SubclassSelector<'a> {
        let alloc = self.alloc;
        let data = match self.field() {
            "SSHash" => SS::SSHash(alloc.new_box(SSHash { name: self.loc_ref() })),
            "SSClass" => SS::SSClass(alloc.new_box(SSClass { name: self.loc_ref() })),
            "SSAttribute" => SS::SSAttribute(alloc.new_box(SSAttribute {
                matcher_op: self.name(),
                matcher_value: self.bytes(),
                namespaced_name: self.namespaced(),
                matcher_modifier: self.num(),
            })),
            "SSPseudoClass" => SS::SSPseudoClass(alloc.new_box(SSPseudoClass {
                name: self.bytes(),
                args: self.optional_list(Self::token),
                is_element: self.flag(),
            })),
            "SSPseudoClassWithSelectorList" => {
                SS::SSPseudoClassWithSelectorList(alloc.new_box(SSPseudoClassWithSelectorList {
                    selectors: self.selectors(),
                    index: self.nth(),
                    kind: PSEUDOS[self.num::<usize>()],
                }))
            }
            kind => panic!("bad subclass selector {kind}"),
        };
        SubclassSelector { data, range: self.range() }
    }
}

#[test]
fn pseudos() {
    for f in cases("pseudo") {
        let kind = PSEUDOS[f[0].parse::<usize>().unwrap()];
        assert_eq!(kind.string(), f[1]);
        assert_eq!(kind.has_nth_index(), f[2] == "true");
    }
    let arena = Arena::new();
    for f in cases("nth") {
        let read = |s| Parser::read(arena.alloc(), s, Parser::nth);
        let mut n = read(f[0]);
        n.minify();
        assert_eq!(n, read(f[1]), "{f:?}");
    }
}

#[test]
fn selectors() {
    let fixture = Fixtures::new();
    for f in cases("selectors") {
        let arena = Arena::new();
        let read = |s| Parser::read(arena.alloc(), s, Parser::selectors);
        let (a, b) = (read(f[1]), read(f[2]));
        let seed = f[0].parse().unwrap();
        assert_eq!(hash_complex_selectors(seed, &a), f[3].parse::<u32>().unwrap(), "{f:?}");
        assert_eq!(hash_complex_selectors(seed, &b), f[4].parse::<u32>().unwrap(), "{f:?}");
        for (j, c) in fixture.checks().iter().enumerate() {
            assert_eq!(complex_selectors_equal(&a, &b, c.as_ref()), f[5 + j] == "true", "{f:?}");
        }
    }
}

#[test]
fn complex_selectors() {
    for f in cases("complex") {
        let arena = Arena::new();
        let read = |s| Parser::read(arena.alloc(), s, Parser::complex);
        let s = read(f[0]);
        assert_eq!(s.contains_nesting_combinator(), f[1] == "true", "{f:?}");
        assert_eq!(s.is_relative(), f[2] == "true", "{f:?}");
        assert_eq!(s.uses_pseudo_element(), f[3] == "true", "{f:?}");
        assert_eq!(s.clone_in(arena.alloc()), read(f[4]), "{f:?}");
    }
}

#[test]
fn compound_selectors() {
    for f in cases("compound") {
        let arena = Arena::new();
        let read = |s| Parser::read(arena.alloc(), s, Parser::compound);
        let c = read(f[0]);
        assert_eq!(c.is_single_ampersand(), f[1] == "true", "{f:?}");
        assert_eq!(c.is_invalid_because_empty(), f[2] == "true", "{f:?}");
        assert_eq!(c.range(), Parser::read(arena.alloc(), f[3], Parser::range), "{f:?}");
        assert_eq!(c.clone_in(arena.alloc()), read(f[4]), "{f:?}");
    }
}

#[test]
fn declarations() {
    assert_eq!(cases("decl").count(), KNOWN_DECLARATIONS.len());
    for f in cases("decl") {
        assert_eq!(known_declaration(f[0]).unwrap() as u16, f[1].parse::<u16>().unwrap());
    }
    for f in cases("typo") {
        assert_eq!(maybe_correct_declaration_typo(f[0]), (f[2] == "true").then_some(f[1]));
    }
}

#[test]
fn invalid_trees() {
    for f in cases("panic") {
        let op = f[0];
        let result = std::panic::catch_unwind(|| {
            let arena = Arena::new();
            let alloc = arena.alloc();
            let bad_dimension = Token { unit_offset: u16::MAX, ..Default::default() };
            let compound = CompoundSelector {
                subclass_selectors: alloc.vec_from_iter([SubclassSelector::default()]),
                ..Default::default()
            };
            let selector = ComplexSelector { selectors: alloc.vec_from_iter([compound]) };
            let rules = [Rule::default()];
            let queries = [MediaQuery::default()];
            match op {
                "percentage" => {
                    Token::default().percentage_value();
                }
                "dimension" => {
                    bad_dimension.dimension_value();
                }
                "unit" => {
                    bad_dimension.dimension_unit();
                }
                "url" => {
                    let url = Token { kind: css_lexer::TURL, payload_index: u32::MAX, ..Default::default() };
                    clone_tokens_with_import_records(alloc, &[url], &[], &mut alloc.new_vec(), &mut Vec::new());
                }
                "empty-selector" => {
                    ComplexSelector::default().is_relative();
                }
                "rule-equal" => {
                    rules_equal(&rules, &rules, None);
                }
                "rule-hash" => {
                    hash_rules(0, &rules);
                }
                "query-equal" => {
                    media_queries_equal(&queries, &queries, None);
                }
                "query-hash" => {
                    hash_media_queries(0, &queries);
                }
                "query-clone" => {
                    clone_media_queries_with_import_records(
                        alloc,
                        &queries,
                        &[],
                        &mut alloc.new_vec(),
                        &mut Vec::new(),
                    );
                }
                "subclass-equal" => {
                    selector.equal(&selector, None);
                }
                "subclass-hash" => {
                    hash_complex_selectors(0, &[selector]);
                }
                "subclass-clone" => {
                    selector.selectors[0].clone_in(alloc);
                }
                _ => return false,
            }
            true
        });
        assert!(!matches!(result, Ok(false)), "unknown operation {op}");
        assert_eq!(result.is_err(), f[1] == "true", "{op}");
    }
}

#[test]
fn ast_storage() {
    fn assert_send<T: Send>() {}
    assert_send::<AST>();
    if cfg!(target_pointer_width = "64") {
        assert_eq!(std::mem::size_of::<Token>(), 40);
    }
    let arena = Arena::new();
    let alloc = arena.alloc();
    let c = CompoundSelector { nesting_selector_locs: alloc.vec_from_iter([Loc { start: 1 }]), ..Default::default() };
    let mut copy = c.clone_in(alloc);
    copy.nesting_selector_locs[0].start += 1;
    assert_eq!(c.nesting_selector_locs[0].start, 1);
}
