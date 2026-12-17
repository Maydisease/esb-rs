//! Statement and expression lowering, js_parser_lower.go:254–2152.
use super::js_parser_lower_rest::{binding_has_object_rest, binding_to_object_rest_target};
use super::js_parser_stmts::GenerateTempRefArg::TempRefNoDeclare;
use super::js_parser_visit_class::CaptureValueMode::ValueDefinitelyNotMutated;
use super::js_parser_visit_expr::{ThisArgFunc, ThisArgWrapFunc};
use super::*;
use js_ast::*;
use std::mem::take;

impl<'a> Parser<'a> {
    pub(super) fn capture_this(&mut self) -> Ref {
        if self.fn_only_data_visit.this_capture_ref.is_none() {
            let r = self.new_symbol(ast::SymbolHoisted, b"_this");
            self.fn_only_data_visit.this_capture_ref = Some(r);
        }
        let r = self.fn_only_data_visit.this_capture_ref.unwrap();
        self.record_usage(r);
        r
    }

    pub(super) fn capture_arguments(&mut self) -> Ref {
        if self.fn_only_data_visit.arguments_capture_ref.is_none() {
            let r = self.new_symbol(ast::SymbolHoisted, b"_arguments");
            self.fn_only_data_visit.arguments_capture_ref = Some(r);
        }
        let r = self.fn_only_data_visit.arguments_capture_ref.unwrap();
        self.record_usage(r);
        r
    }
}

