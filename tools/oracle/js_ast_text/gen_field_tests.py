#!/usr/bin/env python3
"""Generates internal/js_ast_text/tests/field_losslessness.rs by parsing the
actual Rust AST struct definitions and emitting one mutation test per pub field
of every AST node and helper struct.
"""

import os
import re
import sys

ROOT = os.path.abspath(os.path.join(os.path.dirname(__file__), "..", "..", ".."))
OUT = os.path.join(ROOT, "internal/js_ast_text/tests/field_losslessness.rs")


def strip_line_comments(text: str) -> str:
    return re.sub(r"//[^\n]*", "", text)


def split_top_level_commas(body: str):
    parts = []
    depth = 0
    start = 0
    for i, c in enumerate(body):
        if c in "<([":
            depth += 1
        elif c in ">)]":
            depth -= 1
        elif c == "," and depth == 0:
            parts.append(body[start:i])
            start = i + 1
    parts.append(body[start:])
    return parts


def parse_structs(rel_path: str):
    path = os.path.join(ROOT, rel_path)
    text = strip_line_comments(open(path, "r", encoding="utf-8").read())
    structs = {}
    for m in re.finditer(r"pub\s+struct\s+(\w+)(?:<[^>]*>)?\s*\{", text):
        name = m.group(1)
        pos = m.end()
        depth = 1
        while pos < len(text) and depth > 0:
            if text[pos] == "{":
                depth += 1
            elif text[pos] == "}":
                depth -= 1
            pos += 1
        body = text[m.end() : pos - 1]
        fields = []
        for line in split_top_level_commas(body):
            line = line.strip()
            fm = re.match(r"pub\s+(r#\w+|\w+)\s*:\s*(.+)$", line, re.S)
            if fm:
                fname = fm.group(1)
                ftype = " ".join(fm.group(2).split())
                fields.append((fname, ftype))
        structs[name] = fields
    return structs


# Non-AST structs in js_ast.rs that don't appear in an AST
SKIP_JS_AST = {"OpTableEntry", "ScopeTree"}

# AST-embedded structs from ast, logger, helpers
EXTRA_STRUCTS = {
    "internal/ast/src/lib.rs": [
        "ImportRecord",
        "ImportAssertOrWith",
        "AssertOrWithEntry",
        "GlobPattern",
        "Symbol",
        "NamespaceAlias",
        "Ref",
        "LocRef",
    ],
    "internal/logger/src/lib.rs": [
        "Loc",
        "Range",
        "Span",
        "Path",
        "PrettyPaths",
        "Source",
    ],
    "internal/helpers/src/glob.rs": [
        "GlobPart",
    ],
}

