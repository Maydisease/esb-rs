//! Replay tools/oracle/css_printer/main.go. Parser uses the prefix notation
//! and AST readers from internal/css_ast/tests/golden.rs.
use arena::{Alloc, Arena};
use ast::{ImportRecord, Ref};
use css_ast::*;
use css_lexer::T;
use esbuild_css_printer::{print, Options};
use logger::Loc;
use sourcemap::{Chunk, Mapping, SourceMap};
use std::collections::HashMap;

const DATA: &str = include_str!("golden/css_printer.tsv");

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
            "-" => R::None,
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
            "-" => SS::None,
            "SSHash" => SS::SSHash(alloc.new_box(SSHash { name: self.loc_ref() })),
            "SSClass" => SS::SSClass(alloc.new_box(SSClass { name: self.loc_ref() })),
            "SSAttribute" => SS::SSAttribute(alloc.new_box(SSAttribute {
                matcher_op: std::str::from_utf8(self.bytes()).unwrap(),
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

impl Parser<'_> {
    fn strings(&mut self) -> Vec<Vec<u8>> {
        let count = self.field();
        if count == "-" {
            return Vec::new();
        }
        (0..count.parse::<usize>().unwrap()).map(|_| self.bytes().to_vec()).collect()
    }

    fn chunk(&mut self) -> Chunk {
        Chunk {
            buffer: sourcemap::MappingsBuffer {
                data: self.bytes().to_vec(),
                first_name_offset: ast::make_index32(self.num()),
            },
            quoted_names: self.strings(),
            end_state: sourcemap::SourceMapState {
                generated_line: self.num(),
                generated_column: self.num(),
                source_index: self.num(),
                original_line: self.num(),
                original_column: self.num(),
                original_name: self.num(),
                has_original_name: self.flag(),
            },
            final_generated_column: self.num(),
            should_ignore: self.flag(),
        }
    }
}

fn records() -> Vec<ImportRecord> {
    use ast::{CONTAINS_UNIQUE_KEY as KEY, SHOULD_NOT_BE_EXTERNAL_IN_METAFILE as INTERNAL};
    let no_flags = ast::ImportRecordFlags::default();
    [
        (ast::ImportAt, "外/é\"file.css", no_flags),
        (ast::ImportAt, "unique-very-long-key", KEY | INTERNAL),
        (ast::ImportURL, "a b", no_flags),
        (ast::ImportURL, "x(y)", no_flags),
        (ast::ImportURL, "abc", KEY),
        (ast::ImportURL, "a'b\"(x)</StYle>é\n零", INTERNAL),
        (ast::ImportURL, "", no_flags),
        (ast::ImportURL, "a\\b\tc", no_flags),
        (ast::ImportURL, "\"'' ( )", no_flags),
        (ast::ImportURL, "👍.png", no_flags),
    ]
    .into_iter()
    .map(|(kind, text, flags)| ImportRecord {
        kind,
        flags,
        path: logger::Path { text: text.as_bytes().to_vec(), ..Default::default() },
        ..Default::default()
    })
    .collect()
}

fn symbols() -> ast::SymbolMap<'static> {
    let mut symbols = ast::new_symbol_map(2);
    for row in &mut symbols.symbols_for_source {
        for original_name in ["1st", "orig♥", "红😀", "a-b", "link"] {
            let symbol = ast::Symbol { original_name: original_name.as_bytes(), ..Default::default() };
            symbol.set_link(ast::INVALID_REF);
            row.push(symbol);
        }
        row[4].set_link(Ref { source_index: 0, inner_index: 1 });
    }
    symbols
}

fn input_map() -> SourceMap {
    SourceMap {
        names: vec!["原名".as_bytes().to_vec(), "😀\n\"name".as_bytes().to_vec()],
        mappings: vec![
            Mapping {
                generated_column: 1,
                source_index: 1,
                original_line: 63,
                original_column: 123,
                original_name: ast::make_index32(1),
                ..Default::default()
            },
            Mapping {
                generated_column: 4,
                source_index: 2,
                original_line: 31,
                original_column: 4,
                ..Default::default()
            },
            Mapping {
                generated_line: 1,
                source_index: 1,
                original_line: 2,
                original_column: 10,
                original_name: ast::make_index32(0),
                ..Default::default()
            },
            Mapping { generated_line: 3, ..Default::default() },
        ],
        ..Default::default()
    }
}

fn check_chunk(actual: &Chunk, expected: &Chunk, line: usize) {
    assert_eq!(actual.buffer.data, expected.buffer.data, "VLQ on line {line}");
    assert_eq!(actual.buffer.first_name_offset, expected.buffer.first_name_offset, "first name on line {line}");
    assert_eq!(actual.quoted_names, expected.quoted_names, "names on line {line}");
    assert_eq!(actual.end_state, expected.end_state, "end state on line {line}");
    assert_eq!(actual.final_generated_column, expected.final_generated_column, "final column on line {line}");
    assert_eq!(actual.should_ignore, expected.should_ignore, "should ignore on line {line}");
}

// Split by the first rule so related failures are easy to rerun and the
// test harness can run the Cartesian products in parallel.
#[derive(PartialEq, Eq)]
enum Group {
    AtRules,
    Declarations,
    Imports,
    Media,
    Selectors,
    Scope,
    Comments,
}

#[test]
fn at_rules() {
    replay(Group::AtRules);
}
#[test]
fn declarations() {
    replay(Group::Declarations);
}
#[test]
fn imports() {
    replay(Group::Imports);
}
#[test]
fn media() {
    replay(Group::Media);
}
#[test]
fn selectors() {
    replay(Group::Selectors);
}
#[test]
fn scope() {
    replay(Group::Scope);
}
#[test]
fn comments() {
    replay(Group::Comments);
}

fn replay(group: Group) {
    let symbols = symbols();
    let local_names = HashMap::from([
        (Ref { source_index: 0, inner_index: 1 }, "9π".as_bytes().to_vec()),
        (Ref { source_index: 1, inner_index: 2 }, b"short".to_vec()),
    ]);
    let tables =
        sourcemap::generate_line_offset_tables("a好😀bc\r\nmiddle line\nfoo\nbar baz\nlast line".as_bytes(), 5);
    let input = input_map();
    let mut lines = DATA.lines().enumerate().take_while(|(_, line)| !line.starts_with("panic\t")).peekable();
    let mut count = 0;
    while let Some((_, header)) = lines.next() {
        let arena = Arena::new();
        let alloc = arena.alloc();
        let mut fields = header.split('\t');
        assert_eq!(fields.next(), Some("tree"));
        let limit = fields.next().unwrap().parse().unwrap();
        let rules = fields.next().unwrap();
        let first = match rules.split_whitespace().nth(1) {
            Some("RAtCharset" | "RAtKeyframes" | "RKnownAt" | "RUnknownAt" | "RAtLayer") => Group::AtRules,
            Some("RDeclaration" | "RBadDeclaration" | "RQualified") => Group::Declarations,
            Some("RAtImport") => Group::Imports,
            Some("RAtMedia") => Group::Media,
            Some("RSelector") => Group::Selectors,
            Some("RAtScope") => Group::Scope,
            Some("RComment") | None => Group::Comments,
            other => panic!("unexpected first rule {other:?}"),
        };
        if first != group {
            while lines.next_if(|(_, s)| !s.starts_with("tree\t")).is_some() {}
            continue;
        }
        let tree =
            AST { rules: Parser::read(alloc, rules, Parser::rules), import_records: records(), ..Default::default() };
        let mut seen = [false; 80];
        while let Some((i, line)) = lines.next_if(|(_, s)| !s.starts_with("tree\t")) {
            let mut fields = line.split('\t');
            let ids = fields.next().unwrap();
            let css = Parser::read(alloc, fields.next().unwrap(), Parser::bytes);
            let comments = Parser::read(alloc, fields.next().unwrap(), Parser::strings);
            let mut read_metadata = || {
                Parser::read(alloc, fields.next().unwrap(), Parser::strings)
                    .into_iter()
                    .map(|s| String::from_utf8(s).unwrap())
                    .collect::<Vec<_>>()
            };
            // Go verifies that the other settings can't affect these three
            // import lists or four chunks, then stores each only once.
            let imports = [Vec::new(), read_metadata(), read_metadata()];
            let mut read_chunk = || Parser::read(alloc, fields.next().unwrap(), Parser::chunk);
            let chunks = [Chunk::default(), read_chunk(), read_chunk(), read_chunk()];
            assert_eq!(fields.next(), None);

            for id in ids.split(',').map(|id| id.parse::<usize>().unwrap()) {
                assert!(!seen[id]);
                seen[id] = true;
                let mask = id / 5;
                let legal_comments = [
                    config::LegalCommentsInline,
                    config::LegalCommentsNone,
                    config::LegalCommentsEndOfFile,
                    config::LegalCommentsLinkedWithComment,
                    config::LegalCommentsExternalWithoutComment,
                ][id % 5];
                for source_map in [
                    config::SourceMapNone,
                    config::SourceMapInline,
                    config::SourceMapLinkedWithComment,
                    config::SourceMapExternalWithoutComment,
                    config::SourceMapInlineAndExternal,
                ] {
                    for bits in 0..16 {
                        let options = Options {
                            input_source_map: (bits & 2 != 0).then_some(&input),
                            line_offset_tables: &tables,
                            local_names: Some(&local_names),
                            line_limit: if mask & 4 != 0 { limit } else { 0 },
                            input_source_index: 1,
                            unsupported_features: if mask & 8 != 0 { compat::INLINE_STYLE } else { Default::default() },
                            minify_whitespace: mask & 1 != 0,
                            ascii_only: mask & 2 != 0,
                            source_map,
                            add_source_mappings: bits & 1 != 0,
                            legal_comments,
                            needs_metafile: bits & 4 != 0,
                            metafile_format: if bits & 8 != 0 {
                                config::MinifiedMetafile
                            } else {
                                config::UnminifiedMetafile
                            },
                        };
                        let r = print(&tree, &symbols, options);
                        let m = if options.needs_metafile { 1 + (bits >> 3) } else { 0 };
                        let c = if source_map == config::SourceMapNone {
                            0
                        } else if !options.add_source_mappings {
                            1
                        } else {
                            2 + ((bits >> 1) & 1)
                        };
                        assert_eq!(r.css, css, "CSS on line {}, layout {id}", i + 1);
                        assert_eq!(r.extracted_legal_comments, comments, "legal comments on line {}", i + 1);
                        assert_eq!(r.json_metadata_imports, imports[m], "metafile on line {}", i + 1);
                        check_chunk(&r.source_map_chunk, &chunks[c], i + 1);
                        count += 1;
                    }
                }
            }
        }
        assert!(seen.iter().all(|&s| s));
    }
    assert!(count >= 6400);
    eprintln!("{} trees, {count} prints", count / 6400);
}

#[test]
fn invalid_trees() {
    let symbols = symbols();
    let mut count = 0;
    for row in DATA.lines().filter_map(|line| line.strip_prefix("panic\t")) {
        let (kind, rules) = row.split_once('\t').unwrap();
        let arena = Arena::new();
        let tree = AST {
            rules: Parser::read(arena.alloc(), rules, Parser::rules),
            import_records: records(),
            ..Default::default()
        };
        let error =
            std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| print(&tree, &symbols, Options::default())))
                .expect_err("expected printer panic");
        // Note: Rust and Go have different runtime panic strings for out-of-bounds
        // accesses. The printer's own "Internal error" must match exactly.
        let message =
            error.downcast_ref::<&str>().copied().or_else(|| error.downcast_ref::<String>().map(String::as_str));
        assert_eq!(message == Some("Internal error"), kind == "internal", "{rules}");
        count += 1;
    }
    assert_eq!(count, 10);
}

