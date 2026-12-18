//! Port of js_parser_lower_class.go.
use super::js_parser_stmts::GenerateTempRefArg::*;
use super::js_parser_visit_class::{CaptureValueMode, CapturedValue, VisitClassResult};
use super::*;
use arena::CloneIn;
use js_ast::*;
use std::mem::take;

fn id<'a>(alloc: Alloc<'a>, loc: Loc, r: Ref) -> Expr<'a> {
    Expr { loc, data: E::EIdentifier(alloc.new_box(EIdentifier { r#ref: r, ..Default::default() })) }
}

fn this<'a>(loc: Loc) -> Expr<'a> {
    Expr { loc, data: E::EThis(EThis) }
}

fn number<'a>(loc: Loc, value: f64) -> Expr<'a> {
    Expr { loc, data: E::ENumber(ENumber { value }) }
}

fn string<'a>(alloc: Alloc<'a>, loc: Loc, name: &[u8]) -> Expr<'a> {
    Expr {
        loc,
        data: E::EString(
            alloc.new_box(EString { value: alloc.slice(&helpers::string_to_utf16(name)), ..Default::default() }),
        ),
    }
}

fn expr_stmt<'a>(alloc: Alloc<'a>, value: Expr<'a>) -> Stmt<'a> {
    Stmt { loc: value.loc, data: S::SExpr(alloc.new_box(SExpr { value, ..Default::default() })) }
}

fn dot<'a>(alloc: Alloc<'a>, loc: Loc, target: Expr<'a>, name: &'a str, name_loc: Loc) -> Expr<'a> {
    Expr { loc, data: E::EDot(alloc.new_box(EDot { target, name, name_loc, ..Default::default() })) }
}