# For each struct, specify: (setup_code, get_mut_target_expr)
# Setup builds `ast: AST<'a>` (using `alloc`).
# After dump + load into `let mut ast = load(&base, alloc);`,
# `get_mut_target_expr` yields `&mut StructType`!
HARNESS = {
    # Helpers
    "Decorator": (
        "ast_with_stmt(alloc, Stmt { loc: Loc::default(), data: S::SClass(alloc.new_box(SClass { class: Class { decorators: alloc.vec_from_std(vec![Decorator::default()]), ..Default::default() }, ..Default::default() })) })",
        "match &mut ast.parts[0].stmts[0].data { S::SClass(s) => &mut s.class.decorators[0], _ => unreachable!() }",
    ),
    "ClassStaticBlock": (
        "ast_with_stmt(alloc, Stmt { loc: Loc::default(), data: S::SClass(alloc.new_box(SClass { class: Class { properties: alloc.vec_from_std(vec![Property { class_static_block: Some(alloc.new_box(ClassStaticBlock::default())), ..Default::default() }]), ..Default::default() }, ..Default::default() })) })",
        "match &mut ast.parts[0].stmts[0].data { S::SClass(s) => s.class.properties[0].class_static_block.as_deref_mut().unwrap(), _ => unreachable!() }",
    ),
    "Property": (
        "ast_with_expr(alloc, Expr { loc: Loc::default(), data: E::EObject(alloc.new_box(EObject { properties: alloc.vec_from_std(vec![Property::default()]), ..Default::default() })) })",
        "match &mut first_expr(&mut ast).data { E::EObject(e) => &mut e.properties[0], _ => unreachable!() }",
    ),
    "PropertyBinding": (
        "ast_with_binding(alloc, Binding { loc: Loc::default(), data: B::BObject(alloc.new_box(BObject { properties: alloc.vec_from_std(vec![PropertyBinding::default()]), ..Default::default() })) })",
        "match &mut first_binding(&mut ast).data { B::BObject(b) => &mut b.properties[0], _ => unreachable!() }",
    ),
    "Arg": (
        "ast_with_expr(alloc, Expr { loc: Loc::default(), data: E::EArrow(alloc.new_box(EArrow { args: alloc.vec_from_std(vec![Arg::default()]), ..Default::default() })) })",
        "match &mut first_expr(&mut ast).data { E::EArrow(e) => &mut e.args[0], _ => unreachable!() }",
    ),
    "Fn": (
        "ast_with_expr(alloc, Expr { loc: Loc::default(), data: E::EFunction(alloc.new_box(EFunction::default())) })",
        "match &mut first_expr(&mut ast).data { E::EFunction(e) => &mut e.r#fn, _ => unreachable!() }",
    ),
    "FnBody": (
        "ast_with_expr(alloc, Expr { loc: Loc::default(), data: E::EArrow(alloc.new_box(EArrow::default())) })",
        "match &mut first_expr(&mut ast).data { E::EArrow(e) => &mut e.body, _ => unreachable!() }",
    ),
    "Class": (
        "ast_with_expr(alloc, Expr { loc: Loc::default(), data: E::EClass(alloc.new_box(EClass::default())) })",
        "match &mut first_expr(&mut ast).data { E::EClass(e) => &mut e.class, _ => unreachable!() }",
    ),
    "ArrayBinding": (
        "ast_with_binding(alloc, Binding { loc: Loc::default(), data: B::BArray(alloc.new_box(BArray { items: alloc.vec_from_std(vec![ArrayBinding::default()]), ..Default::default() })) })",
        "match &mut first_binding(&mut ast).data { B::BArray(b) => &mut b.items[0], _ => unreachable!() }",
    ),
    "Binding": (
        "ast_with_binding(alloc, Binding::default())",
        "first_binding(&mut ast)",
    ),
    "BIdentifier": (
        "ast_with_binding(alloc, Binding { loc: Loc::default(), data: B::BIdentifier(BIdentifier::default()) })",
        "match &mut first_binding(&mut ast).data { B::BIdentifier(b) => b, _ => unreachable!() }",
    ),
    "BArray": (
        "ast_with_binding(alloc, Binding { loc: Loc::default(), data: B::BArray(alloc.new_box(BArray::default())) })",
        "match &mut first_binding(&mut ast).data { B::BArray(b) => &mut **b, _ => unreachable!() }",
    ),
    "BObject": (
        "ast_with_binding(alloc, Binding { loc: Loc::default(), data: B::BObject(alloc.new_box(BObject::default())) })",
        "match &mut first_binding(&mut ast).data { B::BObject(b) => &mut **b, _ => unreachable!() }",
    ),
    "Expr": (
        "ast_with_expr(alloc, Expr::default())",
        "first_expr(&mut ast)",
    ),
    "TemplatePart": (
        "ast_with_expr(alloc, Expr { loc: Loc::default(), data: E::ETemplate(alloc.new_box(ETemplate { parts: alloc.vec_from_std(vec![TemplatePart::default()]), ..Default::default() })) })",
        "match &mut first_expr(&mut ast).data { E::ETemplate(e) => &mut e.parts[0], _ => unreachable!() }",
    ),
    "Stmt": (
        "ast_with_stmt(alloc, Stmt::default())",
        "&mut ast.parts[0].stmts[0]",
    ),
    "ExportStarAlias": (
        "ast_with_stmt(alloc, Stmt { loc: Loc::default(), data: S::SExportStar(alloc.new_box(SExportStar { alias: Some(alloc.new_box(ExportStarAlias::default())), ..Default::default() })) })",
        "match &mut ast.parts[0].stmts[0].data { S::SExportStar(s) => s.alias.as_deref_mut().unwrap(), _ => unreachable!() }",
    ),
    "EnumValue": (
        "ast_with_stmt(alloc, Stmt { loc: Loc::default(), data: S::SEnum(alloc.new_box(SEnum { values: alloc.vec_from_std(vec![EnumValue::default()]), ..Default::default() })) })",
        "match &mut ast.parts[0].stmts[0].data { S::SEnum(s) => &mut s.values[0], _ => unreachable!() }",
    ),
    "Catch": (
        "ast_with_stmt(alloc, Stmt { loc: Loc::default(), data: S::STry(alloc.new_box(STry { catch: Some(alloc.new_box(Catch::default())), ..Default::default() })) })",
        "match &mut ast.parts[0].stmts[0].data { S::STry(s) => s.catch.as_deref_mut().unwrap(), _ => unreachable!() }",
    ),
    "Finally": (
        "ast_with_stmt(alloc, Stmt { loc: Loc::default(), data: S::STry(alloc.new_box(STry { finally: Some(alloc.new_box(Finally::default())), ..Default::default() })) })",
        "match &mut ast.parts[0].stmts[0].data { S::STry(s) => s.finally.as_deref_mut().unwrap(), _ => unreachable!() }",
    ),
    "Case": (
        "ast_with_stmt(alloc, Stmt { loc: Loc::default(), data: S::SSwitch(alloc.new_box(SSwitch { cases: alloc.vec_from_std(vec![Case::default()]), ..Default::default() })) })",
        "match &mut ast.parts[0].stmts[0].data { S::SSwitch(s) => &mut s.cases[0], _ => unreachable!() }",
    ),
    "ClauseItem": (
        "ast_with_stmt(alloc, Stmt { loc: Loc::default(), data: S::SExportClause(alloc.new_box(SExportClause { items: alloc.vec_from_std(vec![ClauseItem::default()]), ..Default::default() })) })",
        "match &mut ast.parts[0].stmts[0].data { S::SExportClause(s) => &mut s.items[0], _ => unreachable!() }",
    ),
    "Decl": (
        "ast_with_stmt(alloc, Stmt { loc: Loc::default(), data: S::SLocal(alloc.new_box(SLocal { decls: alloc.vec_from_std(vec![Decl::default()]), ..Default::default() })) })",
        "match &mut ast.parts[0].stmts[0].data { S::SLocal(s) => &mut s.decls[0], _ => unreachable!() }",
    ),
    "ScopeMember": (
        "ast_with_scope_member(alloc)",
        "&mut ast.scopes[ScopeId(0)].replaced[0]",
    ),
    "Scope": (
        "ast_with_two_scopes(alloc)",
        "&mut ast.scopes[ScopeId(0)]",
    ),
    "TSNamespaceScope": (
        "ast_with_ts_namespace(alloc)",
        "ast.scopes[ScopeId(0)].ts_namespace.as_deref_mut().unwrap()",
    ),
    "TSNamespaceMember": (
        "ast_with_ts_namespace(alloc)",
        "ast.scopes[TSNamespaceMembersId(0)].get_mut(&b\"prop\"[..]).unwrap()",
    ),
    "TSNamespaceMemberNamespace": (
        "ast_with_ts_namespace(alloc)",
        "match &mut ast.scopes[TSNamespaceMembersId(0)].get_mut(&b\"sub\"[..]).unwrap().data { TSNamespaceMemberData::TSNamespaceMemberNamespace(x) => x, _ => unreachable!() }",
    ),
    "TSNamespaceMemberEnumNumber": (
        "ast_with_ts_namespace(alloc)",
        "match &mut ast.scopes[TSNamespaceMembersId(0)].get_mut(&b\"num\"[..]).unwrap().data { TSNamespaceMemberData::TSNamespaceMemberEnumNumber(x) => x, _ => unreachable!() }",
    ),
    "TSNamespaceMemberEnumString": (
        "ast_with_ts_namespace(alloc)",
        "match &mut ast.scopes[TSNamespaceMembersId(0)].get_mut(&b\"str\"[..]).unwrap().data { TSNamespaceMemberData::TSNamespaceMemberEnumString(x) => x, _ => unreachable!() }",
    ),
    "ModuleTypeData": (
        "ast_base(alloc)",
        "&mut ast.module_type_data",
    ),
    "AST": (
        "ast_with_two_scopes(alloc)",
        "&mut ast",
    ),
    "TSEnumValue": (
        "ast_with_ts_enum_val(alloc)",
        "ast.ts_enums.get_mut(&Ref::default()).unwrap().get_mut(&b\"k\"[..]).unwrap()",
    ),
    "ConstValue": (
        "ast_with_const_val(alloc)",
        "ast.const_values.get_mut(&Ref::default()).unwrap()",
    ),
    "NamedImport": (
        "ast_with_named_import(alloc)",
        "ast.named_imports.get_mut(&Ref::default()).unwrap()",
    ),
    "NamedExport": (
        "ast_with_named_export(alloc)",
        "ast.named_exports.get_mut(\"e\").unwrap()",
    ),
    "Part": (
        "ast_with_two_scopes(alloc)",
        "&mut ast.parts[0]",
    ),
    "Dependency": (
        "ast_with_dependency(alloc)",
        "&mut ast.parts[0].dependencies[0]",
    ),
    "DeclaredSymbol": (
        "ast_with_declared_symbol(alloc)",
        "&mut ast.parts[0].declared_symbols[0]",
    ),
    "SymbolUse": (
        "ast_with_symbol_use(alloc)",
        "ast.parts[0].symbol_uses.get_mut(&Ref::default()).unwrap()",
    ),
    "SymbolCallUse": (
        "ast_with_symbol_call_use(alloc)",
        "ast.parts[0].symbol_call_uses.get_mut(&Ref::default()).unwrap()",
    ),
    # ast::*
    "ImportRecord": (
        "ast_with_import_record(alloc)",
        "&mut ast.import_records[0]",
    ),
    "ImportAssertOrWith": (
        "ast_with_import_record(alloc)",
        "Arc::make_mut(ast.import_records[0].assert_or_with.as_mut().unwrap())",
    ),
    "AssertOrWithEntry": (
        "ast_with_import_record(alloc)",
        "&mut Arc::make_mut(ast.import_records[0].assert_or_with.as_mut().unwrap()).entries[0]",
    ),
    "GlobPattern": (
        "ast_with_import_record(alloc)",
        "Arc::make_mut(ast.import_records[0].glob_pattern.as_mut().unwrap())",
    ),
    "GlobPart": (
        "ast_with_import_record(alloc)",
        "&mut Arc::make_mut(ast.import_records[0].glob_pattern.as_mut().unwrap()).parts[0]",
    ),
    "Symbol": (
        "ast_with_symbol(alloc)",
        "&mut ast.symbols[0]",
    ),
    "NamespaceAlias": (
        "ast_with_symbol(alloc)",
        "ast.symbols[0].namespace_alias.as_deref_mut().unwrap()",
    ),
    "Ref": (
        "ast_base(alloc)",
        "&mut ast.exports_ref",
    ),
    "LocRef": (
        "ast_with_stmt(alloc, Stmt { loc: Loc::default(), data: S::SExportDefault(alloc.new_box(SExportDefault::default())) })",
        "match &mut ast.parts[0].stmts[0].data { S::SExportDefault(s) => &mut s.default_name, _ => unreachable!() }",
    ),
    # logger::*
    "Loc": (
        "ast_with_stmt(alloc, Stmt::default())",
        "&mut ast.parts[0].stmts[0].loc",
    ),
    "Range": (
        "ast_base(alloc)",
        "&mut ast.export_keyword",
    ),
    "Span": (
        "ast_base(alloc)",
        "&mut ast.source_map_comment",
    ),
    "Path": (
        "ast_with_import_record(alloc)",
        "&mut ast.import_records[0].path",
    ),
    "PrettyPaths": (
        "ast_with_source(alloc)",
        "&mut Arc::make_mut(ast.module_type_data.source.as_mut().unwrap()).pretty_paths",
    ),
    "Source": (
        "ast_with_source(alloc)",
        "Arc::make_mut(ast.module_type_data.source.as_mut().unwrap())",
    ),
}

