package main

// Focused statement, class and binding fixtures. The names in the input
// columns describe the nodes built by tests/removal_golden.rs.
import (
	"bufio"
	"fmt"
	"strings"

	"github.com/evanw/esbuild/internal/ast"
	j "github.com/evanw/esbuild/internal/js_ast"
	"github.com/evanw/esbuild/internal/logger"
)

func removalCases(out *bufio.Writer) {
	id := j.Expr{Data: &j.EIdentifier{Ref: ast.Ref{InnerIndex: 7}}}
	call := j.Expr{Data: &j.ECall{Target: id}}
	null := j.Expr{Data: j.ENullShared}
	undef := j.Expr{Data: j.EUndefinedShared}
	declID := j.Binding{Data: &j.BIdentifier{}}
	effect := j.Stmt{Data: &j.SExpr{Value: call}}
	empty := j.Stmt{Data: &j.SEmpty{}}
	function := j.Stmt{Data: &j.SFunction{}}
	ret := j.Stmt{Data: &j.SReturn{}}
	clause := j.Stmt{Data: &j.SExportClause{}}
	block := func(s j.Stmt) j.SBlock { return j.SBlock{Stmts: []j.Stmt{s}} }

	for _, unbound := range []bool{false, true} {
		ctx := j.MakeHelperContext(func(ref ast.Ref) bool { return unbound && ref.InnerIndex == 7 })
		stmts := func(name string, list ...j.Stmt) {
			for flags := j.StmtsCanBeRemovedIfUnusedFlags(0); flags < 4; flags++ {
				fmt.Fprintf(out, "removal\tstmts\t%t\t%d\t%s\t%t\n", unbound, flags, name, ctx.StmtsCanBeRemovedIfUnused(list, flags))
			}
		}
		stmt := func(name string, data j.S) { stmts(name, j.Stmt{Data: data}) }
		stmts("none")
		stmts("function", function)
		stmts("empty", empty)
		stmt("import", &j.SImport{})
		stmt("from", &j.SExportFrom{})
		stmt("debugger", &j.SDebugger{})
		stmts("clause", clause)
		stmts("return", ret)
		stmt("return-id", &j.SReturn{ValueOrNil: id})
		stmt("return-call", &j.SReturn{ValueOrNil: call})
		stmt("expr-id", &j.SExpr{Value: id})
		stmts("expr-call", effect)
		stmt("generated", &j.SExpr{Value: call, IsFromClassOrFnThatCanBeRemovedIfUnused: true})
		stmts("empty,expr-call,function", empty, effect, function)
		stmts("clause,return", clause, ret)
		stmt("default-function", &j.SExportDefault{Value: function})
		stmt("default-id", &j.SExportDefault{Value: j.Stmt{Data: &j.SExpr{Value: id}}})
		stmt("default-call", &j.SExportDefault{Value: effect})

		// Catch bodies aren't visited. Both the try and finally bodies are
		// visited with zero flags, even if the outer flags allow returns.
		stmt("try-catch", &j.STry{Block: block(empty), Catch: &j.Catch{Block: block(effect)}})
		stmt("try-call", &j.STry{Block: block(effect), Catch: &j.Catch{}})
		stmt("try-return", &j.STry{Block: block(ret), Catch: &j.Catch{}})
		stmt("finally-call", &j.STry{Block: block(empty), Finally: &j.Finally{Block: block(effect)}})
		stmt("finally-return", &j.STry{Block: block(empty), Finally: &j.Finally{Block: block(ret)}})
		stmt("finally-clause", &j.STry{Block: block(empty), Finally: &j.Finally{Block: block(clause)}})

		for _, kind := range []j.LocalKind{j.LocalVar, j.LocalLet, j.LocalConst, j.LocalUsing, j.LocalAwaitUsing} {
			for _, value := range []struct {
				name string
				expr j.Expr
			}{
				{"none", j.Expr{}}, {"id", id}, {"null", null}, {"undefined", undef}, {"call", call},
				{"array", j.Expr{Data: &j.EArray{Items: []j.Expr{null}}}},
				{"array-call", j.Expr{Data: &j.EArray{Items: []j.Expr{call}}}},
			} {
				// A leading safe declaration keeps the second declaration's
				// lookup and early exits observable.
				local := func(name string, binding j.Binding) {
					stmt(fmt.Sprintf("local/%d/%s/%s", kind, name, value.name), &j.SLocal{Kind: kind, Decls: []j.Decl{
						{Binding: declID, ValueOrNil: null}, {Binding: binding, ValueOrNil: value.expr},
					}})
				}
				local("identifier", declID)
				local("object", j.Binding{Data: &j.BObject{}})
				for _, item := range []struct {
					name    string
					binding j.Binding
					def     j.Expr
				}{
					{"array", declID, j.Expr{}}, {"default-id", declID, id}, {"default-call", declID, call},
					{"nested", j.Binding{Data: &j.BArray{}}, j.Expr{}},
				} {
					local(item.name, j.Binding{Data: &j.BArray{Items: []j.ArrayBinding{
						{Binding: j.Binding{Data: &j.BMissing{}}}, {Binding: item.binding, DefaultValueOrNil: item.def},
					}}})
				}
			}
		}

		for _, define := range []bool{false, true} {
			class := func(name string, c j.Class) {
				c.UseDefineForClassFields = define
				s := j.Stmt{Data: &j.SClass{Class: c}}
				fmt.Fprintf(out, "removal\tclass\t%t\t%t\t%s\t%t\t%t\t%t\t%t\n", unbound, define, name,
					ctx.ClassCanBeRemovedIfUnused(c), ctx.ExprCanBeRemovedIfUnused(j.Expr{Data: &j.EClass{Class: c}}),
					ctx.StmtsCanBeRemovedIfUnused([]j.Stmt{s}, 0),
					ctx.StmtsCanBeRemovedIfUnused([]j.Stmt{{Data: &j.SExportDefault{Value: s}}}, 0))
			}
			decorators := []j.Decorator{{Value: id}}
			class("empty", j.Class{})
			class("decorated", j.Class{Decorators: decorators})
			class("extends-id", j.Class{ExtendsOrNil: id})
			class("extends-call", j.Class{ExtendsOrNil: call})
			class("extends-null", j.Class{ExtendsOrNil: null})
			property := func(name string, p j.Property) {
				class(name, j.Class{Properties: []j.Property{{Key: null}, p}})
			}
			property("decorated-field", j.Property{Decorators: decorators})
			property("computed-id", j.Property{Flags: j.PropertyIsComputed, Key: id})
			property("computed-null", j.Property{Flags: j.PropertyIsComputed, Key: null})
			property("computed-symbol", j.Property{Flags: j.PropertyIsComputed, Key: j.Expr{Data: &j.EDot{Target: id, Name: "x", IsSymbolInstance: true}}})
			property("computed-dot", j.Property{Flags: j.PropertyIsComputed, Key: j.Expr{Data: &j.EDot{Target: id, Name: "x"}}})
			property("computed-symbol-index", j.Property{Flags: j.PropertyIsComputed, Key: j.Expr{Data: &j.EIndex{Target: id, Index: null, IsSymbolInstance: true}}})
			property("computed-index", j.Property{Flags: j.PropertyIsComputed, Key: j.Expr{Data: &j.EIndex{Target: id, Index: null}}})
			// The method check is conditional on the value being an EFunction.
			property("missing-method", j.Property{Kind: j.PropertyMethod})
			property("instance-call", j.Property{InitializerOrNil: call})
			property("static-field", j.Property{Flags: j.PropertyIsStatic})
			property("static-id", j.Property{Flags: j.PropertyIsStatic, InitializerOrNil: id})
			property("static-call", j.Property{Flags: j.PropertyIsStatic, InitializerOrNil: call})
			property("static-value", j.Property{Kind: j.PropertyAutoAccessor, Flags: j.PropertyIsStatic, ValueOrNil: id})
			property("static-value-call", j.Property{Kind: j.PropertyAutoAccessor, Flags: j.PropertyIsStatic, ValueOrNil: call})
			property("static-block", j.Property{Kind: j.PropertyClassStaticBlock, ClassStaticBlock: &j.ClassStaticBlock{Block: block(empty)}})
			property("static-block-call", j.Property{Kind: j.PropertyClassStaticBlock, ClassStaticBlock: &j.ClassStaticBlock{Block: block(effect)}})
			property("static-block-return", j.Property{Kind: j.PropertyClassStaticBlock, ClassStaticBlock: &j.ClassStaticBlock{Block: block(ret)}})
			class("block-then-call", j.Class{Properties: []j.Property{
				{Kind: j.PropertyClassStaticBlock, ClassStaticBlock: &j.ClassStaticBlock{Block: block(empty)}},
				{Flags: j.PropertyIsStatic, InitializerOrNil: call},
			}})
			for _, kind := range []j.PropertyKind{j.PropertyMethod, j.PropertyGetter, j.PropertySetter, j.PropertyField} {
				for _, decorated := range []bool{false, true} {
					args := []j.Arg{{Binding: declID}, {Binding: declID}}
					if decorated {
						args[1].Decorators = decorators
					}
					property(fmt.Sprintf("fn/%d/%t", kind, decorated), j.Property{Kind: kind, Flags: j.PropertyIsStatic, ValueOrNil: j.Expr{Data: &j.EFunction{Fn: j.Fn{Args: args}}}})
				}
			}
		}
	}

	// This is the one invalid default-export shape, caught at the oracle
	// boundary so a Go panic can't turn into a successful boolean result.
	func() {
		defer func() {
			fmt.Fprintf(out, "removal\tinvalid-default\t%v\n", recover())
		}()
		j.MakeHelperContext(func(ast.Ref) bool { return false }).StmtsCanBeRemovedIfUnused(
			[]j.Stmt{{Data: &j.SExportDefault{Value: empty}}}, 0)
	}()
	bindingCases(out)
}