impl<'a> Parser<'a> {
    #[allow(clippy::too_many_arguments)]
    pub(super) fn lower_function(
        &mut self,
        is_async: &mut bool,
        is_generator: Option<&mut bool>,
        args: &mut arena::Vec<'a, Arg<'a>>,
        body_loc: Loc,
        body_block: &mut SBlock<'a>,
        prefer_expr: Option<&mut bool>,
        has_rest_arg: &mut bool,
        is_arrow: bool,
    ) {
        let alloc = self.alloc;
        let unsupported = self.options.unsupported_js_features;
        // Lower object rest binding patterns in function arguments
        if unsupported.has(compat::OBJECT_REST_SPREAD) {
            let mut prefix_stmts = alloc.new_vec();
            // Lower each argument individually instead of lowering all arguments
            // together. There is a correctness tradeoff here around default values
            // for function arguments, with no right answer.
            //
            // Lowering all arguments together will preserve the order of side effects
            // for default values, but will mess up their scope:
            //
            //   // Side effect order: a(), b(), c()
            //   function foo([{[a()]: w, ...x}, y = b()], z = c()) {}
            //
            //   // Side effect order is correct but scope is wrong
            //   function foo(_a, _b) {
            //     var [[{[a()]: w, ...x}, y = b()], z = c()] = [_a, _b]
            //   }
            //
            // Lowering each argument individually will preserve the scope for default
            // values that don't contain object rest binding patterns, but will mess up
            // the side effect order:
            //
            //   // Side effect order: a(), b(), c()
            //   function foo([{[a()]: w, ...x}, y = b()], z = c()) {}
            //
            //   // Side effect order is wrong but scope for c() is correct
            //   function foo(_a, z = c()) {
            //     var [{[a()]: w, ...x}, y = b()] = _a
            //   }
            //
            // This transform chooses to lower each argument individually with the
            // thinking that perhaps scope matters more in real-world code than side
            // effect order.
            for arg in &mut *args {
                if binding_has_object_rest(&arg.binding) {
                    let r = self.generate_temp_ref(TempRefNoDeclare, b"");
                    let loc = arg.binding.loc;
                    let target = binding_to_object_rest_target(alloc, &mut arg.binding);
                    let init = self.visit_identifier_ref(loc, r);
                    self.record_usage(r);
                    if let Some(target) = target {
                        let mut decls = alloc.new_vec();
                        assert!(self.lower_object_rest_to_decls(target, init, &mut decls));
                        // Replace the binding but leave the default value intact
                        arg.binding = Binding { loc, data: B::BIdentifier(BIdentifier { r#ref: r }) };
                        // Append a variable declaration to the function body
                        prefix_stmts.push(
                            alloc,
                            Stmt {
                                loc,
                                data: S::SLocal(alloc.new_box(SLocal { kind: LocalVar, decls, ..Default::default() })),
                            },
                        );
                    }
                }
            }
            if !prefix_stmts.is_empty() {
                prefix_stmts.append(alloc, &mut body_block.stmts);
                body_block.stmts = prefix_stmts;
            }
        }

        // Lower async functions and async generator functions
        if *is_async
            && (unsupported.has(compat::ASYNC_AWAIT)
                || (is_generator.as_deref() == Some(&true) && unsupported.has(compat::ASYNC_GENERATOR)))
        {
            // Use the shortened form if we're an arrow function
            if let Some(prefer) = prefer_expr {
                *prefer = true;
            }
            // Determine the value for "this"
            let this_value = self.value_for_this(body_loc, false, AssignTargetNone, false, false);
            let this_value = if is_arrow && !self.fn_only_data_visit.has_this_usage {
                Expr { loc: body_loc, data: E::ENull(ENull) }
            } else {
                this_value.unwrap_or(Expr { loc: body_loc, data: E::EThis(EThis) })
            };

            // Move the code into a nested generator function
            let mut function = Fn {
                is_generator: true,
                body: FnBody {
                    loc: body_loc,
                    block: SBlock { stmts: take(&mut body_block.stmts), close_brace_loc: body_block.close_brace_loc },
                },
                ..Default::default()
            };

            // Errors thrown during argument evaluation must reject the
            // resulting promise, which needs more complex code to handle
            let could_throw_errors = args.iter().any(|arg| {
                !matches!(arg.binding.data, B::BIdentifier(_))
                    || arg.default_or_nil.as_ref().is_some_and(|x| could_potentially_throw(&x.data))
            });
            // Forward the arguments to the wrapper function
            let arguments_ref = self.fn_only_data_visit.arguments_ref;
            let uses_arguments_ref = !is_arrow
                && arguments_ref.is_some_and(|r| {
                    self.current_part.as_ref().unwrap().symbol_uses.get(&r).map_or(0, |u| u.count_estimate) > 0
                });
            let forwarded_args = if !could_throw_errors && !uses_arguments_ref {
                // Simple case: the arguments can stay on the outer function. It's
                // worth separating out the simple case because it's the common case
                // and it generates smaller code.
                Expr { loc: body_loc, data: E::ENull(ENull) }
            } else {
                // If code uses "arguments" then we must move the arguments to the inner
                // function. This is because you can modify arguments by assigning to
                // elements in the "arguments" object:
                //
                //   async function foo(x) {
                //     arguments[0] = 1;
                //     // "x" must be 1 here
                //   }
                //

                // Complex case: the arguments must be moved to the inner function
                function.args = take(args);
                function.has_rest_arg = take(has_rest_arg);

                // Make sure to not change the value of the "length" property. This is
                // done by generating dummy arguments for the outer function equal to
                // the expected length of the function:
                //
                //   async function foo(a, b, c = d, ...e) {
                //   }
                //
                // This turns into:
                //
                //   function foo(_0, _1) {
                //     return __async(this, arguments, function* (a, b, c = d, ...e) {
                //     });
                //   }
                //
                // The "_0" and "_1" are dummy variables to ensure "foo.length" is 2.
                for (i, arg) in function.args.iter().enumerate() {
                    if arg.default_or_nil.is_some() || (function.has_rest_arg && i + 1 == function.args.len()) {
                        // Arguments from here on don't add to the "length"
                        break;
                    }
                    // Generate a dummy variable
                    let arg_ref = self.new_symbol(ast::SymbolOther, alloc.slice(format!("_{i}").as_bytes()));
                    self.scopes[self.current_scope].generated.push(arg_ref);
                    args.push(
                        alloc,
                        Arg {
                            binding: Binding {
                                loc: arg.binding.loc,
                                data: B::BIdentifier(BIdentifier { r#ref: arg_ref }),
                            },
                            ..Default::default()
                        },
                    );
                }
                // Forward all arguments from the outer function to the inner function
                if !is_arrow {
                    // Normal functions can just use "arguments" to forward everything
                    self.visit_identifier_ref(body_loc, arguments_ref.unwrap())
                } else {
                    // Arrow functions can't use "arguments", so we need to forward
                    // the arguments manually.
                    //
                    // Note that if the arrow function references "arguments" in its body
                    // (even if it's inside another nested arrow function), that reference
                    // to "arguments" will have to be substituted with a captured variable.
                    // This is because we're changing the arrow function into a generator
                    // function, which introduces a variable named "arguments". This is
                    // handled separately during symbol resolution instead of being handled
                    // here so we don't need to re-traverse the arrow function body.

                    // If we need to forward more than the current number of arguments,
                    // add a rest argument to the set of forwarding variables. This is the
                    // case if the arrow function has rest or default arguments.
                    if args.len() < function.args.len() {
                        let arg_ref =
                            self.new_symbol(ast::SymbolOther, alloc.slice(format!("_{}", args.len()).as_bytes()));
                        self.scopes[self.current_scope].generated.push(arg_ref);
                        args.push(
                            alloc,
                            Arg {
                                binding: Binding {
                                    loc: body_loc,
                                    data: B::BIdentifier(BIdentifier { r#ref: arg_ref }),
                                },
                                ..Default::default()
                            },
                        );
                        *has_rest_arg = true;
                    }
                    // Forward all of the arguments
                    let mut items = alloc.vec_with_capacity(args.len());
                    for (i, arg) in args.iter().enumerate() {
                        let B::BIdentifier(id) = &arg.binding.data else { unreachable!() };
                        let mut item = self.visit_identifier_ref(arg.binding.loc, id.r#ref);
                        if *has_rest_arg && i + 1 == args.len() {
                            item = Expr { loc: item.loc, data: E::ESpread(alloc.new_box(ESpread { value: item })) };
                        }
                        items.push(alloc, item);
                    }
                    Expr {
                        loc: body_loc,
                        data: E::EArray(alloc.new_box(EArray { items, is_single_line: true, ..Default::default() })),
                    }
                }
            };
            let name = if let Some(generator @ true) = is_generator {
                // "async function* foo(a, b) { stmts }" => "function foo(a, b) { return __asyncGenerator(this, null, function* () { stmts }) }"
                *generator = false;
                "__asyncGenerator"
            } else {
                // "async function foo(a, b) { stmts }" => "function foo(a, b) { return __async(this, null, function* () { stmts }) }"
                "__async"
            };
            *is_async = false;
            let call_async = self.call_runtime(
                body_loc,
                name,
                alloc.vec_from_iter([
                    this_value,
                    forwarded_args,
                    Expr {
                        loc: body_loc,
                        data: E::EFunction(alloc.new_box(EFunction { r#fn: function, ..Default::default() })),
                    },
                ]),
            );
            body_block.stmts = alloc.vec_from_iter([Stmt {
                loc: body_loc,
                data: S::SReturn(alloc.new_box(SReturn { value_or_nil: Some(call_async) })),
            }]);
        }
    }
}

impl<'a> Parser<'a> {
    fn lower_assignment_operator(
        &mut self,
        value: Expr<'a>,
        callback: impl FnOnce(&mut Self, Expr<'a>, Expr<'a>) -> Expr<'a>,
    ) -> Expr<'a> {
        let loc = value.loc;
        let alloc = self.alloc;
        match value.data {
            E::EDot(left) if left.optional_chain == OptionalChainNone => {
                let left = left.into_inner();
                let mut reference =
                    self.capture_value_with_possible_side_effects(loc, 2, left.target, ValueDefinitelyNotMutated);
                let dot = |target| Expr {
                    loc,
                    data: E::EDot(alloc.new_box(EDot {
                        target,
                        name: left.name,
                        name_loc: left.name_loc,
                        ..Default::default()
                    })),
                };
                let a = dot(reference.value_for_wrap(self));
                let b = dot(reference.value(self));
                let result = callback(self, a, b);
                reference.wrap(alloc, Some(result))
            }
            E::EIndex(left) if left.optional_chain == OptionalChainNone => {
                let left = left.into_inner();
                let mut target =
                    self.capture_value_with_possible_side_effects(loc, 2, left.target, ValueDefinitelyNotMutated);
                let mut index =
                    self.capture_value_with_possible_side_effects(loc, 2, left.index, ValueDefinitelyNotMutated);
                let item = |target, index| Expr {
                    loc,
                    data: E::EIndex(alloc.new_box(EIndex { target, index, ..Default::default() })),
                };
                let a = item(target.value_for_wrap(self), index.value_for_wrap(self));
                let b = item(target.value(self), index.value(self));
                let result = callback(self, a, b);
                target.wrap(alloc, Some(index.wrap(alloc, Some(result))))
            }
            E::EIdentifier(ref left) => {
                // Make sure we record this usage in the usage count so that duplicating
                // a single-use reference means it's no longer considered a single-use
                // reference. Otherwise the single-use reference inlining code may
                // incorrectly inline the initializer into the first reference, leaving
                // the second reference without a definition. For example:
                //
                //   let x;
                //   x ||= {};
                //
                // We're changing that to this:
                //
                //   let x;
                //   x || (x = {});
                //
                // And we don't want to believe that "x" still has a single reference, as
                // then we may incorrectly inline the undefined value like this:
                //
                //   void 0 || (x = {});
                //
                self.record_usage(left.r#ref);
                callback(self, self.visit_identifier_ref(loc, left.r#ref), value)
            }
            // We shouldn't get here with valid syntax? Just let this through for now
            // since there's currently no assignment target validation. Garbage in,
            // garbage out.
            _ => value,
        }
    }

    pub(super) fn lower_exponentiation_assignment_operator(&mut self, loc: Loc, e: &mut EBinary<'a>) -> Expr<'a> {
        if let Some((target, private_loc, private)) = self.extract_private_index(&mut e.left) {
            // "a.#b **= c" => "__privateSet(a, #b, __pow(__privateGet(a, #b), c))"
            let mut target = self.capture_value_with_possible_side_effects(loc, 2, target, ValueDefinitelyNotMutated);
            let a = target.value_for_wrap(self);
            let b = target.value(self);
            let get = self.lower_private_get(b, private_loc, &private);
            let pow = self.call_runtime(loc, "__pow", self.alloc.vec_from_iter([get, e.right.take()]));
            let set = self.lower_private_set(a, private_loc, &private, pow);
            return target.wrap(self.alloc, Some(set));
        }
        self.lower_assignment_operator(e.left.take(), |p, a, b| {
            // "a **= b" => "a = __pow(a, b)"
            assign(p.alloc, a, p.call_runtime(loc, "__pow", p.alloc.vec_from_iter([b, e.right.take()])))
        })
    }

    pub(super) fn lower_nullish_coalescing_assignment_operator(
        &mut self,
        loc: Loc,
        e: &mut EBinary<'a>,
    ) -> Option<Expr<'a>> {
        let unsupported = self.options.unsupported_js_features;
        if let Some((target, private_loc, private)) = self.extract_private_index(&mut e.left) {
            let mut target = self.capture_value_with_possible_side_effects(loc, 2, target, ValueDefinitelyNotMutated);
            let a = target.value_for_wrap(self);
            let left = self.lower_private_get(a, private_loc, &private);
            let b = target.value(self);
            let right = self.lower_private_set(b, private_loc, &private, e.right.take());
            let result = if unsupported.has(compat::NULLISH_COALESCING) {
                // "a.#b ??= c" => "(_a = __privateGet(a, #b)) != null ? _a : __privateSet(a, #b, c)"
                self.lower_nullish_coalescing(loc, left, right)
            } else {
                // "a.#b ??= c" => "__privateGet(a, #b) ?? __privateSet(a, #b, c)"
                Expr {
                    loc,
                    data: E::EBinary(self.alloc.new_box(EBinary {
                        op: BinOpNullishCoalescing,
                        left,
                        right,
                        ..Default::default()
                    })),
                }
            };
            return Some(target.wrap(self.alloc, Some(result)));
        }

        if unsupported.has(compat::LOGICAL_ASSIGNMENT) {
            return Some(self.lower_assignment_operator(e.left.take(), |p, a, b| {
                if unsupported.has(compat::NULLISH_COALESCING) {
                    // "a ??= b" => "(_a = a) != null ? _a : a = b"
                    return p.lower_nullish_coalescing(loc, a, assign(p.alloc, b, e.right.take()));
                }
                // "a ??= b" => "a ?? (a = b)"
                Expr {
                    loc,
                    data: E::EBinary(p.alloc.new_box(EBinary {
                        op: BinOpNullishCoalescing,
                        left: a,
                        right: assign(p.alloc, b, e.right.take()),
                        ..Default::default()
                    })),
                }
            }));
        }
        None
    }

    pub(super) fn lower_logical_assignment_operator(
        &mut self,
        loc: Loc,
        e: &mut EBinary<'a>,
        op: OpCode,
    ) -> Option<Expr<'a>> {
        if let Some((target, private_loc, private)) = self.extract_private_index(&mut e.left) {
            // "a.#b &&= c" => "__privateGet(a, #b) && __privateSet(a, #b, c)"
            // "a.#b ||= c" => "__privateGet(a, #b) || __privateSet(a, #b, c)"
            let mut target = self.capture_value_with_possible_side_effects(loc, 2, target, ValueDefinitelyNotMutated);
            let a = target.value_for_wrap(self);
            let left = self.lower_private_get(a, private_loc, &private);
            let b = target.value(self);
            let right = self.lower_private_set(b, private_loc, &private, e.right.take());
            return Some(target.wrap(
                self.alloc,
                Some(Expr {
                    loc,
                    data: E::EBinary(self.alloc.new_box(EBinary { op, left, right, ..Default::default() })),
                }),
            ));
        }
        if self.options.unsupported_js_features.has(compat::LOGICAL_ASSIGNMENT) {
            return Some(self.lower_assignment_operator(e.left.take(), |p, a, b| {
                // "a &&= b" => "a && (a = b)"
                // "a ||= b" => "a || (a = b)"
                Expr {
                    loc,
                    data: E::EBinary(p.alloc.new_box(EBinary {
                        op,
                        left: a,
                        right: assign(p.alloc, b, e.right.take()),
                        ..Default::default()
                    })),
                }
            }));
        }
        None
    }

    pub(super) fn lower_nullish_coalescing(&mut self, loc: Loc, left: Expr<'a>, right: Expr<'a>) -> Expr<'a> {
        // "x ?? y" => "x != null ? x : y"
        // "x() ?? y()" => "_a = x(), _a != null ? _a : y"
        let mut left = self.capture_value_with_possible_side_effects(loc, 2, left, ValueDefinitelyNotMutated);
        let test = Expr {
            loc,
            data: E::EBinary(self.alloc.new_box(EBinary {
                op: BinOpLooseNe,
                left: left.value_for_wrap(self),
                right: Expr { loc, data: E::ENull(ENull) },
                ..Default::default()
            })),
        };
        let yes = left.value(self);
        left.wrap(self.alloc, Some(Expr { loc, data: E::EIf(self.alloc.new_box(EIf { test, yes, no: right })) }))
    }

    // Lower object spread for environments that don't support them. Non-spread
    // properties are grouped into object literals and then passed to the
    // "__spreadValues" and "__spreadProps" functions like this:
    //
    //	"{a, b, ...c, d, e}" => "__spreadProps(__spreadValues(__spreadProps({a, b}, c), {d, e})"
    //
    // If the object literal starts with a spread, then we pass an empty object
    // literal to "__spreadValues" to make sure we clone the object:
    //
    //	"{...a, b}" => "__spreadProps(__spreadValues({}, a), {b})"
    //
    // It's not immediately obvious why we don't compile everything to a single
    // call to a function that takes any number of arguments, since that would be
    // shorter. The reason is to preserve the order of side effects. Consider
    // this code:
    //
    //	let a = {
    //	  get x() {
    //	    b = {y: 2}
    //	    return 1
    //	  }
    //	}
    //	let b = {}
    //	let c = {...a, ...b}
    //
    // Converting the above code to "let c = __spreadFn({}, a, null, b)" means "c"
    // becomes "{x: 1}" which is incorrect. Converting the above code instead to
    // "let c = __spreadProps(__spreadProps({}, a), b)" means "c" becomes
    // "{x: 1, y: 2}" which is correct.
    pub(super) fn lower_object_spread(&mut self, loc: Loc, e: arena::Box<'a, EObject<'a>>) -> Expr<'a> {
        let needs_lowering = self.options.unsupported_js_features.has(compat::OBJECT_REST_SPREAD)
            && e.properties.iter().any(|property| property.kind == PropertySpread);
        if !needs_lowering {
            return Expr { loc, data: E::EObject(e) };
        }

        let e = e.into_inner();
        let alloc = self.alloc;
        let object = |properties, close_brace_loc| Expr {
            loc,
            data: E::EObject(alloc.new_box(EObject {
                properties,
                is_single_line: e.is_single_line,
                close_brace_loc,
                ..Default::default()
            })),
        };
        let mut result = None;
        let mut properties = alloc.new_vec();
        for property in e.properties {
            if property.kind != PropertySpread {
                properties.push(alloc, property);
                continue;
            }
            if !properties.is_empty() || result.is_none() {
                let obj = object(take(&mut properties), Loc::default());
                result = Some(match result {
                    // "{a, ...b}" => "__spreadValues({a}, b)"
                    None => obj,
                    // "{...a, b, ...c}" => "__spreadValues(__spreadProps(__spreadValues({}, a), {b}), c)"
                    Some(prev) => self.call_runtime(loc, "__spreadProps", alloc.vec_from_iter([prev, obj])),
                });
            }
            // "{a, ...b}" => "__spreadValues({a}, b)"
            result = Some(self.call_runtime(
                loc,
                "__spreadValues",
                alloc.vec_from_iter([result.unwrap(), property.value_or_nil.unwrap()]),
            ));
        }
        let mut result = result.unwrap();
        if !properties.is_empty() {
            // "{...a, b}" => "__spreadProps(__spreadValues({}, a), {b})"
            result = self.call_runtime(
                loc,
                "__spreadProps",
                alloc.vec_from_iter([result, object(properties, e.close_brace_loc)]),
            );
        }
        result
    }
}

impl<'a> Parser<'a> {
    pub(super) fn lower_template_literal(
        &mut self,
        loc: Loc,
        e: arena::Box<'a, ETemplate<'a>>,
        tag_this_func: Option<ThisArgFunc<'a>>,
        tag_wrap_func: Option<ThisArgWrapFunc<'a>>,
    ) -> Expr<'a> {
        let e = e.into_inner();
        let alloc = self.alloc;
        let string =
            |loc, value| Expr { loc, data: E::EString(alloc.new_box(EString { value, ..Default::default() })) };
        // If there is no tag, turn this into normal string concatenation
        let Some(tag) = e.tag_or_nil else {
            // Handle the head
            let mut value = Expr {
                loc,
                data: E::EString(alloc.new_box(EString {
                    value: e.head_cooked,
                    legacy_octal_loc: e.legacy_octal_loc,
                    ..Default::default()
                })),
            };
            // Handle the tail. Each one is handled with a separate call to ".concat()"
            // to handle various corner cases in the specification including:
            //
            //   * For objects, "toString" must be called instead of "valueOf"
            //   * Side effects must happen inline instead of at the end
            //   * Passing a "Symbol" instance should throw
            //
            for part in e.parts {
                let name_loc = part.value.loc;
                let args = if !part.tail_cooked.is_empty() {
                    alloc.vec_from_iter([part.value, string(part.tail_loc, part.tail_cooked)])
                } else {
                    alloc.vec_from_iter([part.value])
                };
                value = Expr {
                    loc,
                    data: E::ECall(alloc.new_box(ECall {
                        target: Expr {
                            loc,
                            data: E::EDot(alloc.new_box(EDot {
                                target: value,
                                name: "concat",
                                name_loc,
                                ..Default::default()
                            })),
                        },
                        args,
                        kind: TargetWasOriginallyPropertyAccess,
                        ..Default::default()
                    })),
                };
            }
            return value;
        };

        // Otherwise, call the tag with the template object
        let mut needs_raw = false;
        let mut cooked = alloc.new_vec();
        let mut raw = alloc.new_vec();
        let mut args = alloc.vec_with_capacity(1 + e.parts.len());
        args.push(alloc, Expr::default());
        let mut add_part = |loc, units: &'a [u16], bytes: &[u8]| {
            // Note: The Rust AST uses an empty slice for both empty and invalid
            // cooked strings. Only line continuations can cook to an empty
            // string from nonempty raw text. CR and CRLF are already normalized.
            let value = if units.is_empty() && !only_line_continuations(bytes) {
                needs_raw = true;
                Expr { loc, data: E::EUndefined(EUndefined) }
            } else {
                if !helpers::utf16_equals_string(units, bytes) {
                    needs_raw = true;
                }
                string(loc, units)
            };
            cooked.push(alloc, value);
            raw.push(alloc, string(loc, alloc.slice(&helpers::string_to_utf16(bytes))));
        };
        // Handle the head
        add_part(e.head_loc, e.head_cooked, e.head_raw);
        // Handle the tail
        for part in e.parts {
            args.push(alloc, part.value);
            add_part(part.tail_loc, part.tail_cooked, part.tail_raw);
        }
        // Construct the template object
        let array = |items| Expr {
            loc: e.head_loc,
            data: E::EArray(alloc.new_box(EArray { items, is_single_line: true, ..Default::default() })),
        };
        let cooked_array = array(cooked);
        let arrays = if needs_raw {
            alloc.vec_from_iter([cooked_array, array(raw)])
        } else {
            alloc.vec_from_iter([cooked_array])
        };
        let template_obj = self.call_runtime(e.head_loc, "__template", arrays);

        // Cache it in a temporary object (required by the specification)
        let temp_ref = self.generate_top_level_temp_ref();
        self.record_usage(temp_ref);
        self.record_usage(temp_ref);
        args[0] = Expr {
            loc,
            data: E::EBinary(alloc.new_box(EBinary {
                op: BinOpLogicalOr,
                left: self.visit_identifier_ref(loc, temp_ref),
                right: assign(alloc, self.visit_identifier_ref(loc, temp_ref), template_obj),
                ..Default::default()
            })),
        };

        // If this optional chain was used as a template tag, then also forward the value for "this"
        if let Some(mut this_arg) = tag_this_func {
            args.insert(alloc, 0, this_arg(self));
            return tag_wrap_func.unwrap()(Expr {
                loc,
                data: E::ECall(alloc.new_box(ECall {
                    target: Expr {
                        loc,
                        data: E::EDot(alloc.new_box(EDot {
                            target: tag,
                            name: "call",
                            name_loc: e.head_loc,
                            ..Default::default()
                        })),
                    },
                    args,
                    kind: TargetWasOriginallyPropertyAccess,
                    ..Default::default()
                })),
            });
        }
        // Call the tag function
        let kind = if e.tag_was_originally_property_access { TargetWasOriginallyPropertyAccess } else { NormalCall };
        Expr { loc, data: E::ECall(alloc.new_box(ECall { target: tag, args, kind, ..Default::default() })) }
    }
}

fn could_potentially_throw(data: &E<'_>) -> bool {
    !matches!(
        data,
        E::ENull(_)
            | E::EUndefined(_)
            | E::EBoolean(_)
            | E::ENumber(_)
            | E::EBigInt(_)
            | E::EString(_)
            | E::EFunction(_)
            | E::EArrow(_)
    )
}

impl<'a> Parser<'a> {
    pub(super) fn maybe_lower_set_bin_op(
        &mut self,
        left: &mut Expr<'a>,
        op: OpCode,
        right: &mut Expr<'a>,
    ) -> Option<Expr<'a>> {
        if let Some((target, loc, private)) = self.extract_private_index(left) {
            return Some(self.lower_private_set_bin_op(target, loc, &private, op, right.take()));
        }
        if let Some(property) = self.extract_super_property(left) {
            return Some(self.lower_super_property_set_bin_op(left.loc, property, op, right.take()));
        }
        None
    }
}

fn only_line_continuations(mut raw: &[u8]) -> bool {
    while !raw.is_empty() {
        raw = match raw {
            [b'\\', b'\n', rest @ ..] | [b'\\', 0xe2, 0x80, 0xa8 | 0xa9, rest @ ..] => rest,
            _ => return false,
        };
    }
    true
}
