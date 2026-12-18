// This file contains code for parsing TypeScript syntax. The parser just skips
// over type expressions as if they are whitespace and doesn't bother generating
// an AST because nothing uses type information.

use super::*;
use js_ast::{LBitwiseAnd, LBitwiseOr, LLowest, LPrefix, L};
use js_lexer::T::*;
use TypeStep::*;

impl Parser<'_> {
    pub(super) fn skip_type_script_binding(&mut self) -> LexResult<()> {
        // Note: Instead of relying on Go's growing stack, save the delimiters
        // of the array/object bindings that still need a comma or a close.
        let mut parents = Vec::new();
        'binding: loop {
            match self.lexer.token {
                TIdentifier | TThis => self.lexer.next()?,
                TOpenBracket => {
                    self.lexer.next()?;
                    // "[, , a]"
                    while self.lexer.token == TComma {
                        self.lexer.next()?;
                    }
                    parents.push(TCloseBracket);
                    if self.lexer.token != TCloseBracket {
                        // "[...a]"
                        if self.lexer.token == TDotDotDot {
                            self.lexer.next()?;
                        }
                        continue;
                    }
                }
                TOpenBrace => {
                    self.lexer.next()?;
                    parents.push(TCloseBrace);
                    if self.lexer.token != TCloseBrace && self.skip_type_script_binding_key()? {
                        continue;
                    }
                }
                _ => return Err(self.lexer.unexpected()),
            }

            while let Some(&close) = parents.last() {
                // "[a, b]"
                if self.lexer.token == TComma {
                    self.lexer.next()?;
                    if self.lexer.token != close {
                        if close == TCloseBracket {
                            if self.lexer.token == TDotDotDot {
                                self.lexer.next()?;
                            }
                        } else if !self.skip_type_script_binding_key()? {
                            continue;
                        }
                        continue 'binding;
                    }
                }
                self.lexer.expect(close)?;
                parents.pop();
            }
            return Ok(());
        }
    }

    fn skip_type_script_binding_key(&mut self) -> LexResult<bool> {
        let mut found_identifier = false;
        match self.lexer.token {
            TDotDotDot => {
                self.lexer.next()?;
                if self.lexer.token != TIdentifier {
                    return Err(self.lexer.unexpected());
                }
                // "{...x}"
                found_identifier = true;
                self.lexer.next()?;
            }
            TIdentifier => {
                // "{x}"
                // "{x: y}"
                found_identifier = true;
                self.lexer.next()?;
            }
            // "{1: y}"
            // "{'x': y}"
            TStringLiteral | TNumericLiteral => self.lexer.next()?,
            _ if self.lexer.is_identifier_or_keyword() => {
                // "{if: x}"
                self.lexer.next()?;
            }
            _ => return Err(self.lexer.unexpected()),
        }
        if self.lexer.token == TColon || !found_identifier {
            self.lexer.expect(TColon)?;
            return Ok(true);
        }
        Ok(false)
    }
}

// Note: Go relies on a growing goroutine stack. These are the calls and
// return positions of the mutually recursive skippers below, in execution
// order within each function. Only unfinished work goes on the stack.
// A Commit frame also serves as the catch point for a speculative scan.
pub(super) enum TypeStep {
    Expect(js_lexer::T),
    Commit(js_lexer::Snapshot),
    FnArgs,
    FnArg,
    EndFnArg,
    ParenOrFn,
    AfterArrowArgs,
    Type(L, SkipTypeFlags),
    Suffix(L, SkipTypeFlags),
    ImportEnd,
    TupleItem,
    TupleLabel,
    TupleComma,
    Template,
    Object,
    Member,
    Index,
    Remap,
    IndexEnd,
    MemberKey(bool),
    MemberValue(bool),
    MethodReturn,
    MemberEnd,
    Parameters(TypeParameterFlags),
    Parameter(TypeParameterFlags, SkipTypeScriptTypeParametersResult),
    ParameterDefault(TypeParameterFlags, SkipTypeScriptTypeParametersResult),
    ParameterEnd(TypeParameterFlags, SkipTypeScriptTypeParametersResult),
    Arguments(SkipTypeScriptTypeArgumentsOpts),
    ArgumentEnd(SkipTypeScriptTypeArgumentsOpts),
    TryArrowArgs,
    TryInfer(SkipTypeFlags),
    CheckInfer(SkipTypeFlags),
}
const TYPE: TypeStep = Type(LLowest, SkipTypeFlags(0));
const RETURN_TYPE: TypeStep = Type(LLowest, IS_RETURN_TYPE_FLAG);

#[derive(Default)]
struct TypeResult {
    passed: bool,
    parameters: SkipTypeScriptTypeParametersResult,
}

impl Parser<'_> {
    fn run_ts(&mut self, first: TypeStep) -> LexResult<TypeResult> {
        let mut stack = std::mem::take(&mut self.ts_type_stack);
        let mut result = TypeResult::default();
        stack.push(first);
        while let Some(step) = stack.pop() {
            if let Err(err) = self.ts_step(&mut stack, &mut result, step) {
                // Implement backtracking by restoring the lexer's memory to its original state.
                loop {
                    match stack.pop() {
                        Some(Commit(saved)) => {
                            self.lexer.restore(saved);
                            result.passed = false;
                            break;
                        }
                        Some(_) => {}
                        None => {
                            self.ts_type_stack = stack;
                            return Err(err);
                        }
                    }
                }
            }
        }
        self.ts_type_stack = stack;
        Ok(result)
    }

    pub(super) fn skip_type_script_fn_args(&mut self) -> LexResult<()> {
        self.run_ts(FnArgs).map(drop)
    }

    fn ts_step(&mut self, stack: &mut Vec<TypeStep>, scan: &mut TypeResult, step: TypeStep) -> LexResult<()> {
        match step {
            Expect(t) => self.lexer.expect(t)?,
            Commit(saved) => {
                // Restore the log disabled flag. Note that we can't just set it back to false
                // because it may have been true to start with.
                self.lexer.commit(saved);
                scan.passed = true;
            }
            FnArgs => {
                self.lexer.expect(TOpenParen)?;
                stack.push(FnArg);
            }
            FnArg => {
                if self.lexer.token == TCloseParen {
                    return self.lexer.expect(TCloseParen);
                }
                // "(...a)"
                if self.lexer.token == TDotDotDot {
                    self.lexer.next()?;
                }
                self.skip_type_script_binding()?;
                // "(a?)"
                if self.lexer.token == TQuestion {
                    self.lexer.next()?;
                }
                // "(a: any)"
                stack.push(EndFnArg);
                if self.lexer.token == TColon {
                    self.lexer.next()?;
                    stack.push(TYPE);
                }
            }
            EndFnArg => {
                // "(a, b)"
                if self.lexer.token != TComma {
                    return self.lexer.expect(TCloseParen);
                }
                self.lexer.next()?;
                stack.push(FnArg);
            }
            ParenOrFn => {
                stack.push(AfterArrowArgs);
                stack.push(TryArrowArgs);
            }
            AfterArrowArgs => {
                if scan.passed {
                    stack.push(RETURN_TYPE);
                } else {
                    self.lexer.expect(TOpenParen)?;
                    stack.push(Expect(TCloseParen));
                    stack.push(TYPE);
                }
            }
            Type(level, flags) => self.ts_type_start(stack, level, flags)?,
            Suffix(level, flags) => self.ts_type_suffix(stack, level, flags)?,
            ImportEnd => {
                // "import('./foo.json', { assert: { type: 'json' } }, )"
                if self.lexer.token == TComma {
                    self.lexer.next()?;
                }
                self.lexer.expect(TCloseParen)?;
            }
            TupleItem => {
                if self.lexer.token == TCloseBracket {
                    return self.lexer.expect(TCloseBracket);
                }
                if self.lexer.token == TDotDotDot {
                    self.lexer.next()?;
                }
                stack.push(TupleLabel);
                stack.push(Type(LLowest, ALLOW_TUPLE_LABELS_FLAG));
            }
            TupleLabel => {
                if self.lexer.token == TQuestion {
                    self.lexer.next()?;
                }
                stack.push(TupleComma);
                if self.lexer.token == TColon {
                    self.lexer.next()?;
                    stack.push(TYPE);
                }
            }
            TupleComma => {
                if self.lexer.token != TComma {
                    return self.lexer.expect(TCloseBracket);
                }
                self.lexer.next()?;
                stack.push(TupleItem);
            }
            Template => {
                self.lexer.rescan_close_brace_as_template_token()?;
                let tail = self.lexer.token == TTemplateTail;
                self.lexer.next()?;
                if !tail {
                    stack.push(Template);
                    stack.push(TYPE);
                }
            }
            Object => {
                self.lexer.expect(TOpenBrace)?;
                stack.push(Member);
            }
            Member => self.ts_object_member(stack)?,
            Index => {
                // "{ [key: string]: number }"
                // "{ readonly [K in keyof T]: T[K] }"
                stack.push(IndexEnd);
                if self.lexer.token == TColon {
                    self.lexer.next()?;
                    stack.push(TYPE);
                } else if self.lexer.token == TIn {
                    self.lexer.next()?;
                    stack.push(Remap);
                    stack.push(TYPE);
                }
            }
            Remap => {
                if self.lexer.is_contextual_keyword("as") {
                    // "{ [K in keyof T as `get-${K}`]: T[K] }"
                    self.lexer.next()?;
                    stack.push(TYPE);
                }
            }
            IndexEnd => {
                self.lexer.expect(TCloseBracket)?;
                // "{ [K in keyof T]+?: T[K] }"
                // "{ [K in keyof T]-?: T[K] }"
                if matches!(self.lexer.token, TPlus | TMinus) {
                    self.lexer.next()?;
                }
                stack.push(MemberKey(true));
            }
            MemberKey(found_key) => {
                // "?" indicates an optional property
                // "!" indicates an initialization assertion
                if found_key && matches!(self.lexer.token, TQuestion | TExclamation) {
                    self.lexer.next()?;
                }
                stack.push(MemberValue(found_key));
                // Type parameters come right after the optional mark
                stack.push(Parameters(ALLOW_CONST_MODIFIER));
            }
            MemberValue(found_key) => {
                stack.push(MemberEnd);
                match self.lexer.token {
                    TColon => {
                        // Regular property
                        if !found_key {
                            self.lexer.expect(TIdentifier)?;
                        }
                        self.lexer.next()?;
                        stack.push(TYPE);
                    }
                    TOpenParen => {
                        // Method signature
                        stack.push(MethodReturn);
                        stack.push(FnArgs);
                    }
                    _ if !found_key => return Err(self.lexer.unexpected()),
                    _ => {}
                }
            }
            MethodReturn => {
                if self.lexer.token == TColon {
                    self.lexer.next()?;
                    stack.push(RETURN_TYPE);
                }
            }
            MemberEnd => {
                match self.lexer.token {
                    TCloseBrace => {}
                    TComma | TSemicolon => self.lexer.next()?,
                    _ if !self.lexer.has_newline_before => return Err(self.lexer.unexpected()),
                    _ => {}
                }
                stack.push(Member);
            }
            Parameters(flags) => {
                if self.lexer.token != TLessThan {
                    scan.parameters = DidNotSkipAnything;
                } else {
                    self.lexer.next()?;
                    if flags.has(ALLOW_EMPTY_TYPE_PARAMETERS) && self.lexer.token == TGreaterThan {
                        self.lexer.next()?;
                        scan.parameters = DefinitelyTypeParameters;
                    } else {
                        stack.push(Parameter(flags, CouldBeTypeCast));
                    }
                }
            }
            Parameter(flags, result) => self.ts_type_parameter(stack, flags, result)?,
            ParameterDefault(flags, result) => {
                // "class Foo<T = void> {}"
                if self.lexer.token == TEquals {
                    self.lexer.next()?;
                    stack.push(ParameterEnd(flags, DefinitelyTypeParameters));
                    stack.push(TYPE);
                } else {
                    stack.push(ParameterEnd(flags, result));
                }
            }
            ParameterEnd(flags, mut result) => {
                if self.lexer.token == TComma {
                    self.lexer.next()?;
                    if self.lexer.token != TGreaterThan {
                        stack.push(Parameter(flags, result));
                        return Ok(());
                    }
                    result = DefinitelyTypeParameters;
                }
                self.lexer.expect_greater_than(false /* isInsideJSXElement */)?;
                scan.parameters = result;
            }
            Arguments(opts) => {
                self.lexer.expect_less_than(false /* isInsideJSXElement */)?;
                stack.push(ArgumentEnd(opts));
                stack.push(TYPE);
            }
            ArgumentEnd(opts) => {
                if self.lexer.token == TComma {
                    self.lexer.next()?;
                    stack.push(ArgumentEnd(opts));
                    stack.push(TYPE);
                } else {
                    self.ts_type_argument_end(opts)?;
                }
            }
            TryArrowArgs => {
                stack.push(Commit(self.lexer.snapshot()));
                self.lexer.is_log_disabled = true;
                stack.push(Expect(TEqualsGreaterThan));
                stack.push(FnArgs);
            }
            TryInfer(flags) => {
                stack.push(Commit(self.lexer.snapshot()));
                self.lexer.is_log_disabled = true;
                self.lexer.expect(TExtends)?;
                stack.push(CheckInfer(flags));
                stack.push(Type(LPrefix, DISALLOW_CONDITIONAL_TYPES_FLAG));
            }
            CheckInfer(flags) => {
                if !flags.has(DISALLOW_CONDITIONAL_TYPES_FLAG) && self.lexer.token == TQuestion {
                    return Err(self.lexer.unexpected());
                }
            }
        }
        Ok(())
    }

    // This is a spot where the TypeScript grammar is highly ambiguous. Here are
    // some cases that are valid:
    //
    //   let x = (y: any): (() => {}) => { };
    //   let x = (y: any): () => {} => { };
    //   let x = (y: any): (y) => {} => { };
    //   let x = (y: any): (y[]) => {};
    //   let x = (y: any): (a | b) => {};
    //
    // Here are some cases that aren't valid:
    //
    //   let x = (y: any): (y) => {};
    //   let x = (y: any): (y) => {return 0};
    //   let x = (y: any): asserts y is (y) => {};
    pub(super) fn skip_type_script_paren_or_fn_type(&mut self) -> LexResult<()> {
        self.run_ts(ParenOrFn).map(drop)
    }

    pub(super) fn skip_type_script_return_type(&mut self) -> LexResult<()> {
        self.skip_type_script_type_with_flags(LLowest, IS_RETURN_TYPE_FLAG)
    }

    pub(super) fn skip_type_script_type(&mut self, level: L) -> LexResult<()> {
        self.skip_type_script_type_with_flags(level, SkipTypeFlags(0))
    }
}