// A short independent transcript for conversion, including flags, locations
// and both components of every reference (the expression generator normally
// uses a fixed source index).
func convertedText(x j.Expr) string {
	if x.Data == nil {
		return "-"
	}
	prefix := fmt.Sprintf("%d:", x.Loc.Start)
	switch e := x.Data.(type) {
	case *j.EIdentifier:
		return prefix + fmt.Sprintf("%d.%d", e.Ref.SourceIndex, e.Ref.InnerIndex)
	case *j.EMissing:
		return prefix + "hole"
	case *j.ENull:
		return prefix + "null"
	case *j.ESpread:
		return prefix + "..." + convertedText(e.Value)
	case *j.EBinary:
		return prefix + fmt.Sprintf("(%s %d %s)", convertedText(e.Left), e.Op, convertedText(e.Right))
	case *j.EArray:
		var items []string
		for _, item := range e.Items {
			items = append(items, convertedText(item))
		}
		return prefix + fmt.Sprintf("%t[%s]", e.IsSingleLine, strings.Join(items, ","))
	case *j.EObject:
		var items []string
		for _, p := range e.Properties {
			items = append(items, fmt.Sprintf("%d.%d:%s:%s:%s", p.Kind, p.Flags, convertedText(p.Key), convertedText(p.ValueOrNil), convertedText(p.InitializerOrNil)))
		}
		return prefix + fmt.Sprintf("%t{%s}", e.IsSingleLine, strings.Join(items, ","))
	default:
		panic("unexpected converted expression")
	}
}

