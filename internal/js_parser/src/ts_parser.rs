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
