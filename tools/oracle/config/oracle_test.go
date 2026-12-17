// Run with tools/run_oracle.sh config. Exercise the real, pinned Go package
// (including its unexported globals table) and record the inputs and results.
package config

import (
	"bufio"
	"fmt"
	"io"
	"math"
	"math/rand"
	"os"
	"sort"
	"strings"
	"testing"

	"github.com/evanw/esbuild/internal/ast"
	"github.com/evanw/esbuild/internal/compat"
	"github.com/evanw/esbuild/internal/js_ast"
	"github.com/evanw/esbuild/internal/logger"
)

func TestZZOracle(t *testing.T) {
	f, err := os.Create(os.Getenv("ORACLE_OUT"))
	if err != nil {
		t.Fatal(err)
	}
	w := bufio.NewWriter(f)
	settings(w)
	loaders(w)
	templates(w)
	plugins(w)
	formatting(w)
	defines(w)
	if err := w.Flush(); err != nil {
		t.Fatal(err)
	}
	if err := f.Close(); err != nil {
		t.Fatal(err)
	}
}

func tsText(c TSConfig) string {
	return fmt.Sprintf("%d%d%d%d%d%d", c.ExperimentalDecorators, c.ImportsNotUsedAsValues,
		c.PreserveValueImports, c.Target, c.UseDefineForClassFields, c.VerbatimModuleSyntax)
}

func ts(n int) TSConfig {
	return TSConfig{
		ExperimentalDecorators:  MaybeBool(n % 3),
		ImportsNotUsedAsValues:  TSImportsNotUsedAsValues(n / 3 % 4),
		PreserveValueImports:    MaybeBool(n / 12 % 3),
		Target:                  TSTarget(n / 36 % 3),
		UseDefineForClassFields: MaybeBool(n / 108 % 3),
		VerbatimModuleSyntax:    MaybeBool(n / 324 % 3),
	}
}

func partsText(parts []string) string {
	if parts == nil {
		return "-"
	}
	return strings.Join(parts, ".")
}

func strText(s *string) string {
	if s == nil {
		return "-"
	}
	return *s
}

func jsxText(c TSConfigJSX) string {
	return fmt.Sprintf("%d,%s,%s,%s", c.JSX, partsText(c.JSXFactory), partsText(c.JSXFragmentFactory), strText(c.JSXImportSource))
}

func settings(w io.Writer) {
	r := rand.New(rand.NewSource(23))
	const size = 3 * 4 * 3 * 3 * 3 * 3
	// Visit every possible TSConfig as both the base and the derived config.
	for i := 0; i < size; i++ {
		for _, base := range []TSConfig{{}, ts(i), ts(r.Intn(size))} {
			c := ts(i)
			before := tsText(c)
			c.ApplyExtendedConfig(base)
			fmt.Fprintf(w, "ts\t%s\t%s\t%s\t%d\n", before, tsText(base), tsText(c), c.UnusedImportFlags())
		}
	}
	parts := [][]string{nil, {}, {"h"}, {"React", "createElement"}, {"a", "λ", "f"}}
	empty, name, custom := "", "react", "@scope/名字"
	sources := []*string{nil, &empty, &name, &custom}
	jsx := func(mode TSJSX) TSConfigJSX {
		return TSConfigJSX{JSX: mode, JSXFactory: parts[r.Intn(len(parts))], JSXFragmentFactory: parts[r.Intn(len(parts))], JSXImportSource: sources[r.Intn(len(sources))]}
	}
	for i := 0; i < 36*64; i++ {
		c, base := jsx(TSJSX(i%6)), jsx(TSJSX(i/6%6))
		before := jsxText(c)
		c.ApplyExtendedConfig(base)
		bits := i / 36
		opts := JSXOptions{
			Factory: DefineExpr{Parts: []string{"old", "f"}}, Fragment: DefineExpr{Parts: []string{"old", "g"}},
			ImportSource: "old", Parse: bits&1 != 0, Preserve: bits&2 != 0, AutomaticRuntime: bits&4 != 0,
			Development: bits&8 != 0, SideEffects: bits&16 != 0,
		}
		if bits&32 != 0 {
			opts.Factory = DefineExpr{InjectedDefineIndex: ast.MakeIndex32(17)}
			opts.Fragment = DefineExpr{Constant: &js_ast.ENull{}}
		}
		c.ApplyTo(&opts)
		fmt.Fprintf(w, "jsx\t%s\t%s\t%d\t%s\t%s\t%s\t%s\t%t\t%t\t%t\t%t\t%t\t%d\t%t\n", before, jsxText(base), bits,
			jsxText(c), partsText(opts.Factory.Parts), partsText(opts.Fragment.Parts), opts.ImportSource,
			opts.Parse, opts.Preserve, opts.AutomaticRuntime, opts.Development, opts.SideEffects,
			opts.Factory.InjectedDefineIndex.GetIndex(), opts.Fragment.Constant != nil)
	}
	for m := ModePassThrough; m <= ModeBundle; m++ {
		for f := FormatPreserve; f <= FormatESModule; f++ {
			fmt.Fprintf(w, "format\t%d\t%d\t%s\t%t\t%t\n", m, f, f.String(), f.KeepESMImportExportSyntax(), ShouldCallRuntimeRequire(m, f))
		}
	}
	for lc := LegalCommentsInline; lc <= LegalCommentsExternalWithoutComment; lc++ {
		fmt.Fprintf(w, "legal\t%d\t%t\n", lc, lc.HasExternalFile())
	}
	for i := 0; i < 4; i++ {
		var e ExternalMatchers
		if i&1 != 0 {
			e.Exact = map[string]bool{"": false}
		}
		if i&2 != 0 {
			e.Patterns = []WildcardPattern{{}}
		}
		fmt.Fprintf(w, "external\t%d\t%t\n", i, e.HasMatchers())
	}
	var flag *CancelFlag
	fmt.Fprintf(w, "cancel\t%t", flag.DidCancel())
	flag = &CancelFlag{}
	fmt.Fprintf(w, "\t%t", flag.DidCancel())
	for i := 0; i < 2; i++ {
		flag.Cancel()
		fmt.Fprintf(w, "\t%t", flag.DidCancel())
	}
	fmt.Fprintln(w)
}