go_std::go_flags! {
    pub(super) struct SkipTypeFlags(u8);
    const IS_RETURN_TYPE_FLAG = 1 << 0;
    const IS_INDEX_SIGNATURE_FLAG = 1 << 1;
    const ALLOW_TUPLE_LABELS_FLAG = 1 << 2;
    const DISALLOW_CONDITIONAL_TYPES_FLAG = 1 << 3;
}

enum TSTypeIdentifierKind {
    Normal,
    Unique,
    Abstract,
    Asserts,
    Prefix,
    Primitive,
    Infer,
}

// Use a map to improve lookup speed.
// Note: Match borrowed strings directly so this lookup needs no initialization.
fn ts_type_identifier_kind(name: &str) -> TSTypeIdentifierKind {
    use TSTypeIdentifierKind::*;
    match name {
        "unique" => Unique,
        "abstract" => Abstract,
        "asserts" => Asserts,
        "keyof" | "readonly" => Prefix,
        "any" | "never" | "unknown" | "undefined" | "object" | "number" | "string" | "boolean" | "bigint"
        | "symbol" => Primitive,
        "infer" => Infer,
        _ => Normal,
    }
}

impl Parser<'_> {
    pub(super) fn skip_type_script_type_with_flags(&mut self, level: L, flags: SkipTypeFlags) -> LexResult<()> {
        self.run_ts(Type(level, flags)).map(drop)
    }

    fn ts_type_start(&mut self, stack: &mut Vec<TypeStep>, level: L, flags: SkipTypeFlags) -> LexResult<()> {
        use TSTypeIdentifierKind::*;
        let tuple_label = flags.has(ALLOW_TUPLE_LABELS_FLAG);
        let suffix = Suffix(level, flags);
        loop {
            match self.lexer.token {
                TNumericLiteral
                | TBigIntegerLiteral
                | TStringLiteral
                | TNoSubstitutionTemplateLiteral
                | TTrue
                | TFalse
                | TNull
                | TVoid => self.lexer.next()?,
                TConst => {
                    let r = self.lexer.range();
                    self.lexer.next()?;
                    // "[const: number]"
                    if tuple_label && self.lexer.token == TColon {
                        self.log.add_error(Some(&mut self.tracker), r, "Unexpected \"const\"");
                    }
                }
                TThis => {
                    self.lexer.next()?;
                    // "function check(): this is boolean"
                    if self.lexer.is_contextual_keyword("is") && !self.lexer.has_newline_before {
                        self.lexer.next()?;
                        stack.push(TYPE);
                        return Ok(());
                    }
                }
                TMinus => {
                    // "-123"
                    // "-123n"
                    self.lexer.next()?;
                    if self.lexer.token == TBigIntegerLiteral {
                        self.lexer.next()?;
                    } else {
                        self.lexer.expect(TNumericLiteral)?;
                    }
                }
                TAmpersand | TBar => {
                    // Support things like "type Foo = | A | B" and "type Foo = & A & B"
                    self.lexer.next()?;
                    continue;
                }
                TImport => {
                    // "import('fs')"
                    self.lexer.next()?;
                    // "[import: number]"
                    // "[import?: number]"
                    if tuple_label && matches!(self.lexer.token, TColon | TQuestion) {
                        return Ok(());
                    }
                    self.lexer.expect(TOpenParen)?;
                    self.lexer.expect(TStringLiteral)?;
                    // "import('./foo.json', { assert: { type: 'json' } })"
                    if self.lexer.token == TComma {
                        self.lexer.next()?;
                        stack.push(suffix);
                        stack.push(ImportEnd);
                        stack.push(Object);
                        return Ok(());
                    }
                    self.lexer.expect(TCloseParen)?;
                }
                TNew | TLessThan => {
                    if self.lexer.token == TNew {
                        // "new () => Foo"
                        // "new <T>() => Foo<T>"
                        self.lexer.next()?;
                        // "[new: number]"
                        // "[new?: number]"
                        if tuple_label && matches!(self.lexer.token, TColon | TQuestion) {
                            return Ok(());
                        }
                    }
                    // "<T>() => Foo<T>"
                    stack.push(suffix);
                    stack.push(ParenOrFn);
                    stack.push(Parameters(ALLOW_CONST_MODIFIER));
                    return Ok(());
                }
                TOpenParen => {
                    // "(number | string)"
                    stack.push(suffix);
                    stack.push(ParenOrFn);
                    return Ok(());
                }
                TIdentifier => {
                    let kind = ts_type_identifier_kind(&self.lexer.identifier.string);
                    let mut check_type_parameters = true;
                    self.lexer.next()?;
                    match kind {
                        Prefix => {
                            // Valid:
                            //   "[keyof: string]"
                            //   "[keyof?: string]"
                            //   "{[keyof: string]: number}"
                            //   "{[keyof in string]: number}"
                            //
                            // Invalid:
                            //   "A extends B ? keyof : string"
                            stack.push(suffix);
                            if !matches!(self.lexer.token, TColon | TQuestion | TIn)
                                || !flags.has(IS_INDEX_SIGNATURE_FLAG | ALLOW_TUPLE_LABELS_FLAG)
                            {
                                stack.push(Type(LPrefix, SkipTypeFlags(0)));
                            }
                            return Ok(());
                        }
                        Infer => {
                            // "type Foo = Bar extends [infer T] ? T : null"
                            // "type Foo = Bar extends [infer T extends string] ? T : null"
                            // "type Foo = Bar extends [infer T extends string ? infer T : never] ? T : null"
                            // "type Foo = { [infer in Bar]: number }"
                            // "type Foo = [infer: number]"
                            // "type Foo = [infer?: number]"
                            stack.push(suffix);
                            if !matches!(self.lexer.token, TColon | TQuestion | TIn)
                                || !flags.has(IS_INDEX_SIGNATURE_FLAG | ALLOW_TUPLE_LABELS_FLAG)
                            {
                                self.lexer.expect(TIdentifier)?;
                                if self.lexer.token == TExtends {
                                    stack.push(TryInfer(flags));
                                }
                            }
                            return Ok(());
                        }
                        Unique => {
                            // "let foo: unique symbol"
                            if self.lexer.is_contextual_keyword("symbol") {
                                self.lexer.next()?;
                                break;
                            }
                        }
                        Abstract => {
                            // "let foo: abstract new () => {}" added in TypeScript 4.2
                            if self.lexer.token == TNew {
                                continue;
                            }
                        }
                        Asserts => {
                            // "function assert(x: boolean): asserts x"
                            // "function assert(x: boolean): asserts x is boolean"
                            if flags.has(IS_RETURN_TYPE_FLAG)
                                && !self.lexer.has_newline_before
                                && matches!(self.lexer.token, TIdentifier | TThis)
                            {
                                self.lexer.next()?;
                            }
                        }
                        Primitive => check_type_parameters = false,
                        Normal => {}
                    }
                    // "function assert(x: any): x is boolean"
                    if self.lexer.is_contextual_keyword("is") && !self.lexer.has_newline_before {
                        self.lexer.next()?;
                        stack.push(TYPE);
                        return Ok(());
                    }
                    // "let foo: any \n <number>foo" must not become a single type
                    if check_type_parameters
                        && !self.lexer.has_newline_before
                        && is_type_argument_start(self.lexer.token)
                    {
                        stack.push(suffix);
                        stack.push(Arguments(Default::default()));
                        return Ok(());
                    }
                }
                TTypeof => {
                    self.lexer.next()?;
                    // "[typeof: number]"
                    // "[typeof?: number]"
                    if tuple_label && matches!(self.lexer.token, TColon | TQuestion) {
                        return Ok(());
                    }
                    if self.lexer.token == TImport {
                        // "typeof import('fs')"
                        continue;
                    }
                    // "typeof x"
                    if !self.lexer.is_identifier_or_keyword() {
                        return Err(self.lexer.expected(TIdentifier));
                    }
                    self.lexer.next()?;
                    // "typeof x.y"
                    // "typeof x.#y"
                    while self.lexer.token == TDot {
                        self.lexer.next()?;
                        if !self.lexer.is_identifier_or_keyword() && self.lexer.token != TPrivateIdentifier {
                            return Err(self.lexer.expected(TIdentifier));
                        }
                        self.lexer.next()?;
                    }
                    if !self.lexer.has_newline_before && is_type_argument_start(self.lexer.token) {
                        stack.push(suffix);
                        stack.push(Arguments(Default::default()));
                        return Ok(());
                    }
                }
                TOpenBracket => {
                    // "[number, string]"
                    // "[first: number, second: string]"
                    self.lexer.next()?;
                    stack.push(suffix);
                    stack.push(TupleItem);
                    return Ok(());
                }
                TOpenBrace => {
                    stack.push(suffix);
                    stack.push(Object);
                    return Ok(());
                }
                TTemplateHead => {
                    // "`${'a' | 'b'}-${'c' | 'd'}`"
                    self.lexer.next()?;
                    stack.push(suffix);
                    stack.push(Template);
                    stack.push(TYPE);
                    return Ok(());
                }
                _ => {
                    // "[function: number]"
                    // "[function?: number]"
                    if tuple_label && self.lexer.is_identifier_or_keyword() {
                        if self.lexer.token != TFunction {
                            self.log.add_error(
                                Some(&mut self.tracker),
                                self.lexer.range(),
                                format!("Unexpected {}", go_std::strconv::quote(self.lexer.raw())),
                            );
                        }
                        self.lexer.next()?;
                        if !matches!(self.lexer.token, TColon | TQuestion) {
                            self.lexer.expect(TColon)?;
                        }
                        return Ok(());
                    }
                    return Err(self.lexer.unexpected());
                }
            }
            break;
        }
        stack.push(suffix);
        Ok(())
    }

    fn ts_type_suffix(&mut self, stack: &mut Vec<TypeStep>, level: L, flags: SkipTypeFlags) -> LexResult<()> {
        loop {
            match self.lexer.token {
                TBar => {
                    if level >= LBitwiseOr {
                        return Ok(());
                    }
                    self.lexer.next()?;
                    stack.push(Suffix(level, flags));
                    stack.push(Type(LBitwiseOr, flags));
                    return Ok(());
                }
                TAmpersand => {
                    if level >= LBitwiseAnd {
                        return Ok(());
                    }
                    self.lexer.next()?;
                    stack.push(Suffix(level, flags));
                    stack.push(Type(LBitwiseAnd, flags));
                    return Ok(());
                }
                TExclamation => {
                    // A postfix "!" is allowed in JSDoc types in TypeScript, which are only
                    // present in comments. While it's not valid in a non-comment position,
                    // it's still parsed and turned into a soft error by the TypeScript
                    // compiler. It turns out parsing this is important for correctness for
                    // "as" casts because the "!" token must still be consumed.
                    if self.lexer.has_newline_before {
                        return Ok(());
                    }
                    self.lexer.next()?;
                }
                TDot => {
                    self.lexer.next()?;
                    if !self.lexer.is_identifier_or_keyword() {
                        self.lexer.expect(TIdentifier)?;
                    }
                    self.lexer.next()?;
                    // "{ <A extends B>(): c.d \n <E extends F>(): g.h }" must not become a single type
                    if !self.lexer.has_newline_before && is_type_argument_start(self.lexer.token) {
                        stack.push(Suffix(level, flags));
                        stack.push(Arguments(Default::default()));
                        return Ok(());
                    }
                }
                TOpenBracket => {
                    // "{ ['x']: string \n ['y']: string }" must not become a single type
                    if self.lexer.has_newline_before {
                        return Ok(());
                    }
                    self.lexer.next()?;
                    stack.push(Suffix(level, flags));
                    stack.push(Expect(TCloseBracket));
                    if self.lexer.token != TCloseBracket {
                        stack.push(TYPE);
                    }
                    return Ok(());
                }
                TExtends => {
                    // "{ x: number \n extends: boolean }" must not become a single type
                    if self.lexer.has_newline_before || flags.has(DISALLOW_CONDITIONAL_TYPES_FLAG) {
                        return Ok(());
                    }
                    self.lexer.next()?;
                    // The type following "extends" is not permitted to be another conditional type
                    stack.push(Suffix(level, flags));
                    stack.push(TYPE);
                    stack.push(Expect(TColon));
                    stack.push(TYPE);
                    stack.push(Expect(TQuestion));
                    stack.push(Type(LLowest, DISALLOW_CONDITIONAL_TYPES_FLAG));
                    return Ok(());
                }
                _ => return Ok(()),
            }
        }
    }

    pub(super) fn skip_type_script_object_type(&mut self) -> LexResult<()> {
        self.run_ts(Object).map(drop)
    }

    fn ts_object_member(&mut self, stack: &mut Vec<TypeStep>) -> LexResult<()> {
        if self.lexer.token == TCloseBrace {
            return self.lexer.expect(TCloseBrace);
        }
        // "{ -readonly [K in keyof T]: T[K] }"
        // "{ +readonly [K in keyof T]: T[K] }"
        if matches!(self.lexer.token, TPlus | TMinus) {
            self.lexer.next()?;
        }
        // Skip over modifiers and the property identifier
        let mut found_key = false;
        while self.lexer.is_identifier_or_keyword() || matches!(self.lexer.token, TStringLiteral | TNumericLiteral) {
            self.lexer.next()?;
            found_key = true;
        }
        if self.lexer.token == TOpenBracket {
            // Index signature or computed property
            self.lexer.next()?;
            stack.push(Index);
            stack.push(Type(LLowest, IS_INDEX_SIGNATURE_FLAG));
        } else {
            stack.push(MemberKey(found_key));
        }
        Ok(())
    }
}

