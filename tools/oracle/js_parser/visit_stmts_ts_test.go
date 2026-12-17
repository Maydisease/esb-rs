package js_parser

import (
	"encoding/json"
	"fmt"
	"os"
	"os/exec"
	"path/filepath"
	"strings"
	"testing"
)

// These two routines in ts_parser.go consume the results of the statement
// visitor. Stop at their inputs so we can compare the actual assignments,
// nested statements, namespace maps and use counts before closure generation.
// The Go tool's overlay changes only the child build, never the checkout.
func visitStmtsBeforeTSClosures(emit func(string, string, string, string)) {
	dir, err := os.MkdirTemp("", "esbuild-visit-stmts-")
	if err != nil {
		panic(err)
	}
	defer os.RemoveAll(dir)
	src, err := os.ReadFile("ts_parser.go")
	if err != nil {
		panic(err)
	}
	code := string(src)
	intercept := func(name, body string) {
		pos := strings.Index(code, "func (p *parser) "+name+"(")
		if pos < 0 {
			panic(name)
		}
		start := strings.Index(code[pos:], ") []js_ast.Stmt {")
		if start < 0 {
			panic(name)
		}
		at := pos + start + len(") []js_ast.Stmt {")
		code = code[:at] + "\nif p!=nil {" + body + "}\n" + code[at:]
	}
	intercept("generateClosureForTypeScriptNamespaceOrEnum", "return append(stmts,stmtsInsideClosure...)")
	intercept("generateClosureForTypeScriptEnum", `
  for _,value:=range exprsInsideClosure { stmts=append(stmts,js_ast.Stmt{Loc:value.Loc,Data:&js_ast.SExpr{Value:value}}) }
  return stmts
 `)
	path := filepath.Join(dir, "ts_parser.go")
	if err := os.WriteFile(path, []byte(code), 0600); err != nil {
		panic(err)
	}
	replace := map[string]string{"ts_parser.go": path}
	overlay, err := json.Marshal(map[string]interface{}{"Replace": replace})
	if err != nil {
		panic(err)
	}
	file := filepath.Join(dir, "overlay.json")
	if err := os.WriteFile(file, overlay, 0600); err != nil {
		panic(err)
	}
	data := filepath.Join(dir, "data.json")
	cmd := exec.Command("go", "test", "-overlay", file, "-count=1", "-run", "^TestZZVisitStmtsBeforeTSClosures$", ".")
	cmd.Env = append(os.Environ(), "ORACLE_OUT=", "VISIT_STMTS_CHILD="+data)
	if out, err := cmd.CombinedOutput(); err != nil {
		panic(fmt.Sprintf("%v: %s", err, out))
	}
	text, err := os.ReadFile(data)
	if err != nil {
		panic(err)
	}
	var rows [][3]string
	if err := json.Unmarshal(text, &rows); err != nil {
		panic(err)
	}
	for _, r := range rows {
		emit("ts", r[0], r[1], r[2])
	}
}

func TestZZVisitStmtsBeforeTSClosures(t *testing.T) {
	path := os.Getenv("VISIT_STMTS_CHILD")
	if path == "" {
		return
	}
	var rows [][3]string
	for _, flags := range []string{"t", "tm", "tB", "tmB"} {
		for _, src := range []string{
			"enum E{'\\ud800'=1,'\\udfff'='n'}", "enum E{'\\ud800'} enum E{B}", "enum E{A} enum E{'\\ud800'=3}", "enum E{}", "enum E{A}", "enum E{A,B,C}", "enum E{A=0,B,C=1,D}", "enum E{A=1.5,B,C=1e100,D}",
			"enum E{A='foo', B, C=2, D}", "enum E{'a b'=1,'2'=2}", "enum E{A=f(),B,C='c'}",
			"enum E{A} enum E{B=2}", "enum E{A} {var q=1} enum F{B}", "enum E{A} function f(){}",
			"namespace N{export let a=1}", "namespace N{export const a=1,b=2}", "namespace N{export var [x]=a}",
			"namespace N{export function f(a){return a}}", "namespace N{export class C{}}",
			"namespace N{export enum E{A,B}}", "namespace A{export namespace B{export let x=1}}",
			"namespace N{export let x=1} namespace N{export let y=2}",
		} {
			rows = append(rows, [3]string{flags, src, visitStmtsTranscript("ts", flags, src)})
		}
	}
	data, err := json.Marshal(rows)
	if err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(path, data, 0600); err != nil {
		t.Fatal(err)
	}
}