func loaders(w io.Writer) {
	for l := LoaderNone; l <= LoaderTSX; l++ {
		fmt.Fprintf(w, "loader\t%d\t%s\t%t\t%t\t%t\n", l, LoaderToString[l], l.IsTypeScript(), l.IsCSS(), l.CanHaveSourceMap())
	}
	r := rand.New(rand.NewSource(42))
	names := []string{"", "file", ".", "..", "file.", "..css", ".js", "a.module.css", "a.b.module.css", "a..x", ".abc.TS", "中.λ", "a\x00.js", strings.Repeat("x.", 4096) + "css"}
	suffixes := []string{"", ".", ".css", ".module.css", ".b.module.css", ".x", "..x", ".ts", ".js", ".λ", ".TS"}
	for i := 0; i < 1200; i++ {
		base := names[i%len(names)]
		if i >= len(names) {
			base = "file"
			for n := r.Intn(8); n > 0; n-- {
				base += suffixes[r.Intn(len(suffixes))]
			}
		}
		ext := map[string]Loader{}
		var entries []string
		for _, suffix := range suffixes {
			if i < len(names) || r.Intn(2) == 0 {
				l := Loader(r.Intn(len(LoaderToString)))
				ext[suffix] = l
				entries = append(entries, fmt.Sprintf("%s:%d", suffix, l))
			}
		}
		fmt.Fprintf(w, "extension\t%x\t%s\t%d\n", base, strings.Join(entries, ","), LoaderFromFileExtension(ext, base))
	}
}

func templateText(t []PathTemplate) string {
	var entries []string
	for _, part := range t {
		entries = append(entries, fmt.Sprintf("%d:%x", part.Placeholder, part.Data))
	}
	return strings.Join(entries, ",")
}

func templates(w io.Writer) {
	r := rand.New(rand.NewSource(29))
	values := []string{"", "", "assets/", ".", "-", "[hash]", "猫", "a/b", "a\x00b", "\r\n\t", "😄"}
	value := func() string { return values[r.Intn(len(values))] }
	for i := 0; i < 1600; i++ {
		var t []PathTemplate
		n := r.Intn(12)
		if i < 96 {
			n = i / 16
		}
		for j := 0; j < n; j++ {
			ph := PathPlaceholder(r.Intn(5))
			if i < 96 {
				ph = PathPlaceholder(j)
			}
			t = append(t, PathTemplate{Data: value(), Placeholder: ph})
		}
		var p PathPlaceholders
		for j, ptr := range []**string{&p.Dir, &p.Name, &p.Hash, &p.Ext} {
			if i&(1<<j) != 0 {
				s := value()
				*ptr = &s
			}
		}
		fmt.Fprintf(w, "template\t%s", templateText(t))
		for ph := NoPlaceholder; ph <= ExtPlaceholder; ph++ {
			if s := p.Get(ph); s != nil {
				fmt.Fprintf(w, "\t%x", *s)
			} else {
				fmt.Fprint(w, "\t-")
			}
		}
		result := SubstituteTemplate(t, p)
		mask := 0
		for ph := NoPlaceholder; ph <= ExtPlaceholder; ph++ {
			if HasPlaceholder(t, ph) {
				mask |= 1 << ph
			}
		}
		sameStorage := len(t) == 0 || &result[0] == &t[0]
		fmt.Fprintf(w, "\t%d\t%x\t%s\t%x\t%t\n", mask, TemplateToString(t), templateText(result), TemplateToString(result), sameStorage)
	}
}

