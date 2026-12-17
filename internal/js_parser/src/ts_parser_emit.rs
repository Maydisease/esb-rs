//! Port of internal/js_parser/ts_parser.go:1822–2086.
use super::*;
use js_ast::*;

type Stmts<'a> = arena::Vec<'a, Stmt<'a>>;

// Note: The isolated statement visitor oracle (visit_stmts_ts_test.go) uses
// a Go overlay to inspect the input to both closure generators. Match that
// boundary for the direct visitor tests only. Parse always emits closures.
#[cfg(test)]
thread_local! {
    static FULL_PARSE: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

#[cfg(test)]
pub(super) fn full_parse_scope() -> impl Drop {
    struct Scope(bool);
    impl Drop for Scope {
        fn drop(&mut self) {
            FULL_PARSE.set(self.0);
        }
    }
    Scope(FULL_PARSE.replace(true))
}

fn identifier<'a>(alloc: Alloc<'a>, loc: Loc, r#ref: Ref) -> Expr<'a> {
    Expr { loc, data: E::EIdentifier(alloc.new_box(EIdentifier { r#ref, ..Default::default() })) }
}

fn expr_stmt<'a>(alloc: Alloc<'a>, value: Expr<'a>) -> Stmt<'a> {
    Stmt { loc: value.loc, data: S::SExpr(alloc.new_box(SExpr { value, ..Default::default() })) }
}

impl<'a> Parser<'a> {
    #[allow(clippy::too_many_arguments)]
    pub(super) fn generate_closure_for_type_script_namespace_or_enum(
        &mut self,
        mut stmts: Stmts<'a>,
        stmt_loc: Loc,
        is_export: bool,
        name_loc: Loc,
        mut name_ref: Ref,
        arg_ref: Ref,
        mut stmts_inside_closure: Stmts<'a>,
    ) -> Stmts<'a> {
        let alloc = self.alloc;
        #[cfg(test)]
        if !FULL_PARSE.get() {
            stmts.append(alloc, &mut stmts_inside_closure);
            return stmts;
        }

        // Follow the link chain in case symbols were merged
        let mut symbol = &self.symbols[name_ref.inner_index as usize];
        while symbol.link() != ast::INVALID_REF {
            name_ref = symbol.link();
            symbol = &self.symbols[name_ref.inner_index as usize];
        }

        // Make sure to only emit a variable once for a given namespace, since there
        // can be multiple namespace blocks for the same namespace
        if matches!(symbol.kind, ast::SymbolTSNamespace | ast::SymbolTSEnum)
            && !self.emitted_namespace_vars.get(&name_ref).copied().unwrap_or(false)
        {
            let decls = alloc.vec_from_iter([Decl {
                binding: Binding { loc: name_loc, data: B::BIdentifier(BIdentifier { r#ref: name_ref }) },
                ..Default::default()
            }]);
            self.emitted_namespace_vars.insert(name_ref, true);
            if self.current_scope == self.module_scope {
                // Top-level namespace: "var"
                stmts.push(
                    alloc,
                    Stmt {
                        loc: stmt_loc,
                        data: S::SLocal(alloc.new_box(SLocal {
                            kind: LocalVar,
                            decls,
                            is_export,
                            ..Default::default()
                        })),
                    },
                );
            } else {
                // Nested namespace: "let"
                stmts.push(
                    alloc,
                    Stmt {
                        loc: stmt_loc,
                        data: S::SLocal(alloc.new_box(SLocal { kind: LocalLet, decls, ..Default::default() })),
                    },
                );
            }
        }

        let id = |r| identifier(alloc, name_loc, r);
        let object = || Expr { loc: name_loc, data: E::EObject(alloc.new_box(EObject::default())) };
        let binary = |op, left, right| Expr {
            loc: name_loc,
            data: E::EBinary(alloc.new_box(EBinary { op, left, right, ..Default::default() })),
        };
        let arg_expr;
        if self.options.minify_syntax && !self.options.unsupported_js_features.has(compat::LOGICAL_ASSIGNMENT) {
            // If the "||=" operator is supported, our minified output can be slightly smaller
            if let Some(enclosing) = self.enclosing_namespace_arg_ref.filter(|_| is_export) {
                // "name = (enclosing.name ||= {})"
                let name = std::str::from_utf8(symbol.original_name).unwrap();
                let left = Expr { loc: name_loc, data: self.dot_or_mangled_prop_visit(id(enclosing), name, name_loc) };
                arg_expr = assign(alloc, id(name_ref), binary(BinOpLogicalOrAssign, left, object()));
                self.record_usage(enclosing);
                self.record_usage(name_ref);
            } else {
                // "name ||= {}"
                arg_expr = binary(BinOpLogicalOrAssign, id(name_ref), object());
                self.record_usage(name_ref);
            }
        } else if let Some(enclosing) = self.enclosing_namespace_arg_ref.filter(|_| is_export) {
            // "name = enclosing.name || (enclosing.name = {})"
            let name = std::str::from_utf8(symbol.original_name).unwrap();
            let left = Expr { loc: name_loc, data: self.dot_or_mangled_prop_visit(id(enclosing), name, name_loc) };
            let target = Expr { loc: name_loc, data: self.dot_or_mangled_prop_visit(id(enclosing), name, name_loc) };
            arg_expr = assign(alloc, id(name_ref), binary(BinOpLogicalOr, left, assign(alloc, target, object())));
            self.record_usage(enclosing);
            self.record_usage(enclosing);
            self.record_usage(name_ref);
        } else {
            // "name || (name = {})"
            arg_expr = binary(BinOpLogicalOr, id(name_ref), assign(alloc, id(name_ref), object()));
            self.record_usage(name_ref);
            self.record_usage(name_ref);
        }

        // Try to use an arrow function if possible for compactness
        let args = alloc.vec_from_iter([Arg {
            binding: Binding { loc: name_loc, data: B::BIdentifier(BIdentifier { r#ref: arg_ref }) },
            ..Default::default()
        }]);
        let target_expr = if self.options.unsupported_js_features.has(compat::ARROW) {
            Expr {
                loc: stmt_loc,
                data: E::EFunction(alloc.new_box(EFunction {
                    r#fn: Fn {
                        args,
                        body: FnBody {
                            loc: stmt_loc,
                            block: SBlock { stmts: stmts_inside_closure, ..Default::default() },
                        },
                        ..Default::default()
                    },
                    ..Default::default()
                })),
            }
        } else {
            // "(() => { foo() })()" => "(() => foo())()"
            if self.options.minify_syntax && stmts_inside_closure.len() == 1 {
                if let S::SExpr(expr) = &mut stmts_inside_closure[0].data {
                    stmts_inside_closure[0].data =
                        S::SReturn(alloc.new_box(SReturn { value_or_nil: Some(expr.value.take()) }));
                }
            }
            Expr {
                loc: stmt_loc,
                data: E::EArrow(alloc.new_box(EArrow {
                    args,
                    body: FnBody { loc: stmt_loc, block: SBlock { stmts: stmts_inside_closure, ..Default::default() } },
                    prefer_expr: true,
                    ..Default::default()
                })),
            }
        };

        // Call the closure with the name object
        stmts.push(
            alloc,
            expr_stmt(
                alloc,
                Expr {
                    loc: stmt_loc,
                    data: E::ECall(alloc.new_box(ECall {
                        target: target_expr,
                        args: alloc.vec_from_iter([arg_expr]),
                        ..Default::default()
                    })),
                },
            ),
        );
        stmts
    }
}

impl<'a> Parser<'a> {
    #[allow(clippy::too_many_arguments)]
    pub(super) fn generate_closure_for_type_script_enum(
        &mut self,
        mut stmts: Stmts<'a>,
        stmt_loc: Loc,
        is_export: bool,
        name_loc: Loc,
        mut name_ref: Ref,
        arg_ref: Ref,
        exprs_inside_closure: arena::Vec<'a, Expr<'a>>,
        all_values_are_pure: bool,
    ) -> Stmts<'a> {
        let alloc = self.alloc;
        #[cfg(test)]
        if !FULL_PARSE.get() {
            for value in exprs_inside_closure {
                stmts.push(alloc, expr_stmt(alloc, value));
            }
            return stmts;
        }

        // Bail back to the namespace code for enums that aren't at the top level.
        // Doing this for nested enums is problematic for two reasons. First of all
        // enums inside of namespaces must be property accesses off the namespace
        // object instead of variable declarations. Also we'd need to use "let"
        // instead of "var" which doesn't allow sibling declarations to be merged.
        if self.current_scope != self.module_scope {
            let mut stmts_inside_closure = alloc.new_vec();
            if !exprs_inside_closure.is_empty() {
                if self.options.minify_syntax {
                    // "a; b; c;" => "a, b, c;"
                    let joined = join_all_with_comma(alloc, exprs_inside_closure).unwrap();
                    stmts_inside_closure.push(alloc, expr_stmt(alloc, joined));
                } else {
                    for expr in exprs_inside_closure {
                        stmts_inside_closure.push(alloc, expr_stmt(alloc, expr));
                    }
                }
            }
            return self.generate_closure_for_type_script_namespace_or_enum(
                stmts,
                stmt_loc,
                is_export,
                name_loc,
                name_ref,
                arg_ref,
                stmts_inside_closure,
            );
        }
        // This uses an output format for enums that's different but equivalent to
        // what TypeScript uses. Here is TypeScript's output:
        //
        //   var x;
        //   (function (x) {
        //     x[x["y"] = 1] = "y";
        //   })(x || (x = {}));
        //
        // And here's our output:
        //
        //   var x = /* @__PURE__ */ ((x) => {
        //     x[x["y"] = 1] = "y";
        //     return x;
        //   })(x || {});
        //
        // One benefit is that the minified output is smaller:
        //
        //   // Old output minified
        //   var x;(function(n){n[n.y=1]="y"})(x||(x={}));
        //
        //   // New output minified
        //   var x=(r=>(r[r.y=1]="y",r))(x||{});
        //
        // Another benefit is that the @__PURE__ annotation means it automatically
        // works with tree-shaking, even with more advanced features such as sibling
        // enum declarations and enum/namespace merges. Ideally all uses of the enum
        // are just direct references to enum members (and are therefore inlined as
        // long as the enum value is a constant) and the enum definition itself is
        // unused and can be removed as dead code.

        // Follow the link chain in case symbols were merged
        let mut symbol = &self.symbols[name_ref.inner_index as usize];
        while symbol.link() != ast::INVALID_REF {
            name_ref = symbol.link();
            symbol = &self.symbols[name_ref.inner_index as usize];
        }

        // Generate the body of the closure, including a return statement at the end
        let mut stmts_inside_closure = alloc.new_vec();
        let arg_expr = identifier(alloc, name_loc, arg_ref);
        if self.options.minify_syntax {
            // "a; b; return c;" => "return a, b, c;"
            let joined = join_all_with_comma(alloc, exprs_inside_closure);
            let joined = join_with_comma(alloc, joined, Some(arg_expr)).unwrap();
            stmts_inside_closure.push(
                alloc,
                Stmt { loc: joined.loc, data: S::SReturn(alloc.new_box(SReturn { value_or_nil: Some(joined) })) },
            );
        } else {
            for expr in exprs_inside_closure {
                stmts_inside_closure.push(alloc, expr_stmt(alloc, expr));
            }
            stmts_inside_closure.push(
                alloc,
                Stmt { loc: arg_expr.loc, data: S::SReturn(alloc.new_box(SReturn { value_or_nil: Some(arg_expr) })) },
            );
        }

        // Try to use an arrow function if possible for compactness
        let args = alloc.vec_from_iter([Arg {
            binding: Binding { loc: name_loc, data: B::BIdentifier(BIdentifier { r#ref: arg_ref }) },
            ..Default::default()
        }]);
        let body = FnBody { loc: stmt_loc, block: SBlock { stmts: stmts_inside_closure, ..Default::default() } };
        let target_expr = if self.options.unsupported_js_features.has(compat::ARROW) {
            Expr {
                loc: stmt_loc,
                data: E::EFunction(
                    alloc.new_box(EFunction { r#fn: Fn { args, body, ..Default::default() }, ..Default::default() }),
                ),
            }
        } else {
            Expr {
                loc: stmt_loc,
                data: E::EArrow(alloc.new_box(EArrow {
                    args,
                    body,
                    prefer_expr: self.options.minify_syntax,
                    ..Default::default()
                })),
            }
        };

        // Call the closure with the name object and store it to the variable
        let decls = alloc.vec_from_iter([Decl {
            binding: Binding { loc: name_loc, data: B::BIdentifier(BIdentifier { r#ref: name_ref }) },
            value_or_nil: Some(Expr {
                loc: stmt_loc,
                data: E::ECall(alloc.new_box(ECall {
                    target: target_expr,
                    args: alloc.vec_from_iter([Expr {
                        loc: name_loc,
                        data: E::EBinary(alloc.new_box(EBinary {
                            op: BinOpLogicalOr,
                            left: identifier(alloc, name_loc, name_ref),
                            right: Expr { loc: name_loc, data: E::EObject(alloc.new_box(EObject::default())) },
                            ..Default::default()
                        })),
                    }]),
                    can_be_unwrapped_if_unused: all_values_are_pure,
                    ..Default::default()
                })),
            }),
        }]);
        self.record_usage(name_ref);

        // Use a "var" statement since this is a top-level enum, but only use "export" once
        stmts.push(
            alloc,
            Stmt {
                loc: stmt_loc,
                data: S::SLocal(alloc.new_box(SLocal {
                    kind: LocalVar,
                    decls,
                    is_export: is_export && !self.emitted_namespace_vars.get(&name_ref).copied().unwrap_or(false),
                    ..Default::default()
                })),
            },
        );
        self.emitted_namespace_vars.insert(name_ref, true);

        stmts
    }

    pub(super) fn wrap_inlined_enum(&self, value: Expr<'a>, comment: &'a [u8]) -> Expr<'a> {
        if comment.windows(2).any(|s| s == b"*/") {
            // Don't wrap with a comment
            return value;
        }

        // Wrap with a comment
        Expr { loc: value.loc, data: E::EInlinedEnum(self.alloc.new_box(EInlinedEnum { value, comment })) }
    }
}
