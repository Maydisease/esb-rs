package main

import (
	"fmt"
	"math"
	"reflect"
	"sort"
	"strconv"
	"strings"
	"unicode/utf8"

	"github.com/evanw/esbuild/internal/ast"
	"github.com/evanw/esbuild/internal/helpers"
	"github.com/evanw/esbuild/internal/js_ast"
	"github.com/evanw/esbuild/internal/logger"
)

type dumper struct {
	sb           strings.Builder
	scopeToID    map[*js_ast.Scope]int
	scopes       []*js_ast.Scope
	nsPtrToID    map[uintptr]int
	nsMembers    []js_ast.TSNamespaceMembers
	invalidUTF8s []string
}

// DumpAST serializes a complete js_ast.AST to a lossless, deterministic,
// line-oriented text representation.
func DumpAST(tree *js_ast.AST) (string, []string) {
	d := &dumper{
		scopeToID: make(map[*js_ast.Scope]int),
		nsPtrToID: make(map[uintptr]int),
	}
	d.collectScopesAndNamespaces(tree)
	d.writeAST(tree)
	return d.sb.String(), d.invalidUTF8s
}

func (d *dumper) visitScope(s *js_ast.Scope) {
	if s == nil {
		return
	}
	if _, ok := d.scopeToID[s]; ok {
		return
	}
	d.scopeToID[s] = len(d.scopes)
	d.scopes = append(d.scopes, s)
	for _, child := range s.Children {
		d.visitScope(child)
	}
}

func (d *dumper) nsID(m js_ast.TSNamespaceMembers) int {
	var ptr uintptr
	if m != nil {
		ptr = reflect.ValueOf(m).Pointer()
	}
	return d.nsPtrToID[ptr]
}

func (d *dumper) visitNSMembers(m js_ast.TSNamespaceMembers) int {
	var ptr uintptr
	if m != nil {
		ptr = reflect.ValueOf(m).Pointer()
	}
	if id, ok := d.nsPtrToID[ptr]; ok {
		return id
	}
	id := len(d.nsMembers)
	d.nsPtrToID[ptr] = id
	d.nsMembers = append(d.nsMembers, m)

	keys := make([]string, 0, len(m))
	for k := range m {
		keys = append(keys, k)
	}
	sort.Strings(keys)
	for _, k := range keys {
		member := m[k]
		switch data := member.Data.(type) {
		case *js_ast.TSNamespaceMemberNamespace:
			d.visitNSMembers(data.ExportedMembers)
		case js_ast.TSNamespaceMemberNamespace:
			d.visitNSMembers(data.ExportedMembers)
		}
	}
	return id
}

func (d *dumper) collectScopesAndNamespaces(tree *js_ast.AST) {
	d.visitScope(tree.ModuleScope)
	for i := range tree.Parts {
		for _, s := range tree.Parts[i].Scopes {
			d.visitScope(s)
		}
	}
	for i := 0; i < len(d.scopes); i++ {
		if d.scopes[i].Parent != nil {
			d.visitScope(d.scopes[i].Parent)
		}
	}
	for _, s := range d.scopes {
		if s.TSNamespace != nil {
			d.visitNSMembers(s.TSNamespace.ExportedMembers)
		}
	}
}

func (d *dumper) indent(level int) {
	for i := 0; i < level; i++ {
		d.sb.WriteString("  ")
	}
}

func (d *dumper) writeStr(field string, s string) {
	if !utf8.ValidString(s) {
		d.invalidUTF8s = append(d.invalidUTF8s, fmt.Sprintf("%s: %x", field, []byte(s)))
	}
	d.sb.WriteByte('"')
	for _, r := range s {
		switch r {
		case '"':
			d.sb.WriteString(`\"`)
		case '\\':
			d.sb.WriteString(`\\`)
		case '\n':
			d.sb.WriteString(`\n`)
		case '\r':
			d.sb.WriteString(`\r`)
		case '\t':
			d.sb.WriteString(`\t`)
		default:
			if r >= 0x20 && r <= 0x7E {
				d.sb.WriteByte(byte(r))
			} else {
				fmt.Fprintf(&d.sb, `\u{%x}`, r)
			}
		}
	}
	d.sb.WriteByte('"')
}

func (d *dumper) writeBytes(b string) {
	d.sb.WriteString(`b"`)
	for i := 0; i < len(b); i++ {
		c := b[i]
		switch c {
		case '"':
			d.sb.WriteString(`\"`)
		case '\\':
			d.sb.WriteString(`\\`)
		case '\n':
			d.sb.WriteString(`\n`)
		case '\r':
			d.sb.WriteString(`\r`)
		case '\t':
			d.sb.WriteString(`\t`)
		default:
			if c >= 0x20 && c <= 0x7E {
				d.sb.WriteByte(c)
			} else {
				fmt.Fprintf(&d.sb, `\x%02x`, c)
			}
		}
	}
	d.sb.WriteByte('"')
}

func (d *dumper) writeUTF16(u []uint16) {
	d.sb.WriteString(`u16"`)
	for _, c := range u {
		switch c {
		case '"':
			d.sb.WriteString(`\"`)
		case '\\':
			d.sb.WriteString(`\\`)
		case '\n':
			d.sb.WriteString(`\n`)
		case '\r':
			d.sb.WriteString(`\r`)
		case '\t':
			d.sb.WriteString(`\t`)
		default:
			if c >= 0x20 && c <= 0x7E {
				d.sb.WriteByte(byte(c))
			} else {
				fmt.Fprintf(&d.sb, `\u%04x`, c)
			}
		}
	}
	d.sb.WriteByte('"')
}

func (d *dumper) writeF64(v float64) {
	if math.IsNaN(v) {
		fmt.Fprintf(&d.sb, "nan:0x%016x", math.Float64bits(v))
		return
	}
	if math.IsInf(v, 1) {
		d.sb.WriteString("+Inf")
		return
	}
	if math.IsInf(v, -1) {
		d.sb.WriteString("-Inf")
		return
	}
	bits := math.Float64bits(v)
	if bits == 0x8000000000000000 {
		d.sb.WriteString("-0")
		return
	}
	if bits == 0 {
		d.sb.WriteString("0")
		return
	}
	d.sb.WriteString(strconv.FormatFloat(v, 'g', -1, 64))
}

func (d *dumper) writeRef(r ast.Ref) {
	if r == ast.InvalidRef {
		d.sb.WriteString("invalid")
		return
	}
	fmt.Fprintf(&d.sb, "%d:%d", r.SourceIndex, r.InnerIndex)
}

func (d *dumper) writeRange(r logger.Range) {
	fmt.Fprintf(&d.sb, "%d+%d", r.Loc.Start, r.Len)
}

func (d *dumper) writeLocRef(lr ast.LocRef) {
	d.writeRef(lr.Ref)
	fmt.Fprintf(&d.sb, "@%d", lr.Loc.Start)
}

func (d *dumper) writeU32Slice(xs []uint32) {
	d.sb.WriteByte('[')
	for i, x := range xs {
		if i > 0 {
			d.sb.WriteString(", ")
		}
		fmt.Fprintf(&d.sb, "%d", x)
	}
	d.sb.WriteByte(']')
}

func (d *dumper) writeIntSlice(xs []int) {
	d.sb.WriteByte('[')
	for i, x := range xs {
		if i > 0 {
			d.sb.WriteString(", ")
		}
		fmt.Fprintf(&d.sb, "%d", x)
	}
	d.sb.WriteByte(']')
}

func sortRefs(refs []ast.Ref) {
	sort.Slice(refs, func(i, j int) bool {
		if refs[i].SourceIndex != refs[j].SourceIndex {
			return refs[i].SourceIndex < refs[j].SourceIndex
		}
		return refs[i].InnerIndex < refs[j].InnerIndex
	})
}

func formatFlags(bits uint64, names []string) string {
	var parts []string
	var known uint64
	for i, name := range names {
		mask := uint64(1) << uint(i)
		known |= mask
		if (bits & mask) != 0 {
			parts = append(parts, name)
		}
	}
	if rest := bits &^ known; rest != 0 {
		parts = append(parts, fmt.Sprintf("0x%x", rest))
	}
	return strings.Join(parts, "|")
}

var propertyFlagNames = []string{
	"IsComputed",
	"IsStatic",
	"WasShorthand",
	"PreferQuotedKey",
}

var annotationFlagNames = []string{
	"CanBeRemovedIfUnused",
}

var symbolFlagNames = []string{
	"MustNotBeRenamed",
	"MustStartWithCapitalLetterForJSX",
	"DidKeepName",
	"PrivateSymbolMustBeLowered",
	"RemoveOverwrittenFunctionDeclaration",
	"DidWarnAboutCommonJSInESM",
	"CouldPotentiallyBeMutated",
	"WasExported",
	"IsEmptyFunction",
	"IsIdentityFunction",
	"CallCanBeUnwrappedIfUnused",
}

var importRecordFlagNames = []string{
	"IsUnused",
	"ContainsImportStar",
	"ContainsDefaultAlias",
	"ContainsESModuleAlias",
	"CallsRunTimeReExportFn",
	"WrapWithToESM",
	"WrapWithToCJS",
	"CallRuntimeRequire",
	"HandlesImportErrors",
	"WasOriginallyBareImport",
	"IsExternalWithoutSideEffects",
	"AssertTypeJSON",
	"ShouldNotBeExternalInMetafile",
	"WasLoadedWithEmptyLoader",
	"ContainsUniqueKey",
}

var pathFlagNames = []string{
	"Disabled",
}

func opCodeName(op js_ast.OpCode) string {
	names := [...]string{
		js_ast.UnOpPos:                      "UnOpPos",
		js_ast.UnOpNeg:                      "UnOpNeg",
		js_ast.UnOpCpl:                      "UnOpCpl",
		js_ast.UnOpNot:                      "UnOpNot",
		js_ast.UnOpVoid:                     "UnOpVoid",
		js_ast.UnOpTypeof:                   "UnOpTypeof",
		js_ast.UnOpDelete:                   "UnOpDelete",
		js_ast.UnOpPreDec:                   "UnOpPreDec",
		js_ast.UnOpPreInc:                   "UnOpPreInc",
		js_ast.UnOpPostDec:                  "UnOpPostDec",
		js_ast.UnOpPostInc:                  "UnOpPostInc",
		js_ast.BinOpAdd:                     "BinOpAdd",
		js_ast.BinOpSub:                     "BinOpSub",
		js_ast.BinOpMul:                     "BinOpMul",
		js_ast.BinOpDiv:                     "BinOpDiv",
		js_ast.BinOpRem:                     "BinOpRem",
		js_ast.BinOpPow:                     "BinOpPow",
		js_ast.BinOpLt:                      "BinOpLt",
		js_ast.BinOpLe:                      "BinOpLe",
		js_ast.BinOpGt:                      "BinOpGt",
		js_ast.BinOpGe:                      "BinOpGe",
		js_ast.BinOpIn:                      "BinOpIn",
		js_ast.BinOpInstanceof:              "BinOpInstanceof",
		js_ast.BinOpShl:                     "BinOpShl",
		js_ast.BinOpShr:                     "BinOpShr",
		js_ast.BinOpUShr:                    "BinOpUShr",
		js_ast.BinOpLooseEq:                 "BinOpLooseEq",
		js_ast.BinOpLooseNe:                 "BinOpLooseNe",
		js_ast.BinOpStrictEq:                "BinOpStrictEq",
		js_ast.BinOpStrictNe:                "BinOpStrictNe",
		js_ast.BinOpNullishCoalescing:       "BinOpNullishCoalescing",
		js_ast.BinOpLogicalOr:               "BinOpLogicalOr",
		js_ast.BinOpLogicalAnd:              "BinOpLogicalAnd",
		js_ast.BinOpBitwiseOr:               "BinOpBitwiseOr",
		js_ast.BinOpBitwiseAnd:              "BinOpBitwiseAnd",
		js_ast.BinOpBitwiseXor:              "BinOpBitwiseXor",
		js_ast.BinOpComma:                   "BinOpComma",
		js_ast.BinOpAssign:                  "BinOpAssign",
		js_ast.BinOpAddAssign:               "BinOpAddAssign",
		js_ast.BinOpSubAssign:               "BinOpSubAssign",
		js_ast.BinOpMulAssign:               "BinOpMulAssign",
		js_ast.BinOpDivAssign:               "BinOpDivAssign",
		js_ast.BinOpRemAssign:               "BinOpRemAssign",
		js_ast.BinOpPowAssign:               "BinOpPowAssign",
		js_ast.BinOpShlAssign:               "BinOpShlAssign",
		js_ast.BinOpShrAssign:               "BinOpShrAssign",
		js_ast.BinOpUShrAssign:              "BinOpUShrAssign",
		js_ast.BinOpBitwiseOrAssign:         "BinOpBitwiseOrAssign",
		js_ast.BinOpBitwiseAndAssign:        "BinOpBitwiseAndAssign",
		js_ast.BinOpBitwiseXorAssign:        "BinOpBitwiseXorAssign",
		js_ast.BinOpNullishCoalescingAssign: "BinOpNullishCoalescingAssign",
		js_ast.BinOpLogicalOrAssign:         "BinOpLogicalOrAssign",
		js_ast.BinOpLogicalAndAssign:        "BinOpLogicalAndAssign",
	}
	return names[op]
}