go_std::go_flags! {
    pub(super) struct TypeParameterFlags(u8);
    // TypeScript 4.7
    const ALLOW_IN_OUT_VARIANCE_ANNOTATIONS = 1 << 0;
    // TypeScript 5.0
    const ALLOW_CONST_MODIFIER = 1 << 1;
    // Allow "<>" without any type parameters
    const ALLOW_EMPTY_TYPE_PARAMETERS = 1 << 2;
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(super) enum SkipTypeScriptTypeParametersResult {
    #[default]
    DidNotSkipAnything,
    CouldBeTypeCast,
    DefinitelyTypeParameters,
}
pub(super) use SkipTypeScriptTypeParametersResult::*;

impl Parser<'_> {
    // This is the type parameter declarations that go with other symbol
    // declarations (class, function, type, etc.)
    pub(super) fn skip_type_script_type_parameters(
        &mut self,
        flags: TypeParameterFlags,
    ) -> LexResult<SkipTypeScriptTypeParametersResult> {
        if self.lexer.token != TLessThan {
            return Ok(DidNotSkipAnything);
        }
        Ok(self.run_ts(Parameters(flags))?.parameters)
    }

    fn ts_type_parameter(
        &mut self,
        stack: &mut Vec<TypeStep>,
        flags: TypeParameterFlags,
        mut result: SkipTypeScriptTypeParametersResult,
    ) -> LexResult<()> {
        let mut has_in = false;
        let mut has_out = false;
        let mut expect_identifier = true;
        // Note: None represents Go's zero-length range. Every modifier token is nonempty.
        let mut invalid_modifier_range = None;
        // Scan over a sequence of "in" and "out" modifiers (a.k.a. optional
        // variance annotations) as well as "const" modifiers
        loop {
            if self.lexer.token == TConst {
                if invalid_modifier_range.is_none() && !flags.has(ALLOW_CONST_MODIFIER) {
                    // Valid:
                    //   "class Foo<const T> {}"
                    // Invalid:
                    //   "interface Foo<const T> {}"
                    invalid_modifier_range = Some(self.lexer.range());
                }
                result = DefinitelyTypeParameters;
                self.lexer.next()?;
                expect_identifier = true;
                continue;
            }
            if self.lexer.token == TIn {
                if invalid_modifier_range.is_none()
                    && (!flags.has(ALLOW_IN_OUT_VARIANCE_ANNOTATIONS) || has_in || has_out)
                {
                    // Valid:
                    //   "type Foo<in T> = T"
                    // Invalid:
                    //   "type Foo<in in T> = T"
                    //   "type Foo<out in T> = T"
                    invalid_modifier_range = Some(self.lexer.range());
                }
                self.lexer.next()?;
                has_in = true;
                expect_identifier = true;
                continue;
            }
            if self.lexer.is_contextual_keyword("out") {
                let r = self.lexer.range();
                if invalid_modifier_range.is_none() && !flags.has(ALLOW_IN_OUT_VARIANCE_ANNOTATIONS) {
                    invalid_modifier_range = Some(r);
                }
                self.lexer.next()?;
                if invalid_modifier_range.is_none() && has_out && matches!(self.lexer.token, TIn | TIdentifier) {
                    // Valid:
                    //   "type Foo<out T> = T"
                    //   "type Foo<out out> = T"
                    //   "type Foo<out out, T> = T"
                    //   "type Foo<out out = T> = T"
                    //   "type Foo<out out extends T> = T"
                    // Invalid:
                    //   "type Foo<out out in T> = T"
                    //   "type Foo<out out T> = T"
                    invalid_modifier_range = Some(r);
                }
                has_out = true;
                expect_identifier = false;
                continue;
            }
            break;
        }
        // Only report an error for the first invalid modifier
        if let Some(invalid_modifier_range) = invalid_modifier_range {
            self.log.add_error(
                Some(&mut self.tracker),
                invalid_modifier_range,
                format!(
                    "The modifier {} is not valid here:",
                    go_std::strconv::quote(self.source.text_for_range(invalid_modifier_range))
                ),
            );
        }
        // expectIdentifier => Mandatory identifier (e.g. after "type Foo <in ___")
        // !expectIdentifier => Optional identifier (e.g. after "type Foo <out ___" since "out" may be the identifier)
        if expect_identifier || self.lexer.token == TIdentifier {
            self.lexer.expect(TIdentifier)?;
        }
        // "class Foo<T extends number> {}"
        if self.lexer.token == TExtends {
            self.lexer.next()?;
            stack.push(ParameterDefault(flags, DefinitelyTypeParameters));
            stack.push(TYPE);
        } else {
            stack.push(ParameterDefault(flags, result));
        }
        Ok(())
    }
}