# Inline E variants (not boxed in E)
INLINE_E = {"EBoolean", "ENewTarget", "EImportMeta", "ENumber"}
# Inline S variants (not boxed in S)
INLINE_S = {"STypeScript"}


def get_harness(name: str):
    if name in HARNESS:
        return HARNESS[name]
    if name.startswith("E"):
        if name in INLINE_E:
            setup = f"ast_with_expr(alloc, Expr {{ loc: Loc::default(), data: E::{name}({name}::default()) }})"
            getter = f"match &mut first_expr(&mut ast).data {{ E::{name}(e) => e, _ => unreachable!() }}"
        else:
            setup = f"ast_with_expr(alloc, Expr {{ loc: Loc::default(), data: E::{name}(alloc.new_box({name}::default())) }})"
            getter = f"match &mut first_expr(&mut ast).data {{ E::{name}(e) => &mut **e, _ => unreachable!() }}"
        return setup, getter
    if name.startswith("S"):
        if name in INLINE_S:
            setup = f"ast_with_stmt(alloc, Stmt {{ loc: Loc::default(), data: S::{name}({name}::default()) }})"
            getter = f"match &mut ast.parts[0].stmts[0].data {{ S::{name}(s) => s, _ => unreachable!() }}"
        else:
            setup = f"ast_with_stmt(alloc, Stmt {{ loc: Loc::default(), data: S::{name}(alloc.new_box({name}::default())) }})"
            getter = f"match &mut ast.parts[0].stmts[0].data {{ S::{name}(s) => &mut **s, _ => unreachable!() }}"
        return setup, getter
    raise ValueError(f"No harness defined for struct {name}")