#[test]
fn parsed_names() {
    let mut count = 0;
    for (i, line) in DATA.lines().enumerate() {
        let Some(row) = line.strip_prefix("parsed\t") else { continue };
        let arena = Arena::new();
        let alloc = arena.alloc();
        let (loader, flags, source, expected) = Parser::read(alloc, row, |p| {
            let loader = [config::LoaderCSS, config::LoaderGlobalCSS, config::LoaderLocalCSS][p.num::<usize>()];
            (loader, p.num::<u8>(), p.bytes(), p.bytes())
        });
        let opts =
            config::Options { minify_whitespace: flags & 1 != 0, minify_syntax: flags & 2 != 0, ..Default::default() };
        let log = logger::new_defer_log(logger::DeferLogNoVerboseOrDebug, Default::default());
        let mut tree = css_parser::parse(
            alloc,
            &log,
            &test_util::source_for_test_bytes(source),
            css_parser::options_from_config(loader, &opts),
        );
        for msg in log.done() {
            assert_ne!(msg.kind, logger::Error, "line {}: {}", i + 1, msg.data.text);
        }
        let mut symbols = ast::new_symbol_map(1);
        symbols.symbols_for_source[0] = std::mem::take(&mut tree.symbols);
        let local_names = (flags & 8 != 0).then(|| {
            tree.local_scope
                .values()
                .map(|name| {
                    let r = name.r#ref;
                    (r, format!("s{}", r.inner_index).into_bytes())
                })
                .collect()
        });
        let options = Options {
            minify_whitespace: opts.minify_whitespace,
            ascii_only: flags & 4 != 0,
            local_names: local_names.as_ref(),
            ..Default::default()
        };
        let result = print(&tree, &symbols, options);
        assert_eq!(result.css, expected, "CSS on line {}", i + 1);
        count += 1;
    }
    assert_eq!(count, 12 * 3 * 16);
}
