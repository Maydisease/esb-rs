// Regenerate with UPDATE_TS_TYPES=1 tools/run_oracle.sh js_parser.
// ORACLE_TRANSCRIPT=N writes row N's full transcript to TS_TRANSCRIPT_OUT.
package js_parser

import (
	"bytes"
	"fmt"
	"hash/fnv"
	"math"
	"os"
	"path/filepath"
	"strconv"
	"strings"

	"github.com/evanw/esbuild/internal/config"
	"github.com/evanw/esbuild/internal/js_ast"
	"github.com/evanw/esbuild/internal/js_lexer"
	"github.com/evanw/esbuild/internal/logger"
	"github.com/evanw/esbuild/internal/test"
)

// The existing TestZZOracle owns js_parser.tsv. Keep this independent fixture
// beside it, and also verify it whenever the acceptance gate runs that test.
// Use the oracle-only test package initializer so the expression oracle can
// own TestMain. Skip its instrumented child process.
func init() {
	if path := os.Getenv("ORACLE_OUT"); path != "" && path != os.DevNull && os.Getenv("ORACLE_EXPR_CHILD") == "" {
		file := filepath.Join(filepath.Dir(path), "ts_types.tsv")
		var out bytes.Buffer
		oracleTSTypes(&out)
		if os.Getenv("UPDATE_TS_TYPES") == "1" {
			if err := os.WriteFile(file, out.Bytes(), 0644); err != nil {
				panic(err)
			}
		} else if want, err := os.ReadFile(file); err != nil || !bytes.Equal(want, out.Bytes()) {
			panic("ts_types.tsv differs from Go; regenerate with UPDATE_TS_TYPES=1 tools/run_oracle.sh js_parser")
		}
	}
}

func tsLexerState(b *strings.Builder, l *js_lexer.Lexer) {
	fmt.Fprintf(b, "/%d@%d+%d/%t,%t,%d,%d/%x.%d/%x,%t,%d", l.Token, l.Loc().Start, l.Range().Len, l.IsLogDisabled, l.HasNewlineBefore, l.HasCommentBefore, l.ApproximateNewlineCount, l.Identifier.String, l.Identifier.Start.GetIndex(), math.Float64bits(l.Number), l.IsLegacyOctalLiteral, l.LegacyOctalLoc.Start)
	for _, list := range [][]logger.Range{l.AllComments, l.CommentsBeforeToken, l.LegalCommentsBeforeToken} {
		b.WriteByte('/')
		for _, r := range list {
			fmt.Fprintf(b, "%d+%d,", r.Loc.Start, r.Len)
		}
	}
	for _, s := range []logger.Span{l.JSXFactoryPragmaComment, l.JSXFragmentPragmaComment, l.JSXRuntimePragmaComment, l.JSXImportSourcePragmaComment, l.SourceMappingURL} {
		fmt.Fprintf(b, "/%d+%d:%x", s.Range.Loc.Start, s.Range.Len, s.Text)
	}
}

// Reading once more also checks the private scanner cursor and the lazily
// decoded UTF-16 value, including after an enclosing scan undoes an inner one.
func tsProbe(b *strings.Builder, l js_lexer.Lexer) {
	defer func() {
		if r := recover(); r != nil {
			if _, ok := r.(js_lexer.LexerPanic); !ok {
				panic(r)
			}
			b.WriteString("/error")
		}
	}()
	l.IsLogDisabled = true
	if l.Token == js_lexer.TStringLiteral || l.Token == js_lexer.TNoSubstitutionTemplateLiteral {
		b.WriteString("/str=")
		oracleUTF16(b, l.StringLiteral())
	}
	l.Next()
	tsLexerState(b, &l)
}