def mutation_expr(struct_name: str, fname: str, ftype: str) -> str:
    # Special-case a few fields where IDs must stay valid in ScopeTree
    if struct_name == "AST" and fname == "scopes":
        return "target.scopes[ScopeId(0)].contains_direct_eval = !target.scopes[ScopeId(0)].contains_direct_eval;"
    if struct_name == "AST" and fname == "module_scope":
        return "target.module_scope = ScopeId(1);"
    if struct_name == "Scope" and fname == "parent":
        return "target.parent = Some(ScopeId(1));"
    if struct_name == "Scope" and fname == "children":
        return "target.children.push(ScopeId(1));"
    if struct_name == "Part" and fname == "scopes":
        return "target.scopes.push(ScopeId(1));"
    if struct_name == "TSNamespaceScope" and fname == "exported_members":
        return "target.exported_members = TSNamespaceMembersId(1);"
    if struct_name == "TSNamespaceMemberNamespace" and fname == "exported_members":
        return "target.exported_members = if target.exported_members == TSNamespaceMembersId(1) { TSNamespaceMembersId(0) } else { TSNamespaceMembersId(1) };"

    t = ftype
    if t == "bool":
        return f"target.{fname} = !target.{fname};"
    if t == "i32":
        return f"target.{fname} = target.{fname}.wrapping_add(1);"
    if t == "u32":
        return f"target.{fname} = target.{fname}.wrapping_add(1);"
    if t == "f64":
        return f"target.{fname} = if target.{fname}.to_bits() == 0 {{ -0.0 }} else {{ 0.0 }};"
    if t in ("Loc", "logger::Loc"):
        return f"target.{fname}.start += 1;"
    if t in ("Range", "logger::Range"):
        return f"target.{fname}.len += 1;"
    if t == "Span":
        return f"target.{fname}.text.push('x');"
    if t == "Ref":
        return f"target.{fname}.inner_index += 1;"
    if t == "AtomicRef":
        return f"let cur = target.{fname}.load(); target.{fname}.store(Ref {{ source_index: cur.source_index, inner_index: cur.inner_index.wrapping_add(1) }});"
    if t == "LocRef":
        return f"target.{fname}.loc.start += 1;"
    if t == "Index32":
        return f"target.{fname} = if target.{fname}.is_valid() {{ Index32::default() }} else {{ make_index32(0) }};"
    if t == "SlotCounts":
        return f"target.{fname}.0[0] += 1;"
    if t == "&'a str":
        return f"target.{fname} = alloc.str(\"mutated\");"
    if t == "&'a [u8]":
        return f"target.{fname} = alloc.slice(b\"mutated\");"
    if t == "&'a [u16]":
        return f"target.{fname} = alloc.slice(&[0x6d, 0xd800]);"
    if t == "String":
        return f"target.{fname}.push('x');"
    if t == "SharedBytes":
        return f"target.{fname} = SharedBytes::from(b\"mutated\".to_vec());"
    if t == "Vec<u8>":
        return f"target.{fname}.push(b'x');"
    if t == "Vec<u16>":
        return f"target.{fname}.push(0x61);"
    if t == "Path" or t == "logger::Path":
        return f"target.{fname}.text.push(b'x');"
    if t == "PrettyPaths":
        return f"target.{fname}.abs.push('x');"
    if t == "ImportAttributes":
        return f"let mut m = HashMap::new(); m.insert(\"k\".to_string(), \"v\".to_string()); target.{fname} = encode_import_attributes(&m);"
    if t in ("PropertyFlags", "AnnotationFlags", "SymbolFlags", "ImportRecordFlags", "PathFlags"):
        return f"target.{fname}.0 ^= 1;"
    if t == "OpCode":
        return f"target.{fname} = OpCode::BinOpAdd;"
    if t == "PropertyKind":
        return f"target.{fname} = PropertyKind::PropertyMethod;"
    if t == "CallKind":
        return f"target.{fname} = CallKind::DirectEval;"
    if t == "OptionalChain":
        return f"target.{fname} = OptionalChain::OptionalChainStart;"
    if t == "LocalKind":
        return f"target.{fname} = LocalKind::LocalConst;"
    if t == "ScopeKind":
        return f"target.{fname} = ScopeKind::ScopeFunctionBody;"
    if t == "StrictModeKind":
        return f"target.{fname} = StrictModeKind::ExplicitStrictMode;"
    if t == "ExportsKind":
        return f"target.{fname} = ExportsKind::ExportsESM;"
    if t == "ModuleType":
        return f"target.{fname} = ModuleType::ModuleESM_MJS;"
    if t == "ConstValueKind":
        return f"target.{fname} = ConstValueKind::ConstValueTrue;"
    if t == "ImportKind":
        return f"target.{fname} = ImportKind::ImportDynamic;"
    if t == "ImportPhase":
        return f"target.{fname} = ImportPhase::DeferPhase;"
    if t == "AssertOrWithKeyword":
        return f"target.{fname} = AssertOrWithKeyword::WithKeyword;"
    if t == "SymbolKind":
        return f"target.{fname} = SymbolKind::SymbolConst;"
    if t == "ImportItemStatus":
        return f"target.{fname} = ImportItemStatus::ImportItemMissing;"
    if t in ("GlobWildcard", "helpers::GlobWildcard"):
        return f"target.{fname} = GlobWildcard::GlobAllExceptSlash;"
    if t == "Expr<'a>":
        return f"target.{fname} = Expr {{ loc: Loc {{ start: 9 }}, data: E::ENull(ENull) }};"
    if t == "Stmt<'a>":
        return f"target.{fname} = Stmt {{ loc: Loc {{ start: 9 }}, data: S::SDebugger(SDebugger) }};"
    if t == "Binding<'a>":
        return f"target.{fname} = Binding {{ loc: Loc {{ start: 9 }}, data: B::BIdentifier(BIdentifier {{ r#ref: Ref {{ source_index: 0, inner_index: 1 }} }}) }};"
    if t == "E<'a>":
        return f"target.{fname} = E::ENull(ENull);"
    if t == "S<'a>":
        return f"target.{fname} = S::SDebugger(SDebugger);"
    if t == "B<'a>":
        return f"target.{fname} = B::BIdentifier(BIdentifier {{ r#ref: Ref {{ source_index: 0, inner_index: 1 }} }});"
    if t == "SBlock<'a>":
        return f"target.{fname}.close_brace_loc.start += 1;"
    if t == "FnBody<'a>":
        return f"target.{fname}.loc.start += 1;"
    if t == "Fn<'a>":
        return f"target.{fname}.is_async = !target.{fname}.is_async;"
    if t == "Class<'a>":
        return f"target.{fname}.body_loc.start += 1;"
    if t == "ModuleTypeData":
        return f"target.{fname}.r#type = ModuleType::ModuleESM_MJS;"
    if t == "TSNamespaceMemberData<'a>":
        return f"target.{fname} = TSNamespaceMemberData::TSNamespaceMemberEnumNumber(TSNamespaceMemberEnumNumber {{ value: 7.0 }});"
    if t == "Option<Expr<'a>>":
        return f"target.{fname} = Some(Expr {{ loc: Loc {{ start: 3 }}, data: E::ENull(ENull) }});"
    if t == "Option<Stmt<'a>>":
        return f"target.{fname} = Some(Stmt {{ loc: Loc {{ start: 3 }}, data: S::SDebugger(SDebugger) }});"
    if t == "Option<Binding<'a>>":
        return f"target.{fname} = Some(Binding {{ loc: Loc {{ start: 3 }}, data: B::BMissing(BMissing) }});"
    if t == "Option<LocRef>":
        return f"target.{fname} = Some(LocRef {{ loc: Loc {{ start: 3 }}, r#ref: Ref {{ source_index: 0, inner_index: 1 }} }});"
    if t == "Option<Loc>":
        return f"target.{fname} = Some(Loc {{ start: 3 }});"
    if t == "Option<&'a [u16]>":
        return f"target.{fname} = Some(alloc.slice(&[]));"
    if t == "Option<Box<'a, ClassStaticBlock<'a>>>":
        return f"target.{fname} = Some(alloc.new_box(ClassStaticBlock::default()));"
    if t == "Option<Box<'a, ExportStarAlias<'a>>>":
        return f"target.{fname} = Some(alloc.new_box(ExportStarAlias::default()));"
    if t == "Option<Box<'a, Catch<'a>>>":
        return f"target.{fname} = Some(alloc.new_box(Catch::default()));"
    if t == "Option<Box<'a, Finally<'a>>>":
        return f"target.{fname} = Some(alloc.new_box(Finally::default()));"
    if t == "Option<Vec<'a, ClauseItem<'a>>>":
        return f"target.{fname} = Some(alloc.new_vec());"
    if t == "Option<std::boxed::Box<TSNamespaceScope<'a>>>":
        return f"let ns_id = ast.scopes.new_ts_namespace_members(); ast.scopes[ScopeId(0)].ts_namespace = Some(std::boxed::Box::new(TSNamespaceScope {{ exported_members: ns_id, lazily_generated_propery_accesses: HashMap::new(), arg_ref: Ref::default(), is_enum_scope: false }}));"
    if t == "Option<std::boxed::Box<CharFreq>>":
        return f"target.{fname} = Some(std::boxed::Box::new(CharFreq::default()));"
    if t == "Option<Box<NamespaceAlias<'a>>>":
        return f"target.{fname} = None;"
    if t == "Option<Arc<Source>>":
        return f"target.{fname} = Some(Arc::new(Source::default()));"
    if t == "Option<Arc<ImportAssertOrWith>>":
        return f"target.{fname} = None;"
    if t == "Option<Arc<GlobPattern>>":
        return f"target.{fname} = None;"
    if t.startswith("Vec<'a, "):
        inner = t[len("Vec<'a, ") : -1].replace("<'a>", "")
        return f"target.{fname}.push(alloc, {inner}::default());"
    if t == "StdVec<Part<'a>>":
        return f"target.{fname}.push(Part::default());"
    if t == "StdVec<Symbol<'a>>":
        return f"target.{fname}.push(Symbol::default());"
    if t == "StdVec<&'a [u8]>":
        return f"target.{fname}.push(alloc.slice(b\"dir\"));"
    if t == "StdVec<ImportRecord>":
        return f"target.{fname}.push(ImportRecord::default());"
    if t == "StdVec<u32>":
        return f"target.{fname}.push(42);"
    if t == "StdVec<ScopeMember>":
        return f"target.{fname}.push(ScopeMember::default());"
    if t == "StdVec<Ref>":
        return f"target.{fname}.push(Ref {{ source_index: 1, inner_index: 2 }});"
    if t == "StdVec<DeclaredSymbol>":
        return f"target.{fname}.push(DeclaredSymbol::default());"
    if t == "StdVec<Dependency>":
        return f"target.{fname}.push(Dependency::default());"
    if t == "Vec<AssertOrWithEntry>":
        return f"target.{fname}.push(AssertOrWithEntry::default());"
    if t == "Vec<helpers::GlobPart>":
        return f"target.{fname}.push(GlobPart::default());"
    if t == "HashMap<Loc, StdVec<&'a [u8]>>":
        return f"target.{fname}.insert(Loc {{ start: 7 }}, vec![alloc.slice(b\"/* c */\")]);"
    if t == "HashMap<Ref, StdVec<u32>>":
        return f"target.{fname}.insert(Ref {{ source_index: 0, inner_index: 9 }}, vec![1]);"
    if t == "HashMap<Ref, HashMap<&'a [u8], TSEnumValue<'a>>>":
        return f"let mut m = HashMap::new(); m.insert(alloc.slice(b\"x\"), TSEnumValue::default()); target.{fname}.insert(Ref::default(), m);"
    if t == "HashMap<Ref, ConstValue<'a>>":
        return f"target.{fname}.insert(Ref::default(), ConstValue::default());"
    if t == "HashMap<&'a str, Ref>":
        return f"target.{fname}.insert(alloc.str(\"mut_key\"), Ref {{ source_index: 0, inner_index: 1 }});"
    if t == "HashMap<&'a [u8], Ref>":
        return f"target.{fname}.insert(alloc.slice(b\"mut_key\"), Ref {{ source_index: 0, inner_index: 1 }});"
    if t == "HashMap<&'a [u8], bool>":
        return f"target.{fname}.insert(alloc.slice(b\"mut_key\"), true);"
    if t == "HashMap<Ref, NamedImport<'a>>":
        return f"target.{fname}.insert(Ref::default(), NamedImport::default());"
    if t == "HashMap<&'a str, NamedExport>":
        return f"target.{fname}.insert(alloc.str(\"mut_key\"), NamedExport::default());"
    if t == "HashMap<&'a [u8], ScopeMember>":
        return f"target.{fname}.insert(alloc.slice(b\"mut_key\"), ScopeMember::default());"
    if t == "HashMap<Ref, SymbolUse>":
        return f"target.{fname}.insert(Ref::default(), SymbolUse {{ count_estimate: 1 }});"
    if t == "HashMap<Ref, SymbolCallUse>":
        return f"target.{fname}.insert(Ref::default(), SymbolCallUse {{ call_count_estimate: 1, single_arg_non_spread_call_count_estimate: 0 }});"
    if t == "HashMap<Ref, HashMap<&'a [u8], SymbolUse>>":
        return f"let mut m = HashMap::new(); m.insert(alloc.slice(b\"p\"), SymbolUse {{ count_estimate: 1 }}); target.{fname}.insert(Ref::default(), m);"
    raise ValueError(f"Unhandled field type for {struct_name}.{fname}: {ftype}")


