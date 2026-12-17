package js_parser

import (
	goast "go/ast"
	goparser "go/parser"
	gotoken "go/token"
	"regexp"
	"strconv"
	"strings"
)

// Read the source argument, including concatenated literals, of every test
// helper call. Don't accidentally use the expected output or diagnostics.
func tsTestString(e goast.Expr) string {
	switch e := e.(type) {
	case *goast.BasicLit:
		if e.Kind == gotoken.STRING {
			value, err := strconv.Unquote(e.Value)
			if err != nil {
				panic(err)
			}
			return value
		}
	case *goast.BinaryExpr:
		if e.Op == gotoken.ADD {
			return tsTestString(e.X) + tsTestString(e.Y)
		}
	case *goast.ParenExpr:
		return tsTestString(e.X)
	}
	panic("non-literal input in ts_parser_test.go")
}

func tsTestCorpus(emit func(string, int, int, string)) {
	f, err := goparser.ParseFile(gotoken.NewFileSet(), "ts_parser_test.go", nil, 0)
	if err != nil {
		panic(err)
	}
	// Keep the suffix intact. The token where the skipper stops matters too,
	// especially for comparisons, casts, and ternaries that aren't really types.
	sites := regexp.MustCompile(`[:<]|\b(?:as|satisfies|type|interface)\b`)
	aliases := regexp.MustCompile(`\btype\s+[$\w]+\s*=`)
	for _, decl := range f.Decls {
		fn, ok := decl.(*goast.FuncDecl)
		if !ok || !strings.HasPrefix(fn.Name.Name, "Test") {
			continue
		}
		goast.Inspect(fn.Body, func(n goast.Node) bool {
			call, ok := n.(*goast.CallExpr)
			if !ok {
				return true
			}
			id, ok := call.Fun.(*goast.Ident)
			if !ok || !strings.HasPrefix(id.Name, "expect") {
				return true
			}
			arg := 1
			if strings.Contains(id.Name, "Target") || strings.Contains(id.Name, "WithUnsupportedFeatures") {
				arg = 2
			}
			source := tsTestString(call.Args[arg])
			for _, m := range sites.FindAllStringIndex(source, -1) {
				suffix := source[m[1]:]
				switch source[m[0]:m[1]] {
				case "type":
					// Named export clauses and star exports call the statement parser.
					// Only enter the type alias path here.
					emit("alias", 1, 0, suffix)
				case "interface":
					emit("interface", 1, 0, suffix)
				case "<":
					emit("type", 0, 0, suffix)
					emit("tryArgs", 0, 0, source[m[0]:])
					emit("tryParams", 0, 0, source[m[0]:])
				case ":":
					emit("type", 0, 0, suffix)
					emit("tryReturn", 0, 0, source[m[0]:])
				default:
					emit("type", 0, 0, suffix)
				}
			}
			for _, m := range aliases.FindAllStringIndex(source, -1) {
				emit("type", 0, 0, source[m[1]:])
			}
			return false
		})
	}
}