func propertyKindName(k js_ast.PropertyKind) string {
	names := [...]string{
		js_ast.PropertyField:             "PropertyField",
		js_ast.PropertyMethod:            "PropertyMethod",
		js_ast.PropertyGetter:            "PropertyGetter",
		js_ast.PropertySetter:            "PropertySetter",
		js_ast.PropertyAutoAccessor:      "PropertyAutoAccessor",
		js_ast.PropertySpread:            "PropertySpread",
		js_ast.PropertyDeclareOrAbstract: "PropertyDeclareOrAbstract",
		js_ast.PropertyClassStaticBlock:  "PropertyClassStaticBlock",
	}
	return names[k]
}

func callKindName(k js_ast.CallKind) string {
	names := [...]string{
		js_ast.NormalCall:                        "NormalCall",
		js_ast.DirectEval:                        "DirectEval",
		js_ast.TargetWasOriginallyPropertyAccess: "TargetWasOriginallyPropertyAccess",
	}
	return names[k]
}

func optionalChainName(oc js_ast.OptionalChain) string {
	names := [...]string{
		js_ast.OptionalChainNone:     "OptionalChainNone",
		js_ast.OptionalChainStart:    "OptionalChainStart",
		js_ast.OptionalChainContinue: "OptionalChainContinue",
	}
	return names[oc]
}

func localKindName(k js_ast.LocalKind) string {
	names := [...]string{
		js_ast.LocalVar:        "LocalVar",
		js_ast.LocalLet:        "LocalLet",
		js_ast.LocalConst:      "LocalConst",
		js_ast.LocalUsing:      "LocalUsing",
		js_ast.LocalAwaitUsing: "LocalAwaitUsing",
	}
	return names[k]
}

func scopeKindName(k js_ast.ScopeKind) string {
	names := [...]string{
		js_ast.ScopeBlock:           "ScopeBlock",
		js_ast.ScopeWith:            "ScopeWith",
		js_ast.ScopeLabel:           "ScopeLabel",
		js_ast.ScopeClassName:       "ScopeClassName",
		js_ast.ScopeClassBody:       "ScopeClassBody",
		js_ast.ScopeCatchBinding:    "ScopeCatchBinding",
		js_ast.ScopeEntry:           "ScopeEntry",
		js_ast.ScopeFunctionArgs:    "ScopeFunctionArgs",
		js_ast.ScopeFunctionBody:    "ScopeFunctionBody",
		js_ast.ScopeClassStaticInit: "ScopeClassStaticInit",
	}
	return names[k]
}

func strictModeKindName(k js_ast.StrictModeKind) string {
	names := [...]string{
		js_ast.SloppyMode:                            "SloppyMode",
		js_ast.ExplicitStrictMode:                    "ExplicitStrictMode",
		js_ast.ImplicitStrictModeClass:               "ImplicitStrictModeClass",
		js_ast.ImplicitStrictModeESM:                 "ImplicitStrictModeESM",
		js_ast.ImplicitStrictModeTSAlwaysStrict:      "ImplicitStrictModeTSAlwaysStrict",
		js_ast.ImplicitStrictModeJSXAutomaticRuntime: "ImplicitStrictModeJSXAutomaticRuntime",
	}
	return names[k]
}

func exportsKindName(k js_ast.ExportsKind) string {
	names := [...]string{
		js_ast.ExportsNone:                   "ExportsNone",
		js_ast.ExportsCommonJS:               "ExportsCommonJS",
		js_ast.ExportsESM:                    "ExportsESM",
		js_ast.ExportsESMWithDynamicFallback: "ExportsESMWithDynamicFallback",
	}
	return names[k]
}

func moduleTypeName(m js_ast.ModuleType) string {
	names := [...]string{
		js_ast.ModuleUnknown:              "ModuleUnknown",
		js_ast.ModuleCommonJS_CJS:         "ModuleCommonJS_CJS",
		js_ast.ModuleCommonJS_CTS:         "ModuleCommonJS_CTS",
		js_ast.ModuleCommonJS_PackageJSON: "ModuleCommonJS_PackageJSON",
		js_ast.ModuleESM_MJS:              "ModuleESM_MJS",
		js_ast.ModuleESM_MTS:              "ModuleESM_MTS",
		js_ast.ModuleESM_PackageJSON:      "ModuleESM_PackageJSON",
	}
	return names[m]
}

func constValueKindName(k js_ast.ConstValueKind) string {
	names := [...]string{
		js_ast.ConstValueNone:      "ConstValueNone",
		js_ast.ConstValueNull:      "ConstValueNull",
		js_ast.ConstValueUndefined: "ConstValueUndefined",
		js_ast.ConstValueTrue:      "ConstValueTrue",
		js_ast.ConstValueFalse:     "ConstValueFalse",
		js_ast.ConstValueNumber:    "ConstValueNumber",
		js_ast.ConstValueString:    "ConstValueString",
	}
	return names[k]
}

func importKindName(k ast.ImportKind) string {
	names := [...]string{
		ast.ImportEntryPoint:     "ImportEntryPoint",
		ast.ImportStmt:           "ImportStmt",
		ast.ImportRequire:        "ImportRequire",
		ast.ImportDynamic:        "ImportDynamic",
		ast.ImportRequireResolve: "ImportRequireResolve",
		ast.ImportAt:             "ImportAt",
		ast.ImportComposesFrom:   "ImportComposesFrom",
		ast.ImportURL:            "ImportURL",
	}
	return names[k]
}

func importPhaseName(p ast.ImportPhase) string {
	names := [...]string{
		ast.EvaluationPhase: "EvaluationPhase",
		ast.DeferPhase:      "DeferPhase",
		ast.SourcePhase:     "SourcePhase",
	}
	return names[p]
}

func assertOrWithKeywordName(k ast.AssertOrWithKeyword) string {
	names := [...]string{
		ast.AssertKeyword: "AssertKeyword",
		ast.WithKeyword:   "WithKeyword",
	}
	return names[k]
}

func symbolKindName(k ast.SymbolKind) string {
	names := [...]string{
		ast.SymbolUnbound:                    "SymbolUnbound",
		ast.SymbolHoisted:                    "SymbolHoisted",
		ast.SymbolHoistedFunction:            "SymbolHoistedFunction",
		ast.SymbolCatchIdentifier:            "SymbolCatchIdentifier",
		ast.SymbolGeneratorOrAsyncFunction:   "SymbolGeneratorOrAsyncFunction",
		ast.SymbolArguments:                  "SymbolArguments",
		ast.SymbolClass:                      "SymbolClass",
		ast.SymbolClassInComputedPropertyKey: "SymbolClassInComputedPropertyKey",
		ast.SymbolPrivateField:               "SymbolPrivateField",
		ast.SymbolPrivateMethod:              "SymbolPrivateMethod",
		ast.SymbolPrivateGet:                 "SymbolPrivateGet",
		ast.SymbolPrivateSet:                 "SymbolPrivateSet",
		ast.SymbolPrivateGetSetPair:          "SymbolPrivateGetSetPair",
		ast.SymbolPrivateStaticField:         "SymbolPrivateStaticField",
		ast.SymbolPrivateStaticMethod:        "SymbolPrivateStaticMethod",
		ast.SymbolPrivateStaticGet:           "SymbolPrivateStaticGet",
		ast.SymbolPrivateStaticSet:           "SymbolPrivateStaticSet",
		ast.SymbolPrivateStaticGetSetPair:    "SymbolPrivateStaticGetSetPair",
		ast.SymbolLabel:                      "SymbolLabel",
		ast.SymbolTSEnum:                     "SymbolTSEnum",
		ast.SymbolTSNamespace:                "SymbolTSNamespace",
		ast.SymbolImport:                     "SymbolImport",
		ast.SymbolConst:                      "SymbolConst",
		ast.SymbolInjected:                   "SymbolInjected",
		ast.SymbolMangledProp:                "SymbolMangledProp",
		ast.SymbolGlobalCSS:                  "SymbolGlobalCSS",
		ast.SymbolLocalCSS:                   "SymbolLocalCSS",
		ast.SymbolOther:                      "SymbolOther",
	}
	return names[k]
}

func importItemStatusName(s ast.ImportItemStatus) string {
	names := [...]string{
		ast.ImportItemNone:      "ImportItemNone",
		ast.ImportItemGenerated: "ImportItemGenerated",
		ast.ImportItemMissing:   "ImportItemMissing",
	}
	return names[s]
}

func globWildcardName(w helpers.GlobWildcard) string {
	names := [...]string{
		helpers.GlobNone:              "GlobNone",
		helpers.GlobAllExceptSlash:    "GlobAllExceptSlash",
		helpers.GlobAllIncludingSlash: "GlobAllIncludingSlash",
	}
	return names[w]
}

func (d *dumper) writePath(indent int, field string, p logger.Path) {
	d.indent(indent)
	fmt.Fprintf(&d.sb, "%s: text=", field)
	d.writeStr("Path.Text", p.Text)
	if p.Namespace != "" {
		d.sb.WriteString(" namespace=")
		d.writeStr("Path.Namespace", p.Namespace)
	}
	if p.IgnoredSuffix != "" {
		d.sb.WriteString(" ignored_suffix=")
		d.writeStr("Path.IgnoredSuffix", p.IgnoredSuffix)
	}
	if p.Flags != 0 {
		fmt.Fprintf(&d.sb, " flags=%s", formatFlags(uint64(p.Flags), pathFlagNames))
	}
	d.sb.WriteByte('\n')
	attrs := p.ImportAttributes.DecodeIntoArray()
	if len(attrs) > 0 {
		d.indent(indent + 1)
		fmt.Fprintf(&d.sb, "import_attributes [%d]\n", len(attrs))
		for _, attr := range attrs {
			d.indent(indent + 2)
			d.writeStr("ImportAttribute.Key", attr.Key)
			d.sb.WriteString(": ")
			d.writeStr("ImportAttribute.Value", attr.Value)
			d.sb.WriteByte('\n')
		}
	}
}