def main():
    js_ast_structs = parse_structs("internal/js_ast/src/js_ast.rs")
    all_targets = []
    for name, fields in js_ast_structs.items():
        if name in SKIP_JS_AST:
            continue
        if not fields:
            continue
        all_targets.append((name, fields))

    for rel_path, names in EXTRA_STRUCTS.items():
        parsed = parse_structs(rel_path)
        for name in names:
            if name not in parsed:
                raise ValueError(f"Expected struct {name} in {rel_path}")
            all_targets.append((name, parsed[name]))

    # Verify every harness target resolves and generate tests
    test_blocks = []
    total_fields = 0
    for struct_name, fields in all_targets:
        setup, getter = get_harness(struct_name)
        for fname, ftype in fields:
            total_fields += 1
            clean_fname = fname.replace("r#", "")
            test_name = f"mutate_{struct_name.lower()}_{clean_fname}"
            mut = mutation_expr(struct_name, fname, ftype)
            # Special case when mutation touches `ast` directly (Scope.ts_namespace)
            if "ast.scopes" in mut and "target." not in mut:
                body = f"""#[test]
fn {test_name}() {{
    let arena = Arena::new();
    let alloc = arena.alloc();
    let initial = {setup};
    let base = dump(&initial);
    let mut ast = load(&base, alloc);
    assert_eq!(dump(&ast), base);
    {mut}
    let mutated = dump(&ast);
    assert_ne!(mutated, base, "mutating {struct_name}.{fname} did not change dump");
    let reloaded = load(&mutated, alloc);
    assert_eq!(dump(&reloaded), mutated, "mutated {struct_name}.{fname} failed round-trip");
}}"""
            else:
                body = f"""#[test]
fn {test_name}() {{
    let arena = Arena::new();
    let alloc = arena.alloc();
    let initial = {setup};
    let base = dump(&initial);
    let mut ast = load(&base, alloc);
    assert_eq!(dump(&ast), base);
    {{
        let target = {getter};
        {mut}
    }}
    let mutated = dump(&ast);
    assert_ne!(mutated, base, "mutating {struct_name}.{fname} did not change dump");
    let reloaded = load(&mutated, alloc);
    assert_eq!(dump(&reloaded), mutated, "mutated {struct_name}.{fname} failed round-trip");
}}"""
            test_blocks.append(body)

    header = """//! Generated by tools/oracle/js_ast_text/gen_field_tests.py.
//! Proves that mutating any single field of any AST struct or node in a loaded
//! tree changes the dumped text and round-trips cleanly.

#![allow(non_snake_case, unused_imports, clippy::all)]

use std::collections::HashMap;
use std::sync::Arc;

use arena::{Alloc, Arena};
use ast::{
    make_index32, AssertOrWithEntry, AssertOrWithKeyword, CharFreq, GlobPattern,
    ImportAssertOrWith, ImportItemStatus, ImportKind, ImportPhase, ImportRecord, Index32, LocRef,
    NamespaceAlias, Ref, SlotCounts, Symbol, SymbolKind, INVALID_REF,
};
use esbuild_js_ast_text::{dump, load};
use helpers::{GlobPart, GlobWildcard};
use js_ast::*;
use logger::{encode_import_attributes, Loc, Path, PrettyPaths, Range, SharedBytes, Source, Span};

fn ast_base<'a>(alloc: Alloc<'a>) -> AST<'a> {
    let mut scopes = ScopeTree::default();
    let root = scopes.new_scope(Scope::default());
    AST {
        module_type_data: ModuleTypeData::default(),
        parts: vec![Part { stmts: alloc.new_vec(), ..Default::default() }],
        symbols: Vec::new(),
        expr_comments: HashMap::new(),
        scopes,
        module_scope: root,
        char_freq: None,
        manifest_for_yarn_pnp: None,
        hashbang: &[],
        directives: Vec::new(),
        url_for_css: String::new(),
        top_level_symbol_to_parts_from_parser: HashMap::new(),
        ts_enums: HashMap::new(),
        const_values: HashMap::new(),
        mangled_props: HashMap::new(),
        reserved_props: HashMap::new(),
        import_records: Vec::new(),
        named_imports: HashMap::new(),
        named_exports: HashMap::new(),
        export_star_import_records: Vec::new(),
        source_map_comment: Span::default(),
        export_keyword: Range::default(),
        top_level_await_keyword: Range::default(),
        live_top_level_await_keyword: Range::default(),
        exports_ref: Ref::default(),
        module_ref: Ref::default(),
        wrapper_ref: Ref::default(),
        approximate_line_count: 0,
        nested_scope_slot_counts: SlotCounts::default(),
        has_lazy_export: false,
        uses_exports_ref: false,
        uses_module_ref: false,
        exports_kind: ExportsKind::ExportsNone,
    }
}

fn ast_with_two_scopes<'a>(alloc: Alloc<'a>) -> AST<'a> {
    let mut ast = ast_base(alloc);
    let child = ast.scopes.new_scope(Scope { parent: Some(ScopeId(0)), ..Default::default() });
    ast.scopes[ScopeId(0)].children.push(child);
    ast
}

fn ast_with_stmt<'a>(alloc: Alloc<'a>, stmt: Stmt<'a>) -> AST<'a> {
    let mut ast = ast_base(alloc);
    ast.parts[0].stmts = alloc.vec_from_std(vec![stmt]);
    ast
}

fn ast_with_expr<'a>(alloc: Alloc<'a>, expr: Expr<'a>) -> AST<'a> {
    ast_with_stmt(
        alloc,
        Stmt { loc: Loc::default(), data: S::SExpr(alloc.new_box(SExpr { value: expr, is_from_class_or_fn_that_can_be_removed_if_unused: false })) },
    )
}

fn ast_with_binding<'a>(alloc: Alloc<'a>, binding: Binding<'a>) -> AST<'a> {
    ast_with_stmt(
        alloc,
        Stmt {
            loc: Loc::default(),
            data: S::SLocal(alloc.new_box(SLocal {
                decls: alloc.vec_from_std(vec![Decl { binding, value_or_nil: None }]),
                kind: LocalKind::LocalVar,
                is_export: false,
                was_ts_import_equals: false,
            })),
        },
    )
}

fn first_expr<'a, 'b>(ast: &'b mut AST<'a>) -> &'b mut Expr<'a> {
    match &mut ast.parts[0].stmts[0].data {
        S::SExpr(s) => &mut s.value,
        _ => unreachable!(),
    }
}

fn first_binding<'a, 'b>(ast: &'b mut AST<'a>) -> &'b mut Binding<'a> {
    match &mut ast.parts[0].stmts[0].data {
        S::SLocal(s) => &mut s.decls[0].binding,
        _ => unreachable!(),
    }
}

fn ast_with_scope_member<'a>(alloc: Alloc<'a>) -> AST<'a> {
    let mut ast = ast_base(alloc);
    ast.scopes[ScopeId(0)].replaced.push(ScopeMember::default());
    ast
}

fn ast_with_ts_namespace<'a>(alloc: Alloc<'a>) -> AST<'a> {
    let mut ast = ast_with_two_scopes(alloc);
    let ns0 = ast.scopes.new_ts_namespace_members();
    let ns1 = ast.scopes.new_ts_namespace_members();
    ast.scopes[ns1].insert(
        alloc.slice(b"inner"),
        TSNamespaceMember {
            data: TSNamespaceMemberData::TSNamespaceMemberProperty(TSNamespaceMemberProperty),
            loc: Loc::default(),
            is_enum_value: false,
        },
    );
    ast.scopes[ns0].insert(
        alloc.slice(b"prop"),
        TSNamespaceMember {
            data: TSNamespaceMemberData::TSNamespaceMemberProperty(TSNamespaceMemberProperty),
            loc: Loc::default(),
            is_enum_value: false,
        },
    );
    ast.scopes[ns0].insert(
        alloc.slice(b"sub"),
        TSNamespaceMember {
            data: TSNamespaceMemberData::TSNamespaceMemberNamespace(TSNamespaceMemberNamespace {
                exported_members: ns1,
            }),
            loc: Loc::default(),
            is_enum_value: false,
        },
    );
    ast.scopes[ns0].insert(
        alloc.slice(b"num"),
        TSNamespaceMember {
            data: TSNamespaceMemberData::TSNamespaceMemberEnumNumber(TSNamespaceMemberEnumNumber {
                value: 0.0,
            }),
            loc: Loc::default(),
            is_enum_value: true,
        },
    );
    ast.scopes[ns0].insert(
        alloc.slice(b"str"),
        TSNamespaceMember {
            data: TSNamespaceMemberData::TSNamespaceMemberEnumString(TSNamespaceMemberEnumString {
                value: &[],
            }),
            loc: Loc::default(),
            is_enum_value: true,
        },
    );
    ast.scopes[ScopeId(0)].ts_namespace = Some(std::boxed::Box::new(TSNamespaceScope {
        exported_members: ns0,
        lazily_generated_propery_accesses: HashMap::new(),
        arg_ref: Ref::default(),
        is_enum_scope: false,
    }));
    ast.scopes[ScopeId(1)].ts_namespace = Some(std::boxed::Box::new(TSNamespaceScope {
        exported_members: ns1,
        lazily_generated_propery_accesses: HashMap::new(),
        arg_ref: Ref::default(),
        is_enum_scope: false,
    }));
    ast
}

fn ast_with_ts_enum_val<'a>(alloc: Alloc<'a>) -> AST<'a> {
    let mut ast = ast_base(alloc);
    let mut inner = HashMap::new();
    inner.insert(alloc.slice(b"k"), TSEnumValue::default());
    ast.ts_enums.insert(Ref::default(), inner);
    ast
}

fn ast_with_const_val<'a>(alloc: Alloc<'a>) -> AST<'a> {
    let mut ast = ast_base(alloc);
    ast.const_values.insert(Ref::default(), ConstValue::default());
    ast
}

fn ast_with_named_import<'a>(alloc: Alloc<'a>) -> AST<'a> {
    let mut ast = ast_base(alloc);
    ast.named_imports.insert(Ref::default(), NamedImport::default());
    ast
}

fn ast_with_named_export<'a>(alloc: Alloc<'a>) -> AST<'a> {
    let mut ast = ast_base(alloc);
    ast.named_exports.insert(alloc.str("e"), NamedExport::default());
    ast
}

fn ast_with_dependency<'a>(alloc: Alloc<'a>) -> AST<'a> {
    let mut ast = ast_base(alloc);
    ast.parts[0].dependencies.push(Dependency::default());
    ast
}

fn ast_with_declared_symbol<'a>(alloc: Alloc<'a>) -> AST<'a> {
    let mut ast = ast_base(alloc);
    ast.parts[0].declared_symbols.push(DeclaredSymbol::default());
    ast
}

fn ast_with_symbol_use<'a>(alloc: Alloc<'a>) -> AST<'a> {
    let mut ast = ast_base(alloc);
    ast.parts[0].symbol_uses.insert(Ref::default(), SymbolUse::default());
    ast
}

fn ast_with_symbol_call_use<'a>(alloc: Alloc<'a>) -> AST<'a> {
    let mut ast = ast_base(alloc);
    ast.parts[0].symbol_call_uses.insert(Ref::default(), SymbolCallUse::default());
    ast
}

fn ast_with_import_record<'a>(alloc: Alloc<'a>) -> AST<'a> {
    let mut ast = ast_base(alloc);
    ast.import_records.push(ImportRecord {
        assert_or_with: Some(Arc::new(ImportAssertOrWith {
            entries: vec![AssertOrWithEntry::default()],
            ..Default::default()
        })),
        glob_pattern: Some(Arc::new(GlobPattern {
            parts: vec![GlobPart::default()],
            ..Default::default()
        })),
        ..Default::default()
    });
    ast
}

fn ast_with_symbol<'a>(alloc: Alloc<'a>) -> AST<'a> {
    let mut ast = ast_base(alloc);
    ast.symbols.push(Symbol {
        namespace_alias: Some(std::boxed::Box::new(NamespaceAlias::default())),
        ..Default::default()
    });
    ast
}

fn ast_with_source<'a>(alloc: Alloc<'a>) -> AST<'a> {
    let mut ast = ast_base(alloc);
    ast.module_type_data.source = Some(Arc::new(Source::default()));
    ast
}
"""

    with open(OUT, "w", encoding="utf-8") as f:
        f.write(header)
        f.write("\n")
        f.write("\n\n".join(test_blocks))
        f.write("\n")

    print(
        f"Generated {total_fields} field-losslessness tests across {len(all_targets)} structs into {OUT}",
        file=sys.stderr,
    )


if __name__ == "__main__":
    main()