#[derive(Clone, Copy, Default)]
pub(super) struct SkipTypeScriptTypeArgumentsOpts {
    pub(super) is_inside_jsx_element: bool,
    pub(super) is_parse_type_arguments_in_expression: bool,
}

fn is_type_argument_start(t: js_lexer::T) -> bool {
    matches!(t, TLessThan | TLessThanEquals | TLessThanLessThan | TLessThanLessThanEquals)
}

impl Parser<'_> {
    pub(super) fn skip_type_script_type_arguments(&mut self, opts: SkipTypeScriptTypeArgumentsOpts) -> LexResult<bool> {
        if !is_type_argument_start(self.lexer.token) {
            return Ok(false);
        }
        self.run_ts(Arguments(opts))?;
        Ok(true)
    }

    fn ts_type_argument_end(&mut self, opts: SkipTypeScriptTypeArgumentsOpts) -> LexResult<()> {
        // This type argument list must end with a ">"
        if !opts.is_parse_type_arguments_in_expression {
            // Normally TypeScript allows any token starting with ">". For example,
            // "Array<Array<number>>()" is a type argument list even though there's a
            // ">>" token, because ">>" starts with ">".
            self.lexer.expect_greater_than(opts.is_inside_jsx_element)
        } else {
            // However, if we're emulating the TypeScript compiler's function called
            // "parseTypeArgumentsInExpression" function, then we must only allow the
            // ">" token itself. For example, "x < y >= z" is not a type argument list.
            //
            // This doesn't detect ">>" in "Array<Array<number>>()" because the inner
            // type argument list isn't a call to "parseTypeArgumentsInExpression"
            // because it's within a type context, not an expression context. So the
            // token that we see here is ">" in that case because the first ">" has
            // already been stripped off of the ">>" by the inner call.
            if opts.is_inside_jsx_element {
                self.lexer.expect_inside_jsx_element(TGreaterThan)
            } else {
                self.lexer.expect(TGreaterThan)
            }
        }
    }

    // Implement backtracking by restoring the lexer's memory to its original state.
    // Note: Keep the expression parser's LexResult interface. A failed
    // speculative scan is a successful return of the Go zero value.
    fn ts_try<R: Default>(&mut self, f: impl FnOnce(&mut Self) -> LexResult<R>) -> LexResult<R> {
        let old_lexer = self.lexer.snapshot();
        self.lexer.is_log_disabled = true;
        match f(self) {
            Ok(result) => {
                // Restore the log disabled flag. Note that we can't just set it back to false
                // because it may have been true to start with.
                self.lexer.commit(old_lexer);
                Ok(result)
            }
            Err(_) => {
                self.lexer.restore(old_lexer);
                Ok(R::default())
            }
        }
    }

    pub(super) fn try_skip_type_arguments_in_expression_with_backtracking(&mut self) -> LexResult<bool> {
        self.ts_try(|p| {
            if p.skip_type_script_type_arguments(SkipTypeScriptTypeArgumentsOpts {
                is_parse_type_arguments_in_expression: true,
                ..Default::default()
            })? && !p.ts_can_follow_type_arguments_in_expression()?
            {
                // Check the token after the type argument list and backtrack if it's invalid
                return Err(p.lexer.unexpected());
            }
            Ok(true)
        })
    }

    pub(super) fn try_skip_type_script_type_parameters_then_open_paren_with_backtracking(
        &mut self,
    ) -> LexResult<SkipTypeScriptTypeParametersResult> {
        self.ts_try(|p| {
            let result = p.skip_type_script_type_parameters(ALLOW_CONST_MODIFIER)?;
            if p.lexer.token != TOpenParen {
                return Err(p.lexer.unexpected());
            }
            Ok(result)
        })
    }

    pub(super) fn try_skip_type_script_arrow_return_type_with_backtracking(&mut self) -> LexResult<bool> {
        self.ts_try(|p| {
            p.lexer.expect(TColon)?;
            p.skip_type_script_return_type()?;
            // Check the token after this and backtrack if it's the wrong one
            if p.lexer.token != TEqualsGreaterThan {
                return Err(p.lexer.unexpected());
            }
            Ok(true)
        })
    }

    // This is a very specific function that determines whether a colon token is a
    // TypeScript arrow function return type in the case where the arrow function
    // is the middle expression of a JavaScript ternary operator (i.e. is between
    // the "?" and ":" tokens). It's separate from the other function above called
    // "trySkipTypeScriptArrowReturnTypeWithBacktracking" because it's much more
    // expensive, and likely not as robust.
    pub(super) fn is_type_script_arrow_return_type_after_question_and_before_colon(
        &mut self,
        r#await: AwaitOrYield,
    ) -> LexResult<bool> {
        // Implement "backtracking" by swallowing lexer errors on a temporary parser
        // THIS IS A GROSS HACK. Some context:
        //
        // JavaScript is designed to not require a backtracking parser. Generally a
        // backtracking parser is not regarded as a good thing and you try to avoid
        // having one if it's not necessary.
        //
        // However, TypeScript's parser does do backtracking in an (admittedly noble)
        // effort to retrofit nice type syntax onto JavaScript. Up until this edge
        // case was discovered, this backtracking was limited to type syntax so
        // esbuild could deal with it by using a backtracking lexer without needing a
        // backtracking parser.
        //
        // This edge case requires a backtracking parser. The TypeScript compiler's
        // algorithm for parsing this is to try to parse the entire arrow function
        // body and then reset all the way back to the colon for the arrow function
        // return type if the token following the arrow function body is not another
        // colon. For example:
        //
        //   x = a ? (b) : c => d;
        //   y = a ? (b) : c => d : e;
        //
        // The first colon of "x" pairs with the "?" because the arrow function
        // "(b) : c => d" is not followed by a colon. However, the first colon of "y"
        // starts a return type because the arrow function "(b) : c => d" is followed
        // by a colon. In other words, the first ":" before the arrow function body
        // must pair with the "?" unless there is another ":" to pair with it after
        // the function body.
        //
        // I'm not going to rewrite esbuild's parser to support backtracking for this
        // one edge case. So instead, esbuild tries to parse the arrow function body
        // using a rough copy of the parser and then always throws the result away.
        // So arrow function bodies will always be parsed twice for this edge case.
        //
        // This is a hack instead of a good solution because the parser isn't designed
        // for this, and doing this is not going to have good test coverage given that
        // it's an edge case. We can't prevent parser code (either currently or in the
        // future) from accidentally depending on some parser state that isn't cloned
        // here. That could result in a parser panic when parsing a more complex
        // version of this edge case.
        // Note: Lend the temporary parser our options and lexer instead of
        // cloning the whole comment history. The replacement lexer is never
        // advanced by the original parser. Restore both even on a syntax error.
        let log = logger::new_defer_log(logger::DeferLogNoVerboseOrDebug, None);
        let Ok(placeholder) = js_lexer::new_lexer(log.clone(), self.source, self.options.ts) else {
            return Ok(false); // Swallow this error
        };
        let saved = self.lexer.snapshot();
        let lexer = std::mem::replace(&mut self.lexer, placeholder);
        let mut p = new_parser(self.alloc, log, self.source, lexer, std::mem::take(&mut self.options));
        // Clone all state that the parser needs to parse this arrow function body
        p.allow_in = self.allow_in;
        p.lexer.is_log_disabled = true;
        p.push_scope_for_parse_pass(js_ast::ScopeEntry, Loc { start: 0 });
        p.push_scope_for_parse_pass(js_ast::ScopeFunctionArgs, Loc { start: 1 });

        let result = (|| -> LexResult<()> {
            // Parse the return type
            p.lexer.expect(TColon)?;
            p.skip_type_script_return_type()?;
            // Parse the body and throw it out (with the side effect of maybe throwing an error)
            p.parse_arrow_body(p.alloc.new_vec(), FnOrArrowDataParse { r#await, ..Default::default() })?;
            // There must be a colon following the arrow function body to pair with the leading "?"
            p.lexer.expect(TColon)
        })();
        self.options = p.options;
        self.lexer = p.lexer;
        self.lexer.restore(saved);
        // Parsing was successful if we get here
        Ok(result.is_ok())
    }

    pub(super) fn try_skip_type_script_arrow_args_with_backtracking(&mut self) -> bool {
        self.run_ts(TryArrowArgs).is_ok_and(|scan| scan.passed)
    }

    pub(super) fn try_skip_type_script_constraint_of_infer_type_with_backtracking(
        &mut self,
        flags: SkipTypeFlags,
    ) -> bool {
        self.run_ts(TryInfer(flags)).is_ok_and(|scan| scan.passed)
    }
}

impl Parser<'_> {
    // Note: Unlike ts_try, Go's two lookaheads propagate syntax errors and
    // only restore the lexer on normal return.
    fn ts_look_ahead(&mut self, f: impl FnOnce(&mut Self) -> LexResult<bool>) -> LexResult<bool> {
        let saved = self.lexer.snapshot();
        let result = f(self);
        if result.is_ok() {
            // Restore the lexer
            self.lexer.restore(saved);
        } else {
            self.lexer.commit(saved);
        }
        result
    }

    // Returns true if the current less-than token is considered to be an arrow
    // function under TypeScript's rules for files containing JSX syntax
    pub(super) fn is_ts_arrow_fn_jsx(&mut self) -> LexResult<bool> {
        self.ts_look_ahead(|p| {
            p.lexer.next()?;
            // Look ahead to see if this should be an arrow function instead
            if p.lexer.token == TConst {
                p.lexer.next()?;
            }
            if p.lexer.token == TIdentifier {
                p.lexer.next()?;
                if matches!(p.lexer.token, TComma | TEquals) {
                    return Ok(true);
                } else if p.lexer.token == TExtends {
                    p.lexer.next()?;
                    return Ok(!matches!(p.lexer.token, TEquals | TGreaterThan | TSlash));
                }
            }
            Ok(false)
        })
    }

    // This function is taken from the official TypeScript compiler source code:
    // https://github.com/microsoft/TypeScript/blob/master/src/compiler/parser.ts
    //
    // This function is pretty inefficient as written, and could be collapsed into
    // a single switch statement. But that would make it harder to keep this in
    // sync with the TypeScript compiler's source code, so we keep doing it the
    // slow way.
    pub(super) fn ts_can_follow_type_arguments_in_expression(&mut self) -> LexResult<bool> {
        match self.lexer.token {
            // These tokens can follow a type argument list in a call expression.
            TOpenParen // foo<x>(
            | TNoSubstitutionTemplateLiteral // foo<T> `...`
            | TTemplateHead => return Ok(true), // foo<T> `...${100}...`
            // A type argument list followed by `<` never makes sense, and a type argument list followed
            // by `>` is ambiguous with a (re-scanned) `>>` operator, so we disqualify both. Also, in
            // this context, `+` and `-` are unary operators, not binary operators.
            TLessThan | TGreaterThan | TPlus | TMinus
            // TypeScript always sees "TGreaterThan" instead of these tokens since
            // their scanner works a little differently than our lexer. So since
            // "TGreaterThan" is forbidden above, we also forbid these too.
            | TGreaterThanEquals | TGreaterThanGreaterThan | TGreaterThanGreaterThanEquals
            | TGreaterThanGreaterThanGreaterThan | TGreaterThanGreaterThanGreaterThanEquals => return Ok(false),
            _ => {}
        }
        // We favor the type argument list interpretation when it is immediately followed by
        // a line break, a binary operator, or something that can't start an expression.
        Ok(self.lexer.has_newline_before || self.ts_is_binary_operator() || !self.ts_is_start_of_expression()?)
    }

    // This function is taken from the official TypeScript compiler source code:
    // https://github.com/microsoft/TypeScript/blob/master/src/compiler/parser.ts
    pub(super) fn ts_is_binary_operator(&self) -> bool {
        match self.lexer.token {
            TIn => self.allow_in,
            TQuestionQuestion
            | TBarBar
            | TAmpersandAmpersand
            | TBar
            | TCaret
            | TAmpersand
            | TEqualsEquals
            | TExclamationEquals
            | TEqualsEqualsEquals
            | TExclamationEqualsEquals
            | TLessThan
            | TGreaterThan
            | TLessThanEquals
            | TGreaterThanEquals
            | TInstanceof
            | TLessThanLessThan
            | TGreaterThanGreaterThan
            | TGreaterThanGreaterThanGreaterThan
            | TPlus
            | TMinus
            | TAsterisk
            | TSlash
            | TPercent
            | TAsteriskAsterisk => true,
            TIdentifier => self.lexer.is_contextual_keyword("as") || self.lexer.is_contextual_keyword("satisfies"),
            _ => false,
        }
    }

    // This function is taken from the official TypeScript compiler source code:
    // https://github.com/microsoft/TypeScript/blob/master/src/compiler/parser.ts
    pub(super) fn ts_is_start_of_expression(&mut self) -> LexResult<bool> {
        if self.ts_is_start_of_left_hand_side_expression()? {
            return Ok(true);
        }
        match self.lexer.token {
            TPlus | TMinus | TTilde | TExclamation | TDelete | TTypeof | TVoid | TPlusPlus | TMinusMinus
            | TLessThan | TPrivateIdentifier | TAt => Ok(true),
            _ => {
                if self.lexer.token == TIdentifier && matches!(self.lexer.identifier.string.as_ref(), "await" | "yield")
                {
                    // Yield/await always starts an expression.  Either it is an identifier (in which case
                    // it is definitely an expression).  Or it's a keyword (either because we're in
                    // a generator or async function, or in strict mode (or both)) and it started a yield or await expression.
                    return Ok(true);
                }
                // Error tolerance.  If we see the start of some binary operator, we consider
                // that the start of an expression.  That way we'll parse out a missing identifier,
                // give a good message about an identifier being missing, and then consume the
                // rest of the binary expression.
                if self.ts_is_binary_operator() {
                    return Ok(true);
                }
                Ok(self.ts_is_identifier())
            }
        }
    }

    // This function is taken from the official TypeScript compiler source code:
    // https://github.com/microsoft/TypeScript/blob/master/src/compiler/parser.ts
    pub(super) fn ts_is_start_of_left_hand_side_expression(&mut self) -> LexResult<bool> {
        match self.lexer.token {
            TThis
            | TSuper
            | TNull
            | TTrue
            | TFalse
            | TNumericLiteral
            | TBigIntegerLiteral
            | TStringLiteral
            | TNoSubstitutionTemplateLiteral
            | TTemplateHead
            | TOpenParen
            | TOpenBracket
            | TOpenBrace
            | TFunction
            | TClass
            | TNew
            | TSlash
            | TSlashEquals
            | TIdentifier => Ok(true),
            TImport => self.ts_look_ahead_next_token_is_open_paren_or_less_than_or_dot(),
            _ => Ok(self.ts_is_identifier()),
        }
    }

    // This function is taken from the official TypeScript compiler source code:
    // https://github.com/microsoft/TypeScript/blob/master/src/compiler/parser.ts
    pub(super) fn ts_look_ahead_next_token_is_open_paren_or_less_than_or_dot(&mut self) -> LexResult<bool> {
        self.ts_look_ahead(|p| {
            p.lexer.next()?;
            Ok(matches!(p.lexer.token, TOpenParen | TLessThan | TDot))
        })
    }

    // This function is taken from the official TypeScript compiler source code:
    // https://github.com/microsoft/TypeScript/blob/master/src/compiler/parser.ts
    pub(super) fn ts_is_identifier(&self) -> bool {
        if self.lexer.token == TIdentifier {
            // If we have a 'yield' keyword, and we're in the [yield] context, then 'yield' is
            // considered a keyword and is not an identifier.
            if self.fn_or_arrow_data_parse.r#yield != AwaitOrYield::AllowIdent
                && self.lexer.identifier.string == "yield"
            {
                return false;
            }
            // If we have a 'await' keyword, and we're in the [Await] context, then 'await' is
            // considered a keyword and is not an identifier.
            if self.fn_or_arrow_data_parse.r#await != AwaitOrYield::AllowIdent
                && self.lexer.identifier.string == "await"
            {
                return false;
            }
            return true;
        }
        false
    }
}