func (d *dumper) writeAST(tree *js_ast.AST) {
	d.sb.WriteString("AST\n")
	d.indent(1)
	fmt.Fprintf(&d.sb, "exports_kind: %s\n", exportsKindName(tree.ExportsKind))
	d.indent(1)
	d.sb.WriteString("exports_ref: ")
	d.writeRef(tree.ExportsRef)
	d.sb.WriteByte('\n')
	d.indent(1)
	d.sb.WriteString("module_ref: ")
	d.writeRef(tree.ModuleRef)
	d.sb.WriteByte('\n')
	d.indent(1)
	d.sb.WriteString("wrapper_ref: ")
	d.writeRef(tree.WrapperRef)
	d.sb.WriteByte('\n')

	if tree.ApproximateLineCount != 0 {
		d.indent(1)
		fmt.Fprintf(&d.sb, "approximate_line_count: %d\n", tree.ApproximateLineCount)
	}
	if tree.NestedScopeSlotCounts != (ast.SlotCounts{}) {
		d.indent(1)
		fmt.Fprintf(&d.sb, "nested_scope_slot_counts: [%d, %d, %d, %d]\n",
			tree.NestedScopeSlotCounts[0], tree.NestedScopeSlotCounts[1],
			tree.NestedScopeSlotCounts[2], tree.NestedScopeSlotCounts[3])
	}
	if tree.HasLazyExport {
		d.indent(1)
		d.sb.WriteString("has_lazy_export\n")
	}
	if tree.UsesExportsRef {
		d.indent(1)
		d.sb.WriteString("uses_exports_ref\n")
	}
	if tree.UsesModuleRef {
		d.indent(1)
		d.sb.WriteString("uses_module_ref\n")
	}
	if tree.ExportKeyword != (logger.Range{}) {
		d.indent(1)
		d.sb.WriteString("export_keyword: ")
		d.writeRange(tree.ExportKeyword)
		d.sb.WriteByte('\n')
	}
	if tree.TopLevelAwaitKeyword != (logger.Range{}) {
		d.indent(1)
		d.sb.WriteString("top_level_await_keyword: ")
		d.writeRange(tree.TopLevelAwaitKeyword)
		d.sb.WriteByte('\n')
	}
	if tree.LiveTopLevelAwaitKeyword != (logger.Range{}) {
		d.indent(1)
		d.sb.WriteString("live_top_level_await_keyword: ")
		d.writeRange(tree.LiveTopLevelAwaitKeyword)
		d.sb.WriteByte('\n')
	}
	if tree.SourceMapComment.Text != "" || tree.SourceMapComment.Range != (logger.Range{}) {
		d.indent(1)
		d.sb.WriteString("source_map_comment: ")
		d.writeRange(tree.SourceMapComment.Range)
		d.sb.WriteByte(' ')
		d.writeStr("SourceMapComment.Text", tree.SourceMapComment.Text)
		d.sb.WriteByte('\n')
	}
	if tree.Hashbang != "" {
		d.indent(1)
		d.sb.WriteString("hashbang: ")
		d.writeBytes(tree.Hashbang)
		d.sb.WriteByte('\n')
	}
	if tree.URLForCSS != "" {
		d.indent(1)
		d.sb.WriteString("url_for_css: ")
		d.writeStr("URLForCSS", tree.URLForCSS)
		d.sb.WriteByte('\n')
	}
	if len(tree.Directives) > 0 {
		d.indent(1)
		fmt.Fprintf(&d.sb, "directives [%d]\n", len(tree.Directives))
		for _, dir := range tree.Directives {
			d.indent(2)
			d.writeBytes(dir)
			d.sb.WriteByte('\n')
		}
	}
	if tree.ModuleTypeData.Type != js_ast.ModuleUnknown || tree.ModuleTypeData.Range != (logger.Range{}) || tree.ModuleTypeData.Source != nil {
		d.indent(1)
		fmt.Fprintf(&d.sb, "module_type_data: %s ", moduleTypeName(tree.ModuleTypeData.Type))
		d.writeRange(tree.ModuleTypeData.Range)
		d.sb.WriteByte('\n')
		if src := tree.ModuleTypeData.Source; src != nil {
			d.indent(2)
			d.sb.WriteString("source:\n")
			d.indent(3)
			fmt.Fprintf(&d.sb, "index: %d\n", src.Index)
			d.indent(3)
			d.sb.WriteString("identifier_name: ")
			d.writeStr("Source.IdentifierName", src.IdentifierName)
			d.sb.WriteByte('\n')
			d.indent(3)
			d.sb.WriteString("pretty_paths: ")
			d.writeStr("Source.PrettyPaths.Abs", src.PrettyPaths.Abs)
			d.sb.WriteByte(' ')
			d.writeStr("Source.PrettyPaths.Rel", src.PrettyPaths.Rel)
			d.sb.WriteByte('\n')
			d.indent(3)
			d.sb.WriteString("contents: ")
			d.writeBytes(src.Contents)
			d.sb.WriteByte('\n')
			d.writePath(3, "key_path", src.KeyPath)
		}
	}
	if tree.CharFreq != nil {
		d.indent(1)
		d.sb.WriteString("char_freq: [")
		for i, c := range *tree.CharFreq {
			if i > 0 {
				d.sb.WriteString(", ")
			}
			fmt.Fprintf(&d.sb, "%d", c)
		}
		d.sb.WriteString("]\n")
	}
	if tree.ManifestForYarnPnP.Data != nil {
		d.indent(1)
		d.sb.WriteString("manifest_for_yarn_pnp: ")
		d.writeExprInline(1, tree.ManifestForYarnPnP)
	}
	if len(tree.ExprComments) > 0 {
		locs := make([]logger.Loc, 0, len(tree.ExprComments))
		for loc := range tree.ExprComments {
			locs = append(locs, loc)
		}
		sort.Slice(locs, func(i, j int) bool { return locs[i].Start < locs[j].Start })
		d.indent(1)
		fmt.Fprintf(&d.sb, "expr_comments [%d]\n", len(locs))
		for _, loc := range locs {
			comments := tree.ExprComments[loc]
			d.indent(2)
			fmt.Fprintf(&d.sb, "@%d [%d]\n", loc.Start, len(comments))
			for _, c := range comments {
				d.indent(3)
				d.writeBytes(c)
				d.sb.WriteByte('\n')
			}
		}
	}
	if len(tree.TopLevelSymbolToPartsFromParser) > 0 {
		refs := make([]ast.Ref, 0, len(tree.TopLevelSymbolToPartsFromParser))
		for r := range tree.TopLevelSymbolToPartsFromParser {
			refs = append(refs, r)
		}
		sortRefs(refs)
		d.indent(1)
		fmt.Fprintf(&d.sb, "top_level_symbol_to_parts [%d]\n", len(refs))
		for _, r := range refs {
			d.indent(2)
			d.writeRef(r)
			d.sb.WriteString(": ")
			d.writeU32Slice(tree.TopLevelSymbolToPartsFromParser[r])
			d.sb.WriteByte('\n')
		}
	}
	if len(tree.TSEnums) > 0 {
		refs := make([]ast.Ref, 0, len(tree.TSEnums))
		for r := range tree.TSEnums {
			refs = append(refs, r)
		}
		sortRefs(refs)
		d.indent(1)
		fmt.Fprintf(&d.sb, "ts_enums [%d]\n", len(refs))
		for _, r := range refs {
			inner := tree.TSEnums[r]
			keys := make([]string, 0, len(inner))
			for k := range inner {
				keys = append(keys, k)
			}
			sort.Strings(keys)
			d.indent(2)
			d.writeRef(r)
			fmt.Fprintf(&d.sb, " [%d]\n", len(keys))
			for _, k := range keys {
				val := inner[k]
				d.indent(3)
				d.writeBytes(k) // Not necessarily UTF-8: this can come from a string literal
				d.sb.WriteByte(':')
				wroteAny := false
				if val.String != nil {
					d.sb.WriteString(" string=")
					d.writeUTF16(val.String)
					wroteAny = true
				}
				if math.Float64bits(val.Number) != 0 {
					d.sb.WriteString(" number=")
					d.writeF64(val.Number)
					wroteAny = true
				}
				if !wroteAny {
					d.sb.WriteString(" empty")
				}
				d.sb.WriteByte('\n')
			}
		}
	}
	if len(tree.ConstValues) > 0 {
		refs := make([]ast.Ref, 0, len(tree.ConstValues))
		for r := range tree.ConstValues {
			refs = append(refs, r)
		}
		sortRefs(refs)
		d.indent(1)
		fmt.Fprintf(&d.sb, "const_values [%d]\n", len(refs))
		for _, r := range refs {
			cv := tree.ConstValues[r]
			d.indent(2)
			d.writeRef(r)
			fmt.Fprintf(&d.sb, ": %s", constValueKindName(cv.Kind))
			if math.Float64bits(cv.Number) != 0 {
				d.sb.WriteString(" number=")
				d.writeF64(cv.Number)
			}
			if len(cv.String) > 0 {
				d.sb.WriteString(" string=")
				d.writeUTF16(cv.String)
			}
			d.sb.WriteByte('\n')
		}
	}
	if len(tree.MangledProps) > 0 {
		keys := make([]string, 0, len(tree.MangledProps))
		for k := range tree.MangledProps {
			keys = append(keys, k)
		}
		sort.Strings(keys)
		d.indent(1)
		fmt.Fprintf(&d.sb, "mangled_props [%d]\n", len(keys))
		for _, k := range keys {
			d.indent(2)
			d.writeBytes(k) // Not necessarily UTF-8: this can come from a string literal
			d.sb.WriteString(": ")
			d.writeRef(tree.MangledProps[k])
			d.sb.WriteByte('\n')
		}
	}
	if len(tree.ReservedProps) > 0 {
		keys := make([]string, 0, len(tree.ReservedProps))
		for k := range tree.ReservedProps {
			keys = append(keys, k)
		}
		sort.Strings(keys)
		d.indent(1)
		fmt.Fprintf(&d.sb, "reserved_props [%d]\n", len(keys))
		for _, k := range keys {
			d.indent(2)
			d.writeBytes(k) // Not necessarily UTF-8: this can come from a string literal
			fmt.Fprintf(&d.sb, ": %t\n", tree.ReservedProps[k])
		}
	}
	if len(tree.NamedImports) > 0 {
		refs := make([]ast.Ref, 0, len(tree.NamedImports))
		for r := range tree.NamedImports {
			refs = append(refs, r)
		}
		sortRefs(refs)
		d.indent(1)
		fmt.Fprintf(&d.sb, "named_imports [%d]\n", len(refs))
		for _, r := range refs {
			ni := tree.NamedImports[r]
			d.indent(2)
			d.writeRef(r)
			d.sb.WriteString(": alias=")
			d.writeStr("NamedImport.Alias", ni.Alias)
			d.sb.WriteString(" namespace=")
			d.writeRef(ni.NamespaceRef)
			fmt.Fprintf(&d.sb, " import_record=%d", ni.ImportRecordIndex)
			if ni.AliasLoc.Start != 0 {
				fmt.Fprintf(&d.sb, " alias_loc=%d", ni.AliasLoc.Start)
			}
			if ni.AliasIsStar {
				d.sb.WriteString(" alias_is_star")
			}
			if ni.IsExported {
				d.sb.WriteString(" is_exported")
			}
			if len(ni.LocalPartsWithUses) > 0 {
				d.sb.WriteString(" local_parts=")
				d.writeU32Slice(ni.LocalPartsWithUses)
			}
			d.sb.WriteByte('\n')
		}
	}
	if len(tree.NamedExports) > 0 {
		keys := make([]string, 0, len(tree.NamedExports))
		for k := range tree.NamedExports {
			keys = append(keys, k)
		}
		sort.Strings(keys)
		d.indent(1)
		fmt.Fprintf(&d.sb, "named_exports [%d]\n", len(keys))
		for _, k := range keys {
			ne := tree.NamedExports[k]
			d.indent(2)
			d.writeStr("NamedExports.Key", k)
			d.sb.WriteString(": ")
			d.writeRef(ne.Ref)
			if ne.AliasLoc.Start != 0 {
				fmt.Fprintf(&d.sb, " alias_loc=%d", ne.AliasLoc.Start)
			}
			d.sb.WriteByte('\n')
		}
	}
	if len(tree.ExportStarImportRecords) > 0 {
		d.indent(1)
		d.sb.WriteString("export_star_import_records: ")
		d.writeU32Slice(tree.ExportStarImportRecords)
		d.sb.WriteByte('\n')
	}

	// Symbols
	d.indent(1)
	fmt.Fprintf(&d.sb, "symbols [%d]\n", len(tree.Symbols))
	for i := range tree.Symbols {
		sym := &tree.Symbols[i]
		d.indent(2)
		fmt.Fprintf(&d.sb, "%d: Symbol ", i)
		d.writeBytes(sym.OriginalName) // Not necessarily UTF-8: this can come from a string literal
		fmt.Fprintf(&d.sb, " kind=%s link=", symbolKindName(sym.Kind))
		d.writeRef(sym.Link)
		if sym.UseCountEstimate != 0 {
			fmt.Fprintf(&d.sb, " uses=%d", sym.UseCountEstimate)
		}
		if sym.ChunkIndex.IsValid() {
			fmt.Fprintf(&d.sb, " chunk_index=%d", sym.ChunkIndex.GetIndex())
		}
		if sym.NestedScopeSlot.IsValid() {
			fmt.Fprintf(&d.sb, " nested_scope_slot=%d", sym.NestedScopeSlot.GetIndex())
		}
		if sym.Flags != 0 {
			fmt.Fprintf(&d.sb, " flags=%s", formatFlags(uint64(sym.Flags), symbolFlagNames))
		}
		if sym.ImportItemStatus != ast.ImportItemNone {
			fmt.Fprintf(&d.sb, " import_item_status=%s", importItemStatusName(sym.ImportItemStatus))
		}
		if sym.NamespaceAlias != nil {
			d.sb.WriteString(" namespace_alias=")
			d.writeRef(sym.NamespaceAlias.NamespaceRef)
			d.sb.WriteByte(' ')
			d.writeStr("NamespaceAlias.Alias", sym.NamespaceAlias.Alias)
		}
		d.sb.WriteByte('\n')
	}

	// TSNamespaceMembers
	if len(d.nsMembers) > 0 {
		d.indent(1)
		fmt.Fprintf(&d.sb, "ts_namespace_members [%d]\n", len(d.nsMembers))
		for i, m := range d.nsMembers {
			keys := make([]string, 0, len(m))
			for k := range m {
				keys = append(keys, k)
			}
			sort.Strings(keys)
			d.indent(2)
			fmt.Fprintf(&d.sb, "%d: [%d]\n", i, len(keys))
			for _, k := range keys {
				member := m[k]
				d.indent(3)
				d.writeBytes(k) // Not necessarily UTF-8: this can come from a string literal
				d.sb.WriteString(": ")
				switch data := member.Data.(type) {
				case *js_ast.TSNamespaceMemberProperty, js_ast.TSNamespaceMemberProperty:
					d.sb.WriteString("Property")
				case *js_ast.TSNamespaceMemberNamespace:
					fmt.Fprintf(&d.sb, "Namespace %d", d.nsID(data.ExportedMembers))
				case js_ast.TSNamespaceMemberNamespace:
					fmt.Fprintf(&d.sb, "Namespace %d", d.nsID(data.ExportedMembers))
				case *js_ast.TSNamespaceMemberEnumNumber:
					d.sb.WriteString("EnumNumber ")
					d.writeF64(data.Value)
				case js_ast.TSNamespaceMemberEnumNumber:
					d.sb.WriteString("EnumNumber ")
					d.writeF64(data.Value)
				case *js_ast.TSNamespaceMemberEnumString:
					d.sb.WriteString("EnumString ")
					d.writeUTF16(data.Value)
				case js_ast.TSNamespaceMemberEnumString:
					d.sb.WriteString("EnumString ")
					d.writeUTF16(data.Value)
				default:
					panic(fmt.Sprintf("unknown TSNamespaceMemberData: %T", member.Data))
				}
				if member.Loc.Start != 0 {
					fmt.Fprintf(&d.sb, " loc=%d", member.Loc.Start)
				}
				if member.IsEnumValue {
					d.sb.WriteString(" is_enum_value")
				}
				d.sb.WriteByte('\n')
			}
		}
	}

	// Scopes
	d.indent(1)
	if tree.ModuleScope != nil {
		fmt.Fprintf(&d.sb, "scopes [%d] module_scope=%d\n", len(d.scopes), d.scopeToID[tree.ModuleScope])
	} else {
		fmt.Fprintf(&d.sb, "scopes [%d]\n", len(d.scopes))
	}
	for i, s := range d.scopes {
		d.indent(2)
		fmt.Fprintf(&d.sb, "%d: Scope kind=%s strict=%s", i, scopeKindName(s.Kind), strictModeKindName(s.StrictMode))
		if s.Parent != nil {
			fmt.Fprintf(&d.sb, " parent=%d", d.scopeToID[s.Parent])
		}
		if s.UseStrictLoc.Start != 0 {
			fmt.Fprintf(&d.sb, " use_strict_loc=%d", s.UseStrictLoc.Start)
		}
		if s.Label != (ast.LocRef{}) {
			d.sb.WriteString(" label=")
			d.writeLocRef(s.Label)
		}
		if s.LabelStmtIsLoop {
			d.sb.WriteString(" label_stmt_is_loop")
		}
		if s.ContainsDirectEval {
			d.sb.WriteString(" contains_direct_eval")
		}
		if s.ForbidArguments {
			d.sb.WriteString(" forbid_arguments")
		}
		if s.IsAfterConstLocalPrefix {
			d.sb.WriteString(" is_after_const_local_prefix")
		}
		d.sb.WriteByte('\n')

		if len(s.Children) > 0 {
			ids := make([]int, len(s.Children))
			for j, c := range s.Children {
				ids[j] = d.scopeToID[c]
			}
			d.indent(3)
			d.sb.WriteString("children: ")
			d.writeIntSlice(ids)
			d.sb.WriteByte('\n')
		}
		if len(s.Members) > 0 {
			keys := make([]string, 0, len(s.Members))
			for k := range s.Members {
				keys = append(keys, k)
			}
			sort.Strings(keys)
			d.indent(3)
			fmt.Fprintf(&d.sb, "members [%d]\n", len(keys))
			for _, k := range keys {
				m := s.Members[k]
				d.indent(4)
				d.writeBytes(k) // Bytes, like the names of symbols
				d.sb.WriteString(": ")
				d.writeRef(m.Ref)
				fmt.Fprintf(&d.sb, "@%d\n", m.Loc.Start)
			}
		}
		if len(s.Replaced) > 0 {
			d.indent(3)
			fmt.Fprintf(&d.sb, "replaced [%d]\n", len(s.Replaced))
			for _, m := range s.Replaced {
				d.indent(4)
				d.writeRef(m.Ref)
				fmt.Fprintf(&d.sb, "@%d\n", m.Loc.Start)
			}
		}
		if len(s.Generated) > 0 {
			d.indent(3)
			d.sb.WriteString("generated: [")
			for j, r := range s.Generated {
				if j > 0 {
					d.sb.WriteString(", ")
				}
				d.writeRef(r)
			}
			d.sb.WriteString("]\n")
		}
		if ns := s.TSNamespace; ns != nil {
			d.indent(3)
			fmt.Fprintf(&d.sb, "ts_namespace: exported_members=%d arg_ref=", d.nsID(ns.ExportedMembers))
			d.writeRef(ns.ArgRef)
			if ns.IsEnumScope {
				d.sb.WriteString(" is_enum_scope")
			}
			d.sb.WriteByte('\n')
			if len(ns.LazilyGeneratedProperyAccesses) > 0 {
				keys := make([]string, 0, len(ns.LazilyGeneratedProperyAccesses))
				for k := range ns.LazilyGeneratedProperyAccesses {
					keys = append(keys, k)
				}
				sort.Strings(keys)
				d.indent(4)
				fmt.Fprintf(&d.sb, "lazily_generated_propery_accesses [%d]\n", len(keys))
				for _, k := range keys {
					d.indent(5)
					d.writeBytes(k) // Bytes, like the names of symbols
					d.sb.WriteString(": ")
					d.writeRef(ns.LazilyGeneratedProperyAccesses[k])
					d.sb.WriteByte('\n')
				}
			}
		}
	}

	// ImportRecords
	if len(tree.ImportRecords) > 0 {
		d.indent(1)
		fmt.Fprintf(&d.sb, "import_records [%d]\n", len(tree.ImportRecords))
		for i := range tree.ImportRecords {
			rec := &tree.ImportRecords[i]
			d.indent(2)
			fmt.Fprintf(&d.sb, "%d: ImportRecord kind=%s phase=%s range=", i, importKindName(rec.Kind), importPhaseName(rec.Phase))
			d.writeRange(rec.Range)
			if rec.ErrorHandlerLoc.Start != 0 {
				fmt.Fprintf(&d.sb, " error_handler_loc=%d", rec.ErrorHandlerLoc.Start)
			}
			if rec.SourceIndex.IsValid() {
				fmt.Fprintf(&d.sb, " source_index=%d", rec.SourceIndex.GetIndex())
			}
			if rec.CopySourceIndex.IsValid() {
				fmt.Fprintf(&d.sb, " copy_source_index=%d", rec.CopySourceIndex.GetIndex())
			}
			if rec.Flags != 0 {
				fmt.Fprintf(&d.sb, " flags=%s", formatFlags(uint64(rec.Flags), importRecordFlagNames))
			}
			d.sb.WriteByte('\n')
			d.writePath(3, "path", rec.Path)
			if aw := rec.AssertOrWith; aw != nil {
				d.indent(3)
				fmt.Fprintf(&d.sb, "assert_or_with: %s", assertOrWithKeywordName(aw.Keyword))
				if aw.KeywordLoc.Start != 0 {
					fmt.Fprintf(&d.sb, " keyword_loc=%d", aw.KeywordLoc.Start)
				}
				if aw.InnerOpenBraceLoc.Start != 0 {
					fmt.Fprintf(&d.sb, " inner_open=%d", aw.InnerOpenBraceLoc.Start)
				}
				if aw.InnerCloseBraceLoc.Start != 0 {
					fmt.Fprintf(&d.sb, " inner_close=%d", aw.InnerCloseBraceLoc.Start)
				}
				if aw.OuterOpenBraceLoc.Start != 0 {
					fmt.Fprintf(&d.sb, " outer_open=%d", aw.OuterOpenBraceLoc.Start)
				}
				if aw.OuterCloseBraceLoc.Start != 0 {
					fmt.Fprintf(&d.sb, " outer_close=%d", aw.OuterCloseBraceLoc.Start)
				}
				d.sb.WriteByte('\n')
				if len(aw.Entries) > 0 {
					d.indent(4)
					fmt.Fprintf(&d.sb, "entries [%d]\n", len(aw.Entries))
					for _, e := range aw.Entries {
						d.indent(5)
						d.writeUTF16(e.Key)
						d.sb.WriteString(" = ")
						d.writeUTF16(e.Value)
						if e.KeyLoc.Start != 0 {
							fmt.Fprintf(&d.sb, " key_loc=%d", e.KeyLoc.Start)
						}
						if e.ValueLoc.Start != 0 {
							fmt.Fprintf(&d.sb, " value_loc=%d", e.ValueLoc.Start)
						}
						if e.PreferQuotedKey {
							d.sb.WriteString(" prefer_quoted_key")
						}
						d.sb.WriteByte('\n')
					}
				}
			}
			if gp := rec.GlobPattern; gp != nil {
				d.indent(3)
				fmt.Fprintf(&d.sb, "glob_pattern: kind=%s", importKindName(gp.Kind))
				if gp.ExportAlias != "" {
					d.sb.WriteString(" export_alias=")
					d.writeStr("GlobPattern.ExportAlias", gp.ExportAlias)
				}
				d.sb.WriteByte('\n')
				if len(gp.Parts) > 0 {
					d.indent(4)
					fmt.Fprintf(&d.sb, "parts [%d]\n", len(gp.Parts))
					for _, part := range gp.Parts {
						d.indent(5)
						fmt.Fprintf(&d.sb, "%s ", globWildcardName(part.Wildcard))
						d.writeStr("GlobPart.Prefix", part.Prefix)
						d.sb.WriteByte('\n')
					}
				}
			}
		}
	}

	// Parts
	d.indent(1)
	fmt.Fprintf(&d.sb, "parts [%d]\n", len(tree.Parts))
	for i := range tree.Parts {
		part := &tree.Parts[i]
		d.indent(2)
		fmt.Fprintf(&d.sb, "%d: Part", i)
		if part.CanBeRemovedIfUnused {
			d.sb.WriteString(" can_be_removed_if_unused")
		}
		if part.ForceTreeShaking {
			d.sb.WriteString(" force_tree_shaking")
		}
		if part.IsLive {
			d.sb.WriteString(" is_live")
		}
		d.sb.WriteByte('\n')

		if len(part.Scopes) > 0 {
			ids := make([]int, len(part.Scopes))
			for j, s := range part.Scopes {
				ids[j] = d.scopeToID[s]
			}
			d.indent(3)
			d.sb.WriteString("scopes: ")
			d.writeIntSlice(ids)
			d.sb.WriteByte('\n')
		}
		if len(part.ImportRecordIndices) > 0 {
			d.indent(3)
			d.sb.WriteString("import_record_indices: ")
			d.writeU32Slice(part.ImportRecordIndices)
			d.sb.WriteByte('\n')
		}
		if len(part.DeclaredSymbols) > 0 {
			d.indent(3)
			fmt.Fprintf(&d.sb, "declared_symbols [%d]\n", len(part.DeclaredSymbols))
			for _, ds := range part.DeclaredSymbols {
				d.indent(4)
				d.writeRef(ds.Ref)
				if ds.IsTopLevel {
					d.sb.WriteString(" top_level")
				}
				d.sb.WriteByte('\n')
			}
		}
		if len(part.SymbolUses) > 0 {
			refs := make([]ast.Ref, 0, len(part.SymbolUses))
			for r := range part.SymbolUses {
				refs = append(refs, r)
			}
			sortRefs(refs)
			d.indent(3)
			fmt.Fprintf(&d.sb, "symbol_uses [%d]\n", len(refs))
			for _, r := range refs {
				d.indent(4)
				d.writeRef(r)
				fmt.Fprintf(&d.sb, ": %d\n", part.SymbolUses[r].CountEstimate)
			}
		}
		if len(part.SymbolCallUses) > 0 {
			refs := make([]ast.Ref, 0, len(part.SymbolCallUses))
			for r := range part.SymbolCallUses {
				refs = append(refs, r)
			}
			sortRefs(refs)
			d.indent(3)
			fmt.Fprintf(&d.sb, "symbol_call_uses [%d]\n", len(refs))
			for _, r := range refs {
				u := part.SymbolCallUses[r]
				d.indent(4)
				d.writeRef(r)
				fmt.Fprintf(&d.sb, ": %d %d\n", u.CallCountEstimate, u.SingleArgNonSpreadCallCountEstimate)
			}
		}
		if len(part.ImportSymbolPropertyUses) > 0 {
			refs := make([]ast.Ref, 0, len(part.ImportSymbolPropertyUses))
			for r := range part.ImportSymbolPropertyUses {
				refs = append(refs, r)
			}
			sortRefs(refs)
			d.indent(3)
			fmt.Fprintf(&d.sb, "import_symbol_property_uses [%d]\n", len(refs))
			for _, r := range refs {
				inner := part.ImportSymbolPropertyUses[r]
				keys := make([]string, 0, len(inner))
				for k := range inner {
					keys = append(keys, k)
				}
				sort.Strings(keys)
				d.indent(4)
				d.writeRef(r)
				fmt.Fprintf(&d.sb, " [%d]\n", len(keys))
				for _, k := range keys {
					d.indent(5)
					d.writeBytes(k) // Not necessarily UTF-8: this can come from a string literal
					fmt.Fprintf(&d.sb, ": %d\n", inner[k].CountEstimate)
				}
			}
		}
		if len(part.Dependencies) > 0 {
			d.indent(3)
			fmt.Fprintf(&d.sb, "dependencies [%d]\n", len(part.Dependencies))
			for _, dep := range part.Dependencies {
				d.indent(4)
				fmt.Fprintf(&d.sb, "%d:%d\n", dep.SourceIndex, dep.PartIndex)
			}
		}
		d.indent(3)
		fmt.Fprintf(&d.sb, "stmts [%d]\n", len(part.Stmts))
		for _, stmt := range part.Stmts {
			d.writeStmt(4, stmt)
		}
	}
}

