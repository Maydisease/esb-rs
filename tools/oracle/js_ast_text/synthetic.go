package main

import (
	"math"

	"github.com/evanw/esbuild/internal/ast"
	"github.com/evanw/esbuild/internal/helpers"
	"github.com/evanw/esbuild/internal/js_ast"
	"github.com/evanw/esbuild/internal/logger"
)

type syntheticCase struct {
	name string
	tree js_ast.AST
}

func syntheticCases() []syntheticCase {
	loc := func(n int32) logger.Loc { return logger.Loc{Start: n} }
	rng := func(s, l int32) logger.Range { return logger.Range{Loc: loc(s), Len: l} }
	ref := func(s, i uint32) ast.Ref { return ast.Ref{SourceIndex: s, InnerIndex: i} }
	locRef := func(s, i uint32, l int32) ast.LocRef { return ast.LocRef{Loc: loc(l), Ref: ref(s, i)} }

	// Shared TSNamespaceMembers map for testing sibling namespace sharing and nested namespaces
	nestedNS := js_ast.TSNamespaceMembers{
		"numVal": {
			Data:        &js_ast.TSNamespaceMemberEnumNumber{Value: math.Copysign(0, -1)},
			Loc:         loc(5),
			IsEnumValue: true,
		},
		"strVal": {
			Data:        &js_ast.TSNamespaceMemberEnumString{Value: []uint16{'a', 0xD800, 0x0000, 'b'}},
			Loc:         loc(6),
			IsEnumValue: true,
		},
	}
	sharedNS := js_ast.TSNamespaceMembers{
		"prop": {
			Data:        &js_ast.TSNamespaceMemberProperty{},
			Loc:         loc(3),
			IsEnumValue: false,
		},
		"sub": {
			Data:        &js_ast.TSNamespaceMemberNamespace{ExportedMembers: nestedNS},
			Loc:         loc(4),
			IsEnumValue: false,
		},
	}

	rootScope := &js_ast.Scope{
		Kind:                    js_ast.ScopeEntry,
		StrictMode:              js_ast.ExplicitStrictMode,
		UseStrictLoc:            loc(1),
		Label:                   locRef(0, 1, 2),
		LabelStmtIsLoop:         true,
		ContainsDirectEval:      true,
		ForbidArguments:         true,
		IsAfterConstLocalPrefix: true,
		Members: map[string]js_ast.ScopeMember{
			"foo": {Ref: ref(0, 0), Loc: loc(10)},
		},
		Replaced:  []js_ast.ScopeMember{{Ref: ref(0, 1), Loc: loc(11)}},
		Generated: []ast.Ref{ref(0, 2), ast.InvalidRef},
	}
	child1 := &js_ast.Scope{
		Parent:     rootScope,
		Kind:       js_ast.ScopeEntry,
		StrictMode: js_ast.ImplicitStrictModeTSAlwaysStrict,
		TSNamespace: &js_ast.TSNamespaceScope{
			ExportedMembers: sharedNS,
			LazilyGeneratedProperyAccesses: map[string]ast.Ref{
				"prop": ref(0, 3),
			},
			ArgRef:      ref(0, 4),
			IsEnumScope: false,
		},
	}
	child2 := &js_ast.Scope{
		Parent:     rootScope,
		Kind:       js_ast.ScopeEntry,
		StrictMode: js_ast.ImplicitStrictModeJSXAutomaticRuntime,
		TSNamespace: &js_ast.TSNamespaceScope{
			ExportedMembers: sharedNS, // Shared with child1!
			ArgRef:          ref(0, 5),
			IsEnumScope:     true,
		},
	}
	rootScope.Children = []*js_ast.Scope{child1, child2}

	var cf ast.CharFreq
	for i := range cf {
		cf[i] = int32(i*3 - 10)
	}

	emptyItems := []js_ast.ClauseItem{}
	starLoc := loc(77)
	defaultName := locRef(0, 0, 12)
	fnName := locRef(0, 1, 13)
	clsName := locRef(0, 2, 14)
	brkLabel := locRef(0, 3, 15)
	contLabel := locRef(0, 4, 16)

	fullAST := js_ast.AST{
		ModuleTypeData: js_ast.ModuleTypeData{
			Type:  js_ast.ModuleESM_PackageJSON,
			Range: rng(10, 20),
			Source: &logger.Source{
				Index:          7,
				IdentifierName: "pkg_json",
				PrettyPaths:    logger.PrettyPaths{Abs: "/abs/package.json", Rel: "package.json"},
				Contents:       "{\"type\":\"module\"}\x00\xff\xfe",
				KeyPath: logger.Path{
					Text:             "/abs/package.json",
					Namespace:        "file",
					IgnoredSuffix:    "?query",
					Flags:            logger.PathDisabled,
					ImportAttributes: logger.EncodeImportAttributes(map[string]string{"type": "json", "a": "b"}),
				},
			},
		},
		ExportsKind:              js_ast.ExportsESMWithDynamicFallback,
		ExportsRef:               ref(0, 0),
		ModuleRef:                ref(0, 1),
		WrapperRef:               ast.InvalidRef,
		ApproximateLineCount:     42,
		NestedScopeSlotCounts:    ast.SlotCounts{1, 2, 3, 4},
		HasLazyExport:            true,
		UsesExportsRef:           true,
		UsesModuleRef:            true,
		ExportKeyword:            rng(1, 6),
		TopLevelAwaitKeyword:     rng(7, 5),
		LiveTopLevelAwaitKeyword: rng(12, 5),
		SourceMapComment:         logger.Span{Text: "app.js.map", Range: rng(100, 30)},
		Hashbang:                 "#!/usr/bin/env node\x1f !\"\\}~\x7f\x80\xff\n",
		URLForCSS:                "url(\x1f !\"\\}~\x7f\u0080\U0001f600)",
		Directives:               []string{"use strict", "bad\xed\xa0\x80utf8"},
		CharFreq:                 &cf,
		ManifestForYarnPnP:       js_ast.Expr{Loc: loc(99), Data: &js_ast.EBoolean{Value: true}},
		ExprComments: map[logger.Loc][]string{
			loc(5):  {"/* raw \xff\x00 */", "// line"},
			loc(20): {"/* @__PURE__ */"},
		},
		TopLevelSymbolToPartsFromParser: map[ast.Ref][]uint32{
			ref(0, 0): {0, 1},
		},
		TSEnums: map[ast.Ref]map[string]js_ast.TSEnumValue{
			ref(0, 0): {
				"emptyStr": {String: []uint16{}, Number: 0},
				"strAndNo": {String: []uint16{'x', 0xDC00}, Number: 3.5},
				"zeroNum":  {String: nil, Number: 0},
				"negZero":  {String: nil, Number: math.Copysign(0, -1)},
				"nanVal":   {String: nil, Number: math.Float64frombits(0x7ff8000000000005)},
			},
		},
		ConstValues: map[ast.Ref]js_ast.ConstValue{
			ref(0, 0): {Kind: js_ast.ConstValueNumber, Number: math.Inf(-1)},
			ref(0, 1): {Kind: js_ast.ConstValueString, String: []uint16{'o', 'k', 0xD800}},
			ref(0, 2): {Kind: js_ast.ConstValueNull},
			ref(0, 3): {Kind: js_ast.ConstValueUndefined},
			ref(0, 4): {Kind: js_ast.ConstValueTrue},
			ref(0, 5): {Kind: js_ast.ConstValueFalse},
		},
		MangledProps:  map[string]ast.Ref{"foo_": ref(0, 2)},
		ReservedProps: map[string]bool{"bar": true, "baz": false},
		NamedImports: map[ast.Ref]js_ast.NamedImport{
			ref(0, 1): {
				Alias:              "imp",
				LocalPartsWithUses: []uint32{0, 1},
				AliasLoc:           loc(15),
				NamespaceRef:       ref(0, 2),
				ImportRecordIndex:  0,
				AliasIsStar:        true,
				IsExported:         true,
			},
		},
		NamedExports: map[string]js_ast.NamedExport{
			"default": {Ref: ref(0, 0), AliasLoc: loc(25)},
		},
		ExportStarImportRecords: []uint32{0, 1},
		Symbols: []ast.Symbol{
			{
				OriginalName:     "sym0",
				Kind:             ast.SymbolOther,
				Link:             ast.InvalidRef,
				UseCountEstimate: 3,
				ChunkIndex:       ast.MakeIndex32(0),
				NestedScopeSlot:  ast.MakeIndex32(5),
				Flags:            ast.MustNotBeRenamed | ast.WasExported | ast.CallCanBeUnwrappedIfUnused | ast.SymbolFlags(1<<15),
				ImportItemStatus: ast.ImportItemGenerated,
				NamespaceAlias:   &ast.NamespaceAlias{Alias: "nsAlias", NamespaceRef: ref(0, 1)},
			},
			{
				OriginalName:     "sym1",
				Kind:             ast.SymbolPrivateStaticGetSetPair,
				Link:             ref(0, 0),
				ImportItemStatus: ast.ImportItemMissing,
			},
		},
		ModuleScope: rootScope,
		ImportRecords: []ast.ImportRecord{
			{
				Kind:            ast.ImportStmt,
				Phase:           ast.DeferPhase,
				Range:           rng(30, 10),
				ErrorHandlerLoc: loc(40),
				SourceIndex:     ast.MakeIndex32(0),
				CopySourceIndex: ast.MakeIndex32(2),
				Flags:           ast.IsUnused | ast.ContainsImportStar | ast.ContainsUniqueKey | ast.ImportRecordFlags(1<<15),
				Path: logger.Path{
					Text:             "./mod.js",
					Namespace:        "file",
					IgnoredSuffix:    "#hash",
					Flags:            logger.PathDisabled,
					ImportAttributes: logger.EncodeImportAttributes(map[string]string{"type": "json"}),
				},
				AssertOrWith: &ast.ImportAssertOrWith{
					Keyword:            ast.WithKeyword,
					KeywordLoc:         loc(41),
					InnerOpenBraceLoc:  loc(42),
					InnerCloseBraceLoc: loc(43),
					OuterOpenBraceLoc:  loc(44),
					OuterCloseBraceLoc: loc(45),
					Entries: []ast.AssertOrWithEntry{
						{
							Key:             []uint16{'t', 'y', 'p', 'e'},
							Value:           []uint16{'j', 's', 'o', 'n', 0xD800},
							KeyLoc:          loc(46),
							ValueLoc:        loc(47),
							PreferQuotedKey: true,
						},
					},
				},
				GlobPattern: &ast.GlobPattern{
					Kind:        ast.ImportDynamic,
					ExportAlias: "exp",
					Parts: []helpers.GlobPart{
						{Prefix: "./dir/", Wildcard: helpers.GlobAllExceptSlash},
						{Prefix: "/sub/", Wildcard: helpers.GlobAllIncludingSlash},
						{Prefix: ".js", Wildcard: helpers.GlobNone},
					},
				},
			},
		},
		Parts: []js_ast.Part{
			{
				CanBeRemovedIfUnused: true,
				ForceTreeShaking:     true,
				IsLive:               true,
				Scopes:               []*js_ast.Scope{rootScope, child1},
				ImportRecordIndices:  []uint32{0},
				DeclaredSymbols: []js_ast.DeclaredSymbol{
					{Ref: ref(0, 0), IsTopLevel: true},
					{Ref: ref(0, 1), IsTopLevel: false},
				},
				SymbolUses: map[ast.Ref]js_ast.SymbolUse{
					ref(0, 0): {CountEstimate: 5},
				},
				SymbolCallUses: map[ast.Ref]js_ast.SymbolCallUse{
					ref(0, 1): {CallCountEstimate: 2, SingleArgNonSpreadCallCountEstimate: 1},
				},
				ImportSymbolPropertyUses: map[ast.Ref]map[string]js_ast.SymbolUse{
					ref(0, 1): {"prop": {CountEstimate: 4}},
				},
				Dependencies: []js_ast.Dependency{
					{SourceIndex: 1, PartIndex: 2},
				},
				Stmts: []js_ast.Stmt{
					{Loc: loc(1), Data: &js_ast.SEmpty{}},
					{Loc: loc(2), Data: &js_ast.SDebugger{}},
					{Loc: loc(3), Data: &js_ast.STypeScript{WasDeclareClass: true}},
					{Loc: loc(4), Data: &js_ast.SComment{Text: "/* \xff\x00\n */", IsLegalComment: true}},
					{Loc: loc(5), Data: &js_ast.SDirective{Value: []uint16{'u', 's', 'e', 0xD800}, LegacyOctalLoc: loc(6)}},
					{Loc: loc(7), Data: &js_ast.SLazyExport{
						Value: js_ast.Expr{Loc: loc(8), Data: &js_ast.EArray{
							CommaAfterSpread: loc(9),
							CloseBracketLoc:  loc(10),
							IsSingleLine:     true,
							IsParenthesized:  true,
							Items: []js_ast.Expr{
								{Loc: loc(11), Data: &js_ast.ENumber{Value: 0}},
								{Loc: loc(12), Data: &js_ast.ENumber{Value: math.Copysign(0, -1)}},
								{Loc: loc(13), Data: &js_ast.ENumber{Value: math.Inf(1)}},
								{Loc: loc(14), Data: &js_ast.ENumber{Value: math.Inf(-1)}},
								{Loc: loc(15), Data: &js_ast.ENumber{Value: math.Float64frombits(0x7ff8000000000001)}},
								{Loc: loc(16), Data: &js_ast.ENumber{Value: math.Float64frombits(0xfff8000000001234)}},
								{Loc: loc(17), Data: &js_ast.ENumber{Value: 1053.74566650390625}},
								{Loc: loc(18), Data: &js_ast.ESuper{}},
								{Loc: loc(19), Data: &js_ast.ENull{}},
								{Loc: loc(20), Data: &js_ast.EUndefined{}},
								{Loc: loc(21), Data: &js_ast.EThis{}},
								{Loc: loc(22), Data: &js_ast.EMissing{}},
								{Loc: loc(23), Data: &js_ast.ENewTarget{Range: rng(23, 10)}},
								{Loc: loc(24), Data: &js_ast.EImportMeta{RangeLen: 11}},
								{Loc: loc(25), Data: &js_ast.ERegExp{Value: "/a\xff/g"}},
								{Loc: loc(26), Data: &js_ast.EJSXText{Raw: "text\x00\xff"}},
								{Loc: loc(27), Data: &js_ast.EBigInt{Value: "12345678901234567890"}},
								{Loc: loc(28), Data: &js_ast.EInlinedEnum{Comment: "Foo.Bar", Value: js_ast.Expr{Loc: loc(29), Data: &js_ast.ENumber{Value: 7}}}},
								{Loc: loc(30), Data: &js_ast.EAnnotation{Flags: js_ast.CanBeRemovedIfUnusedFlag | js_ast.AnnotationFlags(1<<7), Value: js_ast.Expr{Loc: loc(31), Data: &js_ast.ENull{}}}},
								{Loc: loc(32), Data: &js_ast.ERequireString{ImportRecordIndex: 0, CloseParenLoc: loc(33)}},
								{Loc: loc(34), Data: &js_ast.ERequireResolveString{ImportRecordIndex: 0, CloseParenLoc: loc(35)}},
								{Loc: loc(36), Data: &js_ast.EImportString{ImportRecordIndex: 0, CloseParenLoc: loc(37)}},
								{Loc: loc(38), Data: &js_ast.EImportCall{
									Expr:          js_ast.Expr{Loc: loc(39), Data: &js_ast.EString{Value: []uint16{0x001F, 0x0020, 0x0021, 0x007D, 0x007E, 0x007F, 0x0080, 0xD800, 0xDC00}}},
									OptionsOrNil:  js_ast.Expr{Loc: loc(40), Data: &js_ast.EObject{}},
									CloseParenLoc: loc(41),
									Phase:         ast.SourcePhase,
								}},
								{Loc: loc(42), Data: &js_ast.ENameOfSymbol{Ref: ref(0, 0), HasPropertyKeyComment: true}},
								{Loc: loc(43), Data: &js_ast.EImportIdentifier{Ref: ref(0, 1), PreferQuotedKey: true, WasOriginallyIdentifier: true}},
								{Loc: loc(44), Data: &js_ast.EPrivateIdentifier{Ref: ref(0, 1)}},
								{Loc: loc(45), Data: &js_ast.EJSXElement{
									TagOrNil: js_ast.Expr{Loc: loc(46), Data: &js_ast.EIdentifier{Ref: ref(0, 0)}},
									NullableChildren: []js_ast.Expr{
										{Loc: loc(47), Data: nil},
										{Loc: loc(48), Data: &js_ast.EJSXText{Raw: "hi"}},
									},
									CloseLoc:        loc(49),
									IsTagSingleLine: true,
								}},
							},
						}},
					}},
					{Loc: loc(50), Data: &js_ast.SImport{
						DefaultName:       &defaultName,
						Items:             &emptyItems, // Non-nil empty slice!
						StarNameLoc:       &starLoc,
						NamespaceRef:      ref(0, 1),
						ImportRecordIndex: 0,
						IsSingleLine:      true,
					}},
					{Loc: loc(51), Data: &js_ast.SImport{
						Items:             nil, // Nil slice!
						NamespaceRef:      ref(0, 1),
						ImportRecordIndex: 0,
					}},
					{Loc: loc(52), Data: &js_ast.SFunction{
						IsExport: true,
						Fn: js_ast.Fn{
							Name:                     &fnName,
							ArgumentsRef:             ref(0, 0),
							OpenParenLoc:             loc(53),
							IsAsync:                  true,
							IsGenerator:              true,
							HasRestArg:               true,
							HasIfScope:               true,
							HasNoSideEffectsComment:  true,
							IsUniqueFormalParameters: true,
						},
					}},
					{Loc: loc(54), Data: &js_ast.SClass{
						IsExport: true,
						Class: js_ast.Class{
							Name:                          &clsName,
							ClassKeyword:                  rng(54, 5),
							BodyLoc:                       loc(60),
							CloseBraceLoc:                 loc(70),
							ShouldLowerStandardDecorators: true,
							UseDefineForClassFields:       true,
						},
					}},
					{Loc: loc(71), Data: &js_ast.SBreak{Label: &brkLabel}},
					{Loc: loc(72), Data: &js_ast.SContinue{Label: &contLabel}},
					{Loc: loc(73), Data: &js_ast.SExportEquals{
						Value: js_ast.Expr{Loc: loc(74), Data: &js_ast.EIdentifier{
							Ref:                        ref(0, 0),
							MustKeepDueToWithStmt:      true,
							CanBeRemovedIfUnused:       true,
							CallCanBeUnwrappedIfUnused: true,
						}},
					}},
					{Loc: loc(75), Data: &js_ast.SEnum{
						Name:     locRef(0, 0, 76),
						Arg:      ref(0, 1),
						IsExport: true,
						Values: []js_ast.EnumValue{
							{
								Loc:        loc(77),
								Name:       []uint16{'A', 0xD800},
								Ref:        ref(0, 2),
								ValueOrNil: js_ast.Expr{Loc: loc(78), Data: &js_ast.ENumber{Value: 1}},
							},
							{
								Loc:  loc(79),
								Name: []uint16{'B'},
								Ref:  ref(0, 3),
							},
						},
					}},
					{Loc: loc(80), Data: &js_ast.SNamespace{
						Name:     locRef(0, 0, 81),
						Arg:      ref(0, 1),
						IsExport: true,
						Stmts: []js_ast.Stmt{
							{Loc: loc(82), Data: &js_ast.SEmpty{}},
						},
					}},
					{Loc: loc(83), Data: &js_ast.SExportStar{
						Alias:             &js_ast.ExportStarAlias{OriginalName: "ns", Loc: loc(84)},
						NamespaceRef:      ref(0, 1),
						ImportRecordIndex: 0,
					}},
				},
			},
		},
	}

	return []syntheticCase{
		{name: "synthetic_full_ast", tree: fullAST},
	}
}
