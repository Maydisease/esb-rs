package js_parser

import (
	"github.com/evanw/esbuild/internal/ast"
	"github.com/evanw/esbuild/internal/helpers"
	"github.com/evanw/esbuild/internal/js_ast"
	"github.com/evanw/esbuild/internal/logger"
)

// Supply the symbol and namespace information normally created by visiting
// import statements and TypeScript declarations before this expression.
const (
	rewriteCall = 1 << (27 + iota)
	rewriteDelete
	rewriteTwice
)

func visitRewriteCases(add func(mode string, flags int, input string)) {
	for _, flags := range []int{0, exprMinify} {
		for _, name := range []string{"ns.a", "ns.default", "ns['a-b']", "ns['π']", "ns['']", "item.x", "item['π']", "item['\\ud800']", "dead.x"} {
			for _, mode := range []int{0, visitBundle, visitBundle | rewriteTwice, visitBundle | rewriteCall} {
				add("rewrite", flags|mode, name)
			}
		}
		for _, name := range []string{"json.x", "json.default", "json['other']", "json['\\ud800']"} {
			for _, mode := range []int{0, visitQuiet} {
				add("rewrite", flags|visitBundle|mode, "/*type:'json'*/"+name)
			}
		}
		for _, name := range []string{"module.require", "module['require']", "module.other"} {
			for _, mode := range []int{0, rewriteCall, visitBundle, visitBundle | rewriteCall} {
				add("rewrite", flags|mode, name)
			}
		}
		for _, name := range []string{"ts.number", "ts.string", "ts.string.length", "ts.missing", "ts.plain", "ts['*/']", "ts['\\ud800']", "ts.sub", "ts['a-b']", "ts['sub']", "ts.sub.answer", "ts['sub'].answer", "ts['a-b']['answer']"} {
			for _, mode := range []int{0, visitAssign, rewriteDelete} {
				add("rewrite", flags|exprTS|mode, name)
			}
		}
	}
}

func visitRewrite(p *parser, x js_ast.Expr, flags int) js_ast.Expr {
	var target *js_ast.Expr
	var name string
	var nameLoc logger.Loc
	preferQuotedKey := false
	switch e := x.Data.(type) {
	case *js_ast.EDot:
		target, name, nameLoc = &e.Target, e.Name, e.NameLoc
	case *js_ast.EIndex:
		target, name, nameLoc = &e.Target, helpers.UTF16ToString(e.Index.Data.(*js_ast.EString).Value), e.Index.Loc
		preferQuotedKey = !p.options.minifySyntax
	default:
		panic("expected property access")
	}

	if id, ok := target.Data.(*js_ast.EIdentifier); ok {
		base := p.loadNameFromRef(id.Ref)
		kind := ast.SymbolImport
		if base == "module" || base == "ts" {
			kind = ast.SymbolOther
		}
		ref := p.newSymbol(kind, base)
		id.Ref = ref
		switch base {
		case "ns", "json":
			record := ast.ImportRecord{}
			if base == "json" {
				record.Flags = ast.AssertTypeJSON
				record.AssertOrWith = &ast.ImportAssertOrWith{Entries: []ast.AssertOrWithEntry{{
					Key: helpers.StringToUTF16("type"), Value: helpers.StringToUTF16("json"),
					KeyLoc: logger.Loc{Start: 2}, ValueLoc: logger.Loc{Start: 7},
				}}}
			}
			p.importRecords = []ast.ImportRecord{record}
			p.importItemsForNamespace[ref] = namespaceImportItems{entries: make(map[string]ast.LocRef)}
		case "module":
			p.moduleRef = ref
			p.requireRef = p.newSymbol(ast.SymbolUnbound, "require")
		case "item", "dead":
			target.Data = &js_ast.EImportIdentifier{Ref: ref}
			p.isControlFlowDead = base == "dead"
		case "ts":
			sub := &js_ast.TSNamespaceMemberNamespace{ExportedMembers: js_ast.TSNamespaceMembers{
				"answer": {Data: &js_ast.TSNamespaceMemberEnumNumber{Value: 42}},
			}}
			p.tsNamespaceTarget = id
			p.tsNamespaceMemberData = &js_ast.TSNamespaceMemberNamespace{ExportedMembers: js_ast.TSNamespaceMembers{
				"number":                                {Data: &js_ast.TSNamespaceMemberEnumNumber{Value: -1.5}},
				"string":                                {Data: &js_ast.TSNamespaceMemberEnumString{Value: []uint16{'a', 0xd800}}},
				"plain":                                 {Data: &js_ast.TSNamespaceMemberProperty{}},
				"*/":                                    {Data: &js_ast.TSNamespaceMemberEnumNumber{Value: 3}},
				helpers.UTF16ToString([]uint16{0xd800}): {Data: &js_ast.TSNamespaceMemberEnumNumber{Value: 4}},
				"sub":                                   {Data: sub}, "a-b": {Data: sub},
			}}
		}
		p.recordUsage(ref)
		if flags&rewriteTwice != 0 {
			p.recordUsage(ref)
			p.maybeRewritePropertyAccess(x.Loc, js_ast.AssignTargetNone, false, *target, name, nameLoc, false, false, preferQuotedKey)
		}
	} else {
		*target = visitRewrite(p, *target, flags&^(visitAssign|rewriteDelete|rewriteCall))
	}

	assign := js_ast.AssignTargetNone
	if flags&visitAssign != 0 {
		assign = js_ast.AssignTargetReplace
	}
	if value, ok := p.maybeRewritePropertyAccess(x.Loc, assign, flags&rewriteDelete != 0, *target, name, nameLoc, flags&rewriteCall != 0, false, preferQuotedKey); ok {
		return value
	}
	return x
}