func (d *dumper) writeDecorators(indent int, decs []js_ast.Decorator) {
	if len(decs) == 0 {
		return
	}
	d.indent(indent)
	fmt.Fprintf(&d.sb, "decorators [%d]\n", len(decs))
	for _, dec := range decs {
		d.indent(indent + 1)
		fmt.Fprintf(&d.sb, "Decorator @%d", dec.AtLoc.Start)
		if dec.OmitNewlineAfter {
			d.sb.WriteString(" omit_newline_after")
		}
		d.sb.WriteByte('\n')
		d.indent(indent + 2)
		d.sb.WriteString("value: ")
		d.writeExprInline(indent+2, dec.Value)
	}
}

func (d *dumper) writeSBlockFields(indent int, block js_ast.SBlock) {
	if block.CloseBraceLoc.Start != 0 {
		d.indent(indent)
		fmt.Fprintf(&d.sb, "close_brace_loc: %d\n", block.CloseBraceLoc.Start)
	}
	d.indent(indent)
	fmt.Fprintf(&d.sb, "stmts [%d]\n", len(block.Stmts))
	for _, s := range block.Stmts {
		d.writeStmt(indent+1, s)
	}
}

func (d *dumper) writeFnBody(indent int, body js_ast.FnBody) {
	d.indent(indent)
	fmt.Fprintf(&d.sb, "body: FnBody @%d", body.Loc.Start)
	if body.Block.CloseBraceLoc.Start != 0 {
		fmt.Fprintf(&d.sb, " close_brace_loc=%d", body.Block.CloseBraceLoc.Start)
	}
	d.sb.WriteByte('\n')
	d.indent(indent + 1)
	fmt.Fprintf(&d.sb, "stmts [%d]\n", len(body.Block.Stmts))
	for _, s := range body.Block.Stmts {
		d.writeStmt(indent+2, s)
	}
}