impl<'a> Parser<'a> {
    fn ts_type_name(&self) -> &'a [u8] {
        match &self.lexer.identifier.string {
            std::borrow::Cow::Borrowed(name) => name.as_bytes(),
            // Note: Only escaped identifiers need a copy before advancing the lexer.
            std::borrow::Cow::Owned(name) => self.alloc.slice(name.as_bytes()),
        }
    }

    pub(super) fn skip_type_script_interface_stmt(&mut self, opts: &ParseStmtOpts<'_>) -> LexResult<()> {
        let name = self.ts_type_name();
        self.lexer.expect(TIdentifier)?;
        if opts.is_module_scope {
            self.local_type_names.insert(name, true);
        }
        self.skip_type_script_type_parameters(ALLOW_IN_OUT_VARIANCE_ANNOTATIONS | ALLOW_EMPTY_TYPE_PARAMETERS)?;
        if self.lexer.token == TExtends {
            self.lexer.next()?;
            loop {
                self.skip_type_script_type(LLowest)?;
                if self.lexer.token != TComma {
                    break;
                }
                self.lexer.next()?;
            }
        }
        if self.lexer.is_contextual_keyword("implements") {
            self.lexer.next()?;
            loop {
                self.skip_type_script_type(LLowest)?;
                if self.lexer.token != TComma {
                    break;
                }
                self.lexer.next()?;
            }
        }
        self.skip_type_script_object_type()
    }

    pub(super) fn skip_type_script_type_stmt(&mut self, opts: &ParseStmtOpts<'_>) -> LexResult<()> {
        if opts.is_export {
            match self.lexer.token {
                TOpenBrace => {
                    // "export type {foo}"
                    // "export type {foo} from 'bar'"
                    self.parse_export_clause()?;
                    if self.lexer.is_contextual_keyword("from") {
                        self.lexer.next()?;
                        self.parse_path()?;
                    }
                    return self.lexer.expect_or_insert_semicolon();
                }
                // This is invalid TypeScript, and is rejected by the TypeScript compiler:
                //
                //   example.ts:1:1 - error TS1383: Only named exports may use 'export type'.
                //
                //   1 export type * from './types'
                //     ~~~~~~~~~~~~~~~~~~~~~~~~~~~~
                //
                // However, people may not know this and then blame esbuild for it not
                // working. So we parse it anyway and then discard it (since we always
                // discard all types). People who do this should be running the TypeScript
                // type checker when using TypeScript, which will then report this error.
                TAsterisk => {
                    // "export type * from 'path'"
                    self.lexer.next()?;
                    if self.lexer.is_contextual_keyword("as") {
                        // "export type * as ns from 'path'"
                        self.lexer.next()?;
                        self.parse_clause_alias("export")?;
                        self.lexer.next()?;
                    }
                    self.lexer.expect_contextual_keyword("from")?;
                    self.parse_path()?;
                    return self.lexer.expect_or_insert_semicolon();
                }
                _ => {}
            }
        }
        let name = self.ts_type_name();
        self.lexer.expect(TIdentifier)?;
        if opts.is_module_scope {
            self.local_type_names.insert(name, true);
        }
        self.skip_type_script_type_parameters(ALLOW_IN_OUT_VARIANCE_ANNOTATIONS | ALLOW_EMPTY_TYPE_PARAMETERS)?;
        self.lexer.expect(TEquals)?;
        self.skip_type_script_type(LLowest)?;
        self.lexer.expect_or_insert_semicolon()
    }
}