func tsTranscript(op string, flags, level int, input string) string {
	log := logger.NewDeferLog(logger.DeferLogAll, nil)
	source := test.SourceForTest(input)
	options := OptionsFromConfig(&config.Options{TS: config.TSOptions{Parse: true}})
	var b strings.Builder
	var p *parser
	func() {
		defer func() {
			if r := recover(); r != nil {
				if _, ok := r.(js_lexer.LexerPanic); !ok {
					panic(r)
				}
				b.WriteString("error")
			}
		}()
		p = newParser(log, source, js_lexer.NewLexer(log, source, options.ts), &options)
		if p.lexer.Token == js_lexer.THashbang {
			p.lexer.Next()
		}
		p.fnOrArrowDataParse.await = allowExpr
		p.fnOrArrowDataParse.isTopLevel = true
		p.lexer.IsLogDisabled = flags&128 != 0
		result := "-"
		switch op {
		case "binding":
			p.skipTypeScriptBinding()
		case "object":
			p.skipTypeScriptObjectType()
		case "fn":
			p.skipTypeScriptFnArgs()
		case "paren":
			p.skipTypeScriptParenOrFnType()
		case "return":
			p.skipTypeScriptReturnType()
		case "type":
			p.skipTypeScriptTypeWithFlags(js_ast.L(level), skipTypeFlags(flags&15))
		case "params":
			result = fmt.Sprint(p.skipTypeScriptTypeParameters(typeParameterFlags(flags & 7)))
		case "args":
			result = fmt.Sprint(p.skipTypeScriptTypeArguments(skipTypeScriptTypeArgumentsOpts{isInsideJSXElement: flags&1 != 0, isParseTypeArgumentsInExpression: flags&2 != 0}))
		case "tryArgs":
			p.allowIn = flags&1 == 0
			result = fmt.Sprint(p.trySkipTypeArgumentsInExpressionWithBacktracking())
		case "tryParams":
			result = fmt.Sprint(p.trySkipTypeScriptTypeParametersThenOpenParenWithBacktracking())
		case "tryReturn":
			result = fmt.Sprint(p.trySkipTypeScriptArrowReturnTypeWithBacktracking())
		case "ternary":
			result = fmt.Sprint(p.isTypeScriptArrowReturnTypeAfterQuestionAndBeforeColon(allowExpr))
		case "jsx":
			result = fmt.Sprint(p.isTSArrowFnJSX())
		case "pred":
			p.lexer.Next()
			p.allowIn = flags&1 == 0
			if flags&2 != 0 {
				p.fnOrArrowDataParse.await = allowIdent
			}
			if flags&4 != 0 {
				p.fnOrArrowDataParse.yield = forbidAll
			}
			result = fmt.Sprintf("%t/%t/%t/%t/%t", p.tsCanFollowTypeArgumentsInExpression(), p.tsIsBinaryOperator(), p.tsIsStartOfExpression(), p.tsIsStartOfLeftHandSideExpression(), p.tsIsIdentifier())
		case "interface", "alias":
			opts := parseStmtOpts{isModuleScope: flags&1 != 0, isExport: flags&2 != 0}
			if op == "interface" {
				p.skipTypeScriptInterfaceStmt(opts)
			} else {
				p.skipTypeScriptTypeStmt(opts)
			}
		case "arrowArgs":
			result = fmt.Sprint(p.trySkipTypeScriptArrowArgsWithBacktracking())
		case "infer":
			result = fmt.Sprint(p.trySkipTypeScriptConstraintOfInferTypeWithBacktracking(skipTypeFlags(flags & 15)))
		default:
			panic(op)
		}
		b.WriteString(result)
	}()
	if p != nil {
		tsLexerState(&b, &p.lexer)
		switch op {
		case "tryArgs", "tryParams", "tryReturn", "arrowArgs", "infer", "ternary", "jsx", "pred":
			tsProbe(&b, p.lexer)
		}
		for name := range p.localTypeNames {
			fmt.Fprintf(&b, "/local=%x", name)
		}
	}
	for _, msg := range log.Done() {
		fmt.Fprintf(&b, "/msg=%d,%d,%x", msg.ID, msg.Kind, msg.String(logger.OutputOptions{}, logger.TerminalInfo{}))
		for _, data := range append([]logger.MsgData{msg.Data}, msg.Notes...) {
			if l := data.Location; l != nil {
				fmt.Fprintf(&b, ":%d,%d,%d,%x,%x", l.Line, l.Column, l.Length, l.LineText, l.Suggestion)
			}
		}
	}
	return b.String()
}