func plugins(w io.Writer) {
	for _, pattern := range []string{"", "[", "(?=x)", "(?<", "(x)\\1", "[\"\n", "a\xffb", "\\", ".*", "^$", "\\.js$", "^@/", "猫", "(?i)^foo$"} {
		for _, kind := range []string{"OnResolve", "OnLoad", "a\n\"\t\\\u2028"} {
			for _, name := range []string{"", "πlugin]"} {
				re, err := CompileFilterForPlugin(name, kind, pattern)
				if err != nil {
					fmt.Fprintf(w, "invalid\t%x\t%x\t%x\t%x\n", name, kind, pattern, err.Error())
					continue
				}
				for _, ns := range []string{"", "file", "custom"} {
					for _, pathNS := range []string{"", "file", "custom"} {
						for _, path := range []string{"", "foo", "Foo", "a.js", "a.jsx", "@/猫.js", "猫", "a.js\n"} {
							p := logger.Path{Text: path, Namespace: pathNS, IgnoredSuffix: ".js"}
							fmt.Fprintf(w, "filter\t%x\t%x\t%x\t%s\t%s\t%x\t%t\n", name, kind, pattern, ns, pathNS, path, PluginAppliesToPath(p, re, ns))
						}
					}
				}
			}
		}
	}
}

func formatting(w io.Writer) {
	r := rand.New(rand.NewSource(137))
	masks := []uint64{0, 1, ^uint64(0)}
	for i := 0; i < 64; i++ {
		masks = append(masks, 1<<i, r.Uint64())
	}
	for _, mask := range masks {
		for _, env := range []string{"", "esnext", "chrome80, safari13", "\"猫\" \n \x00%"} {
			fmt.Fprintf(w, "env\t%x\t%d\t%x\n", env, mask, PrettyPrintTargetEnvironment(env, compat.JSFeature(mask)))
		}
	}
	inputs := []string{"", " \n ", "\t\r\n x \v\f ", "%s \x00 \xfe\n\xed\xa0\x80", "  \"λ \u00a0 猫\" : [ ] \n", strings.Repeat("\n ", 16384)}
	for i := 0; i < 300; i++ {
		buf := make([]byte, r.Intn(100))
		for j := range buf {
			buf[j] = []byte{' ', '\n', '\t', '\r', byte(r.Intn(256))}[r.Intn(5)]
		}
		inputs = append(inputs, string(buf))
	}
	for _, input := range inputs {
		for _, mf := range []MetafileFormat{UnminifiedMetafile, MinifiedMetafile} {
			fmt.Fprintf(w, "whitespace\t%x\t%x\t%d\n", input, mf.MaybeRemoveWhitespace(input), mf)
		}
	}
}

// Record all of DefineData, including whether a missing expression clears an
// earlier replacement. Keep float payloads and UTF-16 units intact.
func defineText(d DefineData) string {
	key := partsText(d.KeyParts)
	expr := "-"
	if e := d.DefineExpr; e != nil {
		switch c := e.Constant.(type) {
		case *js_ast.EUndefined:
			expr = "undefined"
		case *js_ast.ENull:
			expr = "null"
		case *js_ast.EBoolean:
			expr = fmt.Sprint(c.Value)
		case *js_ast.ENumber:
			expr = fmt.Sprintf("n%016x", math.Float64bits(c.Value))
		case *js_ast.EBigInt:
			expr = "b" + c.Value
		case *js_ast.EString:
			expr = "s"
			for _, unit := range c.Value {
				expr += fmt.Sprintf("%04x", unit)
			}
		case nil:
			if e.InjectedDefineIndex.IsValid() {
				expr = fmt.Sprintf("i%d", e.InjectedDefineIndex.GetIndex())
			} else {
				expr = "p" + partsText(e.Parts)
			}
		default:
			panic("unexpected constant")
		}
	}
	return fmt.Sprintf("%s:%d:%s", key, d.Flags, expr)
}

func listText(ds []DefineData) string {
	var entries []string
	for _, d := range ds {
		entries = append(entries, defineText(d))
	}
	return strings.Join(entries, "|")
}

func bucket(result ProcessedDefines, key string) string {
	if key[0] == 'I' {
		return defineText(result.IdentifierDefines[key[1:]])
	}
	return listText(result.DotDefines[key[1:]])
}