func (d *dumper) writeArgs(indent int, args []js_ast.Arg) {
	if len(args) == 0 {
		return
	}
	d.indent(indent)
	fmt.Fprintf(&d.sb, "args [%d]\n", len(args))
	for _, arg := range args {
		d.indent(indent + 1)
		d.sb.WriteString("Arg")
		if arg.IsTypeScriptCtorField {
			d.sb.WriteString(" is_ts_ctor_field")
		}
		d.sb.WriteByte('\n')
		d.writeDecorators(indent+2, arg.Decorators)
		d.indent(indent + 2)
		d.sb.WriteString("binding: ")
		d.writeBindingInline(indent+2, arg.Binding)
		if arg.DefaultOrNil.Data != nil {
			d.indent(indent + 2)
			d.sb.WriteString("default: ")
			d.writeExprInline(indent+2, arg.DefaultOrNil)
		}
	}
}

func (d *dumper) writeFn(indent int, fn js_ast.Fn) {
	d.indent(indent)
	d.sb.WriteString("fn: Fn arguments_ref=")
	d.writeRef(fn.ArgumentsRef)
	if fn.Name != nil {
		d.sb.WriteString(" name=")
		d.writeLocRef(*fn.Name)
	}
	if fn.OpenParenLoc.Start != 0 {
		fmt.Fprintf(&d.sb, " open_paren_loc=%d", fn.OpenParenLoc.Start)
	}
	if fn.IsAsync {
		d.sb.WriteString(" is_async")
	}
	if fn.IsGenerator {
		d.sb.WriteString(" is_generator")
	}
	if fn.HasRestArg {
		d.sb.WriteString(" has_rest_arg")
	}
	if fn.HasIfScope {
		d.sb.WriteString(" has_if_scope")
	}
	if fn.HasNoSideEffectsComment {
		d.sb.WriteString(" has_no_side_effects_comment")
	}
	if fn.IsUniqueFormalParameters {
		d.sb.WriteString(" is_unique_formal_parameters")
	}
	d.sb.WriteByte('\n')
	d.writeArgs(indent+1, fn.Args)
	d.writeFnBody(indent+1, fn.Body)
}

func (d *dumper) writeProperties(indent int, props []js_ast.Property) {
	if len(props) == 0 {
		return
	}
	d.indent(indent)
	fmt.Fprintf(&d.sb, "properties [%d]\n", len(props))
	for _, prop := range props {
		d.indent(indent + 1)
		fmt.Fprintf(&d.sb, "Property @%d kind=%s", prop.Loc.Start, propertyKindName(prop.Kind))
		if prop.CloseBracketLoc.Start != 0 {
			fmt.Fprintf(&d.sb, " close_bracket_loc=%d", prop.CloseBracketLoc.Start)
		}
		if prop.Flags != 0 {
			fmt.Fprintf(&d.sb, " flags=%s", formatFlags(uint64(prop.Flags), propertyFlagNames))
		}
		d.sb.WriteByte('\n')
		d.writeDecorators(indent+2, prop.Decorators)
		if prop.ClassStaticBlock != nil {
			d.indent(indent + 2)
			fmt.Fprintf(&d.sb, "class_static_block: @%d", prop.ClassStaticBlock.Loc.Start)
			if prop.ClassStaticBlock.Block.CloseBraceLoc.Start != 0 {
				fmt.Fprintf(&d.sb, " close_brace_loc=%d", prop.ClassStaticBlock.Block.CloseBraceLoc.Start)
			}
			d.sb.WriteByte('\n')
			d.indent(indent + 3)
			fmt.Fprintf(&d.sb, "stmts [%d]\n", len(prop.ClassStaticBlock.Block.Stmts))
			for _, s := range prop.ClassStaticBlock.Block.Stmts {
				d.writeStmt(indent+4, s)
			}
		}
		d.indent(indent + 2)
		d.sb.WriteString("key: ")
		d.writeExprInline(indent+2, prop.Key)
		if prop.ValueOrNil.Data != nil {
			d.indent(indent + 2)
			d.sb.WriteString("value: ")
			d.writeExprInline(indent+2, prop.ValueOrNil)
		}
		if prop.InitializerOrNil.Data != nil {
			d.indent(indent + 2)
			d.sb.WriteString("initializer: ")
			d.writeExprInline(indent+2, prop.InitializerOrNil)
		}
	}
}

func (d *dumper) writeClass(indent int, class js_ast.Class) {
	d.indent(indent)
	d.sb.WriteString("class: Class")
	if class.Name != nil {
		d.sb.WriteString(" name=")
		d.writeLocRef(*class.Name)
	}
	if class.ClassKeyword != (logger.Range{}) {
		d.sb.WriteString(" class_keyword=")
		d.writeRange(class.ClassKeyword)
	}
	if class.BodyLoc.Start != 0 {
		fmt.Fprintf(&d.sb, " body_loc=%d", class.BodyLoc.Start)
	}
	if class.CloseBraceLoc.Start != 0 {
		fmt.Fprintf(&d.sb, " close_brace_loc=%d", class.CloseBraceLoc.Start)
	}
	if class.ShouldLowerStandardDecorators {
		d.sb.WriteString(" should_lower_standard_decorators")
	}
	if class.UseDefineForClassFields {
		d.sb.WriteString(" use_define_for_class_fields")
	}
	d.sb.WriteByte('\n')
	d.writeDecorators(indent+1, class.Decorators)
	if class.ExtendsOrNil.Data != nil {
		d.indent(indent + 1)
		d.sb.WriteString("extends: ")
		d.writeExprInline(indent+1, class.ExtendsOrNil)
	}
	d.writeProperties(indent+1, class.Properties)
}

func (d *dumper) writeClauseItems(indent int, field string, items []js_ast.ClauseItem) {
	d.indent(indent)
	fmt.Fprintf(&d.sb, "%s [%d]\n", field, len(items))
	for _, item := range items {
		d.indent(indent + 1)
		d.sb.WriteString("ClauseItem alias=")
		d.writeStr("ClauseItem.Alias", item.Alias)
		if item.OriginalName != "" {
			d.sb.WriteString(" original_name=")
			d.writeStr("ClauseItem.OriginalName", item.OriginalName)
		}
		if item.AliasLoc.Start != 0 {
			fmt.Fprintf(&d.sb, " alias_loc=%d", item.AliasLoc.Start)
		}
		d.sb.WriteString(" name=")
		d.writeLocRef(item.Name)
		d.sb.WriteByte('\n')
	}
}

func (d *dumper) writeBindingInline(indent int, binding js_ast.Binding) {
	switch b := binding.Data.(type) {
	case nil, *js_ast.BMissing:
		fmt.Fprintf(&d.sb, "BMissing @%d\n", binding.Loc.Start)
	case *js_ast.BIdentifier:
		fmt.Fprintf(&d.sb, "BIdentifier @%d ", binding.Loc.Start)
		d.writeRef(b.Ref)
		d.sb.WriteByte('\n')
	case *js_ast.BArray:
		fmt.Fprintf(&d.sb, "BArray @%d", binding.Loc.Start)
		if b.CloseBracketLoc.Start != 0 {
			fmt.Fprintf(&d.sb, " close_bracket_loc=%d", b.CloseBracketLoc.Start)
		}
		if b.HasSpread {
			d.sb.WriteString(" has_spread")
		}
		if b.IsSingleLine {
			d.sb.WriteString(" is_single_line")
		}
		d.sb.WriteByte('\n')
		if len(b.Items) > 0 {
			d.indent(indent + 1)
			fmt.Fprintf(&d.sb, "items [%d]\n", len(b.Items))
			for _, item := range b.Items {
				d.indent(indent + 2)
				fmt.Fprintf(&d.sb, "ArrayBinding @%d\n", item.Loc.Start)
				d.indent(indent + 3)
				d.sb.WriteString("binding: ")
				d.writeBindingInline(indent+3, item.Binding)
				if item.DefaultValueOrNil.Data != nil {
					d.indent(indent + 3)
					d.sb.WriteString("default: ")
					d.writeExprInline(indent+3, item.DefaultValueOrNil)
				}
			}
		}
	case *js_ast.BObject:
		fmt.Fprintf(&d.sb, "BObject @%d", binding.Loc.Start)
		if b.CloseBraceLoc.Start != 0 {
			fmt.Fprintf(&d.sb, " close_brace_loc=%d", b.CloseBraceLoc.Start)
		}
		if b.IsSingleLine {
			d.sb.WriteString(" is_single_line")
		}
		d.sb.WriteByte('\n')
		if len(b.Properties) > 0 {
			d.indent(indent + 1)
			fmt.Fprintf(&d.sb, "properties [%d]\n", len(b.Properties))
			for _, prop := range b.Properties {
				d.indent(indent + 2)
				fmt.Fprintf(&d.sb, "PropertyBinding @%d", prop.Loc.Start)
				if prop.CloseBracketLoc.Start != 0 {
					fmt.Fprintf(&d.sb, " close_bracket_loc=%d", prop.CloseBracketLoc.Start)
				}
				if prop.IsComputed {
					d.sb.WriteString(" is_computed")
				}
				if prop.IsSpread {
					d.sb.WriteString(" is_spread")
				}
				if prop.PreferQuotedKey {
					d.sb.WriteString(" prefer_quoted_key")
				}
				d.sb.WriteByte('\n')
				d.indent(indent + 3)
				d.sb.WriteString("key: ")
				d.writeExprInline(indent+3, prop.Key)
				d.indent(indent + 3)
				d.sb.WriteString("value: ")
				d.writeBindingInline(indent+3, prop.Value)
				if prop.DefaultValueOrNil.Data != nil {
					d.indent(indent + 3)
					d.sb.WriteString("default: ")
					d.writeExprInline(indent+3, prop.DefaultValueOrNil)
				}
			}
		}
	default:
		panic(fmt.Sprintf("unknown binding type: %T", b))
	}
}