impl<'a> Parser<'a> {
    pub(super) fn parse_type_script_enum_stmt(
        &mut self,
        loc: Loc,
        opts: ParseStmtOpts<'a>,
    ) -> LexResult<js_ast::Stmt<'a>> {
        self.lexer.expect(TEnum)?;
        let name_loc = self.lexer.loc();
        let name_text = self.identifier_bytes(&self.lexer.identifier, self.lexer.raw());
        self.lexer.expect(TIdentifier)?;
        let mut name = ast::LocRef { loc: name_loc, r#ref: ast::INVALID_REF };

        // Generate the namespace object
        let exported_members = self.get_or_create_exported_namespace_members(name_text, opts.is_export);
        let mut arg_ref = ast::INVALID_REF;
        let enum_member_data =
            js_ast::TSNamespaceMemberData::TSNamespaceMemberNamespace(js_ast::TSNamespaceMemberNamespace {
                exported_members,
            });

        // Declare the enum and create the scope
        let scope_index = self.scopes_in_order.len();
        if !opts.is_type_script_declare {
            name.r#ref = self.declare_symbol(ast::SymbolTSEnum, name_loc, name_text);
            self.push_scope_for_parse_pass(js_ast::ScopeEntry, loc);
            self.scopes[self.current_scope].ts_namespace = Some(Box::new(js_ast::TSNamespaceScope {
                exported_members,
                lazily_generated_propery_accesses: HashMap::default(),
                arg_ref,
                is_enum_scope: true,
            }));
            self.ref_to_ts_namespace_member_data.insert(name.r#ref, enum_member_data);
        }

        self.lexer.expect(TOpenBrace)?;
        let mut values = self.alloc.new_vec();

        let old_fn_or_arrow_data = std::mem::replace(
            &mut self.fn_or_arrow_data_parse,
            FnOrArrowDataParse { is_this_disallowed: true, needs_async_loc: Loc { start: -1 }, ..Default::default() },
        );

        // Parse the body
        while self.lexer.token != TCloseBrace {
            let name_range = self.lexer.range();
            let mut value = js_ast::EnumValue { loc: name_range.loc, r#ref: ast::INVALID_REF, ..Default::default() };

            // Parse the name
            let name_text = if self.lexer.token == TStringLiteral {
                value.name = self.alloc.slice(self.lexer.string_literal()?);
                self.alloc.slice(&helpers::utf16_to_string(value.name))
            } else if self.lexer.is_identifier_or_keyword() {
                let text = self.identifier_bytes(&self.lexer.identifier, self.lexer.raw());
                value.name = if text == self.lexer.identifier.string.as_bytes() {
                    self.identifier_utf16(&self.lexer.identifier.string)
                } else {
                    // Note: An escaped lone surrogate decoded by the lexer isn't valid UTF-8.
                    self.alloc.slice(&helpers::string_to_utf16(text))
                };
                text
            } else {
                return Err(self.lexer.expected(TIdentifier));
            };
            self.lexer.next()?;

            // Identifiers can be referenced by other values
            if !opts.is_type_script_declare && js_ast::is_identifier_utf16(value.name) {
                value.r#ref = self.declare_symbol(ast::SymbolOther, value.loc, name_text);
            }

            // Parse the initializer
            if self.lexer.token == TEquals {
                self.lexer.next()?;
                value.value_or_nil = Some(self.parse_expr(js_ast::LComma)?);
            }

            let has_value = value.value_or_nil.is_some();
            let value_loc = value.loc;
            values.push(self.alloc, value);

            // Add this enum value as a member of the enum's namespace
            self.scopes[exported_members].insert(
                name_text,
                js_ast::TSNamespaceMember {
                    loc: value_loc,
                    data: js_ast::TSNamespaceMemberData::TSNamespaceMemberProperty(js_ast::TSNamespaceMemberProperty),
                    is_enum_value: true,
                },
            );

            if self.lexer.token != TComma && self.lexer.token != TSemicolon {
                if self.lexer.is_identifier_or_keyword() || self.lexer.token == TStringLiteral {
                    let (error_loc, error_text) = if !has_value {
                        (
                            Loc { start: name_range.end() },
                            format!("Expected \",\" after {} in enum", go_std::strconv::quote(name_text)),
                        )
                    } else {
                        let next_name = if self.lexer.token == TStringLiteral {
                            go_std::strconv::quote(&helpers::utf16_to_string(self.lexer.string_literal()?))
                        } else {
                            go_std::strconv::quote(self.identifier_bytes(&self.lexer.identifier, self.lexer.raw()))
                        };
                        (self.lexer.loc(), format!("Expected \",\" before {next_name} in enum"))
                    };

                    let mut data = self.tracker.msg_data(Range { loc: error_loc, len: 0 }, error_text);
                    if let Some(location) = &mut data.location {
                        location.suggestion = ",".into();
                    }
                    self.log.add_msg(logger::Msg { kind: logger::Error, data, ..Default::default() });
                    return Err(js_lexer::LexerPanic);
                }
                break;
            }
            self.lexer.next()?;
        }

        self.fn_or_arrow_data_parse = old_fn_or_arrow_data;

        if !opts.is_type_script_declare {
            // Avoid a collision with the enum closure argument variable if the
            // enum exports a symbol with the same name as the enum itself:
            //
            //   enum foo {
            //     foo = 123,
            //     bar = foo,
            //   }
            //
            // TypeScript generates the following code in this case:
            //
            //   var foo;
            //   (function (foo) {
            //     foo[foo["foo"] = 123] = "foo";
            //     foo[foo["bar"] = 123] = "bar";
            //   })(foo || (foo = {}));
            //
            // Whereas in this case:
            //
            //   enum foo {
            //     bar = foo as any,
            //   }
            //
            // TypeScript generates the following code:
            //
            //   var foo;
            //   (function (foo) {
            //     foo[foo["bar"] = foo] = "bar";
            //   })(foo || (foo = {}));
            //
            if self.scopes[self.current_scope].members.contains_key(name_text) {
                // Add a "_" to make tests easier to read, since non-bundler tests don't
                // run the renamer. For external-facing things the renamer will avoid
                // collisions automatically so this isn't important for correctness.
                let prefixed = self.alloc.slice_from_iter((0..name_text.len() + 1).map(|i| {
                    if i == 0 {
                        b'_'
                    } else {
                        name_text[i - 1]
                    }
                }));
                arg_ref = self.new_symbol(ast::SymbolHoisted, prefixed);
                self.scopes[self.current_scope].generated.push(arg_ref);
            } else {
                arg_ref = self.declare_symbol(ast::SymbolHoisted, name_loc, name_text);
            }
            self.scopes[self.current_scope].ts_namespace.as_mut().unwrap().arg_ref = arg_ref;
            self.ref_to_ts_namespace_member_data.insert(arg_ref, enum_member_data);

            self.pop_scope();
        }

        self.lexer.expect(TCloseBrace)?;

        if opts.is_type_script_declare {
            if opts.is_namespace_scope && opts.is_export {
                self.has_non_local_export_declare_inside_namespace = true;
            }

            return Ok(js_ast::Stmt { loc, data: js_ast::S::STypeScript(Default::default()) });
        }

        // Save these for when we do out-of-order enum visiting.
        // Make a copy of "scopesInOrder" instead of a slice since the original
        // array may be flattened in the future by "popAndFlattenScope"
        self.scopes_in_order_for_enum.insert(loc, self.scopes_in_order[scope_index..].to_vec());

        Ok(js_ast::Stmt {
            loc,
            data: js_ast::S::SEnum(self.alloc.new_box(js_ast::SEnum {
                name,
                arg: arg_ref,
                values,
                is_export: opts.is_export,
            })),
        })
    }

    // This assumes the caller has already parsed the "import" token
    pub(super) fn parse_type_script_import_equals_stmt(
        &mut self,
        loc: Loc,
        opts: ParseStmtOpts<'a>,
        default_name_loc: Loc,
        default_name: &'a [u8],
    ) -> LexResult<js_ast::Stmt<'a>> {
        self.lexer.expect(TEquals)?;

        let kind = self.select_local_kind(js_ast::LocalConst);
        let is_require = self.lexer.identifier.string == "require";
        let mut value = Expr {
            loc: self.lexer.loc(),
            data: E::EIdentifier(
                self.alloc.new_box(js_ast::EIdentifier { r#ref: self.current_name_ref(), ..Default::default() }),
            ),
        };
        self.lexer.expect(TIdentifier)?;

        if is_require && self.lexer.token == TOpenParen {
            // "import ns = require('x')"
            self.lexer.next()?;
            let path = Expr {
                loc: self.lexer.loc(),
                data: E::EString(self.alloc.new_box(js_ast::EString {
                    value: self.alloc.slice(self.lexer.string_literal()?),
                    ..Default::default()
                })),
            };
            self.lexer.expect(TStringLiteral)?;
            self.lexer.expect(TCloseParen)?;
            value = Expr {
                loc: value.loc,
                data: E::ECall(self.alloc.new_box(js_ast::ECall {
                    target: value,
                    args: self.alloc.vec_from_iter([path]),
                    ..Default::default()
                })),
            };
        } else {
            // "import Foo = Bar"
            // "import Foo = Bar.Baz"
            while self.lexer.token == TDot {
                self.lexer.next()?;
                value = Expr {
                    loc: value.loc,
                    data: E::EDot(self.alloc.new_box(js_ast::EDot {
                        target: value,
                        name: self.name_text(&self.lexer.identifier),
                        name_loc: self.lexer.loc(),
                        can_be_removed_if_unused: true,
                        ..Default::default()
                    })),
                };
                self.lexer.expect(TIdentifier)?;
            }
        }

        self.lexer.expect_or_insert_semicolon()?;

        if opts.is_type_script_declare {
            // "import type foo = require('bar');"
            // "import type foo = bar.baz;"
            return Ok(js_ast::Stmt { loc, data: js_ast::S::STypeScript(Default::default()) });
        }

        let r = self.declare_symbol(ast::SymbolConst, default_name_loc, default_name);
        let decls = self.alloc.vec_from_iter([js_ast::Decl {
            binding: js_ast::Binding {
                loc: default_name_loc,
                data: js_ast::B::BIdentifier(js_ast::BIdentifier { r#ref: r }),
            },
            value_or_nil: Some(value),
        }]);

        Ok(js_ast::Stmt {
            loc,
            data: js_ast::S::SLocal(self.alloc.new_box(js_ast::SLocal {
                kind,
                decls,
                is_export: opts.is_export,
                was_ts_import_equals: true,
            })),
        })
    }

    // Generate a TypeScript namespace object for this namespace's scope. If this
    // namespace is another block that is to be merged with an existing namespace,
    // use that earlier namespace's object instead.
    fn get_or_create_exported_namespace_members(
        &mut self,
        name: &[u8],
        is_export: bool,
    ) -> js_ast::TSNamespaceMembersId {
        // Merge with a sibling namespace from the same scope
        if let Some(existing_member) = self.scopes[self.current_scope].members.get(name) {
            if let Some(js_ast::TSNamespaceMemberData::TSNamespaceMemberNamespace(ns_member_data)) =
                self.ref_to_ts_namespace_member_data.get(&existing_member.r#ref)
            {
                return ns_member_data.exported_members;
            }
        }

        // Merge with a sibling namespace from a different scope
        if is_export {
            if let Some(parent_namespace) = &self.scopes[self.current_scope].ts_namespace {
                if let Some(existing) = self.scopes[parent_namespace.exported_members].get(name) {
                    if let js_ast::TSNamespaceMemberData::TSNamespaceMemberNamespace(existing) = existing.data {
                        return existing.exported_members;
                    }
                }
            }
        }

        // Otherwise, generate a new namespace object
        self.scopes.new_ts_namespace_members()
    }

    pub(super) fn parse_type_script_namespace_stmt(
        &mut self,
        mut loc: Loc,
        mut opts: ParseStmtOpts<'a>,
    ) -> LexResult<js_ast::Stmt<'a>> {
        use js_ast::TSNamespaceMemberData::{TSNamespaceMemberNamespace, TSNamespaceMemberProperty};
        use js_ast::{Stmt, TSNamespaceMember, S};

        // Note: Go recurses on each dot in "namespace A.B.C". Hold unfinished
        // parents explicitly so a long qualified name doesn't exhaust the stack.
        struct Namespace<'a> {
            loc: Loc,
            name_loc: Loc,
            name_text: &'a [u8],
            scope_index: usize,
            exported_members: js_ast::TSNamespaceMembersId,
            is_module_scope: bool,
            is_export: bool,
            old_has_non_local_export_declare_inside_namespace: bool,
            old_fn_or_arrow_data: FnOrArrowDataParse,
        }
        let mut parents = Vec::new();
        let mut stmts = self.alloc.new_vec();
        let mut current = loop {
            // "namespace Foo {}"
            let name_loc = self.lexer.loc();
            let name_text = self.identifier_bytes(&self.lexer.identifier, self.lexer.raw());
            self.lexer.next()?;

            // Generate the namespace object
            let exported_members = self.get_or_create_exported_namespace_members(name_text, opts.is_export);
            let ts_namespace = js_ast::TSNamespaceScope {
                exported_members,
                lazily_generated_propery_accesses: HashMap::default(),
                arg_ref: ast::INVALID_REF,
                is_enum_scope: false,
            };

            // Declare the namespace and create the scope
            let scope_index = self.push_scope_for_parse_pass(js_ast::ScopeEntry, loc);
            self.scopes[self.current_scope].ts_namespace = Some(Box::new(ts_namespace));

            let old_has_non_local_export_declare_inside_namespace =
                std::mem::take(&mut self.has_non_local_export_declare_inside_namespace);
            let old_fn_or_arrow_data = std::mem::replace(
                &mut self.fn_or_arrow_data_parse,
                FnOrArrowDataParse {
                    is_this_disallowed: true,
                    is_return_disallowed: true,
                    needs_async_loc: Loc { start: -1 },
                    ..Default::default()
                },
            );
            let current = Namespace {
                loc,
                name_loc,
                name_text,
                scope_index,
                exported_members,
                is_module_scope: opts.is_module_scope,
                is_export: opts.is_export,
                old_has_non_local_export_declare_inside_namespace,
                old_fn_or_arrow_data,
            };

            // Parse the statements inside the namespace
            if self.lexer.token == TDot {
                let dot_loc = self.lexer.loc();
                self.lexer.next()?;
                parents.push(current);
                loc = dot_loc;
                opts = ParseStmtOpts {
                    is_export: true,
                    is_namespace_scope: true,
                    is_type_script_declare: opts.is_type_script_declare,
                    ..Default::default()
                };
                continue;
            } else if opts.is_type_script_declare && self.lexer.token != TOpenBrace {
                self.lexer.expect_or_insert_semicolon()?;
            } else {
                self.lexer.expect(TOpenBrace)?;
                stmts = self.parse_stmts_up_to(
                    TCloseBrace,
                    ParseStmtOpts {
                        is_namespace_scope: true,
                        is_type_script_declare: opts.is_type_script_declare,
                        ..Default::default()
                    },
                )?;
                self.lexer.next()?;
            }
            break current;
        };

        loop {
            let Namespace {
                loc,
                name_loc,
                name_text,
                scope_index,
                exported_members,
                is_module_scope,
                is_export,
                old_has_non_local_export_declare_inside_namespace,
                old_fn_or_arrow_data,
            } = current;
            let has_non_local_export_declare_inside_namespace = self.has_non_local_export_declare_inside_namespace;
            self.has_non_local_export_declare_inside_namespace = old_has_non_local_export_declare_inside_namespace;
            self.fn_or_arrow_data_parse = old_fn_or_arrow_data;

            // Add any exported members from this namespace's body as members of the
            // associated namespace object.
            for stmt in &stmts {
                match &stmt.data {
                    S::SFunction(s) if s.is_export => {
                        let name = s.r#fn.name.unwrap();
                        let member = TSNamespaceMember {
                            loc: name.loc,
                            data: TSNamespaceMemberProperty(js_ast::TSNamespaceMemberProperty),
                            is_enum_value: false,
                        };
                        self.scopes[exported_members]
                            .insert(self.symbols[name.r#ref.inner_index as usize].original_name, member);
                        self.ref_to_ts_namespace_member_data.insert(name.r#ref, member.data);
                    }
                    S::SClass(s) if s.is_export => {
                        let name = s.class.name.unwrap();
                        let member = TSNamespaceMember {
                            loc: name.loc,
                            data: TSNamespaceMemberProperty(js_ast::TSNamespaceMemberProperty),
                            is_enum_value: false,
                        };
                        self.scopes[exported_members]
                            .insert(self.symbols[name.r#ref.inner_index as usize].original_name, member);
                        self.ref_to_ts_namespace_member_data.insert(name.r#ref, member.data);
                    }
                    S::SNamespace(s) if s.is_export => {
                        if let Some(&data @ TSNamespaceMemberNamespace(_)) =
                            self.ref_to_ts_namespace_member_data.get(&s.name.r#ref)
                        {
                            let member = TSNamespaceMember { loc: s.name.loc, data, is_enum_value: false };
                            self.scopes[exported_members]
                                .insert(self.symbols[s.name.r#ref.inner_index as usize].original_name, member);
                            self.ref_to_ts_namespace_member_data.insert(s.name.r#ref, member.data);
                        }
                    }
                    S::SEnum(s) if s.is_export => {
                        if let Some(&data @ TSNamespaceMemberNamespace(_)) =
                            self.ref_to_ts_namespace_member_data.get(&s.name.r#ref)
                        {
                            let member = TSNamespaceMember { loc: s.name.loc, data, is_enum_value: false };
                            self.scopes[exported_members]
                                .insert(self.symbols[s.name.r#ref.inner_index as usize].original_name, member);
                            self.ref_to_ts_namespace_member_data.insert(s.name.r#ref, member.data);
                        }
                    }
                    S::SLocal(s) if s.is_export => {
                        for_each_identifier_binding_in_decls(&s.decls, &mut |loc, b| {
                            let name = self.symbols[b.r#ref.inner_index as usize].original_name;
                            let member = TSNamespaceMember {
                                loc,
                                data: TSNamespaceMemberProperty(js_ast::TSNamespaceMemberProperty),
                                is_enum_value: false,
                            };
                            self.scopes[exported_members].insert(name, member);
                            self.ref_to_ts_namespace_member_data.insert(b.r#ref, member.data);
                        });
                    }
                    _ => {}
                }
            }

            // Import assignments may be only used in type expressions, not value
            // expressions. If this is the case, the TypeScript compiler removes
            // them entirely from the output. That can cause the namespace itself
            // to be considered empty and thus be removed.
            let mut import_equals_count = 0;
            for stmt in &stmts {
                if matches!(&stmt.data, S::SLocal(local) if local.was_ts_import_equals && !local.is_export) {
                    import_equals_count += 1;
                }
            }

            // TypeScript omits namespaces without values. These namespaces
            // are only allowed to be used in type expressions. They are
            // allowed to be exported, but can also only be used in type
            // expressions when imported. So we shouldn't count them as a
            // real export either.
            //
            // TypeScript also strangely counts namespaces containing only
            // "export declare" statements as non-empty even though "declare"
            // statements are only type annotations. We cannot omit the namespace
            // in that case. See https://github.com/evanw/esbuild/issues/1158.
            let stmt = if (stmts.len() == import_equals_count && !has_non_local_export_declare_inside_namespace)
                || opts.is_type_script_declare
            {
                self.pop_and_discard_scope(scope_index);
                if is_module_scope {
                    self.local_type_names.insert(name_text, true);
                }
                Stmt { loc, data: S::STypeScript(Default::default()) }
            } else {
                // Avoid a collision with the namespace closure argument variable if the
                // namespace exports a symbol with the same name as the namespace itself:
                //
                //   namespace foo {
                //     export let foo = 123
                //     console.log(foo)
                //   }
                //
                // TypeScript generates the following code in this case:
                //
                //   var foo;
                //   (function (foo_1) {
                //     foo_1.foo = 123;
                //     console.log(foo_1.foo);
                //   })(foo || (foo = {}));
                //
                let arg_ref = if self.scopes[self.current_scope].members.contains_key(name_text) {
                    // Add a "_" to make tests easier to read, since non-bundler tests don't
                    // run the renamer. For external-facing things the renamer will avoid
                    // collisions automatically so this isn't important for correctness.
                    let prefixed = self.alloc.slice_from_iter((0..name_text.len() + 1).map(|i| {
                        if i == 0 {
                            b'_'
                        } else {
                            name_text[i - 1]
                        }
                    }));
                    let arg_ref = self.new_symbol(ast::SymbolHoisted, prefixed);
                    self.scopes[self.current_scope].generated.push(arg_ref);
                    arg_ref
                } else {
                    self.declare_symbol(ast::SymbolHoisted, name_loc, name_text)
                };
                self.scopes[self.current_scope].ts_namespace.as_mut().unwrap().arg_ref = arg_ref;
                let ns_member_data =
                    TSNamespaceMemberNamespace(js_ast::TSNamespaceMemberNamespace { exported_members });
                self.ref_to_ts_namespace_member_data.insert(arg_ref, ns_member_data);

                self.pop_scope();
                let name = ast::LocRef {
                    loc: name_loc,
                    r#ref: self.declare_symbol(ast::SymbolTSNamespace, name_loc, name_text),
                };
                self.ref_to_ts_namespace_member_data.insert(name.r#ref, ns_member_data);
                Stmt {
                    loc,
                    data: S::SNamespace(self.alloc.new_box(js_ast::SNamespace {
                        name,
                        arg: arg_ref,
                        stmts,
                        is_export,
                    })),
                }
            };
            let Some(parent) = parents.pop() else { return Ok(stmt) };
            current = parent;
            stmts = self.alloc.vec_from_iter([stmt]);
        }
    }
}

// Note: js_ast::for_each_identifier_binding_in_decls recursively visits nested
// patterns. Use a stack here just as for Parser::declare_binding.
pub(super) fn for_each_identifier_binding_in_decls(
    decls: &[js_ast::Decl],
    callback: &mut impl FnMut(Loc, &js_ast::BIdentifier),
) {
    let mut pending = Vec::new();
    for decl in decls {
        let mut binding = &decl.binding;
        loop {
            match &binding.data {
                js_ast::B::BMissing(_) => {}
                js_ast::B::BIdentifier(b) => callback(binding.loc, b),
                js_ast::B::BArray(b) => pending.extend(b.items.iter().rev().map(|item| &item.binding)),
                js_ast::B::BObject(b) => pending.extend(b.properties.iter().rev().map(|property| &property.value)),
            }
            let Some(next) = pending.pop() else { break };
            binding = next;
        }
    }
}

#[cfg(test)]
mod statement_tests {
    use super::*;
    use js_ast::S;

    fn with_ts(text: &str, run: impl FnOnce(&mut Parser<'_>)) {
        let arena = arena::Arena::new();
        let source = test_util::source_for_test(text);
        let log = logger::new_defer_log(logger::DeferLogAll, None);
        let mut options = Options::default();
        options.ts.parse = true;
        let lexer = js_lexer::new_lexer(log.clone(), &source, options.ts).unwrap();
        let mut p = new_parser(arena.alloc(), log, &source, lexer, options);
        run(&mut p);
    }

    // ts_parser_test.go: TestTSEnum
    #[test]
    fn enum_separator_diagnostics() {
        for (text, expected, column) in [
            ("enum x { y z }", r#"Expected "," after "y" in enum"#, 10),
            ("enum x { 'y' 'z' }", r#"Expected "," after "y" in enum"#, 12),
            ("enum x { y = 0 z }", r#"Expected "," before "z" in enum"#, 15),
            ("enum x { 'y' = 0 'z' }", r#"Expected "," before "z" in enum"#, 17),
        ] {
            with_ts(text, |p| {
                assert!(p.parse_type_script_enum_stmt(p.lexer.loc(), Default::default()).is_err());
                let messages = p.log.done();
                assert_eq!(messages.len(), 1);
                assert_eq!(messages[0].kind, logger::Error);
                assert_eq!(messages[0].data.text, expected);
                let location = messages[0].data.location.as_ref().unwrap();
                assert_eq!((location.column, location.length, location.suggestion.as_str()), (column, 0, ","));
            });
        }
    }

    #[test]
    fn enum_members_and_argument_collision() {
        with_ts(r#"enum X { X, "\uD800", default = 1; } enum X { Y = X }"#, |p| {
            let mut members = None;
            for expected_arg in [b"_X".as_slice(), b"X"] {
                let loc = p.lexer.loc();
                let S::SEnum(s) = p.parse_type_script_enum_stmt(loc, Default::default()).unwrap().data else {
                    panic!("expected enum");
                };
                assert_eq!(p.symbols[s.arg.inner_index as usize].original_name, expected_arg);
                let scope = p.scopes_in_order_for_enum[&loc][0].scope;
                let ns = p.scopes[scope].ts_namespace.as_ref().unwrap();
                assert!(ns.is_enum_scope);
                assert_eq!(ns.arg_ref, s.arg);
                assert_eq!(ns.exported_members, *members.get_or_insert(ns.exported_members));
                assert_eq!(p.ref_to_ts_namespace_member_data[&s.arg], p.ref_to_ts_namespace_member_data[&s.name.r#ref]);
            }
            let members = &p.scopes[members.unwrap()];
            assert_eq!(members.len(), 4);
            for key in [b"X".as_slice(), b"\xed\xa0\x80", b"default", b"Y"] {
                assert!(members[key].is_enum_value);
            }
            assert!(p.log.done().is_empty());
        });
    }

    #[test]
    fn import_equals() {
        for (text, is_require) in [(r#"= require("\uD800");"#, true), ("= Bar.Baz;", false)] {
            with_ts(text, |p| {
                let loc = p.lexer.loc();
                let S::SLocal(s) =
                    p.parse_type_script_import_equals_stmt(loc, Default::default(), loc, b"Foo").unwrap().data
                else {
                    panic!("expected local");
                };
                assert!(s.was_ts_import_equals);
                assert_eq!(s.kind, js_ast::LocalConst);
                match &s.decls[0].value_or_nil.as_ref().unwrap().data {
                    E::ECall(e) if is_require => {
                        assert!(matches!(&e.args[0].data, E::EString(path) if path.value == [0xD800]));
                    }
                    E::EDot(e) if !is_require => {
                        assert_eq!(e.name, "Baz");
                        assert!(e.can_be_removed_if_unused);
                    }
                    _ => panic!("unexpected import assignment"),
                }
                assert!(p.log.done().is_empty());
            });
        }
    }

    #[test]
    fn merged_namespace_exports() {
        with_ts(
            "namespace A.B { export enum E { X } export const [x, {y}] = z; } \
             namespace A.B { export enum E { Y } export class C {} export function f() {} }",
            |p| {
                for _ in 0..2 {
                    let loc = p.lexer.loc();
                    p.lexer.expect_contextual_keyword("namespace").unwrap();
                    let opts = ParseStmtOpts { is_module_scope: true, ..Default::default() };
                    assert!(matches!(p.parse_type_script_namespace_stmt(loc, opts).unwrap().data, S::SNamespace(_)));
                }
                let namespace = |data| match data {
                    js_ast::TSNamespaceMemberData::TSNamespaceMemberNamespace(ns) => &p.scopes[ns.exported_members],
                    _ => panic!("expected namespace"),
                };
                let a = p.scopes[p.current_scope].members[b"A".as_slice()].r#ref;
                let a = namespace(p.ref_to_ts_namespace_member_data[&a]);
                let b = namespace(a[b"B".as_slice()].data);
                for key in [b"E", b"x", b"y", b"C", b"f"] {
                    assert!(b.contains_key(key.as_slice()));
                }
                let e = namespace(b[b"E".as_slice()].data);
                for key in [b"X", b"Y"] {
                    assert!(e[key.as_slice()].is_enum_value);
                }
                assert!(p.log.done().is_empty());
            },
        );
    }

    #[test]
    fn namespace_elision() {
        for (text, omitted) in [
            ("namespace N {}", true),
            ("namespace N { import X = A.B }", true),
            ("namespace N { import X = A.B; import Y = C.D }", true),
            ("namespace N { import X = A.B; 0 }", false),
            ("namespace N { export import X = A.B }", false),
            ("namespace N { export declare enum E {} }", false),
            ("namespace N { export declare const x: number }", false),
            ("declare namespace N { export enum E {} }", true),
        ] {
            with_ts(text, |p| {
                let opts = ParseStmtOpts { is_module_scope: true, ..Default::default() };
                let stmt = p.parse_stmt(opts).unwrap();
                assert_eq!(matches!(stmt.data, S::STypeScript(_)), omitted, "{text}");
                assert_eq!(p.scopes_in_order.len() == 1, omitted, "{text}");
                assert_eq!(p.local_type_names.contains_key(b"N".as_slice()), omitted, "{text}");
                assert_eq!(p.current_scope, p.scopes_in_order[0].scope);
                assert!(!p.has_non_local_export_declare_inside_namespace);
                assert!(p.log.done().is_empty());
            });
        }
    }

    #[test]
    fn deep_dotted_namespace() {
        let text = format!("namespace {}A {{ 0 }}", "A.".repeat(9_999));
        with_ts(&text, |p| {
            let loc = p.lexer.loc();
            p.lexer.expect_contextual_keyword("namespace").unwrap();
            let opts = ParseStmtOpts { is_module_scope: true, ..Default::default() };
            let mut stmt = p.parse_type_script_namespace_stmt(loc, opts).unwrap();
            // Note: The heap version of the tree must be dropped iteratively too.
            for i in 0..10_000 {
                let S::SNamespace(mut ns) = stmt.data else { panic!("expected namespace") };
                assert_eq!(ns.is_export, i != 0);
                stmt = ns.stmts.pop().unwrap();
            }
            assert!(matches!(stmt.data, S::SExpr(_)));
            assert!(p.log.done().is_empty());
        });
    }

    #[test]
    fn import_phases_and_raw_paths() {
        for (text, phase, default_name, star) in [
            (r#"import source from from "\uD800""#, ast::SourcePhase, Some("from"), false),
            (r#"import source from "\uD800""#, ast::EvaluationPhase, Some("source"), false),
            (r#"import source x from "\uD800""#, ast::SourcePhase, Some("x"), false),
            (r#"import defer * as ns from "\uD800""#, ast::DeferPhase, None, true),
            (r#"import type from "\uD800""#, ast::EvaluationPhase, Some("type"), false),
            (r#"import d, * as ns from "\uD800""#, ast::EvaluationPhase, Some("d"), true),
            (r#"import "\uD800""#, ast::EvaluationPhase, None, false),
        ] {
            with_ts(text, |p| {
                let opts = ParseStmtOpts { is_module_scope: true, ..Default::default() };
                let S::SImport(s) = p.parse_stmt(opts).unwrap().data else { panic!("expected import") };
                assert_eq!(
                    s.default_name.map(|x| p.symbols[x.r#ref.inner_index as usize].original_name),
                    default_name.map(str::as_bytes)
                );
                assert_eq!(s.star_name_loc.is_some(), star);
                assert_eq!(p.import_records.len(), 1);
                let record = &p.import_records[s.import_record_index as usize];
                assert_eq!(record.path.text, b"\xed\xa0\x80");
                assert_eq!(record.phase, phase);
                assert_eq!(record.flags.has(ast::WAS_ORIGINALLY_BARE_IMPORT), default_name.is_none() && !star);
                assert!(p.scopes[p.current_scope].is_after_const_local_prefix);
                assert!(p.log.done().is_empty());
            });
        }
    }

    #[test]
    fn type_only_imports_and_empty_clauses() {
        for (text, kept, has_items) in [
            ("import type from from 'bar'", false, false),
            ("import type * as foo from 'bar'", false, false),
            ("import type {foo} from 'bar'", false, false),
            ("import type foo = require('bar')", false, false),
            ("import {} from 'bar'", false, false),
            ("import {type x} from 'bar'", false, false),
            ("import d, {} from 'bar'", true, false),
            ("import d, {type x} from 'bar'", true, false),
            ("import d, {x as y, type z} from 'bar'", true, true),
        ] {
            with_ts(text, |p| {
                p.options.ts.config.preserve_value_imports = config::True;
                let opts = ParseStmtOpts { is_module_scope: true, ..Default::default() };
                match p.parse_stmt(opts).unwrap().data {
                    S::SImport(s) if kept => {
                        assert_eq!(s.items.is_some(), has_items);
                        let entries = &p.import_items_for_namespace[&s.namespace_ref].entries;
                        assert_eq!(entries.len(), usize::from(has_items));
                        if has_items {
                            let r = entries[&b"x"[..]].r#ref;
                            assert!(p.is_import_item[&r]);
                            assert_eq!(p.symbols[r.inner_index as usize].original_name, b"y");
                        }
                    }
                    S::STypeScript(_) if !kept => {}
                    _ => panic!("unexpected import for {text}"),
                }
                assert_eq!(p.import_records.len(), usize::from(kept));
                assert_eq!(p.scopes[p.current_scope].is_after_const_local_prefix, kept);
                assert!(p.log.done().is_empty());
            });
        }
    }
}