func bindingCases(out *bufio.Writer) {
	at := func(start int32) logger.Loc { return logger.Loc{Start: start} }
	id := func(n int32) j.Binding {
		return j.Binding{Loc: at(n), Data: &j.BIdentifier{Ref: ast.Ref{SourceIndex: uint32(n + 10), InnerIndex: uint32(n + 20)}}}
	}
	null := j.Expr{Loc: at(25), Data: j.ENullShared}
	hole := j.Binding{Loc: at(3), Data: &j.BMissing{}}
	obj := j.Binding{Loc: at(4), Data: &j.BObject{IsSingleLine: true, Properties: []j.PropertyBinding{
		{Key: null, Value: id(5), DefaultValueOrNil: null, IsComputed: true},
		{Key: null, Value: id(6), IsSpread: true},
	}}}
	array := j.Binding{Loc: at(1), Data: &j.BArray{HasSpread: true, Items: []j.ArrayBinding{
		{Binding: id(2), DefaultValueOrNil: null}, {Binding: hole}, {Binding: obj}, {Binding: id(7)},
	}}}
	var seen []string
	visit := func(loc logger.Loc, b *j.BIdentifier) {
		seen = append(seen, fmt.Sprintf("%d:%d.%d", loc.Start, b.Ref.SourceIndex, b.Ref.InnerIndex))
	}
	wrap := func(loc logger.Loc, ref ast.Ref) j.Expr {
		return j.Expr{Loc: at(loc.Start + 100), Data: &j.EIdentifier{Ref: ast.Ref{SourceIndex: ref.InnerIndex, InnerIndex: ref.SourceIndex}}}
	}
	var decls []j.Decl
	for _, binding := range []j.Binding{hole, id(9), obj, array, {Loc: at(8), Data: &j.BArray{}}, {Loc: at(10), Data: &j.BObject{}}} {
		decls = append(decls, j.Decl{Binding: binding, ValueOrNil: null})
		seen = nil
		j.ForEachIdentifierBinding(binding, visit)
		left := j.ConvertBindingToExpr(binding, nil)
		right := j.ConvertBindingToExpr(binding, wrap)
		stmt := j.AssignStmt(left, right)
		fmt.Fprintf(out, "removal\tbinding\t%d\t%s\t%s\t%s\t%d\t%s\n", binding.Loc.Start, strings.Join(seen, ","), convertedText(left), convertedText(right), stmt.Loc.Start, convertedText(stmt.Data.(*j.SExpr).Value))
	}
	for _, list := range [][]j.Decl{nil, decls} {
		seen = nil
		j.ForEachIdentifierBindingInDecls(list, visit)
		fmt.Fprintf(out, "removal\tdecls\t%d\t%s\n", len(list), "["+strings.Join(seen, ",")+"]")
	}
}