func (d *dumper) writeExpr(indent int, expr js_ast.Expr) {
	d.indent(indent)
	d.writeExprInline(indent, expr)
}

func (d *dumper) writeExprInline(indent int, expr js_ast.Expr) {
	switch e := expr.Data.(type) {
	case nil, *js_ast.EMissing:
		fmt.Fprintf(&d.sb, "EMissing @%d\n", expr.Loc.Start)
	case *js_ast.ESuper:
		fmt.Fprintf(&d.sb, "ESuper @%d\n", expr.Loc.Start)
	case *js_ast.ENull:
		fmt.Fprintf(&d.sb, "ENull @%d\n", expr.Loc.Start)
	case *js_ast.EUndefined:
		fmt.Fprintf(&d.sb, "EUndefined @%d\n", expr.Loc.Start)
	case *js_ast.EThis:
		fmt.Fprintf(&d.sb, "EThis @%d\n", expr.Loc.Start)
	case *js_ast.EBoolean:
		fmt.Fprintf(&d.sb, "EBoolean @%d %t\n", expr.Loc.Start, e.Value)
	case *js_ast.ENumber:
		fmt.Fprintf(&d.sb, "ENumber @%d ", expr.Loc.Start)
		d.writeF64(e.Value)
		d.sb.WriteByte('\n')
	case *js_ast.EBigInt:
		fmt.Fprintf(&d.sb, "EBigInt @%d ", expr.Loc.Start)
		d.writeStr("EBigInt.Value", e.Value)
		d.sb.WriteByte('\n')
	case *js_ast.ERegExp:
		fmt.Fprintf(&d.sb, "ERegExp @%d ", expr.Loc.Start)
		d.writeBytes(e.Value)
		d.sb.WriteByte('\n')
	case *js_ast.EJSXText:
		fmt.Fprintf(&d.sb, "EJSXText @%d ", expr.Loc.Start)
		d.writeBytes(e.Raw)
		d.sb.WriteByte('\n')
	case *js_ast.ENewTarget:
		fmt.Fprintf(&d.sb, "ENewTarget @%d ", expr.Loc.Start)
		d.writeRange(e.Range)
		d.sb.WriteByte('\n')
	case *js_ast.EImportMeta:
		fmt.Fprintf(&d.sb, "EImportMeta @%d %d\n", expr.Loc.Start, e.RangeLen)
	case *js_ast.EIdentifier:
		fmt.Fprintf(&d.sb, "EIdentifier @%d ", expr.Loc.Start)
		d.writeRef(e.Ref)
		if e.MustKeepDueToWithStmt {
			d.sb.WriteString(" must_keep_due_to_with_stmt")
		}
		if e.CanBeRemovedIfUnused {
			d.sb.WriteString(" can_be_removed_if_unused")
		}
		if e.CallCanBeUnwrappedIfUnused {
			d.sb.WriteString(" call_can_be_unwrapped_if_unused")
		}
		d.sb.WriteByte('\n')
	case *js_ast.EImportIdentifier:
		fmt.Fprintf(&d.sb, "EImportIdentifier @%d ", expr.Loc.Start)
		d.writeRef(e.Ref)
		if e.PreferQuotedKey {
			d.sb.WriteString(" prefer_quoted_key")
		}
		if e.WasOriginallyIdentifier {
			d.sb.WriteString(" was_originally_identifier")
		}
		d.sb.WriteByte('\n')
	case *js_ast.EPrivateIdentifier:
		fmt.Fprintf(&d.sb, "EPrivateIdentifier @%d ", expr.Loc.Start)
		d.writeRef(e.Ref)
		d.sb.WriteByte('\n')
	case *js_ast.ENameOfSymbol:
		fmt.Fprintf(&d.sb, "ENameOfSymbol @%d ", expr.Loc.Start)
		d.writeRef(e.Ref)
		if e.HasPropertyKeyComment {
			d.sb.WriteString(" has_property_key_comment")
		}
		d.sb.WriteByte('\n')
	case *js_ast.EString:
		fmt.Fprintf(&d.sb, "EString @%d ", expr.Loc.Start)
		d.writeUTF16(e.Value)
		if e.LegacyOctalLoc.Start != 0 {
			fmt.Fprintf(&d.sb, " legacy_octal_loc=%d", e.LegacyOctalLoc.Start)
		}
		if e.PreferTemplate {
			d.sb.WriteString(" prefer_template")
		}
		if e.HasPropertyKeyComment {
			d.sb.WriteString(" has_property_key_comment")
		}
		if e.ContainsUniqueKey {
			d.sb.WriteString(" contains_unique_key")
		}
		d.sb.WriteByte('\n')
	case *js_ast.ERequireString:
		fmt.Fprintf(&d.sb, "ERequireString @%d %d", expr.Loc.Start, e.ImportRecordIndex)
		if e.CloseParenLoc.Start != 0 {
			fmt.Fprintf(&d.sb, " close_paren_loc=%d", e.CloseParenLoc.Start)
		}
		d.sb.WriteByte('\n')
	case *js_ast.ERequireResolveString:
		fmt.Fprintf(&d.sb, "ERequireResolveString @%d %d", expr.Loc.Start, e.ImportRecordIndex)
		if e.CloseParenLoc.Start != 0 {
			fmt.Fprintf(&d.sb, " close_paren_loc=%d", e.CloseParenLoc.Start)
		}
		d.sb.WriteByte('\n')
	case *js_ast.EImportString:
		fmt.Fprintf(&d.sb, "EImportString @%d %d", expr.Loc.Start, e.ImportRecordIndex)
		if e.CloseParenLoc.Start != 0 {
			fmt.Fprintf(&d.sb, " close_paren_loc=%d", e.CloseParenLoc.Start)
		}
		d.sb.WriteByte('\n')
	case *js_ast.EImportCall:
		fmt.Fprintf(&d.sb, "EImportCall @%d phase=%s", expr.Loc.Start, importPhaseName(e.Phase))
		if e.CloseParenLoc.Start != 0 {
			fmt.Fprintf(&d.sb, " close_paren_loc=%d", e.CloseParenLoc.Start)
		}
		d.sb.WriteByte('\n')
		d.indent(indent + 1)
		d.sb.WriteString("expr: ")
		d.writeExprInline(indent+1, e.Expr)
		if e.OptionsOrNil.Data != nil {
			d.indent(indent + 1)
			d.sb.WriteString("options: ")
			d.writeExprInline(indent+1, e.OptionsOrNil)
		}
	case *js_ast.EArray:
		fmt.Fprintf(&d.sb, "EArray @%d", expr.Loc.Start)
		if e.CommaAfterSpread.Start != 0 {
			fmt.Fprintf(&d.sb, " comma_after_spread=%d", e.CommaAfterSpread.Start)
		}
		if e.CloseBracketLoc.Start != 0 {
			fmt.Fprintf(&d.sb, " close_bracket_loc=%d", e.CloseBracketLoc.Start)
		}
		if e.IsSingleLine {
			d.sb.WriteString(" is_single_line")
		}
		if e.IsParenthesized {
			d.sb.WriteString(" is_parenthesized")
		}
		d.sb.WriteByte('\n')
		if len(e.Items) > 0 {
			d.indent(indent + 1)
			fmt.Fprintf(&d.sb, "items [%d]\n", len(e.Items))
			for _, item := range e.Items {
				d.writeExpr(indent+2, item)
			}
		}
	case *js_ast.EUnary:
		fmt.Fprintf(&d.sb, "EUnary @%d %s", expr.Loc.Start, opCodeName(e.Op))
		if e.WasOriginallyTypeofIdentifier {
			d.sb.WriteString(" was_originally_typeof_identifier")
		}
		if e.WasOriginallyDeleteOfIdentifierOrPropertyAccess {
			d.sb.WriteString(" was_originally_delete_of_identifier_or_property_access")
		}
		d.sb.WriteByte('\n')
		d.indent(indent + 1)
		d.sb.WriteString("value: ")
		d.writeExprInline(indent+1, e.Value)
	case *js_ast.EBinary:
		fmt.Fprintf(&d.sb, "EBinary @%d %s", expr.Loc.Start, opCodeName(e.Op))
		if e.IsParenthesized {
			d.sb.WriteString(" is_parenthesized")
		}
		d.sb.WriteByte('\n')
		d.indent(indent + 1)
		d.sb.WriteString("left: ")
		d.writeExprInline(indent+1, e.Left)
		d.indent(indent + 1)
		d.sb.WriteString("right: ")
		d.writeExprInline(indent+1, e.Right)
	case *js_ast.ENew:
		fmt.Fprintf(&d.sb, "ENew @%d", expr.Loc.Start)
		if e.CloseParenLoc.Start != 0 {
			fmt.Fprintf(&d.sb, " close_paren_loc=%d", e.CloseParenLoc.Start)
		}
		if e.IsMultiLine {
			d.sb.WriteString(" is_multi_line")
		}
		if e.CanBeUnwrappedIfUnused {
			d.sb.WriteString(" can_be_unwrapped_if_unused")
		}
		d.sb.WriteByte('\n')
		d.indent(indent + 1)
		d.sb.WriteString("target: ")
		d.writeExprInline(indent+1, e.Target)
		if len(e.Args) > 0 {
			d.indent(indent + 1)
			fmt.Fprintf(&d.sb, "args [%d]\n", len(e.Args))
			for _, arg := range e.Args {
				d.writeExpr(indent+2, arg)
			}
		}
	case *js_ast.ECall:
		fmt.Fprintf(&d.sb, "ECall @%d", expr.Loc.Start)
		if e.CloseParenLoc.Start != 0 {
			fmt.Fprintf(&d.sb, " close_paren_loc=%d", e.CloseParenLoc.Start)
		}
		if e.OptionalChain != js_ast.OptionalChainNone {
			fmt.Fprintf(&d.sb, " optional_chain=%s", optionalChainName(e.OptionalChain))
		}
		if e.Kind != js_ast.NormalCall {
			fmt.Fprintf(&d.sb, " kind=%s", callKindName(e.Kind))
		}
		if e.IsMultiLine {
			d.sb.WriteString(" is_multi_line")
		}
		if e.CanBeUnwrappedIfUnused {
			d.sb.WriteString(" can_be_unwrapped_if_unused")
		}
		d.sb.WriteByte('\n')
		d.indent(indent + 1)
		d.sb.WriteString("target: ")
		d.writeExprInline(indent+1, e.Target)
		if len(e.Args) > 0 {
			d.indent(indent + 1)
			fmt.Fprintf(&d.sb, "args [%d]\n", len(e.Args))
			for _, arg := range e.Args {
				d.writeExpr(indent+2, arg)
			}
		}
	case *js_ast.EDot:
		fmt.Fprintf(&d.sb, "EDot @%d ", expr.Loc.Start)
		d.writeStr("EDot.Name", e.Name)
		if e.NameLoc.Start != 0 {
			fmt.Fprintf(&d.sb, " name_loc=%d", e.NameLoc.Start)
		}
		if e.OptionalChain != js_ast.OptionalChainNone {
			fmt.Fprintf(&d.sb, " optional_chain=%s", optionalChainName(e.OptionalChain))
		}
		if e.CanBeRemovedIfUnused {
			d.sb.WriteString(" can_be_removed_if_unused")
		}
		if e.CallCanBeUnwrappedIfUnused {
			d.sb.WriteString(" call_can_be_unwrapped_if_unused")
		}
		if e.IsSymbolInstance {
			d.sb.WriteString(" is_symbol_instance")
		}
		d.sb.WriteByte('\n')
		d.indent(indent + 1)
		d.sb.WriteString("target: ")
		d.writeExprInline(indent+1, e.Target)
	case *js_ast.EIndex:
		fmt.Fprintf(&d.sb, "EIndex @%d", expr.Loc.Start)
		if e.CloseBracketLoc.Start != 0 {
			fmt.Fprintf(&d.sb, " close_bracket_loc=%d", e.CloseBracketLoc.Start)
		}
		if e.OptionalChain != js_ast.OptionalChainNone {
			fmt.Fprintf(&d.sb, " optional_chain=%s", optionalChainName(e.OptionalChain))
		}
		if e.CanBeRemovedIfUnused {
			d.sb.WriteString(" can_be_removed_if_unused")
		}
		if e.CallCanBeUnwrappedIfUnused {
			d.sb.WriteString(" call_can_be_unwrapped_if_unused")
		}
		if e.IsSymbolInstance {
			d.sb.WriteString(" is_symbol_instance")
		}
		d.sb.WriteByte('\n')
		d.indent(indent + 1)
		d.sb.WriteString("target: ")
		d.writeExprInline(indent+1, e.Target)
		d.indent(indent + 1)
		d.sb.WriteString("index: ")
		d.writeExprInline(indent+1, e.Index)
	case *js_ast.EArrow:
		fmt.Fprintf(&d.sb, "EArrow @%d", expr.Loc.Start)
		if e.IsAsync {
			d.sb.WriteString(" is_async")
		}
		if e.HasRestArg {
			d.sb.WriteString(" has_rest_arg")
		}
		if e.PreferExpr {
			d.sb.WriteString(" prefer_expr")
		}
		if e.IsParenthesized {
			d.sb.WriteString(" is_parenthesized")
		}
		if e.HasNoSideEffectsComment {
			d.sb.WriteString(" has_no_side_effects_comment")
		}
		d.sb.WriteByte('\n')
		d.writeArgs(indent+1, e.Args)
		d.writeFnBody(indent+1, e.Body)
	case *js_ast.EFunction:
		fmt.Fprintf(&d.sb, "EFunction @%d", expr.Loc.Start)
		if e.IsParenthesized {
			d.sb.WriteString(" is_parenthesized")
		}
		d.sb.WriteByte('\n')
		d.writeFn(indent+1, e.Fn)
	case *js_ast.EClass:
		fmt.Fprintf(&d.sb, "EClass @%d\n", expr.Loc.Start)
		d.writeClass(indent+1, e.Class)
	case *js_ast.EJSXElement:
		fmt.Fprintf(&d.sb, "EJSXElement @%d", expr.Loc.Start)
		if e.CloseLoc.Start != 0 {
			fmt.Fprintf(&d.sb, " close_loc=%d", e.CloseLoc.Start)
		}
		if e.IsTagSingleLine {
			d.sb.WriteString(" is_tag_single_line")
		}
		d.sb.WriteByte('\n')
		if e.TagOrNil.Data != nil {
			d.indent(indent + 1)
			d.sb.WriteString("tag: ")
			d.writeExprInline(indent+1, e.TagOrNil)
		}
		d.writeProperties(indent+1, e.Properties)
		if len(e.NullableChildren) > 0 {
			d.indent(indent + 1)
			fmt.Fprintf(&d.sb, "children [%d]\n", len(e.NullableChildren))
			for _, child := range e.NullableChildren {
				d.writeExpr(indent+2, child)
			}
		}
	case *js_ast.EObject:
		fmt.Fprintf(&d.sb, "EObject @%d", expr.Loc.Start)
		if e.CommaAfterSpread.Start != 0 {
			fmt.Fprintf(&d.sb, " comma_after_spread=%d", e.CommaAfterSpread.Start)
		}
		if e.CloseBraceLoc.Start != 0 {
			fmt.Fprintf(&d.sb, " close_brace_loc=%d", e.CloseBraceLoc.Start)
		}
		if e.IsSingleLine {
			d.sb.WriteString(" is_single_line")
		}
		if e.IsParenthesized {
			d.sb.WriteString(" is_parenthesized")
		}
		d.sb.WriteByte('\n')
		d.writeProperties(indent+1, e.Properties)
	case *js_ast.ESpread:
		fmt.Fprintf(&d.sb, "ESpread @%d\n", expr.Loc.Start)
		d.indent(indent + 1)
		d.sb.WriteString("value: ")
		d.writeExprInline(indent+1, e.Value)
	case *js_ast.ETemplate:
		fmt.Fprintf(&d.sb, "ETemplate @%d", expr.Loc.Start)
		if e.HeadLoc.Start != 0 {
			fmt.Fprintf(&d.sb, " head_loc=%d", e.HeadLoc.Start)
		}
		if e.LegacyOctalLoc.Start != 0 {
			fmt.Fprintf(&d.sb, " legacy_octal_loc=%d", e.LegacyOctalLoc.Start)
		}
		if e.CanBeUnwrappedIfUnused {
			d.sb.WriteString(" can_be_unwrapped_if_unused")
		}
		if e.TagWasOriginallyPropertyAccess {
			d.sb.WriteString(" tag_was_originally_property_access")
		}
		d.sb.WriteByte('\n')
		if e.TagOrNil.Data != nil {
			d.indent(indent + 1)
			d.sb.WriteString("tag: ")
			d.writeExprInline(indent+1, e.TagOrNil)
		}
		if e.HeadRaw != "" {
			d.indent(indent + 1)
			d.sb.WriteString("head_raw: ")
			d.writeBytes(e.HeadRaw)
			d.sb.WriteByte('\n')
		}
		if len(e.HeadCooked) > 0 {
			d.indent(indent + 1)
			d.sb.WriteString("head_cooked: ")
			d.writeUTF16(e.HeadCooked)
			d.sb.WriteByte('\n')
		}
		if len(e.Parts) > 0 {
			d.indent(indent + 1)
			fmt.Fprintf(&d.sb, "parts [%d]\n", len(e.Parts))
			for _, part := range e.Parts {
				d.indent(indent + 2)
				fmt.Fprintf(&d.sb, "TemplatePart @%d\n", part.TailLoc.Start)
				d.indent(indent + 3)
				d.sb.WriteString("value: ")
				d.writeExprInline(indent+3, part.Value)
				if part.TailRaw != "" {
					d.indent(indent + 3)
					d.sb.WriteString("tail_raw: ")
					d.writeBytes(part.TailRaw)
					d.sb.WriteByte('\n')
				}
				if len(part.TailCooked) > 0 {
					d.indent(indent + 3)
					d.sb.WriteString("tail_cooked: ")
					d.writeUTF16(part.TailCooked)
					d.sb.WriteByte('\n')
				}
			}
		}
	case *js_ast.EInlinedEnum:
		fmt.Fprintf(&d.sb, "EInlinedEnum @%d ", expr.Loc.Start)
		d.writeBytes(e.Comment) // Not necessarily UTF-8: this can come from a string literal
		d.sb.WriteByte('\n')
		d.indent(indent + 1)
		d.sb.WriteString("value: ")
		d.writeExprInline(indent+1, e.Value)
	case *js_ast.EAnnotation:
		fmt.Fprintf(&d.sb, "EAnnotation @%d", expr.Loc.Start)
		if e.Flags != 0 {
			fmt.Fprintf(&d.sb, " flags=%s", formatFlags(uint64(e.Flags), annotationFlagNames))
		}
		d.sb.WriteByte('\n')
		d.indent(indent + 1)
		d.sb.WriteString("value: ")
		d.writeExprInline(indent+1, e.Value)
	case *js_ast.EAwait:
		fmt.Fprintf(&d.sb, "EAwait @%d\n", expr.Loc.Start)
		d.indent(indent + 1)
		d.sb.WriteString("value: ")
		d.writeExprInline(indent+1, e.Value)
	case *js_ast.EYield:
		fmt.Fprintf(&d.sb, "EYield @%d", expr.Loc.Start)
		if e.IsStar {
			d.sb.WriteString(" is_star")
		}
		d.sb.WriteByte('\n')
		if e.ValueOrNil.Data != nil {
			d.indent(indent + 1)
			d.sb.WriteString("value: ")
			d.writeExprInline(indent+1, e.ValueOrNil)
		}
	case *js_ast.EIf:
		fmt.Fprintf(&d.sb, "EIf @%d\n", expr.Loc.Start)
		d.indent(indent + 1)
		d.sb.WriteString("test: ")
		d.writeExprInline(indent+1, e.Test)
		d.indent(indent + 1)
		d.sb.WriteString("yes: ")
		d.writeExprInline(indent+1, e.Yes)
		d.indent(indent + 1)
		d.sb.WriteString("no: ")
		d.writeExprInline(indent+1, e.No)
	default:
		panic(fmt.Sprintf("unknown expr type: %T", e))
	}
}

