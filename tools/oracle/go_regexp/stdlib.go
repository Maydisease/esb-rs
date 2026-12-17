// Copyright 2011 The Go Authors. All rights reserved.
// Use of this source code is governed by a BSD-style
// license that can be found in the LICENSE file.

package main

import (
	"bufio"
	"fmt"
	"go/ast"
	"go/parser"
	"go/token"
	"os"
	"path/filepath"
	"regexp"
	"regexp/syntax"
	"runtime"
	"strconv"
	"strings"
	"unicode/utf8"
)

// Read the tables directly from the same Go distribution that runs the
// oracle. Only the pattern (and, for matching, the text) is needed.
// The golden file itself is self-contained and needs no Go installation.
func goFile(name string) string {
	return filepath.Join(runtime.GOROOT(), "src", "regexp", name)
}

func vectors(filename string, visit func(name string, elems []ast.Expr)) {
	f, err := parser.ParseFile(token.NewFileSet(), goFile(filename), nil, 0)
	if err != nil {
		panic(err)
	}
	for _, d := range f.Decls {
		decl, ok := d.(*ast.GenDecl)
		if !ok || decl.Tok != token.VAR {
			continue
		}
		for _, spec := range decl.Specs {
			v := spec.(*ast.ValueSpec)
			if len(v.Values) == 1 {
				if table, ok := v.Values[0].(*ast.CompositeLit); ok {
					for _, row := range table.Elts {
						cols := []ast.Expr{row}
						if r, ok := row.(*ast.CompositeLit); ok {
							cols = r.Elts
						}
						visit(v.Names[0].Name, cols)
					}
				}
			}
		}
	}
}

// Test tables use string literals, concatenation, and strings.Repeat.
func value(e ast.Expr) string {
	switch x := e.(type) {
	case *ast.BasicLit:
		s, err := strconv.Unquote(x.Value)
		if err != nil {
			panic(err)
		}
		return s
	case *ast.BinaryExpr:
		if x.Op == token.ADD {
			return value(x.X) + value(x.Y)
		}
	case *ast.CallExpr:
		if x.Fun.(*ast.SelectorExpr).Sel.Name == "Repeat" {
			return strings.Repeat(value(x.Args[0]), count(x.Args[1]))
		}
	}
	panic(fmt.Sprintf("unexpected test expression: %T", e))
}

func count(e ast.Expr) int {
	if x, ok := e.(*ast.BinaryExpr); ok && x.Op == token.SHL {
		return count(x.X) << uint(count(x.Y))
	}
	n, err := strconv.Atoi(e.(*ast.BasicLit).Value)
	if err != nil {
		panic(err)
	}
	return n
}

func stdlib() {
	vectors("syntax/parse_test.go", func(name string, cols []ast.Expr) {
		switch name {
		case "parseTests", "foldcaseTests", "literalTests", "matchnlTests", "nomatchnlTests":
			pattern := value(cols[0])
			switch name {
			case "parseTests", "matchnlTests":
				// MatchNL and multiline ^$ in syntax.testFlags.
				pattern = "(?ms)" + pattern
			case "foldcaseTests":
				pattern = "(?i)" + pattern
			case "literalTests":
				pattern = regexp.QuoteMeta(pattern)
			case "nomatchnlTests":
				// ClassNL is always on in regexp.Compile. Include the newline
				// in the negative class for this POSIX-mode test.
				pattern = strings.ReplaceAll(pattern, "[^a]", `[^a\n]`)
			}
			check(name, pattern)
			if lit, ok := cols[1].(*ast.BasicLit); ok && value(lit) == "" {
				return // For the large tests, success is all we care about.
			}
			re, err := syntax.Parse(pattern, syntax.Perl)
			if err != nil {
				panic(err)
			}
			fmt.Fprintf(out, "dump\t%s\t%s\n", h(pattern), h(dump(re)))
			// TestToStringEquivalentParse also reparses the string form.
			if s := re.String(); s != pattern {
				check("roundtrip", s)
			}
		case "invalidRegexps", "onlyPOSIX", "onlyPerl", "stringTests":
			// Note: Invalid pattern bytes cannot be passed to compile(&str).
			// The match corpus does include invalid bytes in the haystack.
			if s := value(cols[0]); utf8.ValidString(s) {
				check(name, s)
			}
		}
	})
	for _, file := range []string{"all_test.go", "find_test.go", "onepass_test.go", "syntax/prog_test.go", "syntax/simplify_test.go"} {
		vectors(file, func(name string, cols []ast.Expr) {
			switch name {
			case "goodRe", "badRe", "minInputLenTests", "onePassTests", "compileTests":
				check(name, value(cols[0]))
			case "findTests", "onePassTests1":
				check(name, value(cols[0]), value(cols[1]))
			case "simplifyTests":
				check(name, "(?ms)"+value(cols[0]))
				check(name, value(cols[1]))
			}
		})
	}
	check("parseAndCompile", "a$", "a\nb")
	check("parseAndCompile", "(?m)a$", "a\nb")
	check("onePassCutoff", `^x{1,1000}y{1,1000}$`, "xy", "y", "x")
	re2Search()
}

// TestRE2Search from regexp/exec_test.go includes both ordinary and
// full-string searches. Ask Go, including for the cases where RE2 and
// Go disagree about byte positions inside non-ASCII characters.
func re2Search() {
	f, err := os.Open(goFile("testdata/re2-search.txt"))
	if err != nil {
		panic(err)
	}
	defer f.Close()
	scanner := bufio.NewScanner(f)
	var inputs []string
	inStrings := false
	for scanner.Scan() {
		line := scanner.Text()
		switch {
		case line == "strings":
			inputs = nil
			inStrings = true
		case line == "regexps":
			inStrings = false
		case strings.HasPrefix(line, "\""):
			q, err := strconv.Unquote(line)
			if err != nil {
				panic(err)
			}
			if inStrings {
				inputs = append(inputs, q)
			} else {
				check("re2", q, inputs...)
				check("re2-full", `\A(?:`+q+`)\z`, inputs...)
			}
		}
	}
	if err := scanner.Err(); err != nil {
		panic(err)
	}
}