func oracleTSTypes(out *bytes.Buffer) {
	line := 0
	debug, _ := strconv.Atoi(os.Getenv("ORACLE_TRANSCRIPT"))
	seen := make(map[string]bool)
	record := func(op string, flags, level int, input, encoded string) {
		key := fmt.Sprintf("%s\t%d\t%d\t%s", op, flags, level, encoded)
		if seen[key] {
			return
		}
		seen[key] = true
		line++
		transcript := tsTranscript(op, flags, level, input)
		if line == debug && os.Getenv("TS_TRANSCRIPT_OUT") != "" {
			if err := os.WriteFile(os.Getenv("TS_TRANSCRIPT_OUT"), []byte(transcript), 0644); err != nil {
				panic(err)
			}
		}
		h := fnv.New64a()
		h.Write([]byte(transcript))
		fmt.Fprintf(out, "%s\t%016x", key, h.Sum64())
		if line <= 100 && len(transcript) < 512 {
			fmt.Fprintf(out, "\t%s", transcript)
		}
		out.WriteByte('\n')
	}
	emit := func(op string, flags, level int, input string) {
		record(op, flags, level, input, fmt.Sprintf("%x", input))
	}
	for _, input := range []string{"", "x", "this", "if", "[a]", "[,,a,b, ...c,]", "[,,]", "[a,,b]", "[a", "[...{}]", "{x, y: z, ...rest}", "{1: this, 'y':[a], if: x}", "{...this}", "{...a:b}", "{if}", "{*}", "{1}", "{x:}", "{x y}", "{}", "{a:[{b:c}]}", "\xff", "/*! hi */ [a, /* b */ {x}] after"} {
		emit("binding", 0, 0, input)
	}
	for _, input := range []string{"", "()", "(this, ...a: any[])", "(a?, {x:y}, [,,z]: T, ...rest: U[])", "(a:)", "(a,,b)", "(a? b)", "(a: number,)", "(a: x | y, b?: T) => string", "(x: (y:T)=>Z)=>x is boolean", "(x | y) => x", "(x[]) => B", "(x:infer T extends X ? Y : Z) => asserts x", "(x: /* @jsx hi */ 'x') /* y */ => X", "(x: 001)/* y */ no", "(\n/*!hi*/ \\u0061: 'x'\n) !", "(a: /*"} {
		for _, op := range []string{"fn", "paren", "arrowArgs"} {
			emit(op, 0, 0, input)
			emit(op, 128, 0, input)
		}
	}
	for _, input := range []string{"extends Foo", "extends infer A", "extends X ? Y : Z", "extends X | Y", "extends (A & B) ? C : D", "extends (A", "extends \xff", "blah"} {
		for _, f := range []int{0, 8, 128, 136} {
			emit("infer", f, 0, input)
		}
	}
	for _, input := range []string{"", "0", "1e999", "0x123456789n", "'abc'", "-0", "-1n", "-x", "`hi`", "'\\ud800'", "'\xff'", "true", "false", "null", "void", "const: A", "this is boolean", "this\nis number", "& A & B | C", "| X", "!", "A.1", "A.if.x![]", "A\n!", "A\n[K]", "A[T[U]]", "A[", "A\nextends B ? C : D", "A extends B extends C ? D : E", "A extends B ? C : D extends E ? F : G", "infer T extends string ? infer U : never", "T extends infer X extends Z ? X : Y", "infer in T", "infer: X", "keyof: X", "keyof?", "keyof in T", "keyof typeof", "readonly T[]", "unique symbol", "unique foo", "abstract foo", "asserts x is boolean", "asserts this", "asserts\nx", "x is T", "function: T", "if?: T", "return", "(foo)", "((a)=>b)", "\xff", "\\u0075nique symbol"} {
		for f := 0; f < 16; f++ {
			emit("type", f, 0, input)
		}
		emit("return", 0, 0, input)
	}
	for _, level := range []int{0, 8, 9, 10, 11, 12, 18} {
		for _, input := range []string{"A | B", "A & B", "A & B | C & D", "A | B | C", "A & B & C", "keyof A & B", "T extends X ? U : V"} {
			emit("type", 0, level, input)
		}
	}
	for _, input := range []string{
		"typeof x", "typeof null", "typeof x.if.#y", "typeof x.#y.z[U]", "typeof [", "typeof x.!", "typeof import('fs').T", "typeof import", "import('fs')", "import('f', { assert: {type:'json'} },)", "import(123)", "import('f',)", "import('f', {},,)", "import('f', {}", "abstract new () => {}", "new () => Foo", "new (z: string) => number",
		"[]", "[a, b,]", "[a,,b]", "[foo: A, second?: B, ...args: readonly T[]]", "[foo?: T?,]", "[A?, ...B[]]", "[const: number]", "[const?: number]", "[keyof: X,infer?: Y,unique: Z]", "[typeof: number, import?: X, new: Y, function: T]", "[function?: T, if?: T]", "[this: T]", "[...]", "[foo:", "[foo bar]", "[T extends infer S extends U ? S : V]", "`a${A | B}c${D}e`", "`${`x${T}`}`", "`a${T`", "`a${}`", "`x${T}", "T extends [infer X extends S ? X : Y] ? U : V",
	} {
		emit("type", 0, 0, input)
	}
	for _, input := range []string{"", "{}", "{x}", "{x:}", "{,}", "{: T}", "{!!}", "{x!: T; y?: U, z: V,}", "{'x':T, 1:Y}", "{[key:string]:number}", "{[Symbol.iterator](): T}", "{ [K in keyof T as `get-${K}`]+?: T[K] }", "{-readonly [K in keyof T]-?: T[K]}", "{+readonly [infer in Bar]:number}", "{[keyof: string]:number}", "{[x in T as]:Y}", "{[foo}", "{(): asserts x is T; new (this: A): B}", "{foo(a: string); bar?: T}", "{a: X b: Y}", "{a: X\n b: Y}", "{x: number\nextends: boolean}", "{['x']: string\n['y']: string}", "{(a) \n(b)}", "{x:A, ;}", "{x: { x: [true, false] }}", "{ [1 + 2]: T }"} {
		emit("object", 0, 0, input)
		emit("type", 0, 0, input)
	}
	for _, input := range []string{"", "x", "<>", "<,", "<T>", "<T,U>", "<T,>", "<T,,>", "<T extends number>", "<T extends>", "<T = >", "<T = void>", "<T extends F<G> = H<I<J>>>", "<T, U extends F<Z>, V>", "<T extends X ? Y : Z>", "<T extends A extends B ? C : D>", "<in>", "<in T>", "<in in T>", "<out>", "<out T>", "<out out>", "<out out, T>", "<out out = T>", "<out out extends T>", "<out out in T>", "<out out T>", "<out in T>", "<in out T>", "<const>", "<const T>", "<const const T>", "<const in out T>", "<out const T>", "<in const T>", "<const T, in U, out V>", "<\\u006fut T>", "<T extends <U>()=>V>", "<T = <U>()=>V>", "<T>>", "<T>=", "<T>>=", "<T>>>=", "<T /*", "<\xff>"} {
		for f := 0; f < 8; f++ {
			emit("params", f, 0, input)
		}
	}
	for _, input := range []string{"", "x", "<>", "<x,>", "<x,y>", "<=x>", "<<=T>", "<<T>()=>A>", "<T>foo-bar", "<T>/>", "<T>=", "<T>>", "<T>>>", "<T>>=", "<T>>>=", "<Array<number>>()", "<Array<Array<number>>>()", "<Array<number>>=", "<A<B<C>>>=", "<Z=>", "<X, Y extends Z ? A:B>", "<x", "<x \xff>", "<T>\nfoo", "<T><", "<T>\"q\""} {
		for f := 0; f < 4; f++ {
			emit("args", f, 0, input)
		}
	}
	for _, input := range []string{"Foo<T>", "Foo\n<T>", "new <T>() => Foo<T>", "<const T>(a:T) => T[]", "abstract new <T>(x: T) => T", "typeof x.y<T>", "typeof x.#y\n<T>", "X.Y<Z>", "X.Y\n<T>", "Foo<<T>() => T>", "T<U<V<W>>>=", "{ <A extends B>(): c.d \n <E extends F>(): g.h }", "{ get?<const T>(key:T):T }", "{ ()<T> }", "{new <T>(x:T): T}"} {
		emit("type", 0, 0, input)
	}
	for _, name := range strings.Fields("unique abstract asserts keyof readonly any never unknown undefined object number string boolean bigint symbol infer foo") {
		for _, suffix := range []string{"<T>", "\n<T>", ".x<T>", " is X", "?: X"} {
			emit("type", 0, 0, name+suffix)
		}
	}
	for _, token := range append(strings.Fields("( < > + - >= >> >>= >>> >>>= in ?? || && | ^ & == != === !== <= instanceof << * / % ** as satisfies ~ ! delete typeof void ++ -- #priv @ await yield this super null true false 0 10n 'x' [ { function class new /= foo import . , ; : } ] ) return = => if ?. ... ? !="),
		"", "`x`", "`x${Y}`", "import(", "import<", "import.", "import x", "import /*", "import \xff", "\\u0061s", "\\u0061wait", "\\u0079ield", "/* @jsx h */ foo") {
		for _, gap := range []string{" ", "\n"} {
			for _, f := range []int{0, 1, 2, 4, 7} {
				emit("pred", f, 0, "x"+gap+token)
			}
			for _, f := range []int{0, 1, 128} {
				emit("tryArgs", f, 0, "<T>"+gap+token)
			}
		}
	}
	for _, input := range []string{"", "(", "X", "<T>", "<T,>", "<T,>(", "<const T>()", "<T=U>(", "<T extends = >(", "<T extends>", "<T extends />", "<T extends A>(", "<T extends A<Y>>()", "<T extends \xff", "<T /*", "<in T>(", "<out T>foo", "<T>>", "<T>=", "<T>>>", "<<T>()=>R>", "<123>", "<A<infer U extends X> >()", "<const >", "<const /**/ X />", "/*! before */ < /*! after */ T, U>(", "/* @jsx h */ <\n/* @jsx x */ '\\x61'\n> foo", "<(a: infer X extends T) => T> what", "<(a: 0x1) => string> +", "<{[K in keyof T]: T[K]}>()", "<T extends (x: T) => U>()"} {
		for _, op := range []string{"tryArgs", "tryParams", "jsx"} {
			emit(op, 0, 0, input)
			emit(op, 128, 0, input)
		}
	}
	for _, input := range []string{"", ":", ": (x: any) => {} => {}", ": (() => {}) => {}", ": () => {} => {}", ": (y) => {} => {}", ": (y[]) => {}", ": (a | b) => {}", ": (y) => {}", ": (y) => {return 0}", ": asserts y is (y) => {}", ": asserts x is T => x", ": X\n=> y", ": Foo<Bar<Baz>> => z", ": (a: <T>() => T) => T => 1", ": T /* @jsx foo */ !", ": T extends U ? X : Y => z", ": T /*"} {
		emit("tryReturn", 0, 0, input)
		emit("tryReturn", 128, 0, input)
	}
	// A valid ternary with a second colon needs parseArrowBody from js_parser.go.
	for _, input := range []string{"", ":", ": \xff", ": (x", ": T => z", ": T => {return 1}", ": X Y", ": A<Y> =>", ": asserts x is T => x;"} {
		emit("ternary", 0, 0, input)
	}
	for _, input := range []string{"", "if {}", "A", "A<> {}", "A<B> {}", "A<in T, out U> extends B<T>, C implements X, Y<U> {foo(x:T):U}", "A implements X {}", "A extends {} {}", "A extends B, {}", "A<const T> {}", "A<T extends Foo<X>=Y> {}", "A<,", "A {}", "A<out out> {x?:T};", "A extends B {", "A extends B implements C, D {readonly [x: string]: T}", "\\u0061 extends X {}", "名 {}", "A \xff"} {
		for _, f := range []int{0, 1} {
			emit("interface", f, 0, input)
		}
	}
	for _, input := range []string{"", "X", "X =", "X = 1; trailing", "X = 1\nnext", "X = 1 next", "X = 1}", "X<T> = {[K in keyof T]:T[K]};", "X<> = T", "X<in T, out U> = T | U", "X<const T> = T", "X<out out T> = X", "X extends T = Y", "X<T>=Y", "X<T>==Y", "X<T>=>Y", "\\u0058 = unique symbol", "💩 = T", "π = number", "X\xff", "X = \xff", "X = T /*", "*", "* nope"} {
		for f := 0; f < 4; f++ {
			emit("alias", f, 0, input)
		}
	}
	for _, input := range []string{
		"/*! old */ < /* @jsx x */ T /* @jsxFrag f */ > /* @jsxRuntime classic */ name",
		"/* @jsx h */ < /* @jsxImportSource foo */ A<X> > /* @__PURE__ */ foo",
		"< /* @__KEY__ */ '\\x61' > // # sourceMappingURL=x\n('b')",
		"<(x: [const: A]) => X> Z", "<infer T extends (x: number) => U> Z",
		"<T> /* @__NO_SIDE_EFFECTS__ */ `a`", "<T> import /*",
		"<T> import /* @jsx x */ .", "/*! old */ < /*! new */ (a: X)=>T> +", "<T>\n\xff", "<T> /*",
		"<T>\n'\\ud800'", "'foo\\x20bar' /* @jsx foo */ '\\ud800'", "'x'\n\\u0061", "#!hashbang\n<T>(", "<\n// # sourceMappingURL=a\n T>\nfoo",
	} {
		for _, op := range []string{"tryArgs", "tryParams", "jsx", "tryReturn", "arrowArgs", "infer"} {
			emit(op, 0, 0, input)
			emit(op, 128, 0, input)
		}
	}
	tsTestCorpus(emit)
	// Encode deep inputs as N*prefix,center,suffix, with the two sides repeated N times.
	for _, c := range [][4]string{
		{"binding", "[", "x", "]"}, {"binding", "{x:", "y", "}"}, {"binding", "[", "x", ""},
		{"type", "[", "X", "]"}, {"type", "(", "T", ")"}, {"type", "A<", "T", ">"},
		{"type", "{x:", "T", "}"}, {"type", "readonly ", "T", ""}, {"type", "T[", "U", "]"},
		{"type", "() => ", "T", ""}, {"type", "(x:", "T", ") => T"}, {"type", "A extends B ? C : ", "D", ""},
		{"type", "`x${", "T", "}`"}, {"type", "<T extends ", "U", ">() => T"},
		{"type", "A<", "T", ""}, {"type", "(", "X", ""}, {"type", "[", "! ", "]"},
		{"type", "F<[{x:", "T", "}]>"}, {"type", "T | ", "U", ""}, {"type", "T & ", "U", ""},
		{"type", "", "1", "0"},
	} {
		const depth = 10000
		input := strings.Repeat(c[1], depth) + c[2] + strings.Repeat(c[3], depth)
		record(c[0], 0, 0, input, fmt.Sprintf("%d*%x,%x,%x", depth, c[1], c[2], c[3]))
	}
}