func (d *dumper) writeStmt(indent int, stmt js_ast.Stmt) {
	d.indent(indent)
	d.writeStmtInline(indent, stmt)
}

func (d *dumper) writeStmtInline(indent int, stmt js_ast.Stmt) {
	switch s := stmt.Data.(type) {
	case nil, *js_ast.SEmpty:
		fmt.Fprintf(&d.sb, "SEmpty @%d\n", stmt.Loc.Start)
	case *js_ast.SDebugger:
		fmt.Fprintf(&d.sb, "SDebugger @%d\n", stmt.Loc.Start)
	case *js_ast.STypeScript:
		fmt.Fprintf(&d.sb, "STypeScript @%d", stmt.Loc.Start)
		if s.WasDeclareClass {
			d.sb.WriteString(" was_declare_class")
		}
		d.sb.WriteByte('\n')
	case *js_ast.SComment:
		fmt.Fprintf(&d.sb, "SComment @%d ", stmt.Loc.Start)
		d.writeBytes(s.Text)
		if s.IsLegalComment {
			d.sb.WriteString(" is_legal_comment")
		}
		d.sb.WriteByte('\n')
	case *js_ast.SDirective:
		fmt.Fprintf(&d.sb, "SDirective @%d ", stmt.Loc.Start)
		d.writeUTF16(s.Value)
		if s.LegacyOctalLoc.Start != 0 {
			fmt.Fprintf(&d.sb, " legacy_octal_loc=%d", s.LegacyOctalLoc.Start)
		}
		d.sb.WriteByte('\n')
	case *js_ast.SBlock:
		fmt.Fprintf(&d.sb, "SBlock @%d", stmt.Loc.Start)
		if s.CloseBraceLoc.Start != 0 {
			fmt.Fprintf(&d.sb, " close_brace_loc=%d", s.CloseBraceLoc.Start)
		}
		d.sb.WriteByte('\n')
		if len(s.Stmts) > 0 {
			d.indent(indent + 1)
			fmt.Fprintf(&d.sb, "stmts [%d]\n", len(s.Stmts))
			for _, child := range s.Stmts {
				d.writeStmt(indent+2, child)
			}
		}
	case *js_ast.SExportClause:
		fmt.Fprintf(&d.sb, "SExportClause @%d", stmt.Loc.Start)
		if s.IsSingleLine {
			d.sb.WriteString(" is_single_line")
		}
		d.sb.WriteByte('\n')
		if len(s.Items) > 0 {
			d.writeClauseItems(indent+1, "items", s.Items)
		}
	case *js_ast.SExportFrom:
		fmt.Fprintf(&d.sb, "SExportFrom @%d namespace=", stmt.Loc.Start)
		d.writeRef(s.NamespaceRef)
		fmt.Fprintf(&d.sb, " import_record=%d", s.ImportRecordIndex)
		if s.IsSingleLine {
			d.sb.WriteString(" is_single_line")
		}
		d.sb.WriteByte('\n')
		if len(s.Items) > 0 {
			d.writeClauseItems(indent+1, "items", s.Items)
		}
	case *js_ast.SExportDefault:
		fmt.Fprintf(&d.sb, "SExportDefault @%d default_name=", stmt.Loc.Start)
		d.writeLocRef(s.DefaultName)
		d.sb.WriteByte('\n')
		d.indent(indent + 1)
		d.sb.WriteString("value: ")
		d.writeStmtInline(indent+1, s.Value)
	case *js_ast.SExportStar:
		fmt.Fprintf(&d.sb, "SExportStar @%d namespace=", stmt.Loc.Start)
		d.writeRef(s.NamespaceRef)
		fmt.Fprintf(&d.sb, " import_record=%d", s.ImportRecordIndex)
		if s.Alias != nil {
			d.sb.WriteString(" alias=")
			d.writeStr("ExportStarAlias.OriginalName", s.Alias.OriginalName)
			fmt.Fprintf(&d.sb, "@%d", s.Alias.Loc.Start)
		}
		d.sb.WriteByte('\n')
	case *js_ast.SExportEquals:
		fmt.Fprintf(&d.sb, "SExportEquals @%d\n", stmt.Loc.Start)
		d.indent(indent + 1)
		d.sb.WriteString("value: ")
		d.writeExprInline(indent+1, s.Value)
	case *js_ast.SLazyExport:
		fmt.Fprintf(&d.sb, "SLazyExport @%d\n", stmt.Loc.Start)
		d.indent(indent + 1)
		d.sb.WriteString("value: ")
		d.writeExprInline(indent+1, s.Value)
	case *js_ast.SExpr:
		fmt.Fprintf(&d.sb, "SExpr @%d", stmt.Loc.Start)
		if s.IsFromClassOrFnThatCanBeRemovedIfUnused {
			d.sb.WriteString(" is_from_class_or_fn_that_can_be_removed_if_unused")
		}
		d.sb.WriteByte('\n')
		d.indent(indent + 1)
		d.sb.WriteString("value: ")
		d.writeExprInline(indent+1, s.Value)
	case *js_ast.SEnum:
		fmt.Fprintf(&d.sb, "SEnum @%d name=", stmt.Loc.Start)
		d.writeLocRef(s.Name)
		d.sb.WriteString(" arg=")
		d.writeRef(s.Arg)
		if s.IsExport {
			d.sb.WriteString(" is_export")
		}
		d.sb.WriteByte('\n')
		if len(s.Values) > 0 {
			d.indent(indent + 1)
			fmt.Fprintf(&d.sb, "values [%d]\n", len(s.Values))
			for _, v := range s.Values {
				d.indent(indent + 2)
				fmt.Fprintf(&d.sb, "EnumValue @%d ", v.Loc.Start)
				d.writeUTF16(v.Name)
				d.sb.WriteByte(' ')
				d.writeRef(v.Ref)
				d.sb.WriteByte('\n')
				if v.ValueOrNil.Data != nil {
					d.indent(indent + 3)
					d.sb.WriteString("value: ")
					d.writeExprInline(indent+3, v.ValueOrNil)
				}
			}
		}
	case *js_ast.SNamespace:
		fmt.Fprintf(&d.sb, "SNamespace @%d name=", stmt.Loc.Start)
		d.writeLocRef(s.Name)
		d.sb.WriteString(" arg=")
		d.writeRef(s.Arg)
		if s.IsExport {
			d.sb.WriteString(" is_export")
		}
		d.sb.WriteByte('\n')
		if len(s.Stmts) > 0 {
			d.indent(indent + 1)
			fmt.Fprintf(&d.sb, "stmts [%d]\n", len(s.Stmts))
			for _, child := range s.Stmts {
				d.writeStmt(indent+2, child)
			}
		}
	case *js_ast.SFunction:
		fmt.Fprintf(&d.sb, "SFunction @%d", stmt.Loc.Start)
		if s.IsExport {
			d.sb.WriteString(" is_export")
		}
		d.sb.WriteByte('\n')
		d.writeFn(indent+1, s.Fn)
	case *js_ast.SClass:
		fmt.Fprintf(&d.sb, "SClass @%d", stmt.Loc.Start)
		if s.IsExport {
			d.sb.WriteString(" is_export")
		}
		d.sb.WriteByte('\n')
		d.writeClass(indent+1, s.Class)
	case *js_ast.SLabel:
		fmt.Fprintf(&d.sb, "SLabel @%d name=", stmt.Loc.Start)
		d.writeLocRef(s.Name)
		if s.IsSingleLineStmt {
			d.sb.WriteString(" is_single_line_stmt")
		}
		d.sb.WriteByte('\n')
		d.indent(indent + 1)
		d.sb.WriteString("stmt: ")
		d.writeStmtInline(indent+1, s.Stmt)
	case *js_ast.SIf:
		fmt.Fprintf(&d.sb, "SIf @%d", stmt.Loc.Start)
		if s.IsSingleLineYes {
			d.sb.WriteString(" is_single_line_yes")
		}
		if s.IsSingleLineNo {
			d.sb.WriteString(" is_single_line_no")
		}
		d.sb.WriteByte('\n')
		d.indent(indent + 1)
		d.sb.WriteString("test: ")
		d.writeExprInline(indent+1, s.Test)
		d.indent(indent + 1)
		d.sb.WriteString("yes: ")
		d.writeStmtInline(indent+1, s.Yes)
		if s.NoOrNil.Data != nil {
			d.indent(indent + 1)
			d.sb.WriteString("no: ")
			d.writeStmtInline(indent+1, s.NoOrNil)
		}
	case *js_ast.SFor:
		fmt.Fprintf(&d.sb, "SFor @%d", stmt.Loc.Start)
		if s.IsSingleLineBody {
			d.sb.WriteString(" is_single_line_body")
		}
		if s.IsLoweredForAwait {
			d.sb.WriteString(" is_lowered_for_await")
		}
		d.sb.WriteByte('\n')
		if s.InitOrNil.Data != nil {
			d.indent(indent + 1)
			d.sb.WriteString("init: ")
			d.writeStmtInline(indent+1, s.InitOrNil)
		}
		if s.TestOrNil.Data != nil {
			d.indent(indent + 1)
			d.sb.WriteString("test: ")
			d.writeExprInline(indent+1, s.TestOrNil)
		}
		if s.UpdateOrNil.Data != nil {
			d.indent(indent + 1)
			d.sb.WriteString("update: ")
			d.writeExprInline(indent+1, s.UpdateOrNil)
		}
		d.indent(indent + 1)
		d.sb.WriteString("body: ")
		d.writeStmtInline(indent+1, s.Body)
	case *js_ast.SForIn:
		fmt.Fprintf(&d.sb, "SForIn @%d", stmt.Loc.Start)
		if s.IsSingleLineBody {
			d.sb.WriteString(" is_single_line_body")
		}
		d.sb.WriteByte('\n')
		d.indent(indent + 1)
		d.sb.WriteString("init: ")
		d.writeStmtInline(indent+1, s.Init)
		d.indent(indent + 1)
		d.sb.WriteString("value: ")
		d.writeExprInline(indent+1, s.Value)
		d.indent(indent + 1)
		d.sb.WriteString("body: ")
		d.writeStmtInline(indent+1, s.Body)
	case *js_ast.SForOf:
		fmt.Fprintf(&d.sb, "SForOf @%d", stmt.Loc.Start)
		if s.Await != (logger.Range{}) {
			d.sb.WriteString(" await=")
			d.writeRange(s.Await)
		}
		if s.IsSingleLineBody {
			d.sb.WriteString(" is_single_line_body")
		}
		d.sb.WriteByte('\n')
		d.indent(indent + 1)
		d.sb.WriteString("init: ")
		d.writeStmtInline(indent+1, s.Init)
		d.indent(indent + 1)
		d.sb.WriteString("value: ")
		d.writeExprInline(indent+1, s.Value)
		d.indent(indent + 1)
		d.sb.WriteString("body: ")
		d.writeStmtInline(indent+1, s.Body)
	case *js_ast.SDoWhile:
		fmt.Fprintf(&d.sb, "SDoWhile @%d\n", stmt.Loc.Start)
		d.indent(indent + 1)
		d.sb.WriteString("body: ")
		d.writeStmtInline(indent+1, s.Body)
		d.indent(indent + 1)
		d.sb.WriteString("test: ")
		d.writeExprInline(indent+1, s.Test)
	case *js_ast.SWhile:
		fmt.Fprintf(&d.sb, "SWhile @%d", stmt.Loc.Start)
		if s.IsSingleLineBody {
			d.sb.WriteString(" is_single_line_body")
		}
		d.sb.WriteByte('\n')
		d.indent(indent + 1)
		d.sb.WriteString("test: ")
		d.writeExprInline(indent+1, s.Test)
		d.indent(indent + 1)
		d.sb.WriteString("body: ")
		d.writeStmtInline(indent+1, s.Body)
	case *js_ast.SWith:
		fmt.Fprintf(&d.sb, "SWith @%d", stmt.Loc.Start)
		if s.BodyLoc.Start != 0 {
			fmt.Fprintf(&d.sb, " body_loc=%d", s.BodyLoc.Start)
		}
		if s.IsSingleLineBody {
			d.sb.WriteString(" is_single_line_body")
		}
		d.sb.WriteByte('\n')
		d.indent(indent + 1)
		d.sb.WriteString("value: ")
		d.writeExprInline(indent+1, s.Value)
		d.indent(indent + 1)
		d.sb.WriteString("body: ")
		d.writeStmtInline(indent+1, s.Body)
	case *js_ast.STry:
		fmt.Fprintf(&d.sb, "STry @%d", stmt.Loc.Start)
		if s.BlockLoc.Start != 0 {
			fmt.Fprintf(&d.sb, " block_loc=%d", s.BlockLoc.Start)
		}
		d.sb.WriteByte('\n')
		d.indent(indent + 1)
		d.sb.WriteString("block:\n")
		d.writeSBlockFields(indent+2, s.Block)
		if s.Catch != nil {
			d.indent(indent + 1)
			fmt.Fprintf(&d.sb, "catch: @%d", s.Catch.Loc.Start)
			if s.Catch.BlockLoc.Start != 0 {
				fmt.Fprintf(&d.sb, " block_loc=%d", s.Catch.BlockLoc.Start)
			}
			d.sb.WriteByte('\n')
			if s.Catch.BindingOrNil.Data != nil {
				d.indent(indent + 2)
				d.sb.WriteString("binding: ")
				d.writeBindingInline(indent+2, s.Catch.BindingOrNil)
			}
			d.writeSBlockFields(indent+2, s.Catch.Block)
		}
		if s.Finally != nil {
			d.indent(indent + 1)
			fmt.Fprintf(&d.sb, "finally: @%d\n", s.Finally.Loc.Start)
			d.writeSBlockFields(indent+2, s.Finally.Block)
		}
	case *js_ast.SSwitch:
		fmt.Fprintf(&d.sb, "SSwitch @%d", stmt.Loc.Start)
		if s.BodyLoc.Start != 0 {
			fmt.Fprintf(&d.sb, " body_loc=%d", s.BodyLoc.Start)
		}
		if s.CloseBraceLoc.Start != 0 {
			fmt.Fprintf(&d.sb, " close_brace_loc=%d", s.CloseBraceLoc.Start)
		}
		d.sb.WriteByte('\n')
		d.indent(indent + 1)
		d.sb.WriteString("test: ")
		d.writeExprInline(indent+1, s.Test)
		if len(s.Cases) > 0 {
			d.indent(indent + 1)
			fmt.Fprintf(&d.sb, "cases [%d]\n", len(s.Cases))
			for _, c := range s.Cases {
				d.indent(indent + 2)
				fmt.Fprintf(&d.sb, "Case @%d\n", c.Loc.Start)
				if c.ValueOrNil.Data != nil {
					d.indent(indent + 3)
					d.sb.WriteString("value: ")
					d.writeExprInline(indent+3, c.ValueOrNil)
				}
				if len(c.Body) > 0 {
					d.indent(indent + 3)
					fmt.Fprintf(&d.sb, "body [%d]\n", len(c.Body))
					for _, bs := range c.Body {
						d.writeStmt(indent+4, bs)
					}
				}
			}
		}
	case *js_ast.SImport:
		fmt.Fprintf(&d.sb, "SImport @%d namespace=", stmt.Loc.Start)
		d.writeRef(s.NamespaceRef)
		fmt.Fprintf(&d.sb, " import_record=%d", s.ImportRecordIndex)
		if s.DefaultName != nil {
			d.sb.WriteString(" default_name=")
			d.writeLocRef(*s.DefaultName)
		}
		if s.StarNameLoc != nil {
			fmt.Fprintf(&d.sb, " star_name_loc=%d", s.StarNameLoc.Start)
		}
		if s.IsSingleLine {
			d.sb.WriteString(" is_single_line")
		}
		d.sb.WriteByte('\n')
		if s.Items != nil {
			d.writeClauseItems(indent+1, "items", *s.Items)
		}
	case *js_ast.SReturn:
		fmt.Fprintf(&d.sb, "SReturn @%d\n", stmt.Loc.Start)
		if s.ValueOrNil.Data != nil {
			d.indent(indent + 1)
			d.sb.WriteString("value: ")
			d.writeExprInline(indent+1, s.ValueOrNil)
		}
	case *js_ast.SThrow:
		fmt.Fprintf(&d.sb, "SThrow @%d\n", stmt.Loc.Start)
		d.indent(indent + 1)
		d.sb.WriteString("value: ")
		d.writeExprInline(indent+1, s.Value)
	case *js_ast.SLocal:
		fmt.Fprintf(&d.sb, "SLocal @%d %s", stmt.Loc.Start, localKindName(s.Kind))
		if s.IsExport {
			d.sb.WriteString(" is_export")
		}
		if s.WasTSImportEquals {
			d.sb.WriteString(" was_ts_import_equals")
		}
		d.sb.WriteByte('\n')
		if len(s.Decls) > 0 {
			d.indent(indent + 1)
			fmt.Fprintf(&d.sb, "decls [%d]\n", len(s.Decls))
			for _, decl := range s.Decls {
				d.indent(indent + 2)
				d.sb.WriteString("Decl\n")
				d.indent(indent + 3)
				d.sb.WriteString("binding: ")
				d.writeBindingInline(indent+3, decl.Binding)
				if decl.ValueOrNil.Data != nil {
					d.indent(indent + 3)
					d.sb.WriteString("value: ")
					d.writeExprInline(indent+3, decl.ValueOrNil)
				}
			}
		}
	case *js_ast.SBreak:
		fmt.Fprintf(&d.sb, "SBreak @%d", stmt.Loc.Start)
		if s.Label != nil {
			d.sb.WriteString(" label=")
			d.writeLocRef(*s.Label)
		}
		d.sb.WriteByte('\n')
	case *js_ast.SContinue:
		fmt.Fprintf(&d.sb, "SContinue @%d", stmt.Loc.Start)
		if s.Label != nil {
			d.sb.WriteString(" label=")
			d.writeLocRef(*s.Label)
		}
		d.sb.WriteByte('\n')
	default:
		panic(fmt.Sprintf("unknown stmt type: %T", s))
	}
}