impl<'a> Parser<'a> {
    pub(super) fn private_symbol_needs_to_be_lowered(&self, private: &EPrivateIdentifier) -> bool {
        let symbol = &self.symbols[private.r#ref.inner_index as usize];
        self.options.unsupported_js_features.has(compat::symbol_feature(symbol.kind))
            || symbol.flags.has(ast::PRIVATE_SYMBOL_MUST_BE_LOWERED)
    }

    pub(super) fn lower_private_brand_check(
        &mut self,
        target: Expr<'a>,
        loc: Loc,
        private: &EPrivateIdentifier,
    ) -> Expr<'a> {
        // "#field in this" => "__privateIn(#field, this)"
        self.call_runtime(loc, "__privateIn", self.alloc.vec_from_iter([id(self.alloc, loc, private.r#ref), target]))
    }

    pub(super) fn lower_private_get(&mut self, target: Expr<'a>, loc: Loc, private: &EPrivateIdentifier) -> Expr<'a> {
        let alloc = self.alloc;
        let target_loc = target.loc;
        let mut args = alloc.vec_from_iter([target, id(alloc, loc, private.r#ref)]);
        let name = match self.symbols[private.r#ref.inner_index as usize].kind {
            ast::SymbolPrivateMethod | ast::SymbolPrivateStaticMethod => {
                // "this.#method" => "__privateMethod(this, #method, method_fn)"
                let r = self.private_getters[&private.r#ref];
                self.record_usage(r);
                args.push(alloc, id(alloc, loc, r));
                "__privateMethod"
            }
            ast::SymbolPrivateGet
            | ast::SymbolPrivateStaticGet
            | ast::SymbolPrivateGetSetPair
            | ast::SymbolPrivateStaticGetSetPair => {
                // "this.#getter" => "__privateGet(this, #getter, getter_get)"
                let r = self.private_getters[&private.r#ref];
                self.record_usage(r);
                args.push(alloc, id(alloc, loc, r));
                "__privateGet"
            }
            // "this.#field" => "__privateGet(this, #field)"
            _ => "__privateGet",
        };
        self.call_runtime(target_loc, name, args)
    }

    pub(super) fn lower_private_set(
        &mut self,
        target: Expr<'a>,
        loc: Loc,
        private: &EPrivateIdentifier,
        value: Expr<'a>,
    ) -> Expr<'a> {
        let alloc = self.alloc;
        let target_loc = target.loc;
        // "this.#field = 123" => "__privateSet(this, #field, 123)"
        let mut args = alloc.vec_from_iter([target, id(alloc, loc, private.r#ref), value]);
        if matches!(
            self.symbols[private.r#ref.inner_index as usize].kind,
            ast::SymbolPrivateSet
                | ast::SymbolPrivateStaticSet
                | ast::SymbolPrivateGetSetPair
                | ast::SymbolPrivateStaticGetSetPair
        ) {
            // "this.#setter = 123" => "__privateSet(this, #setter, 123, setter_set)"
            let r = self.private_setters[&private.r#ref];
            self.record_usage(r);
            args.push(alloc, id(alloc, loc, r));
        }
        self.call_runtime(target_loc, "__privateSet", args)
    }

    pub(super) fn lower_private_set_un_op(
        &mut self,
        target: Expr<'a>,
        loc: Loc,
        private: &EPrivateIdentifier,
        op: OpCode,
    ) -> Expr<'a> {
        let kind = self.symbols[private.r#ref.inner_index as usize].kind;
        let alloc = self.alloc;
        // Determine the setter, if any
        let setter = match kind {
            ast::SymbolPrivateSet
            | ast::SymbolPrivateStaticSet
            | ast::SymbolPrivateGetSetPair
            | ast::SymbolPrivateStaticGetSetPair => {
                let r = self.private_setters[&private.r#ref];
                self.record_usage(r);
                Some(id(alloc, loc, r))
            }
            _ => None,
        };
        // Determine the getter, if any
        let getter = match kind {
            ast::SymbolPrivateGet
            | ast::SymbolPrivateStaticGet
            | ast::SymbolPrivateGetSetPair
            | ast::SymbolPrivateStaticGetSetPair => {
                let r = self.private_getters[&private.r#ref];
                self.record_usage(r);
                Some(id(alloc, loc, r))
            }
            _ => None,
        };
        // Only include necessary arguments
        let target_loc = target.loc;
        let mut args = alloc.vec_from_iter([target, id(alloc, loc, private.r#ref)]);
        if let Some(setter) = setter {
            args.push(alloc, setter);
        } else if getter.is_some() {
            args.push(alloc, Expr { loc, data: E::ENull(ENull) });
        }
        if let Some(getter) = getter {
            args.push(alloc, getter);
        }
        // "target.#private++" => "__privateWrapper(target, #private, private_set, private_get)._++"
        let value = dot(alloc, target_loc, self.call_runtime(target_loc, "__privateWrapper", args), "_", target_loc);
        Expr { loc, data: E::EUnary(alloc.new_box(EUnary { op, value, ..Default::default() })) }
    }

    pub(super) fn lower_private_set_bin_op(
        &mut self,
        target: Expr<'a>,
        loc: Loc,
        private: &EPrivateIdentifier,
        op: OpCode,
        value: Expr<'a>,
    ) -> Expr<'a> {
        // "target.#private += 123" => "__privateSet(target, #private, __privateGet(target, #private) + 123)"
        let mut capture = self.capture_value_with_possible_side_effects(
            target.loc,
            2,
            target,
            CaptureValueMode::ValueDefinitelyNotMutated,
        );
        let target = capture.value(self);
        let read = capture.value(self);
        let left = self.lower_private_get(read, loc, private);
        let value = Expr {
            loc: value.loc,
            data: E::EBinary(self.alloc.new_box(EBinary { op, left, right: value, ..Default::default() })),
        };
        let set = self.lower_private_set(target, loc, private, value);
        capture.wrap(self.alloc, Some(set))
    }

    // Returns valid data if target is an expression of the form "foo.#bar" and if
    // the language target is such that private members must be lowered
    pub(super) fn extract_private_index(
        &self,
        target: &mut Expr<'a>,
    ) -> Option<(Expr<'a>, Loc, arena::Box<'a, EPrivateIdentifier>)> {
        if let E::EIndex(e) = &mut target.data {
            if matches!(&e.index.data,E::EPrivateIdentifier(p) if self.private_symbol_needs_to_be_lowered(p)) {
                let index = e.index.take();
                let E::EPrivateIdentifier(p) = index.data else { unreachable!() };
                return Some((e.target.take(), index.loc, p));
            }
        }
        None
    }

    // Returns a valid property if target is an expression of the form "super.bar"
    // or "super[bar]" and if the situation is such that it must be lowered
    pub(super) fn extract_super_property(&self, target: &mut Expr<'a>) -> Option<Expr<'a>> {
        match &mut target.data {
            E::EDot(e) if self.should_lower_super_property_access(&e.target) => {
                Some(string(self.alloc, e.name_loc, e.name.as_bytes()))
            }
            E::EIndex(e) if self.should_lower_super_property_access(&e.target) => Some(e.index.take()),
            _ => None,
        }
    }

    // Note: Update the owned assignment pattern in place and return Go's didLower.
    pub(super) fn lower_super_property_or_private_in_assign(&mut self, expr: &mut Expr<'a>) -> bool {
        let mut did_lower = false;
        let alloc = self.alloc;
        let loc = expr.loc;
        match &mut expr.data {
            E::ESpread(e) => did_lower = self.lower_super_property_or_private_in_assign(&mut e.value),
            E::EDot(e) => {
                // "[super.foo] = [bar]" => "[__superWrapper(this, 'foo')._] = [bar]"
                if self.should_lower_super_property_access(&e.target) {
                    let key = string(alloc, e.name_loc, e.name.as_bytes());
                    *expr = self.call_super_property_wrapper(loc, key);
                    did_lower = true;
                }
            }
            E::EIndex(e) => {
                // "[super[foo]] = [bar]" => "[__superWrapper(this, foo)._] = [bar]"
                if self.should_lower_super_property_access(&e.target) {
                    *expr = self.call_super_property_wrapper(loc, e.index.take());
                    return true;
                }
                // "[a.#b] = [c]" => "[__privateWrapper(a, #b)._] = [c]"
                let e = &mut **e;
                if let E::EPrivateIdentifier(private) = &e.index.data {
                    if self.private_symbol_needs_to_be_lowered(private) {
                        // "this.#field" => "__privateWrapper(this, #field)"
                        let mut args = alloc.vec_from_iter([e.target.take(), id(alloc, loc, private.r#ref)]);
                        if matches!(
                            self.symbols[private.r#ref.inner_index as usize].kind,
                            ast::SymbolPrivateSet
                                | ast::SymbolPrivateStaticSet
                                | ast::SymbolPrivateGetSetPair
                                | ast::SymbolPrivateStaticGetSetPair
                        ) {
                            // "this.#setter" => "__privateWrapper(this, #setter, setter_set)"
                            let r = self.private_setters[&private.r#ref];
                            self.record_usage(r);
                            args.push(alloc, id(alloc, loc, r));
                        }
                        // "__privateWrapper(this, #field)" => "__privateWrapper(this, #field)._"
                        *expr = dot(alloc, loc, self.call_runtime(loc, "__privateWrapper", args), "_", loc);
                        did_lower = true;
                    }
                }
            }
            E::EArray(e) => {
                for item in &mut e.items {
                    did_lower |= self.lower_super_property_or_private_in_assign(item);
                }
            }
            E::EObject(e) => {
                for property in &mut e.properties {
                    if let Some(value) = &mut property.value_or_nil {
                        did_lower |= self.lower_super_property_or_private_in_assign(value);
                    }
                }
            }
            _ => {}
        }
        did_lower
    }

    pub(super) fn should_lower_super_property_access(&self, expr: &Expr<'_>) -> bool {
        self.fn_or_arrow_data_visit.should_lower_super_property_access && matches!(expr.data, E::ESuper(_))
    }

    // Note: All three runtime calls build the same first three arguments.
    fn super_property_args(&mut self, loc: Loc, key: Expr<'a>) -> arena::Vec<'a, Expr<'a>> {
        let r = self.fn_only_data_visit.inner_class_name_ref.unwrap();
        self.record_usage(r);
        let mut class = id(self.alloc, loc, r);
        let mut receiver = this(loc);
        // Handle "this" in lowered static class field initializers
        if self.fn_only_data_visit.should_replace_this_with_inner_class_name_ref {
            self.record_usage(r);
            receiver = id(self.alloc, loc, r);
        }
        if !self.fn_only_data_visit.is_in_static_class_context {
            class = dot(self.alloc, loc, class, "prototype", loc);
        }
        self.alloc.vec_from_iter([class, receiver, key])
    }

    pub(super) fn call_super_property_wrapper(&mut self, loc: Loc, key: Expr<'a>) -> Expr<'a> {
        // "super.foo" => "__superWrapper(Class.prototype, this, 'foo')._"
        // "super[foo]" => "__superWrapper(Class.prototype, this, foo)._"
        let args = self.super_property_args(loc, key);
        dot(self.alloc, loc, self.call_runtime(loc, "__superWrapper", args), "_", loc)
    }

    pub(super) fn lower_super_property_get(&mut self, loc: Loc, key: Expr<'a>) -> Expr<'a> {
        // "super.foo" => "__superGet(Class.prototype, this, 'foo')"
        // "super[foo]" => "__superGet(Class.prototype, this, foo)"
        let args = self.super_property_args(loc, key);
        self.call_runtime(loc, "__superGet", args)
    }

    pub(super) fn lower_super_property_set(&mut self, loc: Loc, key: Expr<'a>, value: Expr<'a>) -> Expr<'a> {
        // "super.foo = bar" => "__superSet(Class, this, 'foo', bar)"
        // "super[foo] = bar" => "__superSet(Class, this, foo, bar)"
        // "super.foo = bar" => "__superSet(Class.prototype, this, 'foo', bar)"
        // "super[foo] = bar" => "__superSet(Class.prototype, this, foo, bar)"
        let mut args = self.super_property_args(loc, key);
        args.push(self.alloc, value);
        self.call_runtime(loc, "__superSet", args)
    }

    pub(super) fn lower_super_property_set_bin_op(
        &mut self,
        loc: Loc,
        property: Expr<'a>,
        op: OpCode,
        value: Expr<'a>,
    ) -> Expr<'a> {
        // "super.foo += bar" => "__superSet(Class, this, 'foo', __superGet(Class, this, 'foo') + bar)"
        // "super[foo] += bar" => "__superSet(Class, this, foo, __superGet(Class, this, foo) + bar)"
        // "super[foo()] += bar" => "__superSet(Class, this, _a = foo(), __superGet(Class, this, _a) + bar)"
        let mut capture = self.capture_value_with_possible_side_effects(
            property.loc,
            2,
            property,
            CaptureValueMode::ValueDefinitelyNotMutated,
        );
        let key = capture.value(self);
        let read = capture.value(self);
        let left = self.lower_super_property_get(loc, read);
        let value = Expr {
            loc: value.loc,
            data: E::EBinary(self.alloc.new_box(EBinary { op, left, right: value, ..Default::default() })),
        };
        let set = self.lower_super_property_set(loc, key, value);
        capture.wrap(self.alloc, Some(set))
    }

    pub(super) fn maybe_lower_super_property_get_inside_call(&mut self, call: &mut ECall<'a>) {
        // Lower "super.prop" or "super[prop]" if necessary
        let Some(key) = self.extract_super_property(&mut call.target) else { return };
        // "super.foo(a, b)" => "__superGet(Class, this, 'foo').call(this, a, b)"
        let loc = call.target.loc;
        let name_loc = key.loc;
        call.target = dot(self.alloc, loc, self.lower_super_property_get(loc, key), "call", name_loc);
        call.args.insert(self.alloc, 0, this(loc));
    }
}

#[derive(Default, Copy, Clone, PartialEq)]
pub(super) struct ClassLoweringInfo {
    lower_all_instance_fields: bool,
    pub(super) lower_all_static_fields: bool,
    pub(super) shim_super_ctor_calls: bool,
}

impl<'a> Parser<'a> {
    pub(super) fn compute_class_lowering_info(&mut self, class: &Class<'a>) -> ClassLoweringInfo {
        let mut result = ClassLoweringInfo::default();
        let features = self.options.unsupported_js_features;
        // Name keeping for classes is implemented with a static block. So we need to
        // lower all static fields if static blocks are unsupported so that the name
        // keeping comes first before other static initializers.
        if self.options.keep_names && features.has(compat::CLASS_STATIC_BLOCKS) {
            result.lower_all_static_fields = true;
        }
        // TypeScript's "experimentalDecorators" feature replaces all references of
        // the class name with the decorated class after class decorators have run.
        // This cannot be done by only reassigning to the class symbol in JavaScript
        // because it's shadowed by the class name within the class body. Instead,
        // we need to hoist all code in static contexts out of the class body so
        // that it's no longer shadowed:
        //
        //   const decorate = x => ({ x })
        //   @decorate
        //   class Foo {
        //     static oldFoo = Foo
        //     static newFoo = () => Foo
        //   }
        //   console.log('This must be false:', Foo.x.oldFoo === Foo.x.newFoo())
        //
        if self.options.ts.parse
            && self.options.ts.config.experimental_decorators == config::True
            && !class.decorators.is_empty()
        {
            result.lower_all_static_fields = true;
        }
        // If something has decorators, just lower everything for now. It's possible
        // that we could avoid lowering in certain cases, but doing so is very tricky
        // due to the complexity of the decorator specification. The specification is
        // also still evolving so trying to optimize it now is also potentially
        // premature.
        if class.should_lower_standard_decorators && class.properties.iter().any(|prop| !prop.decorators.is_empty()) {
            for prop in &class.properties {
                if let E::EPrivateIdentifier(private) = &prop.key.data {
                    self.symbols[private.r#ref.inner_index as usize].flags |= ast::PRIVATE_SYMBOL_MUST_BE_LOWERED;
                }
            }
            result.lower_all_static_fields = true;
            result.lower_all_instance_fields = true;
        }
        // Conservatively lower fields of a given type (instance or static) when any
        // member of that type needs to be lowered. This must be done to preserve
        // evaluation order. For example:
        //
        //   class Foo {
        //     #foo = 123
        //     bar = this.#foo
        //   }
        //
        // It would be bad if we transformed that into something like this:
        //
        //   var _foo;
        //   class Foo {
        //     constructor() {
        //       _foo.set(this, 123);
        //     }
        //     bar = __privateGet(this, _foo);
        //   }
        //   _foo = new WeakMap();
        //
        // That evaluates "bar" then "foo" instead of "foo" then "bar" like the
        // original code. We need to do this instead:
        //
        //   var _foo;
        //   class Foo {
        //     constructor() {
        //       _foo.set(this, 123);
        //       __publicField(this, "bar", __privateGet(this, _foo));
        //     }
        //   }
        //   _foo = new WeakMap();
        //
        for prop in &class.properties {
            if prop.kind == PropertyClassStaticBlock {
                if features.has(compat::CLASS_STATIC_BLOCKS) {
                    result.lower_all_static_fields = true;
                }
                continue;
            }
            if let E::EPrivateIdentifier(private) = &prop.key.data {
                if prop.flags.has(PROPERTY_IS_STATIC) {
                    if self.private_symbol_needs_to_be_lowered(private) {
                        result.lower_all_static_fields = true;
                    }
                } else if self.private_symbol_needs_to_be_lowered(private) {
                    result.lower_all_instance_fields = true;
                    // We can't transform this:
                    //
                    //   class Foo {
                    //     #foo = 123
                    //     static bar = new Foo().#foo
                    //   }
                    //
                    // into this:
                    //
                    //   var _foo;
                    //   const _Foo = class {
                    //     constructor() {
                    //       _foo.set(this, 123);
                    //     }
                    //     static bar = __privateGet(new _Foo(), _foo);
                    //   };
                    //   let Foo = _Foo;
                    //   _foo = new WeakMap();
                    //
                    // because "_Foo" won't be initialized in the initializer for "bar".
                    // So we currently lower all static fields in this case too. This
                    // isn't great and it would be good to find a way to avoid this.
                    // The inner class name symbol substitution mechanism should probably
                    // be rethought.
                    result.lower_all_static_fields = true;
                }
                continue;
            }
            if prop.kind == PropertyAutoAccessor {
                if prop.flags.has(PROPERTY_IS_STATIC) {
                    if features.has(compat::CLASS_PRIVATE_STATIC_FIELD) {
                        result.lower_all_static_fields = true;
                    }
                } else if features.has(compat::CLASS_PRIVATE_FIELD) {
                    result.lower_all_instance_fields = true;
                    result.lower_all_static_fields = true;
                }
                continue;
            }
            // This doesn't come before the private member check above because
            // unsupported private methods must also trigger field lowering:
            //
            //   class Foo {
            //     bar = this.#foo()
            //     #foo() {}
            //   }
            //
            // It would be bad if we transformed that to something like this:
            //
            //   var _foo, foo_fn;
            //   class Foo {
            //     constructor() {
            //       _foo.add(this);
            //     }
            //     bar = __privateMethod(this, _foo, foo_fn).call(this);
            //   }
            //   _foo = new WeakSet();
            //   foo_fn = function() {
            //   };
            //
            // In that case the initializer of "bar" would fail to call "#foo" because
            // it's only added to the instance in the body of the constructor.
            if prop.kind.is_method_definition() {
                // We need to shim "super()" inside the constructor if this is a derived
                // class and the constructor has any parameter properties, since those
                // use "this" and we can only access "this" after "super()" is called
                if class.extends_or_nil.is_some()
                    && matches!(&prop.key.data, E::EString(key) if helpers::utf16_equals_string(key.value, "constructor"))
                {
                    if let Some(Expr { data: E::EFunction(f), .. }) = &prop.value_or_nil {
                        if f.r#fn.args.iter().any(|arg| arg.is_type_script_ctor_field) {
                            result.shim_super_ctor_calls = true;
                        }
                    }
                }
                continue;
            }
            if prop.flags.has(PROPERTY_IS_STATIC) {
                // Static fields must be lowered if the target doesn't support them
                if features.has(compat::CLASS_STATIC_FIELD) {
                    result.lower_all_static_fields = true;
                }
                // Convert static fields to assignment statements if the TypeScript
                // setting for this is enabled. I don't think this matters for private
                // fields because there's no way for this to call a setter in the base
                // class, so this isn't done for private fields.
                //
                // If class static blocks are supported, then we can do this inline
                // without needing to move the initializers outside of the class body.
                // Otherwise, we need to lower all static class fields.
                if self.options.ts.parse
                    && !class.use_define_for_class_fields
                    && features.has(compat::CLASS_STATIC_BLOCKS)
                {
                    result.lower_all_static_fields = true;
                }
            } else if self.options.ts.parse && !class.use_define_for_class_fields {
                // Convert instance fields to assignment statements if the TypeScript
                // setting for this is enabled. I don't think this matters for private
                // fields because there's no way for this to call a setter in the base
                // class, so this isn't done for private fields.
                if prop.initializer_or_nil.is_some() {
                    // We can skip lowering all instance fields if all instance fields
                    // disappear completely when lowered. This happens when
                    // "useDefineForClassFields" is false and there is no initializer.
                    result.lower_all_instance_fields = true;
                }
            } else if features.has(compat::CLASS_FIELD) {
                // Instance fields must be lowered if the target doesn't support them
                result.lower_all_instance_fields = true;
            }
        }
        // We need to shim "super()" inside the constructor if this is a derived
        // class and there are any instance fields that need to be lowered, since
        // those use "this" and we can only access "this" after "super()" is called
        if result.lower_all_instance_fields && class.extends_or_nil.is_some() {
            result.shim_super_ctor_calls = true;
        }
        result
    }
}

#[derive(Default, PartialEq, Eq, Clone, Copy)]
enum ClassKind {
    #[default]
    Expr,
    Stmt,
    ExportStmt,
    ExportDefaultStmt,
}

#[derive(Default)]
struct LowerClassContext<'a> {
    name_to_keep: &'a [u8],
    kind: ClassKind,
    class: Class<'a>,
    class_loc: Loc,
    class_expr: Option<Expr<'a>>, // Only for "kind == classKindExpr", may be replaced by "nameFunc()"
    default_name: ast::LocRef,

    // Note: Use the index in the retained property list to avoid aliasing the constructor.
    ctor: Option<usize>,
    extends_ref: Ref,
    parameter_field_props: arena::Vec<'a, Property<'a>>,
    parameter_fields: arena::Vec<'a, Stmt<'a>>,
    instance_members: arena::Vec<'a, Stmt<'a>>,
    instance_private_methods: arena::Vec<'a, Stmt<'a>>,
    auto_accessor_count: usize,

    // These expressions are generated after the class body, in this order
    computed_property_chain: Option<Expr<'a>>,
    private_members: arena::Vec<'a, Expr<'a>>,
    static_members: arena::Vec<'a, Expr<'a>>,
    static_private_methods: arena::Vec<'a, Expr<'a>>,

    // These contain calls to "__decorateClass" for TypeScript experimental decorators
    instance_experimental_decorators: arena::Vec<'a, Expr<'a>>,
    static_experimental_decorators: arena::Vec<'a, Expr<'a>>,

    // These are used for implementing JavaScript decorators
    decorator_context_ref: Ref,
    decorator_class_decorators: Option<Expr<'a>>,
    decorator_property_to_initializer_map: HashMap<usize, usize>,
    decorator_call_instance_method_extra_initializers: bool,
    decorator_call_static_method_extra_initializers: bool,
    decorator_static_non_field_elements: arena::Vec<'a, Expr<'a>>,
    decorator_instance_non_field_elements: arena::Vec<'a, Expr<'a>>,
    decorator_static_field_elements: arena::Vec<'a, Expr<'a>>,
    decorator_instance_field_elements: arena::Vec<'a, Expr<'a>>,

    // These are used by "lowerMethod"
    private_instance_method_ref: Ref,
    private_static_method_ref: Ref,

    // These are only for class expressions that need to be captured
    capture: Option<CapturedValue<'a>>,
    did_capture_class_expr: bool,
    // Note: Store the reference Go keeps in the nameFunc closure.
    inner_class_name_ref: Ref,
}

impl<'a> Parser<'a> {
    // Apply all relevant transforms to a class object (either a statement or an
    // expression) including:
    //
    //   - Transforming class fields for older environments
    //   - Transforming static blocks for older environments
    //   - Transforming TypeScript experimental decorators into JavaScript
    //   - Transforming TypeScript class fields into assignments for "useDefineForClassFields"
    //
    // Note that this doesn't transform any nested AST subtrees inside the class
    // body (e.g. the contents of initializers, methods, and static blocks). Those
    // have already been transformed by "visitClass" by this point. It's done that
    // way for performance so that we don't need to do another AST pass.
    pub(super) fn lower_class(
        &mut self,
        stmt: Stmt<'a>,
        expr: Expr<'a>,
        result: VisitClassResult,
        name_to_keep: &'a [u8],
    ) -> (arena::Vec<'a, Stmt<'a>>, Expr<'a>, Option<ast::LocRef>) {
        let mut ctx = LowerClassContext {
            name_to_keep,
            extends_ref: ast::INVALID_REF,
            decorator_context_ref: ast::INVALID_REF,
            private_instance_method_ref: ast::INVALID_REF,
            private_static_method_ref: ast::INVALID_REF,
            class_loc: stmt.loc,
            ..Default::default()
        };
        // Unpack the class from the statement or expression
        match stmt.data {
            S::SEmpty(_) => {
                let E::EClass(mut e) = expr.data else { unreachable!() };
                ctx.class = take(&mut e.class);
                ctx.class_loc = expr.loc;
                ctx.class_expr = Some(Expr { loc: expr.loc, data: E::EClass(e) });
                ctx.kind = ClassKind::Expr;
                if let Some(name) = ctx.class.name {
                    ctx.name_to_keep = self.symbols[name.r#ref.inner_index as usize].original_name;
                    // The inner class name inside the class expression should be the same as
                    // the class expression name itself
                    if result.inner_class_name_ref != ast::INVALID_REF {
                        self.merge_symbols(result.inner_class_name_ref, name.r#ref);
                    }
                    // Remove unused class names when minifying. Check this after we merge in
                    // the inner class name above since that will adjust the use count.
                    if self.options.minify_syntax
                        && self.symbols[name.r#ref.inner_index as usize].use_count_estimate == 0
                    {
                        ctx.class.name = None;
                    }
                }
            }
            S::SClass(s) => {
                ctx.kind = if s.is_export { ClassKind::ExportStmt } else { ClassKind::Stmt };
                ctx.class = s.into_inner().class;
                if let Some(name) = ctx.class.name {
                    ctx.name_to_keep = self.symbols[name.r#ref.inner_index as usize].original_name;
                }
            }
            S::SExportDefault(s) => {
                ctx.default_name = s.default_name;
                let S::SClass(s) = s.into_inner().value.data else { unreachable!() };
                ctx.class = s.into_inner().class;
                if let Some(name) = ctx.class.name {
                    ctx.name_to_keep = self.symbols[name.r#ref.inner_index as usize].original_name;
                }
                ctx.kind = ClassKind::ExportDefaultStmt;
            }
            _ => unreachable!(),
        }
        let info = self.compute_class_lowering_info(&ctx.class);
        ctx.enable_name_capture(result);
        ctx.process_properties(self, info, result);
        ctx.insert_initializers_into_constructor(self, info, result);
        ctx.finish_and_generate_code(self, result)
    }
}

impl<'a> LowerClassContext<'a> {
    fn enable_name_capture(&mut self, result: VisitClassResult) {
        // Note: name_func accesses this lazily instead of closing over the parser.
        self.inner_class_name_ref = result.inner_class_name_ref;
    }

    // Class statements can be missing a name if they are in an
    // "export default" statement:
    //
    //   export default class {
    //     static foo = 123
    //   }
    //
    fn name_func(&mut self, p: &mut Parser<'a>) -> Expr<'a> {
        if let Some(capture) = &mut self.capture {
            return capture.value(p);
        }
        if self.kind == ClassKind::Expr {
            // If this is a class expression, capture and store it. We have to
            // do this even if it has a name since the name isn't exposed
            // outside the class body.
            // Note: Capture the empty class shell. Go shares the mutable class
            // with the assignment. We move the final class into it just once,
            // after all its fields and methods have been processed.
            let mut capture = p.capture_value_with_possible_side_effects(
                self.class_loc,
                2,
                self.class_expr.take().unwrap(),
                CaptureValueMode::ValueDefinitelyNotMutated,
            );
            self.class_expr = Some(capture.value(p));
            self.did_capture_class_expr = true;
            let name = capture.value(p);
            self.capture = Some(capture);
            // If we're storing the class expression in a variable, remove the class
            // name and rewrite all references to the class name with references to
            // the temporary variable holding the class expression. This ensures that
            // references to the class expression by name in any expressions that end
            // up being pulled outside of the class body still work. For example:
            //
            //   let Bar = class Foo {
            //     static foo = 123
            //     static bar = Foo.foo
            //   }
            //
            // This might be converted into the following:
            //
            //   var _a;
            //   let Bar = (_a = class {
            //   }, _a.foo = 123, _a.bar = _a.foo, _a);
            //
            if let Some(old) = self.class.name.take() {
                let E::EIdentifier(new) = &name.data else { unreachable!() };
                p.merge_symbols(old.r#ref, new.r#ref);
            }
            return name;
        }
        // If anything referenced the inner class name, then we should use that
        // name for any automatically-generated initialization code, since it
        // will come before the outer class name is initialized.
        if self.inner_class_name_ref != ast::INVALID_REF {
            p.record_usage(self.inner_class_name_ref);
            return id(p.alloc, self.class.name.unwrap().loc, self.inner_class_name_ref);
        }
        // Otherwise we should just use the outer class name
        let name = *self.class.name.get_or_insert_with(|| {
            if self.kind == ClassKind::ExportDefaultStmt {
                self.default_name
            } else {
                ast::LocRef { loc: self.class_loc, r#ref: p.generate_temp_ref(TempRefNoDeclare, b"") }
            }
        });
        p.record_usage(name.r#ref);
        id(p.alloc, name.loc, name.r#ref)
    }

    fn take_class_expr(&mut self) -> Expr<'a> {
        let mut expr = self.class_expr.take().unwrap();
        let data = match &mut expr.data {
            E::EBinary(e) => &mut e.right.data,
            data => data,
        };
        let E::EClass(e) = data else { unreachable!() };
        e.class = take(&mut self.class);
        expr
    }
}

impl<'a> LowerClassContext<'a> {
    // Handle lowering of instance and static fields. Move their initializers
    // from the class body to either the constructor (instance fields) or after
    // the class (static fields).
    //
    // If this returns true, the return property should be added to the class
    // body. Otherwise the property should be omitted from the class body.
    // Note: Update the property in place when keeping it, and use None for
    // Go's -1 initializer index.
    fn lower_field(
        &mut self,
        p: &mut Parser<'a>,
        prop: &mut Property<'a>,
        private: Option<Ref>,
        should_omit_field_initializer: bool,
        static_field_to_block_assign: bool,
        initializer_index: Option<usize>,
    ) -> (Ref, bool) {
        let alloc = p.alloc;
        let must_lower_private =
            private.filter(|&r| p.private_symbol_needs_to_be_lowered(&EPrivateIdentifier { r#ref: r }));
        let mut r = ast::INVALID_REF;

        // The TypeScript compiler doesn't follow the JavaScript spec for
        // uninitialized fields. They are supposed to be set to undefined but the
        // TypeScript compiler just omits them entirely.
        if !should_omit_field_initializer {
            let loc = prop.loc;

            // Determine where to store the field
            let is_static = prop.flags.has(PROPERTY_IS_STATIC);
            let mut target = if is_static && !static_field_to_block_assign { self.name_func(p) } else { this(loc) };

            // Generate the assignment initializer
            let mut init = prop.initializer_or_nil.take().unwrap_or(Expr { loc, data: E::EUndefined(EUndefined) });

            // Optionally call registered decorator initializers
            if let Some(index) = initializer_index {
                let value = if is_static { self.name_func(p) } else { this(loc) };
                let mut args = alloc.vec_from_iter([
                    id(alloc, loc, self.decorator_context_ref),
                    number(loc, ((4 + 2 * index) << 1) as f64),
                    value,
                ]);
                let init_loc = init.loc;
                if !matches!(init.data, E::EUndefined(_)) {
                    args.push(alloc, init);
                }
                init = p.call_runtime(init_loc, "__runInitializers", args);
                p.record_usage(self.decorator_context_ref);
            }

            // Generate the assignment target
            let mut member_expr;
            if let Some(private) = must_lower_private {
                // Generate a new symbol for this private field
                let name = &p.symbols[private.inner_index as usize].original_name[1..];
                r = p.generate_temp_ref(TempRefNeedsDeclare, alloc.slice(&[b"_", name].concat()));
                p.symbols[private.inner_index as usize].link.store(r);

                // Initialize the private field to a new WeakMap
                if p.weak_map_ref == ast::INVALID_REF {
                    p.weak_map_ref = p.new_symbol(ast::SymbolUnbound, b"WeakMap");
                    p.scopes[p.module_scope].generated.push(p.weak_map_ref);
                }
                let key_loc = prop.key.loc;
                self.private_members.push(
                    alloc,
                    assign(
                        alloc,
                        id(alloc, key_loc, r),
                        Expr {
                            loc: key_loc,
                            data: E::ENew(
                                alloc
                                    .new_box(ENew { target: id(alloc, key_loc, p.weak_map_ref), ..Default::default() }),
                            ),
                        },
                    ),
                );
                p.record_usage(r);

                // Add every newly-constructed instance into this map
                let key = id(alloc, key_loc, r);
                let mut args = alloc.vec_from_iter([target, key]);
                if !matches!(init.data, E::EUndefined(_)) {
                    args.push(alloc, init);
                }
                member_expr = p.call_runtime(loc, "__privateAdd", args);
                p.record_usage(r);
            } else if private.is_none() && self.class.use_define_for_class_fields {
                if p.should_add_key_comment {
                    if let E::EString(s) = &mut prop.key.data {
                        s.has_property_key_comment = true;
                    }
                }
                let mut args = alloc.vec_from_iter([target, prop.key.take()]);
                if !matches!(init.data, E::EUndefined(_)) {
                    args.push(alloc, init);
                }
                member_expr = Expr {
                    loc,
                    data: E::ECall(alloc.new_box(ECall {
                        target: p.import_from_runtime(loc, "__publicField"),
                        args,
                        ..Default::default()
                    })),
                };
            } else {
                let name = match &prop.key.data {
                    E::EString(key)
                        if !prop.flags.has(PROPERTY_IS_COMPUTED) && !prop.flags.has(PROPERTY_PREFER_QUOTED_KEY) =>
                    {
                        Some(helpers::utf16_to_string(key.value))
                    }
                    _ => None,
                };
                if let Some(name) = name {
                    target = if let Ok(text) = std::str::from_utf8(&name) {
                        dot(alloc, loc, target, alloc.str(text), prop.key.loc)
                    } else {
                        // Note: Minification can drop the quote preference even
                        // for a key containing a lone surrogate. Go's EDot then
                        // contains WTF-8, which cannot be stored in EDot.name
                        // here. Use an index with the exact UTF-16 sequence
                        // that the Go printer produces via printQuotedUTF8.
                        let index = string(alloc, prop.key.loc, &name);
                        Expr { loc, data: E::EIndex(alloc.new_box(EIndex { target, index, ..Default::default() })) }
                    };
                } else {
                    // Note: A retained private field also needs the original key.
                    let index = if private.is_some() { prop.key.clone_in(alloc) } else { prop.key.take() };
                    target =
                        Expr { loc, data: E::EIndex(alloc.new_box(EIndex { target, index, ..Default::default() })) };
                }

                member_expr = assign(alloc, target, init);
            }

            // Run extra initializers
            if let Some(index) = initializer_index {
                let value = if is_static { self.name_func(p) } else { this(loc) };
                let extra = p.call_runtime(
                    loc,
                    "__runInitializers",
                    alloc.vec_from_iter([
                        id(alloc, loc, self.decorator_context_ref),
                        number(loc, (((5 + 2 * index) << 1) | 1) as f64),
                        value,
                    ]),
                );
                member_expr = join_with_comma(alloc, Some(member_expr), Some(extra)).unwrap();
                p.record_usage(self.decorator_context_ref);
            }

            if is_static {
                // Move this property to an assignment after the class ends
                if static_field_to_block_assign {
                    // Use inline assignment in a static block instead of lowering
                    *prop = Property {
                        loc,
                        kind: PropertyClassStaticBlock,
                        class_static_block: Some(alloc.new_box(ClassStaticBlock {
                            loc,
                            block: SBlock {
                                stmts: alloc.vec_from_iter([expr_stmt(alloc, member_expr)]),
                                ..Default::default()
                            },
                        })),
                        ..Default::default()
                    };
                    return (r, true);
                } else {
                    // Move this property to an assignment after the class ends
                    self.static_members.push(alloc, member_expr);
                }
            } else {
                // Move this property to an assignment inside the class constructor
                self.instance_members.push(alloc, expr_stmt(alloc, member_expr));
            }
        }

        if private.is_none() || must_lower_private.is_some() {
            // Remove the field from the class body
            return (r, false);
        }

        // Keep the private field but remove the initializer
        prop.initializer_or_nil = None;
        (r, true)
    }

    fn lower_private_method(&mut self, p: &mut Parser<'a>, prop: &Property<'a>, private: Ref) {
        let alloc = p.alloc;
        // All private methods can share the same WeakSet
        let is_static = prop.flags.has(PROPERTY_IS_STATIC);
        let mut r = if is_static { self.private_static_method_ref } else { self.private_instance_method_ref };
        if r == ast::INVALID_REF {
            // Generate a new symbol to store the WeakSet
            let mut name: &[u8] = if is_static { b"_static" } else { b"_instances" };
            if !self.name_to_keep.is_empty() {
                name = alloc.slice(&[b"_", self.name_to_keep, name].concat());
            }
            r = p.generate_temp_ref(TempRefNeedsDeclare, name);
            if is_static {
                self.private_static_method_ref = r;
            } else {
                self.private_instance_method_ref = r;
            }

            // Generate the initializer
            if p.weak_set_ref == ast::INVALID_REF {
                p.weak_set_ref = p.new_symbol(ast::SymbolUnbound, b"WeakSet");
                p.scopes[p.module_scope].generated.push(p.weak_set_ref);
            }
            let loc = self.class_loc;
            self.private_members.push(
                alloc,
                assign(
                    alloc,
                    id(alloc, loc, r),
                    Expr {
                        loc,
                        data: E::ENew(
                            alloc.new_box(ENew { target: id(alloc, loc, p.weak_set_ref), ..Default::default() }),
                        ),
                    },
                ),
            );
            p.record_usage(r);
            p.record_usage(p.weak_set_ref);

            // Determine what to store in the WeakSet
            let target = if is_static { self.name_func(p) } else { this(loc) };

            // Add every newly-constructed instance into this set
            let method_expr = p.call_runtime(loc, "__privateAdd", alloc.vec_from_iter([target, id(alloc, loc, r)]));
            p.record_usage(r);

            // Make sure that adding to the map happens before any field
            // initializers to handle cases like this:
            //
            //   class A {
            //     pub = this.#priv;
            //     #priv() {}
            //   }
            //
            if is_static {
                // Move this property to an assignment after the class ends
                self.static_private_methods.push(alloc, method_expr);
            } else {
                // Move this property to an assignment inside the class constructor
                self.instance_private_methods.push(alloc, expr_stmt(alloc, method_expr));
            }
        }
        p.symbols[private.inner_index as usize].link.store(r);
    }

    // If this returns true, the method property should be dropped as it has
    // already been accounted for elsewhere (e.g. a lowered private method).
    fn lower_method(
        &mut self,
        p: &mut Parser<'a>,
        prop: &mut Property<'a>,
        private: Option<Ref>,
        property_index: usize,
    ) -> bool {
        let alloc = p.alloc;
        if let Some(private) =
            private.filter(|&r| p.private_symbol_needs_to_be_lowered(&EPrivateIdentifier { r#ref: r }))
        {
            self.lower_private_method(p, prop, private);

            // Move the method definition outside the class body
            let method_ref = p.generate_temp_ref(TempRefNeedsDeclare, b"_");
            p.symbols[method_ref.inner_index as usize].link.store(if prop.kind == PropertySetter {
                p.private_setters[&private]
            } else {
                p.private_getters[&private]
            });
            p.record_usage(method_ref);
            self.private_members
                .push(alloc, assign(alloc, id(alloc, prop.key.loc, method_ref), prop.value_or_nil.take().unwrap()));
            return true;
        }

        if matches!(&prop.key.data, E::EString(key) if helpers::utf16_equals_string(key.value, b"constructor")) {
            if let Some(Expr { data: E::EFunction(f), .. }) = &prop.value_or_nil {
                // Remember where the constructor is for later
                // Note: Use its index in the filtered list instead of aliasing the function.
                self.ctor = Some(property_index);

                // Initialize TypeScript constructor parameter fields
                if p.options.ts.parse {
                    for arg in &f.r#fn.args {
                        if !arg.is_type_script_ctor_field {
                            continue;
                        }
                        if let B::BIdentifier(binding) = &arg.binding.data {
                            let loc = arg.binding.loc;
                            let name = p.symbols[binding.r#ref.inner_index as usize].original_name;
                            let target = this(loc);
                            let init = id(alloc, loc, binding.r#ref);

                            // See: https://github.com/evanw/esbuild/issues/4421
                            if !self.class.use_define_for_class_fields
                                || !p.options.unsupported_js_features.has(compat::CLASS_FIELD)
                            {
                                let name = std::str::from_utf8(name).expect("parameter identifier");
                                let data = p.dot_or_mangled_prop_visit(target, name, loc);
                                self.parameter_fields.push(alloc, assign_stmt(alloc, Expr { loc, data }, init));
                            } else {
                                let key = string(alloc, loc, name);
                                let value = Expr {
                                    loc,
                                    data: E::ECall(alloc.new_box(ECall {
                                        target: p.import_from_runtime(loc, "__publicField"),
                                        args: alloc.vec_from_iter([target, key, init]),
                                        ..Default::default()
                                    })),
                                };
                                self.parameter_fields.push(alloc, expr_stmt(alloc, value));
                            }
                            if self.class.use_define_for_class_fields
                                && !p.options.unsupported_js_features.has(compat::CLASS_FIELD)
                            {
                                let key = string(alloc, loc, name);
                                self.parameter_field_props
                                    .push(alloc, Property { kind: PropertyField, loc, key, ..Default::default() });
                            }
                        }
                    }
                }
            }
        }

        false
    }
}

// Note: The property owns its decorators. Remember which slice to use
// instead of borrowing it across later changes to the property.
#[derive(Default)]
struct PropertyAnalysis {
    private: Option<Ref>,
    prop_experimental_decorators: bool,
    prop_decorators: bool,
    must_lower_field: bool,
    needs_value_of_key: bool,
    rewrite_auto_accessor_to_get_set: bool,
    should_omit_field_initializer: bool,
    static_field_to_block_assign: bool,
    is_computed_property_copied_or_moved: bool,
}

impl<'a> LowerClassContext<'a> {
    fn analyze_property(
        &self,
        p: &Parser<'a>,
        prop: &Property<'a>,
        class_lowering_info: ClassLoweringInfo,
    ) -> PropertyAnalysis {
        let mut analysis = PropertyAnalysis::default();
        // The TypeScript class field transform requires removing fields without
        // initializers. If the field is removed, then we only need the key for
        // its side effects and we don't need a temporary reference for the key.
        // However, the TypeScript compiler doesn't remove the field when doing
        // strict class field initialization, so we shouldn't either.
        let mut must_lower_private = false;
        if let E::EPrivateIdentifier(private) = &prop.key.data {
            analysis.private = Some(private.r#ref);
            must_lower_private = p.private_symbol_needs_to_be_lowered(private);
        }
        analysis.should_omit_field_initializer = p.options.ts.parse
            && !prop.kind.is_method_definition()
            && prop.initializer_or_nil.is_none()
            && !self.class.use_define_for_class_fields
            && !must_lower_private
            && !self.class.should_lower_standard_decorators;

        // Class fields must be lowered if the environment doesn't support them
        if !prop.kind.is_method_definition() {
            if prop.flags.has(PROPERTY_IS_STATIC) {
                analysis.must_lower_field = class_lowering_info.lower_all_static_fields;
            } else if prop.kind == PropertyField
                && p.options.ts.parse
                && !self.class.use_define_for_class_fields
                && analysis.private.is_none()
            {
                // Lower non-private instance fields (not accessors) if TypeScript's
                // "useDefineForClassFields" setting is disabled. When all such fields
                // have no initializers, we avoid setting the "lowerAllInstanceFields"
                // flag as an optimization because we can just remove all class field
                // declarations in that case without messing with the constructor. But
                // we must set the "mustLowerField" flag here to cause this class field
                // declaration to still be removed.
                analysis.must_lower_field = true;
            } else {
                analysis.must_lower_field = class_lowering_info.lower_all_instance_fields;
            }
        }

        // If the field uses the TypeScript "declare" or "abstract" keyword, just
        // omit it entirely. However, we must still keep any side-effects in the
        // computed value and/or in the decorators.
        if prop.kind == PropertyDeclareOrAbstract && prop.value_or_nil.is_none() {
            analysis.must_lower_field = true;
            analysis.should_omit_field_initializer = true;
        }

        // For convenience, split decorators off into separate fields based on how
        // they will end up being lowered (if they are even being lowered at all)
        if p.options.ts.parse && p.options.ts.config.experimental_decorators == config::True {
            analysis.prop_experimental_decorators = !prop.decorators.is_empty();
        } else if self.class.should_lower_standard_decorators {
            analysis.prop_decorators = !prop.decorators.is_empty();
        }

        // Note: Auto-accessors use a different transform when they are decorated.
        // This transform trades off worse run-time performance for better code size.
        analysis.rewrite_auto_accessor_to_get_set = !analysis.prop_decorators
            && prop.kind == PropertyAutoAccessor
            && (p.options.unsupported_js_features.has(compat::DECORATORS) || analysis.must_lower_field);

        // Transform non-lowered static fields that use assign semantics into an
        // assignment in an inline static block instead of lowering them. This lets
        // us avoid having to unnecessarily lower static private fields when
        // "useDefineForClassFields" is disabled.
        analysis.static_field_to_block_assign = prop.kind == PropertyField
            && !analysis.must_lower_field
            && !self.class.use_define_for_class_fields
            && prop.flags.has(PROPERTY_IS_STATIC)
            && analysis.private.is_none();

        // Computed properties can't be copied or moved because they have side effects
        // and we don't want to evaluate their side effects twice or change their
        // evaluation order. We'll need to store them in temporary variables to keep
        // their side effects in place when we reference them elsewhere.
        analysis.needs_value_of_key = true;
        if prop.flags.has(PROPERTY_IS_COMPUTED)
            && (analysis.prop_experimental_decorators
                || analysis.prop_decorators
                || analysis.must_lower_field
                || analysis.static_field_to_block_assign
                || analysis.rewrite_auto_accessor_to_get_set)
        {
            analysis.is_computed_property_copied_or_moved = true;

            // Determine if we don't actually need the value of the key (only the side
            // effects). In that case we don't need a temporary variable.
            if !analysis.prop_experimental_decorators
                && !analysis.prop_decorators
                && !analysis.rewrite_auto_accessor_to_get_set
                && analysis.should_omit_field_initializer
            {
                analysis.needs_value_of_key = false;
            }
        }
        analysis
    }
}

impl<'a> Parser<'a> {
    fn property_name_hint(&self, key: &Expr<'a>) -> &'a [u8] {
        match &key.data {
            E::EString(k) => self.alloc.slice(&helpers::utf16_to_string(k.value)),
            E::EIdentifier(k) => self.symbols[k.r#ref.inner_index as usize].original_name,
            E::EPrivateIdentifier(k) => &self.symbols[k.r#ref.inner_index as usize].original_name[1..],
            _ => b"",
        }
    }
}

impl<'a> LowerClassContext<'a> {
    fn hoist_computed_properties(
        &mut self,
        p: &mut Parser<'a>,
        class_lowering_info: ClassLoweringInfo,
    ) -> (HashMap<usize, Ref>, HashMap<usize, Ref>) {
        let alloc = p.alloc;
        let mut property_key_temp_refs = HashMap::default();
        let mut decorator_temp_refs = HashMap::default();
        // Note: Remember the index instead of retaining a mutable reference
        // to the key while iterating over the other properties.
        let mut next_computed_property_key: Option<usize> = None;

        // Computed property keys must be evaluated in a specific order for their
        // side effects. This order must be preserved even when we have to move a
        // class element around. For example, this can happen when using class fields
        // with computed property keys and targeting environments without class field
        // support. For example:
        //
        //   class Foo {
        //     [a()]() {}
        //     static [b()] = null;
        //     [c()]() {}
        //   }
        //
        // If we need to lower the static field because static fields aren't supported,
        // we still need to ensure that "b()" is called before "a()" and after "c()".
        // That looks something like this:
        //
        //   var _a;
        //   class Foo {
        //     [a()]() {}
        //     [(_a = b(), c())]() {}
        //   }
        //   __publicField(Foo, _a, null);
        //
        // Iterate in reverse so that any initializers are "pushed up" before the
        // class body if there's nowhere else to put them. They can't be "pushed
        // down" into a static block in the class body (the logical place to put
        // them that's next in the evaluation order) because these expressions
        // may contain "await" and static blocks do not allow "await".
        for prop_index in (0..self.class.properties.len()).rev() {
            let analysis = self.analyze_property(p, &self.class.properties[prop_index], class_lowering_info);
            let prop = &mut self.class.properties[prop_index];

            // Evaluate the decorator expressions inline before computed property keys
            let mut decorators = None;
            if analysis.prop_decorators {
                let name = p.property_name_hint(&prop.key);
                let name = if name.is_empty() { b"_dec" } else { alloc.slice(&[b"_", name, b"_dec"].concat()) };
                let r = p.generate_temp_ref(TempRefNeedsDeclare, name);
                // Note: Move each expression, retaining the decorator locations
                // and count for the next pass through the properties.
                let items = alloc.vec_from_iter(prop.decorators.iter_mut().map(|decorator| decorator.value.take()));
                let at_loc = prop.decorators[0].at_loc;
                decorators = Some(assign(
                    alloc,
                    id(alloc, at_loc, r),
                    Expr {
                        loc: at_loc,
                        data: E::EArray(alloc.new_box(EArray { items, is_single_line: true, ..Default::default() })),
                    },
                ));
                p.record_usage(r);
                decorator_temp_refs.insert(prop_index, r);
            }

            // Skip property keys that we know are side-effect free
            match &prop.key.data {
                E::EString(_) | E::ENameOfSymbol(_) | E::ENumber(_) | E::EPrivateIdentifier(_) => {
                    // Figure out where to stick the decorator side effects to preserve their order
                    if let Some(next) = next_computed_property_key {
                        // Insert it before everything that comes after it
                        let key = &mut self.class.properties[next].key;
                        *key = join_with_comma(alloc, decorators, Some(key.take())).unwrap();
                    } else {
                        // Insert it after the first thing that comes before it
                        self.computed_property_chain =
                            join_with_comma(alloc, decorators, self.computed_property_chain.take());
                    }
                    continue;
                }
                _ => {
                    // Otherwise, evaluate the decorators right before the property key
                    if decorators.is_some() {
                        prop.key = join_with_comma(alloc, decorators, Some(prop.key.take())).unwrap();
                        prop.flags |= PROPERTY_IS_COMPUTED;
                    }
                }
            }

            // If this key is referenced elsewhere, make sure to still preserve
            // its side effects in the property's original location
            if analysis.is_computed_property_copied_or_moved {
                // If this property is being duplicated instead of moved or removed, then
                // we still need the assignment to the temporary so that we can reference
                // it in multiple places, but we don't have to hoist the assignment to an
                // earlier property (since this property is still there). In that case
                // we can reduce generated code size by avoiding the hoist. One example
                // of this case is a decorator on a class element with a computed
                // property key:
                //
                //   class Foo {
                //     @dec [a()]() {}
                //   }
                //
                // We want to do this:
                //
                //   var _a;
                //   class Foo {
                //     [_a = a()]() {}
                //   }
                //   __decorateClass([dec], Foo.prototype, _a, 1);
                //
                // instead of this:
                //
                //   var _a;
                //   _a = a();
                //   class Foo {
                //     [_a]() {}
                //   }
                //   __decorateClass([dec], Foo.prototype, _a, 1);
                //
                // So only do the hoist if this property is being moved or removed.
                if !analysis.rewrite_auto_accessor_to_get_set
                    && (analysis.must_lower_field || analysis.static_field_to_block_assign)
                {
                    let loc = prop.key.loc;
                    let mut inline_key = prop.key.take();

                    if !analysis.needs_value_of_key {
                        // In certain cases, we only need to evaluate a property key for its
                        // side effects but we don't actually need the value of the key itself.
                        // For example, a TypeScript class field without an initializer is
                        // omitted when TypeScript's "useDefineForClassFields" setting is false.
                    } else {
                        // Store the key in a temporary so we can refer to it later
                        let r = p.generate_temp_ref(TempRefNeedsDeclare, b"");
                        inline_key = assign(alloc, id(alloc, loc, r), inline_key);
                        p.record_usage(r);

                        // Replace this property key with a reference to the temporary. We
                        // don't need to store the temporary in the "propertyKeyTempRefs"
                        // map because all references will refer to the temporary, not just
                        // some of them.
                        prop.key = id(alloc, loc, r);
                        p.record_usage(r);
                    }

                    // Figure out where to stick this property's side effect to preserve its order
                    if let Some(next) = next_computed_property_key {
                        // Insert it before everything that comes after it
                        let key = &mut self.class.properties[next].key;
                        *key = join_with_comma(alloc, Some(inline_key), Some(key.take())).unwrap();
                    } else {
                        // Insert it after the first thing that comes before it
                        self.computed_property_chain =
                            join_with_comma(alloc, Some(inline_key), self.computed_property_chain.take());
                    }
                    continue;
                }

                // Otherwise, we keep the side effects in place (as described above) but
                // just store the key in a temporary so we can refer to it later.
                let r = p.generate_temp_ref(TempRefNeedsDeclare, b"");
                prop.key = assign(alloc, id(alloc, prop.key.loc, r), prop.key.take());
                p.record_usage(r);

                // Use this temporary when creating duplicate references to this key
                property_key_temp_refs.insert(prop_index, r);

                // Deliberately continue to fall through to the "computed" case below:
            }

            // Otherwise, this computed property could be a good location to evaluate
            // something that comes before it. Remember this location for later.
            if prop.flags.has(PROPERTY_IS_COMPUTED) {
                // If any side effects after this were hoisted here, then inline them now.
                // We don't want to reorder any side effects.
                if let Some(chain) = self.computed_property_chain.take() {
                    let loc = prop.key.loc;
                    let r = if let Some(&r) = property_key_temp_refs.get(&prop_index) {
                        r
                    } else {
                        let r = p.generate_temp_ref(TempRefNeedsDeclare, b"");
                        prop.key = assign(alloc, id(alloc, loc, r), prop.key.take());
                        p.record_usage(r);
                        r
                    };
                    prop.key = join_with_comma(
                        alloc,
                        join_with_comma(alloc, Some(prop.key.take()), Some(chain)),
                        Some(id(alloc, loc, r)),
                    )
                    .unwrap();
                    p.record_usage(r);
                }

                // Remember this location for later
                next_computed_property_key = Some(prop_index);
            }
        }

        // If any side effects in the class body were hoisted up to the "extends"
        // clause, then inline them before the "extends" clause is evaluated. We
        // don't want to reorder any side effects. For example:
        //
        //   class Foo extends a() {
        //     static [b()]
        //   }
        //
        // We want to do this:
        //
        //   var _a, _b;
        //   class Foo extends (_b = a(), _a = b(), _b) {
        //   }
        //   __publicField(Foo, _a);
        //
        // instead of this:
        //
        //   var _a;
        //   _a = b();
        //   class Foo extends a() {
        //   }
        //   __publicField(Foo, _a);
        //
        if self.computed_property_chain.is_some() && self.class.extends_or_nil.is_some() {
            self.extends_ref = p.generate_temp_ref(TempRefNeedsDeclare, b"");
            let extends = self.class.extends_or_nil.take().unwrap();
            let loc = extends.loc;
            self.class.extends_or_nil = join_with_comma(
                alloc,
                join_with_comma(
                    alloc,
                    Some(assign(alloc, id(alloc, loc, self.extends_ref), extends)),
                    self.computed_property_chain.take(),
                ),
                Some(id(alloc, loc, self.extends_ref)),
            );
            p.record_usage(self.extends_ref);
            p.record_usage(self.extends_ref);
        }
        (property_key_temp_refs, decorator_temp_refs)
    }
}

// This corresponds to the initialization order in the specification:
//
//  27. For each element e of staticElements, do
//     a. If e is a ClassElementDefinition Record and e.[[Kind]] is not field, then
//
//  28. For each element e of instanceElements, do
//     a. If e.[[Kind]] is not field, then
//
//  29. For each element e of staticElements, do
//     a. If e.[[Kind]] is field, then
//
//  30. For each element e of instanceElements, do
//     a. If e.[[Kind]] is field, then
fn field_or_accessor_order(kind: PropertyKind, flags: PropertyFlags) -> Option<usize> {
    if kind == PropertyAutoAccessor {
        Some(if flags.has(PROPERTY_IS_STATIC) { 0 } else { 1 })
    } else if kind == PropertyField {
        Some(if flags.has(PROPERTY_IS_STATIC) { 2 } else { 3 })
    } else {
        None
    }
}

impl<'a> LowerClassContext<'a> {
    fn process_properties(
        &mut self,
        p: &mut Parser<'a>,
        class_lowering_info: ClassLoweringInfo,
        result: VisitClassResult,
    ) {
        let alloc = p.alloc;
        let mut properties = alloc.vec_with_capacity(self.class.properties.len());
        let (property_key_temp_refs, decorator_temp_refs) = self.hoist_computed_properties(p, class_lowering_info);

        // Save the initializer index for each field and accessor element
        if self.class.should_lower_standard_decorators {
            let mut counts = [0usize; 4];

            // Count how many initializers there are in each section
            for prop in &self.class.properties {
                if !prop.decorators.is_empty() {
                    if let Some(i) = field_or_accessor_order(prop.kind, prop.flags) {
                        counts[i] += 1;
                    } else if prop.flags.has(PROPERTY_IS_STATIC) {
                        self.decorator_call_static_method_extra_initializers = true;
                    } else {
                        self.decorator_call_instance_method_extra_initializers = true;
                    }
                }
            }

            // Give each on an index for the order it will be initialized in
            if counts != [0; 4] {
                let mut indices = [0, counts[0], counts[0] + counts[1], counts[0] + counts[1] + counts[2]];
                for (prop_index, prop) in self.class.properties.iter().enumerate() {
                    if !prop.decorators.is_empty() {
                        if let Some(i) = field_or_accessor_order(prop.kind, prop.flags) {
                            self.decorator_property_to_initializer_map.insert(prop_index, indices[i]);
                            indices[i] += 1;
                        }
                    }
                }
            }
        }

        // Evaluate the decorator expressions inline
        if self.class.should_lower_standard_decorators && !self.class.decorators.is_empty() {
            let mut name = self.name_to_keep;
            if name.is_empty() {
                name = b"class";
            }
            let decorators_ref =
                p.generate_temp_ref(TempRefNeedsDeclare, alloc.slice(&[b"_", name, b"_decorators"].concat()));
            let at_loc = self.class.decorators[0].at_loc;
            let values =
                alloc.vec_from_iter(take(&mut self.class.decorators).into_iter().map(|decorator| decorator.value));
            self.computed_property_chain = join_with_comma(
                alloc,
                Some(assign(
                    alloc,
                    id(alloc, at_loc, decorators_ref),
                    Expr {
                        loc: at_loc,
                        data: E::EArray(alloc.new_box(EArray {
                            items: values,
                            is_single_line: true,
                            ..Default::default()
                        })),
                    },
                )),
                self.computed_property_chain.take(),
            );
            p.record_usage(decorators_ref);
            self.decorator_class_decorators = Some(id(alloc, at_loc, decorators_ref));
            p.record_usage(decorators_ref);
        }

        // Note: Move properties out so that processing them can also mutate the class.
        for (prop_index, mut prop) in take(&mut self.class.properties).into_iter().enumerate() {
            if prop.kind == PropertyClassStaticBlock {
                // Drop empty class blocks when minifying
                if p.options.minify_syntax && prop.class_static_block.as_ref().unwrap().block.stmts.is_empty() {
                    continue;
                }

                // Lower this block if needed
                if class_lowering_info.lower_all_static_fields {
                    self.lower_static_block(p, prop.loc, prop.class_static_block.unwrap().into_inner());
                    continue;
                }

                // Otherwise, keep this property
                properties.push(alloc, prop);
                continue;
            }

            // Merge parameter decorators with method decorators
            if p.options.ts.parse && prop.kind.is_method_definition() {
                if let Some(Expr { data: E::EFunction(f), .. }) = &mut prop.value_or_nil {
                    let is_constructor = matches!(&prop.key.data, E::EString(key) if helpers::utf16_equals_string(key.value, "constructor"));
                    for (i, arg) in f.r#fn.args.iter_mut().enumerate() {
                        for decorator in take(&mut arg.decorators) {
                            // Generate a call to "__decorateParam()" for this parameter decorator
                            let decorators =
                                if is_constructor { &mut self.class.decorators } else { &mut prop.decorators };
                            let loc = decorator.value.loc;
                            decorators.push(
                                alloc,
                                Decorator {
                                    value: p.call_runtime(
                                        loc,
                                        "__decorateParam",
                                        alloc.vec_from_iter([number(loc, i as f64), decorator.value]),
                                    ),
                                    at_loc: decorator.at_loc,
                                    ..Default::default()
                                },
                            );
                        }
                    }
                }
            }

            let analysis = self.analyze_property(p, &prop, class_lowering_info);

            // When the property key needs to be referenced multiple times, subsequent
            // references may need to reference a temporary variable instead of copying
            // the whole property key expression (since we only want to evaluate side
            // effects once).
            let temp_key = property_key_temp_refs.get(&prop_index).map(|&r| id(alloc, prop.key.loc, r));
            let key_expr_no_side_effects = temp_key.as_ref().unwrap_or(&prop.key);

            // Handle TypeScript experimental decorators
            if analysis.prop_experimental_decorators {
                let decorators = take(&mut prop.decorators);

                // Generate a single call to "__decorateClass()" for this property
                let loc = prop.key.loc;

                // This code tells "__decorateClass()" if the descriptor should be undefined
                let descriptor_kind =
                    if matches!(prop.kind, PropertyField | PropertyDeclareOrAbstract) { 2.0 } else { 1.0 };

                // Instance properties use the prototype, static properties use the class
                let target = if prop.flags.has(PROPERTY_IS_STATIC) {
                    self.name_func(p)
                } else {
                    dot(alloc, loc, self.name_func(p), "prototype", loc)
                };

                let values = alloc.vec_from_iter(decorators.into_iter().map(|decorator| decorator.value));
                let decorator = p.call_runtime(
                    loc,
                    "__decorateClass",
                    alloc.vec_from_iter([
                        Expr { loc, data: E::EArray(alloc.new_box(EArray { items: values, ..Default::default() })) },
                        target,
                        clone_key_for_lower_class(alloc, key_expr_no_side_effects),
                        number(loc, descriptor_kind),
                    ]),
                );

                // Static decorators are grouped after instance decorators
                if prop.flags.has(PROPERTY_IS_STATIC) {
                    self.static_experimental_decorators.push(alloc, decorator);
                } else {
                    self.instance_experimental_decorators.push(alloc, decorator);
                }
            }

            // Handle JavaScript decorators
            let mut initializer_index = None;
            if analysis.prop_decorators {
                let loc = prop.loc;
                let key_loc = prop.key.loc;
                let at_loc = prop.decorators[0].at_loc;
                prop.decorators.clear();

                // Encode information about this property using bit flags
                let mut flags = match prop.kind {
                    PropertyMethod => 1,
                    PropertyGetter => 2,
                    PropertySetter => 3,
                    PropertyAutoAccessor => 4,
                    PropertyField => 5,
                    _ => 0,
                };
                if flags >= 4 {
                    initializer_index = Some(self.decorator_property_to_initializer_map[&prop_index]);
                }
                if prop.flags.has(PROPERTY_IS_STATIC) {
                    flags |= 8;
                }
                if analysis.private.is_some() {
                    flags |= 16;
                }

                // Start the arguments for the call to "__decorateElement"
                let decorators_ref = decorator_temp_refs[&prop_index];
                if self.decorator_context_ref == ast::INVALID_REF {
                    self.decorator_context_ref = p.generate_temp_ref(TempRefNeedsDeclare, b"_init");
                }
                let key = if let Some(private) = analysis.private {
                    string(alloc, loc, p.symbols[private.inner_index as usize].original_name)
                } else {
                    clone_key_for_lower_class(alloc, key_expr_no_side_effects)
                };
                let mut args = alloc.vec_from_iter([
                    id(alloc, loc, self.decorator_context_ref),
                    number(loc, flags as f64),
                    key,
                    id(alloc, at_loc, decorators_ref),
                ]);
                p.record_usage(self.decorator_context_ref);
                p.record_usage(decorators_ref);

                // Append any optional additional arguments
                let mut private_fn_ref = ast::INVALID_REF;
                if let Some(private) = analysis.private {
                    // Add the "target" argument (the weak set)
                    args.push(alloc, id(alloc, key_loc, private));
                    p.record_usage(private);

                    // Add the "extra" argument (the function)
                    private_fn_ref = match prop.kind {
                        PropertyMethod | PropertyGetter => p.private_getters[&private],
                        PropertySetter => p.private_setters[&private],
                        _ => ast::INVALID_REF,
                    };
                    if private_fn_ref != ast::INVALID_REF {
                        args.push(alloc, id(alloc, key_loc, private_fn_ref));
                        p.record_usage(private_fn_ref);
                    }
                } else {
                    // Add the "target" argument (the class object)
                    args.push(alloc, self.name_func(p));
                }

                // Auto-accessors will generate a private field for storage. Lower this
                // field, which will generate a WeakMap instance, and then pass the
                // WeakMap instance into the decorator helper so the lowered getter and
                // setter can use it.
                if prop.kind == PropertyAutoAccessor {
                    let kind = if prop.flags.has(PROPERTY_IS_STATIC) {
                        ast::SymbolPrivateStaticField
                    } else {
                        ast::SymbolPrivateField
                    };
                    let r = p.new_symbol(kind, alloc.slice(&[b"#", p.property_name_hint(&prop.key)].concat()));
                    p.symbols[r.inner_index as usize].flags |= ast::PRIVATE_SYMBOL_MUST_BE_LOWERED;
                    let (auto_accessor_weak_map_ref, _) =
                        self.lower_field(p, &mut prop, Some(r), false, false, initializer_index);
                    args.push(alloc, id(alloc, key_loc, auto_accessor_weak_map_ref));
                    p.record_usage(auto_accessor_weak_map_ref);
                }

                // Assign the result
                let mut element = p.call_runtime(loc, "__decorateElement", args);
                if private_fn_ref != ast::INVALID_REF {
                    element = assign(alloc, id(alloc, key_loc, private_fn_ref), element);
                    p.record_usage(private_fn_ref);
                } else if let (PropertyAutoAccessor, Some(private)) = (prop.kind, analysis.private) {
                    let r = p.generate_temp_ref(TempRefNeedsDeclare, b"");
                    let private_get_fn_ref = p.generate_temp_ref(TempRefNeedsDeclare, b"_");
                    let private_set_fn_ref = p.generate_temp_ref(TempRefNeedsDeclare, b"_");
                    p.symbols[private_get_fn_ref.inner_index as usize].link.store(p.private_getters[&private]);
                    p.symbols[private_set_fn_ref.inner_index as usize].link.store(p.private_setters[&private]);

                    // Unpack the "get" and "set" properties from the returned property descriptor
                    element = join_all_with_comma(
                        alloc,
                        [
                            assign(alloc, id(alloc, loc, r), element),
                            assign(
                                alloc,
                                id(alloc, key_loc, private_get_fn_ref),
                                dot(alloc, loc, id(alloc, loc, r), "get", loc),
                            ),
                            assign(
                                alloc,
                                id(alloc, key_loc, private_set_fn_ref),
                                dot(alloc, loc, id(alloc, loc, r), "set", loc),
                            ),
                        ],
                    )
                    .unwrap();
                    p.record_usage(r);
                    p.record_usage(private_get_fn_ref);
                    p.record_usage(r);
                    p.record_usage(private_set_fn_ref);
                    p.record_usage(r);
                }

                // Put the call to the decorators in the right place
                if prop.kind == PropertyField {
                    // Field
                    if prop.flags.has(PROPERTY_IS_STATIC) {
                        self.decorator_static_field_elements.push(alloc, element);
                    } else {
                        self.decorator_instance_field_elements.push(alloc, element);
                    }
                } else {
                    // Non-field
                    if prop.flags.has(PROPERTY_IS_STATIC) {
                        self.decorator_static_non_field_elements.push(alloc, element);
                    } else {
                        self.decorator_instance_non_field_elements.push(alloc, element);
                    }
                }

                // Omit decorated auto-accessors as they will be now generated at run-time instead
                if prop.kind == PropertyAutoAccessor {
                    if let Some(private) = analysis.private {
                        self.lower_private_method(p, &prop, private);
                    }
                    continue;
                }
            }

            // Generate get/set methods for auto-accessors
            if analysis.rewrite_auto_accessor_to_get_set {
                // Note: Give the setter its own key before moving the original to the getter.
                let key = temp_key.unwrap_or_else(|| clone_key_for_lower_class(alloc, &prop.key));
                self.rewrite_auto_accessor_to_get_set(
                    p,
                    prop,
                    &mut properties,
                    key,
                    analysis.must_lower_field,
                    analysis.private,
                    result,
                );
                continue;
            }

            // Lower fields
            if (!prop.kind.is_method_definition() && analysis.must_lower_field) || analysis.static_field_to_block_assign
            {
                let (_, keep) = self.lower_field(
                    p,
                    &mut prop,
                    analysis.private,
                    analysis.should_omit_field_initializer,
                    analysis.static_field_to_block_assign,
                    initializer_index,
                );
                if !keep {
                    continue;
                }
            }

            // Lower methods
            if prop.kind.is_method_definition() && self.lower_method(p, &mut prop, analysis.private, properties.len()) {
                continue;
            }

            // Keep this property
            properties.push(alloc, prop);
        }

        // Finish the filtering operation
        self.class.properties = properties;
    }

    fn lower_static_block(&mut self, p: &mut Parser<'a>, loc: Loc, block: ClassStaticBlock<'a>) {
        let alloc = p.alloc;
        // Are all statements in the block expression statements?
        // Note: Check before moving the expressions out because an IIFE needs the intact block.
        if block.block.stmts.iter().all(|stmt| matches!(stmt.data, S::SEmpty(_) | S::SExpr(_))) {
            // I think it should be safe to inline the static block IIFE here
            // since all uses of "this" should have already been replaced by now.
            for stmt in block.block.stmts {
                // Omit stray semicolons completely
                if let S::SExpr(s) = stmt.data {
                    self.static_members.push(alloc, s.into_inner().value);
                }
            }
        } else {
            // But if there is a non-expression statement, fall back to using an
            // IIFE since we may be in an expression context and can't use a block.
            let is_unbound = |r| (p.ast_helpers)(&p.symbols, r);
            let can_be_unwrapped_if_unused =
                make_helper_context(&is_unbound).stmts_can_be_removed_if_unused(&block.block.stmts, Default::default());
            self.static_members.push(
                alloc,
                Expr {
                    loc,
                    data: E::ECall(alloc.new_box(ECall {
                        target: Expr {
                            loc,
                            data: E::EArrow(alloc.new_box(EArrow {
                                body: FnBody { loc: block.loc, block: block.block },
                                ..Default::default()
                            })),
                        },
                        can_be_unwrapped_if_unused,
                        ..Default::default()
                    })),
                },
            );
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn rewrite_auto_accessor_to_get_set(
        &mut self,
        p: &mut Parser<'a>,
        prop: Property<'a>,
        properties: &mut arena::Vec<'a, Property<'a>>,
        key_expr_no_side_effects: Expr<'a>,
        must_lower_field: bool,
        private: Option<Ref>,
        result: VisitClassResult,
    ) {
        let alloc = p.alloc;
        let storage_kind =
            if prop.flags.has(PROPERTY_IS_STATIC) { ast::SymbolPrivateStaticField } else { ast::SymbolPrivateField };

        // Generate the name of the private field to use for storage
        let storage_name = match &key_expr_no_side_effects.data {
            E::EString(k) => alloc.slice(&[b"#".as_slice(), &helpers::utf16_to_string(k.value)].concat()),
            E::EPrivateIdentifier(k) => {
                alloc.slice(&[b"#_", &p.symbols[k.r#ref.inner_index as usize].original_name[1..]].concat())
            }
            _ => {
                static MINIFIER: std::sync::LazyLock<ast::NameMinifier> =
                    std::sync::LazyLock::new(ast::default_name_minifier_js);
                let name = MINIFIER.number_to_minified_name(self.auto_accessor_count);
                self.auto_accessor_count += 1;
                alloc.slice(&[b"#", name.as_bytes()].concat())
            }
        };

        // Generate the symbols we need
        let storage_ref = p.new_symbol(storage_kind, storage_name);
        let arg_ref = p.new_symbol(ast::SymbolOther, b"_");
        p.scopes[result.body_scope].generated.push(storage_ref);
        let child =
            p.scopes.new_scope(Scope { kind: ScopeFunctionBody, generated: vec![arg_ref], ..Default::default() });
        p.scopes[result.body_scope].children.push(child);

        // Replace this accessor with other properties
        let loc = key_expr_no_side_effects.loc;
        let storage_private = EPrivateIdentifier { r#ref: storage_ref };
        if must_lower_field {
            // Forward the accessor's lowering status on to the storage field. If we
            // don't do this, then we risk having the underlying private symbol
            // behaving differently than if it were authored manually (e.g. being
            // placed outside of the class body, which is a syntax error).
            p.symbols[storage_ref.inner_index as usize].flags |= ast::PRIVATE_SYMBOL_MUST_BE_LOWERED;
        }
        let storage_needs_to_be_lowered = p.private_symbol_needs_to_be_lowered(&storage_private);
        let mut storage_prop = Property {
            loc: prop.loc,
            kind: PropertyField,
            flags: prop.flags & PROPERTY_IS_STATIC,
            key: Expr { loc, data: E::EPrivateIdentifier(alloc.new_box(storage_private)) },
            initializer_or_nil: prop.initializer_or_nil,
            ..Default::default()
        };
        if !must_lower_field || self.lower_field(p, &mut storage_prop, Some(storage_ref), false, false, None).1 {
            properties.push(alloc, storage_prop);
        }

        // Getter
        let get_expr = if storage_needs_to_be_lowered {
            p.lower_private_get(this(loc), loc, &storage_private)
        } else {
            p.record_usage(storage_ref);
            Expr {
                loc,
                data: E::EIndex(alloc.new_box(EIndex {
                    target: this(loc),
                    index: Expr { loc, data: E::EPrivateIdentifier(alloc.new_box(storage_private)) },
                    ..Default::default()
                })),
            }
        };
        let mut getter_prop = Property {
            loc: prop.loc,
            kind: PropertyGetter,
            flags: prop.flags,
            key: prop.key,
            value_or_nil: Some(Expr {
                loc,
                data: E::EFunction(alloc.new_box(EFunction {
                    r#fn: js_ast::Fn {
                        body: FnBody {
                            loc,
                            block: SBlock {
                                stmts: alloc.vec_from_iter([Stmt {
                                    loc,
                                    data: S::SReturn(alloc.new_box(SReturn { value_or_nil: Some(get_expr) })),
                                }]),
                                ..Default::default()
                            },
                        },
                        ..Default::default()
                    },
                    ..Default::default()
                })),
            }),
            ..Default::default()
        };
        if !self.lower_method(p, &mut getter_prop, private, properties.len()) {
            properties.push(alloc, getter_prop);
        }

        // Setter
        let set_expr = if storage_needs_to_be_lowered {
            p.lower_private_set(this(loc), loc, &storage_private, id(alloc, loc, arg_ref))
        } else {
            p.record_usage(storage_ref);
            p.record_usage(arg_ref);
            assign(
                alloc,
                Expr {
                    loc,
                    data: E::EIndex(alloc.new_box(EIndex {
                        target: this(loc),
                        index: Expr { loc, data: E::EPrivateIdentifier(alloc.new_box(storage_private)) },
                        ..Default::default()
                    })),
                },
                id(alloc, loc, arg_ref),
            )
        };
        let mut setter_prop = Property {
            loc: prop.loc,
            kind: PropertySetter,
            flags: prop.flags,
            key: key_expr_no_side_effects,
            value_or_nil: Some(Expr {
                loc,
                data: E::EFunction(alloc.new_box(EFunction {
                    r#fn: js_ast::Fn {
                        args: alloc.vec_from_iter([Arg {
                            binding: Binding { loc, data: B::BIdentifier(BIdentifier { r#ref: arg_ref }) },
                            ..Default::default()
                        }]),
                        body: FnBody {
                            loc,
                            block: SBlock {
                                stmts: alloc.vec_from_iter([expr_stmt(alloc, set_expr)]),
                                ..Default::default()
                            },
                        },
                        ..Default::default()
                    },
                    ..Default::default()
                })),
            }),
            ..Default::default()
        };
        if !self.lower_method(p, &mut setter_prop, private, properties.len()) {
            properties.push(alloc, setter_prop);
        }
    }
}

impl<'a> LowerClassContext<'a> {
    fn insert_initializers_into_constructor(
        &mut self,
        p: &mut Parser<'a>,
        class_lowering_info: ClassLoweringInfo,
        result: VisitClassResult,
    ) {
        let alloc = p.alloc;
        let loc = self.class_loc;
        if !self.parameter_field_props.is_empty() {
            // Note: The constructor is indexed in the property list instead of
            // storing a second pointer to its function.
            if let Some(i) = &mut self.ctor {
                *i += self.parameter_field_props.len();
            }
            self.parameter_field_props.append(alloc, &mut self.class.properties);
            self.class.properties = take(&mut self.parameter_field_props);
        }

        if self.parameter_fields.is_empty()
            && !self.decorator_call_instance_method_extra_initializers
            && self.instance_private_methods.is_empty()
            && self.instance_members.is_empty()
            && (self.ctor.is_none() || result.super_ctor_ref == ast::INVALID_REF)
        {
            // No need to generate a constructor
            return;
        }

        // Create a constructor if one doesn't already exist
        if self.ctor.is_none() {
            let mut body = FnBody { loc, ..Default::default() };

            // Make sure the constructor has a super() call if needed
            if self.class.extends_or_nil.is_some() {
                let mut target = Expr { loc, data: E::ESuper(ESuper) };
                if class_lowering_info.shim_super_ctor_calls {
                    p.record_usage(result.super_ctor_ref);
                    target = id(alloc, loc, result.super_ctor_ref);
                }
                let arguments_ref = p.new_symbol(ast::SymbolUnbound, b"arguments");
                p.scopes[p.current_scope].generated.push(arguments_ref);
                let args = alloc.vec_from_iter([Expr {
                    loc,
                    data: E::ESpread(alloc.new_box(ESpread { value: id(alloc, loc, arguments_ref) })),
                }]);
                let call = Expr { loc, data: E::ECall(alloc.new_box(ECall { target, args, ..Default::default() })) };
                body.block.stmts.push(alloc, expr_stmt(alloc, call));
            }

            // Append it to the list to reuse existing allocation space
            self.ctor = Some(self.class.properties.len());
            self.class.properties.push(
                alloc,
                Property {
                    kind: PropertyMethod,
                    loc,
                    key: string(alloc, loc, b"constructor"),
                    value_or_nil: Some(Expr {
                        loc,
                        data: E::EFunction(alloc.new_box(EFunction {
                            r#fn: js_ast::Fn { body, ..Default::default() },
                            ..Default::default()
                        })),
                    }),
                    ..Default::default()
                },
            );
        }

        // Run instanceMethodExtraInitializers if needed
        let mut decorator_instance_method_extra_initializers = None;
        if self.decorator_call_instance_method_extra_initializers {
            decorator_instance_method_extra_initializers = Some(p.call_runtime(
                loc,
                "__runInitializers",
                alloc.vec_from_iter([
                    id(alloc, loc, self.decorator_context_ref),
                    number(loc, ((2 << 1) | 1) as f64),
                    this(loc),
                ]),
            ));
            p.record_usage(self.decorator_context_ref);
        }

        // Make sure the instance field initializers come after "super()" since
        // they need "this" to be available
        let mut generated_stmts = alloc.vec_with_capacity(
            self.parameter_fields.len()
                + self.instance_private_methods.len()
                + self.instance_members.len()
                + usize::from(decorator_instance_method_extra_initializers.is_some()),
        );
        generated_stmts.append(alloc, &mut self.parameter_fields);
        if let Some(expr) = decorator_instance_method_extra_initializers {
            generated_stmts.push(alloc, expr_stmt(alloc, expr));
        }
        generated_stmts.append(alloc, &mut self.instance_private_methods);
        generated_stmts.append(alloc, &mut self.instance_members);
        let i = self.ctor.unwrap();
        let E::EFunction(ctor) = &mut self.class.properties[i].value_or_nil.as_mut().unwrap().data else {
            unreachable!()
        };
        p.insert_stmts_after_super_call(&mut ctor.r#fn.body, generated_stmts, result.super_ctor_ref);

        // Sort the constructor first to match the TypeScript compiler's output
        self.class.properties[..=i].rotate_right(1);
        self.ctor = Some(0);
    }
}

impl<'a> LowerClassContext<'a> {
    fn finish_and_generate_code(
        mut self,
        p: &mut Parser<'a>,
        result: VisitClassResult,
    ) -> (arena::Vec<'a, Stmt<'a>>, Expr<'a>, Option<ast::LocRef>) {
        let alloc = p.alloc;
        let loc = self.class_loc;
        // When bundling is enabled, we convert top-level class statements to
        // expressions:
        //
        //   // Before
        //   class Foo {
        //     static foo = () => Foo
        //   }
        //   Foo = wrap(Foo)
        //
        //   // After
        //   var _Foo = class _Foo {
        //     static foo = () => _Foo;
        //   };
        //   var Foo = _Foo;
        //   Foo = wrap(Foo);
        //
        // One reason to do this is that esbuild's bundler sometimes needs to lazily-
        // evaluate a module. For example, a module may end up being both the target
        // of a dynamic "import()" call and a static "import" statement. Lazy module
        // evaluation is done by wrapping the top-level module code in a closure. To
        // avoid a performance hit for static "import" statements, esbuild stores
        // top-level exported symbols outside of the closure and references them
        // directly instead of indirectly.
        //
        // Another reason to do this is that multiple JavaScript VMs have had and
        // continue to have performance issues with TDZ (i.e. "temporal dead zone")
        // checks. These checks validate that a let, or const, or class symbol isn't
        // used before it's initialized. Here are two issues with well-known VMs:
        //
        //   * V8: https://bugs.chromium.org/p/v8/issues/detail?id=13723 (10% slowdown)
        //   * JavaScriptCore: https://bugs.webkit.org/show_bug.cgi?id=199866 (1,000% slowdown!)
        //
        // JavaScriptCore had a severe performance issue as their TDZ implementation
        // had time complexity that was quadratic in the number of variables needing
        // TDZ checks in the same scope (with the top-level scope typically being the
        // worst offender). V8 has ongoing issues with TDZ checks being present
        // throughout the code their JIT generates even when they have already been
        // checked earlier in the same function or when the function in question has
        // already been run (so the checks have already happened).
        //
        // Due to esbuild's parallel architecture, we both a) need to transform class
        // statements to variables during parsing and b) don't yet know whether this
        // module will need to be lazily-evaluated or not in the parser. So we always
        // do this just in case it's needed.
        let must_convert_stmt_to_expr = self.kind != ClassKind::Expr
            && p.scopes[p.current_scope].parent.is_none()
            && (p.options.mode == config::ModeBundle || p.will_wrap_module_in_try_catch_for_using);

        // Check to see if we have lowered decorators on the class itself
        let mut class_decorators = None;
        let mut class_experimental_decorators = alloc.new_vec();
        if p.options.ts.parse && p.options.ts.config.experimental_decorators == config::True {
            class_experimental_decorators = take(&mut self.class.decorators);
        } else if self.class.should_lower_standard_decorators {
            class_decorators = self.decorator_class_decorators.take();
        }

        let has_class_decorators = class_decorators.is_some();
        let has_experimental_decorators = !class_experimental_decorators.is_empty();
        let mut decorate_class_expr = None;
        if let Some(decorators) = class_decorators {
            // Handle JavaScript decorators on the class itself
            if self.decorator_context_ref == ast::INVALID_REF {
                self.decorator_context_ref = p.generate_temp_ref(TempRefNeedsDeclare, b"_init");
            }
            let args = alloc.vec_from_iter([
                id(alloc, loc, self.decorator_context_ref),
                number(loc, 0.0),
                string(alloc, loc, self.name_to_keep),
                decorators,
                self.name_func(p),
            ]);
            let decorate = p.call_runtime(loc, "__decorateElement", args);
            p.record_usage(self.decorator_context_ref);
            decorate_class_expr = Some(assign(alloc, self.name_func(p), decorate));
        } else if self.decorator_context_ref != ast::INVALID_REF {
            // Decorator metadata is present if there are any decorators on the class at all
            let args = alloc.vec_from_iter([id(alloc, loc, self.decorator_context_ref), self.name_func(p)]);
            decorate_class_expr = Some(p.call_runtime(loc, "__decoratorMetadata", args));
        }

        // If this is true, we have removed some code from the class body that could
        // potentially contain an expression that captures the inner class name.
        // In this case we must explicitly store the class to a separate inner class
        // name binding to avoid incorrect behavior if the class is later re-assigned,
        // since the removed code will no longer be in the class body scope.
        let has_potential_inner_class_name_escape = result.inner_class_name_ref != ast::INVALID_REF
            && (self.computed_property_chain.is_some()
                || !self.private_members.is_empty()
                || !self.static_private_methods.is_empty()
                || !self.static_members.is_empty()
                // TypeScript experimental decorators
                || !self.instance_experimental_decorators.is_empty()
                || !self.static_experimental_decorators.is_empty()
                || has_experimental_decorators
                // JavaScript decorators
                || self.decorator_context_ref != ast::INVALID_REF);

        // If we need to represent the class as an expression (even if it's a
        // statement), then generate another symbol to use as the class name
        let mut name_for_class_decorators = ast::LocRef { r#ref: ast::INVALID_REF, ..Default::default() };
        if has_experimental_decorators || has_potential_inner_class_name_escape || must_convert_stmt_to_expr {
            if self.kind == ClassKind::Expr {
                // For expressions, the inner and outer class names are the same
                let name = self.name_func(p);
                let E::EIdentifier(sym) = name.data else { unreachable!() };
                name_for_class_decorators = ast::LocRef { loc: name.loc, r#ref: sym.r#ref };
            } else {
                // For statements we need to use the outer class name, not the inner one
                name_for_class_decorators = if let Some(name) = self.class.name {
                    name
                } else if self.kind == ClassKind::ExportDefaultStmt {
                    self.default_name
                } else {
                    ast::LocRef { loc, r#ref: p.generate_temp_ref(TempRefNoDeclare, b"") }
                };
                p.record_usage(name_for_class_decorators.r#ref);
            }
        }

        let mut prefix_exprs = alloc.new_vec();
        let mut suffix_exprs = alloc.new_vec();

        // If there are JavaScript decorators, start by allocating a context object
        if self.decorator_context_ref != ast::INVALID_REF {
            let mut base = Expr { loc, data: E::ENull(ENull) };
            if let Some(extends) = &mut self.class.extends_or_nil {
                if self.extends_ref == ast::INVALID_REF {
                    self.extends_ref = p.generate_temp_ref(TempRefNeedsDeclare, b"");
                    *extends = assign(alloc, id(alloc, extends.loc, self.extends_ref), extends.take());
                    p.record_usage(self.extends_ref);
                }
                base = id(alloc, loc, self.extends_ref);
            }
            suffix_exprs.push(
                alloc,
                assign(
                    alloc,
                    id(alloc, loc, self.decorator_context_ref),
                    p.call_runtime(loc, "__decoratorStart", alloc.vec_from_iter([base])),
                ),
            );
            p.record_usage(self.decorator_context_ref);
        }

        // Any of the computed property chain that we hoisted out of the class
        // body needs to come before the class expression.
        if let Some(chain) = self.computed_property_chain.take() {
            prefix_exprs.push(alloc, chain);
        }

        // WeakSets and WeakMaps
        suffix_exprs.append(alloc, &mut self.private_members);

        // Evaluate JavaScript decorators here
        suffix_exprs.append(alloc, &mut self.decorator_static_non_field_elements);
        suffix_exprs.append(alloc, &mut self.decorator_instance_non_field_elements);
        suffix_exprs.append(alloc, &mut self.decorator_static_field_elements);
        suffix_exprs.append(alloc, &mut self.decorator_instance_field_elements);

        // Lowered initializers for static methods (including getters and setters)
        suffix_exprs.append(alloc, &mut self.static_private_methods);

        // Run JavaScript class decorators at the end of class initialization
        if let Some(expr) = decorate_class_expr {
            suffix_exprs.push(alloc, expr);
        }

        // For each element initializer of staticMethodExtraInitializers
        if self.decorator_call_static_method_extra_initializers {
            let args = alloc.vec_from_iter([
                id(alloc, loc, self.decorator_context_ref),
                number(loc, ((1 << 1) | 1) as f64),
                self.name_func(p),
            ]);
            suffix_exprs.push(alloc, p.call_runtime(loc, "__runInitializers", args));
            p.record_usage(self.decorator_context_ref);
        }

        // Lowered initializers for static fields, static accessors, and static blocks
        suffix_exprs.append(alloc, &mut self.static_members);

        // The official TypeScript compiler adds generated code after the class body
        // in this exact order. Matching this order is important for correctness.
        suffix_exprs.append(alloc, &mut self.instance_experimental_decorators);
        suffix_exprs.append(alloc, &mut self.static_experimental_decorators);

        // For each element initializer of classExtraInitializers
        if has_class_decorators {
            let args = alloc.vec_from_iter([
                id(alloc, loc, self.decorator_context_ref),
                number(loc, 1.0), // (0 << 1) | 1
                self.name_func(p),
            ]);
            suffix_exprs.push(alloc, p.call_runtime(loc, "__runInitializers", args));
            p.record_usage(self.decorator_context_ref);
        }

        // Run TypeScript experimental class decorators at the end of class initialization
        if has_experimental_decorators {
            let values = alloc.vec_from_iter(class_experimental_decorators.into_iter().map(|d| d.value));
            let name = name_for_class_decorators;
            let args = alloc.vec_from_iter([
                Expr { loc, data: E::EArray(alloc.new_box(EArray { items: values, ..Default::default() })) },
                id(alloc, name.loc, name.r#ref),
            ]);
            suffix_exprs.push(
                alloc,
                assign(alloc, id(alloc, name.loc, name.r#ref), p.call_runtime(loc, "__decorateClass", args)),
            );
            p.record_usage(name.r#ref);
            p.record_usage(name.r#ref);
        }

        // Our caller expects us to return the same form that was originally given to
        // us. If the class was originally an expression, then return an expression.
        if self.kind == ClassKind::Expr {
            // Calling "nameFunc" will replace "classExpr", so make sure to do that first
            // before joining "classExpr" with any other expressions
            let name_to_join = (self.did_capture_class_expr || !suffix_exprs.is_empty()).then(|| self.name_func(p));

            // Insert expressions on either side of the class as appropriate
            let class_expr =
                join_with_comma(alloc, join_all_with_comma(alloc, prefix_exprs), Some(self.take_class_expr()));
            let class_expr = join_with_comma(alloc, class_expr, join_all_with_comma(alloc, suffix_exprs));

            // Finally join "classExpr" with the variable that holds the class object
            let mut class_expr = join_with_comma(alloc, class_expr, name_to_join).unwrap();
            if let Some(capture) = self.capture {
                class_expr = capture.wrap(alloc, Some(class_expr));
            }
            return (alloc.new_vec(), class_expr, None);
        }

        // Otherwise, the class was originally a statement. Return an array of
        // statements instead.
        let mut stmts = alloc.vec_with_capacity(prefix_exprs.len() + 1 + suffix_exprs.len());
        let mut outer_class_name_decl = None;

        // Note: Go shallow-copies the class when converting a statement to an
        // expression. The shared Name pointer still belongs to the original
        // statement, so changing Name.Ref also changes the namespace export.
        // Return that binding explicitly since Rust moves the class instead.
        let mut statement_name = self.class.name;

        // Insert expressions before the class as appropriate
        for expr in prefix_exprs {
            stmts.push(alloc, expr_stmt(alloc, expr));
        }

        // Handle converting a class statement to a class expression
        let is_export = self.kind == ClassKind::ExportStmt;
        if name_for_class_decorators.r#ref != ast::INVALID_REF {
            let name = name_for_class_decorators;
            // Note: Move the class into its expression after changing its name.
            let init = |class| Expr { loc, data: E::EClass(alloc.new_box(EClass { class })) };
            let local = |kind, is_export, r, value| Stmt {
                loc,
                data: S::SLocal(alloc.new_box(SLocal {
                    kind,
                    is_export,
                    decls: alloc.vec_from_iter([Decl {
                        binding: Binding { loc: name.loc, data: B::BIdentifier(BIdentifier { r#ref: r }) },
                        value_or_nil: Some(value),
                    }]),
                    ..Default::default()
                })),
            };

            // If the inner class name was referenced, then set the name of the class
            // that we will end up printing to the inner class name. Otherwise if the
            // inner class name was unused, we can just leave it blank.
            if result.inner_class_name_ref != ast::INVALID_REF {
                // "class Foo { x = Foo }" => "const Foo = class _Foo { x = _Foo }"
                self.class.name.as_mut().unwrap().r#ref = result.inner_class_name_ref;
                statement_name = self.class.name;
            } else {
                // "class Foo {}" => "const Foo = class {}"
                self.class.name = None;
            }

            // Generate the class initialization statement
            if has_experimental_decorators {
                // If there are class decorators, then we actually need to mutate the
                // immutable "const" binding that shadows everything in the class body.
                // The official TypeScript compiler does this by rewriting all class name
                // references in the class body to another temporary variable. This is
                // basically what we're doing here.
                p.record_usage(name.r#ref);
                if let Some(inner_name) = self.class.name.take() {
                    p.merge_symbols(inner_name.r#ref, name.r#ref);
                }
                stmts.push(alloc, local(p.select_local_kind(LocalLet), is_export, name.r#ref, init(self.class)));
            } else if has_potential_inner_class_name_escape {
                // If the inner class name was used, then we explicitly generate a binding
                // for it. That means the mutable outer class name is separate, and is
                // initialized after all static member initializers have finished.
                let capture_ref = p.new_symbol(
                    ast::SymbolOther,
                    p.symbols[result.inner_class_name_ref.inner_index as usize].original_name,
                );
                p.scopes[p.current_scope].generated.push(capture_ref);
                p.record_declared_symbol(capture_ref);
                p.merge_symbols(result.inner_class_name_ref, capture_ref);
                let mut kind = LocalConst;
                if has_class_decorators {
                    // Class decorators need to be able to potentially mutate this binding
                    kind = LocalLet;
                }
                stmts.push(alloc, local(p.select_local_kind(kind), false, capture_ref, init(self.class)));
                p.record_usage(name.r#ref);
                p.record_usage(capture_ref);
                outer_class_name_decl =
                    Some(local(p.select_local_kind(LocalLet), is_export, name.r#ref, id(alloc, loc, capture_ref)));
            } else {
                // Otherwise, the inner class name isn't needed and we can just
                // use a single variable declaration for the outer class name.
                p.record_usage(name.r#ref);
                stmts.push(alloc, local(p.select_local_kind(LocalLet), is_export, name.r#ref, init(self.class)));
            }
        } else {
            // Generate the specific kind of class statement that was passed in to us
            let name = self.class.name;
            let class = Stmt { loc, data: S::SClass(alloc.new_box(SClass { class: self.class, is_export })) };
            match self.kind {
                ClassKind::Stmt | ClassKind::ExportStmt => stmts.push(alloc, class),
                ClassKind::ExportDefaultStmt => stmts.push(
                    alloc,
                    Stmt {
                        loc,
                        data: S::SExportDefault(
                            alloc.new_box(SExportDefault { default_name: self.default_name, value: class }),
                        ),
                    },
                ),
                ClassKind::Expr => unreachable!(),
            }

            // The inner class name inside the class statement should be the same as
            // the class statement name itself
            if let (Some(name), true) = (name, result.inner_class_name_ref != ast::INVALID_REF) {
                // If the class body contains a direct eval call, then the inner class
                // name will be marked as "MustNotBeRenamed" (because we have already
                // popped the class body scope) but the outer class name won't be marked
                // as "MustNotBeRenamed" yet (because we haven't yet popped the containing
                // scope). Propagate this flag now before we merge these symbols so we
                // don't end up accidentally renaming the outer class name to the inner
                // class name.
                if p.scopes[p.current_scope].contains_direct_eval {
                    let flags =
                        p.symbols[result.inner_class_name_ref.inner_index as usize].flags & ast::MUST_NOT_BE_RENAMED;
                    p.symbols[name.r#ref.inner_index as usize].flags |= flags;
                }
                p.merge_symbols(result.inner_class_name_ref, name.r#ref);
            }
        }

        // Insert expressions after the class as appropriate
        for expr in suffix_exprs {
            stmts.push(alloc, expr_stmt(alloc, expr));
        }

        // This must come after the class body initializers have finished
        if let Some(decl) = outer_class_name_decl {
            stmts.push(alloc, decl);
        }

        if name_for_class_decorators.r#ref != ast::INVALID_REF && self.kind == ClassKind::ExportDefaultStmt {
            // "export default class x {}" => "class x {} export {x as default}"
            stmts.push(
                alloc,
                Stmt {
                    loc,
                    data: S::SExportClause(alloc.new_box(SExportClause {
                        items: alloc.vec_from_iter([ClauseItem {
                            alias: "default",
                            name: self.default_name,
                            ..Default::default()
                        }]),
                        ..Default::default()
                    })),
                },
            );
        }
        (stmts, Expr::default(), statement_name)
    }
}

fn clone_key_for_lower_class<'a>(alloc: Alloc<'a>, key: &Expr<'a>) -> Expr<'a> {
    match key.data {
        // Note: Go makes a separate copy of these leaf nodes for every use.
        E::ENumber(_) | E::EString(_) | E::EIdentifier(_) | E::ENameOfSymbol(_) | E::EPrivateIdentifier(_) => {
            key.clone_in(alloc)
        }
        _ => panic!("Internal error"),
    }
}

impl<'a> Parser<'a> {
    // Replace "super()" calls with our shim so that we can guarantee
    // that instance field initialization doesn't happen before "super()"
    // is called, since at that point "this" isn't available.
    fn insert_stmts_after_super_call(
        &mut self,
        body: &mut FnBody<'a>,
        mut stmts_to_insert: arena::Vec<'a, Stmt<'a>>,
        super_ctor_ref: Ref,
    ) {
        let alloc = self.alloc;
        // If this class has no base class, then there's no "super()" call to handle
        if super_ctor_ref == ast::INVALID_REF
            || self.symbols[super_ctor_ref.inner_index as usize].use_count_estimate == 0
        {
            stmts_to_insert.append(alloc, &mut body.block.stmts);
            body.block.stmts = stmts_to_insert;
            return;
        }

        // It's likely that there's only one "super()" call, and that it's a
        // top-level expression in the constructor function body. If so, we
        // can generate tighter code for this common case.
        if self.symbols[super_ctor_ref.inner_index as usize].use_count_estimate == 1 {
            for (i, stmt) in body.block.stmts.iter_mut().enumerate() {
                // Note: Return, throw, if and switch still need an expression
                // afterwards. An expression statement or a for initializer can
                // instead be removed altogether.
                let (value, allow_last) = match &mut stmt.data {
                    S::SExpr(s) => (&mut s.value, true),
                    S::SReturn(s) => {
                        let Some(value) = &mut s.value_or_nil else { continue };
                        (value, false)
                    }
                    S::SThrow(s) => (&mut s.value, false),
                    S::SIf(s) => (&mut s.test, false),
                    S::SSwitch(s) => (&mut s.test, false),
                    S::SFor(s) => {
                        let Some(Stmt { data: S::SExpr(expr), .. }) = &mut s.init_or_nil else { continue };
                        (&mut expr.value, true)
                    }
                    _ => continue,
                };
                let Some((before, call, after)) =
                    find_first_top_level_super_call(alloc, value, super_ctor_ref, allow_last)
                else {
                    continue;
                };
                let after = if let Some(expr) = after {
                    stmt.loc = expr.loc;
                    *value = expr;
                    Some(take(stmt))
                } else if let S::SFor(s) = &mut stmt.data {
                    s.init_or_nil = None;
                    stmt.loc = Loc::default();
                    Some(take(stmt))
                } else {
                    None
                };

                // Revert "__super()" back to "super()"
                // Note: The search has already changed the call's target.
                self.ignore_usage(super_ctor_ref);

                // Inject "stmtsToInsert" after "super()"
                let mut stmts = alloc.vec_with_capacity(
                    body.block.stmts.len()
                        + stmts_to_insert.len()
                        + usize::from(before.is_some())
                        + usize::from(after.is_some()),
                );
                let mut iter = take(&mut body.block.stmts).into_iter();
                stmts.extend(alloc, iter.by_ref().take(i));
                iter.next();
                if let Some(before) = before {
                    stmts.push(alloc, expr_stmt(alloc, before));
                }
                stmts.push(alloc, expr_stmt(alloc, call));
                stmts.append(alloc, &mut stmts_to_insert);
                if let Some(after) = after {
                    stmts.push(alloc, after);
                }
                stmts.extend(alloc, iter);
                body.block.stmts = stmts;
                return;
            }
        }

        // Otherwise, inject a generated "__super" helper function at the top of the
        // constructor that looks like this:
        //
        //   var __super = (...args) => {
        //     super(...args);
        //     ...stmtsToInsert...
        //     return this;
        //   };
        //
        let loc = body.loc;
        let args_ref = self.new_symbol(ast::SymbolOther, b"args");
        self.scopes[self.current_scope].generated.push(args_ref);
        self.record_usage(args_ref);
        let super_call = Expr {
            loc,
            data: E::ECall(alloc.new_box(ECall {
                target: Expr { loc, data: E::ESuper(ESuper) },
                args: alloc.vec_from_iter([Expr {
                    loc,
                    data: E::ESpread(alloc.new_box(ESpread { value: id(alloc, loc, args_ref) })),
                }]),
                ..Default::default()
            })),
        };
        stmts_to_insert.insert(alloc, 0, expr_stmt(alloc, super_call));
        stmts_to_insert
            .push(alloc, Stmt { loc, data: S::SReturn(alloc.new_box(SReturn { value_or_nil: Some(this(loc)) })) });
        if self.options.minify_syntax {
            stmts_to_insert = self.mangle_stmts(stmts_to_insert, super::js_parser_visit_stmts::StmtsKind::FnBody);
        }
        let arrow = Expr {
            loc,
            data: E::EArrow(alloc.new_box(EArrow {
                has_rest_arg: true,
                prefer_expr: true,
                args: alloc.vec_from_iter([Arg {
                    binding: Binding { loc, data: B::BIdentifier(BIdentifier { r#ref: args_ref }) },
                    ..Default::default()
                }]),
                body: FnBody { loc, block: SBlock { stmts: stmts_to_insert, ..Default::default() } },
                ..Default::default()
            })),
        };
        body.block.stmts.insert(
            alloc,
            0,
            Stmt {
                loc,
                data: S::SLocal(alloc.new_box(SLocal {
                    decls: alloc.vec_from_iter([Decl {
                        binding: Binding { loc, data: B::BIdentifier(BIdentifier { r#ref: super_ctor_ref }) },
                        value_or_nil: Some(arrow),
                    }]),
                    ..Default::default()
                })),
            },
        );
    }
}

fn find_first_top_level_super_call<'a>(
    alloc: Alloc<'a>,
    expr: &mut Expr<'a>,
    super_ctor_ref: Ref,
    allow_last: bool,
) -> Option<(Option<Expr<'a>>, Expr<'a>, Option<Expr<'a>>)> {
    if let E::ECall(call) = &mut expr.data {
        if matches!(&call.target.data, E::EIdentifier(target) if target.r#ref == super_ctor_ref) {
            call.target.data = E::ESuper(ESuper);
            // Note: Go mutates the target even when the caller rejects a
            // trailing call. Leave the tree in place in that case.
            return allow_last.then(|| (None, expr.take(), None));
        }
    }

    // Also search down comma operator chains for a super call
    if let E::EBinary(comma) = &mut expr.data {
        if comma.op == BinOpComma {
            if let Some((before, call, after)) =
                find_first_top_level_super_call(alloc, &mut comma.left, super_ctor_ref, true)
            {
                return Some((before, call, join_with_comma(alloc, after, Some(comma.right.take()))));
            }
            if let Some((before, call, after)) =
                find_first_top_level_super_call(alloc, &mut comma.right, super_ctor_ref, allow_last)
            {
                return Some((join_with_comma(alloc, Some(comma.left.take()), before), call, after));
            }
        }
    }

    None
}