func randomExpr(r *rand.Rand) *DefineExpr {
	switch r.Intn(12) {
	case 0, 1:
		return nil
	case 2:
		return &DefineExpr{Constant: js_ast.EUndefinedShared}
	case 3:
		return &DefineExpr{Constant: &js_ast.ENull{}}
	case 4:
		return &DefineExpr{Constant: &js_ast.EBoolean{Value: r.Intn(2) == 0}}
	case 5:
		return &DefineExpr{Constant: &js_ast.ENumber{Value: math.Float64frombits(r.Uint64())}}
	case 6:
		return &DefineExpr{Constant: &js_ast.EBigInt{Value: "9999999999999999999999999"}}
	case 7:
		return &DefineExpr{Constant: &js_ast.EString{Value: []uint16{0, 0xd800, uint16(r.Uint32())}}}
	case 8:
		return &DefineExpr{InjectedDefineIndex: ast.MakeIndex32([]uint32{0, 0xfffffffe, r.Uint32()}[r.Intn(3)])}
	case 9:
		return &DefineExpr{}
	default:
		return &DefineExpr{Parts: []string{"process", "env", fmt.Sprintf("x%d", r.Intn(10))}}
	}
}

func defines(w io.Writer) {
	// Zero parts is a caller error. A single empty part is a valid map key.
	func() {
		defer func() { fmt.Fprintf(w, "emptyKeyParts\t%t\n", recover() != nil) }()
		ProcessDefines([]DefineData{{}})
	}()
	for _, parts := range knownGlobals {
		fmt.Fprintf(w, "known\t%s\n", partsText(parts))
	}
	for i := 0; i < 256; i++ {
		flags := DefineFlags(i)
		var bits [32]byte
		for mask := 0; mask < 256; mask++ {
			if flags.Has(DefineFlags(mask)) {
				bits[mask/8] |= 1 << (mask % 8)
			}
		}
		fmt.Fprintf(w, "flags\t%d\t%x\t%t\t%t\t%t\t%t\n", i, bits, flags.Has(CanBeRemovedIfUnused),
			flags.Has(CallCanBeUnwrappedIfUnused), flags.Has(MethodCallsMustBeReplacedWithUndefined), flags.Has(IsSymbolInstance))
	}
	globals := ProcessDefines(nil)
	var keys []string
	for k := range globals.IdentifierDefines {
		keys = append(keys, "I"+k)
	}
	for k := range globals.DotDefines {
		keys = append(keys, "D"+k)
	}
	sort.Strings(keys)
	for _, key := range keys {
		fmt.Fprintf(w, "global\t%s\t%s\n", key, bucket(globals, key))
	}

	r := rand.New(rand.NewSource(143))
	names := []string{"undefined", "NaN", "Infinity", "Object", "console", "Math", "console.log", "log", "Symbol.iterator",
		"Object.prototype.toString", "a.b", "a.b.c", "a.c", "a.b.d", "x.b.c", "x.y.c", "x.log", "Array.from", "Map.from",
		"process.env.NODE_ENV", "process.env.DEBUG", "import.meta", "import.meta.env", "env", "x", "π.猫", "", ".", "a..c"}
	for i := 0; i < 1024; i++ {
		var input []DefineData
		touched := map[string]bool{}
		for j, n := 0, 4+r.Intn(16); j < n; j++ {
			parts := strings.Split(names[r.Intn(len(names))], ".")
			switch {
			case j == 0:
				parts = knownGlobals[i%len(knownGlobals)]
			case j == 1:
				parts = strings.Split(names[i%len(names)], ".")
			case j == 2 || r.Intn(4) == 0:
				parts = input[r.Intn(j)].KeyParts
			}
			d := DefineData{KeyParts: parts, Flags: DefineFlags(r.Intn(256)), DefineExpr: randomExpr(r)}
			input = append(input, d)
			if len(parts) == 1 {
				touched["I"+parts[0]] = true
			} else {
				touched["D"+parts[len(parts)-1]] = true
			}
		}
		result := ProcessDefines(input)
		// Store the complete ordered contents of every affected bucket. The
		// others are identical to the "global" records emitted above.
		keys = keys[:0]
		for key := range touched {
			keys = append(keys, key)
		}
		sort.Strings(keys)
		fmt.Fprintf(w, "defines\t%s\t%d\t%d", listText(input), len(result.IdentifierDefines), len(result.DotDefines))
		for _, key := range keys {
			fmt.Fprintf(w, "\t%s=%s", key, bucket(result, key))
		}
		fmt.Fprintln(w)
	}
}
