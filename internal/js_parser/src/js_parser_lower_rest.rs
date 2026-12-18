//! Object rest patterns (js_parser_lower.go:1277–1764).
use super::js_parser_stmts::GenerateTempRefArg::{self, *};
use super::js_parser_visit_class::{CaptureValueMode, CapturedValue};
use super::*;
use js_ast::*;
use std::mem::{replace, take};

pub(super) enum ObjRestMode {
    MustReturnInitExpr,
    ReturnValueIsUnused,
}

pub(super) fn binding_has_object_rest(binding: &Binding<'_>) -> bool {
    scan_binding(binding, false)
}

// Note: Go's binding scan enters array rest items, while the expression
// scan stops at ESpread. Check the latter before consuming a binding so we
// can keep the original declaration if lowering would return false.
fn scan_binding(mut binding: &Binding<'_>, skip_array_rest: bool) -> bool {
    let mut stack = Vec::new();
    loop {
        match &binding.data {
            B::BArray(b) => {
                let items = if skip_array_rest && b.has_spread { &b.items[..b.items.len() - 1] } else { &b.items[..] };
                for item in items {
                    if matches!(item.binding.data, B::BArray(_) | B::BObject(_)) {
                        stack.push(&item.binding);
                    }
                }
            }
            B::BObject(b) => {
                for property in &b.properties {
                    if property.is_spread {
                        return true;
                    }
                    if matches!(property.value.data, B::BArray(_) | B::BObject(_)) {
                        stack.push(&property.value);
                    }
                }
            }
            _ => {}
        }
        let Some(next) = stack.pop() else { return false };
        binding = next;
    }
}

pub(super) fn expr_has_object_rest(mut expr: &Expr<'_>) -> bool {
    let mut stack = Vec::new();
    loop {
        match &expr.data {
            E::EBinary(e) if e.op == BinOpAssign => stack.push(&e.left),
            E::EArray(e) => stack.extend(e.items.iter()),
            E::EObject(e) => {
                for property in &e.properties {
                    if property.kind == PropertySpread {
                        return true;
                    }
                    if let Some(value) = &property.value_or_nil {
                        stack.push(value);
                    }
                }
            }
            _ => {}
        }
        let Some(next) = stack.pop() else { return false };
        expr = next;
    }
}

fn identifier<'a>(alloc: Alloc<'a>, loc: Loc, r: Ref) -> Expr<'a> {
    Expr { loc, data: E::EIdentifier(alloc.new_box(EIdentifier { r#ref: r, ..Default::default() })) }
}

impl<'a> Parser<'a> {
    pub(super) fn lower_object_rest_in_decls(&mut self, decls: arena::Vec<'a, Decl<'a>>) -> arena::Vec<'a, Decl<'a>> {
        if !self.options.unsupported_js_features.has(compat::OBJECT_REST_SPREAD) {
            return decls;
        }

        // Don't do any allocations if there are no object rest patterns. We want as
        // little overhead as possible in the common case.
        let Some(i) =
            decls.iter().position(|decl| decl.value_or_nil.is_some() && binding_has_object_rest(&decl.binding))
        else {
            return decls;
        };
        let mut result = self.alloc.vec_with_capacity(decls.len());
        let mut decls = decls.into_iter();
        result.extend(self.alloc, decls.by_ref().take(i));
        for mut decl in decls {
            if decl.value_or_nil.is_some() {
                if let Some(target) = binding_to_object_rest_target(self.alloc, &mut decl.binding) {
                    assert!(self.lower_object_rest_to_decls(target, decl.value_or_nil.take().unwrap(), &mut result));
                    continue;
                }
            }
            result.push(self.alloc, decl);
        }
        result
    }

    pub(super) fn lower_object_rest_in_for_loop_init(&mut self, init: &mut Stmt<'a>, body: &mut Stmt<'a>) {
        if !self.options.unsupported_js_features.has(compat::OBJECT_REST_SPREAD) {
            return;
        }
        let alloc = self.alloc;
        let body_prefix_stmt = match &mut init.data {
            // "for ({...x} in y) {}"
            // "for ({...x} of y) {}"
            S::SExpr(s) if expr_has_object_rest(&s.value) => {
                let r = self.generate_temp_ref(TempRefNeedsDeclare, b"");
                let loc = s.value.loc;
                let expr = match self.lower_assign(
                    s.value.take(),
                    identifier(alloc, init.loc, r),
                    ObjRestMode::ReturnValueIsUnused,
                ) {
                    Ok(expr) => expr,
                    Err((value, _)) => {
                        s.value = value;
                        return;
                    }
                };
                self.record_usage(r);
                s.value = identifier(alloc, loc, r);
                Stmt { loc: expr.loc, data: S::SExpr(alloc.new_box(SExpr { value: expr, ..Default::default() })) }
            }
            // "for (let {...x} in y) {}"
            // "for (let {...x} of y) {}"
            S::SLocal(s) if s.decls.len() == 1 && binding_has_object_rest(&s.decls[0].binding) => {
                let r = self.generate_temp_ref(TempRefNoDeclare, b"");
                let loc = s.decls[0].binding.loc;
                let binding =
                    replace(&mut s.decls[0].binding, Binding { loc, data: B::BIdentifier(BIdentifier { r#ref: r }) });
                let decl = Decl { binding, value_or_nil: Some(identifier(alloc, init.loc, r)) };
                self.record_usage(r);
                let decls = self.lower_object_rest_in_decls(alloc.vec_from_iter([decl]));
                Stmt {
                    loc: init.loc,
                    data: S::SLocal(alloc.new_box(SLocal { kind: s.kind, decls, ..Default::default() })),
                }
            }
            _ => return,
        };

        if let S::SBlock(block) = &mut body.data {
            // If there's already a block, insert at the front
            block.stmts.insert(alloc, 0, body_prefix_stmt);
        } else {
            // Otherwise, make a block and insert at the front
            let original = take(body);
            body.loc = original.loc;
            body.data =
                S::SBlock(alloc.new_box(SBlock {
                    stmts: alloc.vec_from_iter([body_prefix_stmt, original]),
                    ..Default::default()
                }));
        }
    }

    pub(super) fn lower_object_rest_in_catch_binding(&mut self, catch: &mut Catch<'a>) {
        if !self.options.unsupported_js_features.has(compat::OBJECT_REST_SPREAD) {
            return;
        }
        if let Some(binding) = catch.binding_or_nil.as_mut().filter(|b| binding_has_object_rest(b)) {
            let alloc = self.alloc;
            let r = self.generate_temp_ref(TempRefNoDeclare, b"");
            let loc = binding.loc;
            let binding = replace(binding, Binding { loc, data: B::BIdentifier(BIdentifier { r#ref: r }) });
            let decl = Decl { binding, value_or_nil: Some(identifier(alloc, loc, r)) };
            self.record_usage(r);
            let decls = self.lower_object_rest_in_decls(alloc.vec_from_iter([decl]));
            let stmt =
                Stmt { loc, data: S::SLocal(alloc.new_box(SLocal { kind: LocalLet, decls, ..Default::default() })) };
            catch.block.stmts.insert(alloc, 0, stmt);
        }
    }

    pub(super) fn lower_assign(
        &mut self,
        mut root_expr: Expr<'a>,
        root_init: Expr<'a>,
        mode: ObjRestMode,
    ) -> Result<Expr<'a>, (Expr<'a>, Expr<'a>)> {
        let did_lower = self.lower_super_property_or_private_in_assign(&mut root_expr);

        let mut expr = None;
        let emit = |p: &mut Self, left, right| {
            expr = join_with_comma(p.alloc, expr.take(), Some(assign(p.alloc, left, right)));
        };

        match self.lower_object_rest_helper(root_expr, root_init, emit, TempRefNeedsDeclare, mode) {
            Ok(Some(mut init)) => {
                let value = init.value_for_wrap(self);
                Ok(init.wrap(self.alloc, join_with_comma(self.alloc, expr, Some(value))))
            }
            Ok(None) => Ok(expr.unwrap()),
            Err((left, right)) if did_lower => Ok(assign(self.alloc, left, right)),
            Err(pair) => Err(pair),
        }
    }

    pub(super) fn lower_object_rest_to_decls(
        &mut self,
        root_expr: Expr<'a>,
        root_init: Expr<'a>,
        decls: &mut arena::Vec<'a, Decl<'a>>,
    ) -> bool {
        let emit = |p: &mut Self, left, right| {
            let binding = p.object_rest_expr_to_binding(left);
            decls.push(p.alloc, Decl { binding, value_or_nil: Some(right) });
        };
        self.lower_object_rest_helper(root_expr, root_init, emit, TempRefNoDeclare, ObjRestMode::ReturnValueIsUnused)
            .is_ok()
    }

    fn lower_object_rest_helper(
        &mut self,
        root_expr: Expr<'a>,
        mut root_init: Expr<'a>,
        mut emit: impl FnMut(&mut Self, Expr<'a>, Expr<'a>),
        declare: GenerateTempRefArg,
        mode: ObjRestMode,
    ) -> Result<Option<CapturedValue<'a>>, (Expr<'a>, Expr<'a>)> {
        if !self.options.unsupported_js_features.has(compat::OBJECT_REST_SPREAD) {
            return Err((root_expr, root_init));
        }

        // Check if this could possibly contain an object rest binding
        if !matches!(root_expr.data, E::EArray(_) | E::EObject(_)) {
            return Err((root_expr, root_init));
        }

        // Scan for object rest bindings and initialize rest binding containment
        // Note: As in the Go map, only the identity of the boxed node matters.
        // The pointers below are keys only and are never dereferenced.
        let mut contains_rest_binding = HashSet::default();
        let mut scan = vec![&root_expr];
        let mut i = 0;
        while i < scan.len() {
            let expr = scan[i];
            i += 1;
            match &expr.data {
                E::EBinary(e) if e.op == BinOpAssign => scan.push(&e.left),
                E::EArray(e) => scan.extend(e.items.iter()),
                E::EObject(e) => {
                    for property in &e.properties {
                        if property.kind != PropertySpread {
                            if let Some(value) = &property.value_or_nil {
                                scan.push(value);
                            }
                        }
                    }
                }
                _ => {}
            }
        }
        // Note: Process children before parents without recursing on deep patterns.
        for expr in scan.into_iter().rev() {
            let found = match &expr.data {
                E::EBinary(e) => e.op == BinOpAssign && contains_rest_binding.contains(&rest_node(&e.left)),
                E::EArray(e) => e.items.iter().any(|item| contains_rest_binding.contains(&rest_node(item))),
                E::EObject(e) => e.properties.iter().any(|property| {
                    property.kind == PropertySpread
                        || property
                            .value_or_nil
                            .as_ref()
                            .is_some_and(|value| contains_rest_binding.contains(&rest_node(value)))
                }),
                _ => false,
            };
            if found {
                contains_rest_binding.insert(rest_node(expr));
            }
        }
        if contains_rest_binding.is_empty() {
            return Err((root_expr, root_init));
        }

        // If there is at least one rest binding, lower the whole expression
        let capture_into_ref = |p: &mut Self, expr: Expr<'a>, emit: &mut dyn FnMut(&mut Self, Expr<'a>, Expr<'a>)| {
            let r = p.generate_temp_ref(declare, b"");
            emit(p, identifier(p.alloc, expr.loc, r), expr);
            p.record_usage(r);
            r
        };

        // This takes an expression representing a binding pattern as input and
        // returns that binding pattern with any object rest patterns stripped out.
        // The object rest patterns are lowered and appended to "exprChain" along
        // with any child binding patterns that came after the binding pattern
        // containing the object rest pattern.
        //
        // This transform must be very careful to preserve the exact evaluation
        // order of all assignments, default values, and computed property keys.
        //
        // Unlike the Babel and TypeScript compilers, this transform does not
        // lower binding patterns other than object rest patterns. For example,
        // array spread patterns are preserved.
        //
        // Certain patterns such as "{a: {...a}, b: {...b}, ...c}" may need to be
        // split multiple times. In this case the "capturedKeys" argument allows
        // the visitor to pass on captured keys to the tail-recursive call that
        // handles the properties after the split.
        //
        // Note: Use an explicit work stack for the recursive visits. The start
        // index represents a Go subslice. Move out each prefix and keep the
        // remaining items in their original buffer until the next split.
        enum Step<'a> {
            Visit(Expr<'a>, Expr<'a>, usize, Vec<CapturedKey<'a>>),
            RecordUsage(Ref),
        }
        use Step::*;

        // Capture and return the value of the initializer if this is an assignment
        // expression and the return value is used:
        //
        //   // Input:
        //   console.log({...x} = x);
        //
        //   // Output:
        //   var _a;
        //   console.log((x = __objRest(_a = x, []), _a));
        //
        // This isn't necessary if the return value is unused:
        //
        //   // Input:
        //   ({...x} = x);
        //
        //   // Output:
        //   x = __objRest(x, []);
        //
        let mut wrap = None;
        if matches!(mode, ObjRestMode::MustReturnInitExpr) {
            let mut init = self.capture_value_with_possible_side_effects(
                root_init.loc,
                2,
                root_init,
                CaptureValueMode::ValueCouldBeMutated,
            );
            root_init = init.value_for_wrap(self);
            wrap = Some(init);
        }

        let alloc = self.alloc;
        let mut stack = vec![Visit(root_expr, root_init, 0, Vec::new())];
        'visit: while let Some(step) = stack.pop() {
            let (mut expr, mut init, start, mut captured_keys) = match step {
                Visit(expr, init, start, keys) => (expr, init, start, keys),
                RecordUsage(r) => {
                    self.record_usage(r);
                    continue;
                }
            };
            match &mut expr.data {
                E::EArray(e) => {
                    // Split on the first binding with a nested rest binding pattern
                    for i in start..e.items.len() {
                        // "let [a, {...b}, c] = d"
                        if !contains_rest_binding.contains(&rest_node(&e.items[i])) {
                            continue;
                        }

                        // If this has a default value, skip the value to target the binding
                        let mut split = e.items[i].take();
                        let split_loc = split.loc;
                        let binding = if matches!(&split.data, E::EBinary(binary) if binary.op == BinOpAssign) {
                            let E::EBinary(binary) = &mut split.data else { unreachable!() };
                            &mut binary.left
                        } else {
                            &mut split
                        };

                        // Swap the binding with a temporary
                        let split_ref = self.generate_temp_ref(declare, b"");
                        let deferred_binding = replace(binding, identifier(alloc, binding.loc, split_ref));
                        let mut items = alloc.vec_from_iter(e.items[start..i].iter_mut().map(Expr::take));
                        items.push(alloc, split);

                        // If there are any items left over, defer them until later too
                        let is_single_line = e.is_single_line;
                        if let Some(after) = e.items.get(i + 1) {
                            let tail_ref = self.generate_temp_ref(declare, b"");
                            let loc = after.loc;
                            let tail_expr = Expr {
                                loc,
                                data: E::EArray(alloc.new_box(EArray {
                                    items: take(&mut e.items),
                                    is_single_line,
                                    ..Default::default()
                                })),
                            };
                            let tail_init = identifier(alloc, loc, tail_ref);
                            items.push(
                                alloc,
                                Expr {
                                    loc,
                                    data: E::ESpread(
                                        alloc.new_box(ESpread { value: identifier(alloc, loc, tail_ref) }),
                                    ),
                                },
                            );
                            self.record_usage(tail_ref);
                            self.record_usage(tail_ref);
                            // Then anything after the split
                            stack.push(Visit(tail_expr, tail_init, i + 1, Vec::new()));
                        }

                        // The original destructuring assignment must come first
                        let left = Expr {
                            loc: split_loc,
                            data: E::EArray(alloc.new_box(EArray { items, is_single_line, ..Default::default() })),
                        };
                        emit(self, left, init);

                        // Then the deferred split is evaluated
                        stack.push(RecordUsage(split_ref));
                        stack.push(Visit(deferred_binding, identifier(alloc, split_loc, split_ref), 0, Vec::new()));
                        continue 'visit;
                    }
                    if start != 0 {
                        e.items = alloc.vec_from_iter(take(&mut e.items).into_iter().skip(start));
                    }
                }
                E::EObject(e) => {
                    let is_single_line = e.is_single_line;
                    let ends_with_rest_binding =
                        e.properties.last().is_some_and(|property| property.kind == PropertySpread);

                    // Split on the first binding with a nested rest binding pattern
                    let count = e.properties.len();
                    for i in start..count {
                        let property = &mut e.properties[i];

                        // "let {a, ...b} = c"
                        if property.kind == PropertySpread {
                            let binding = property.value_or_nil.take().unwrap();
                            // If there are properties before this one, store the initializer in a
                            // temporary so we can reference it multiple times, then create a new
                            // destructuring assignment for these properties
                            if i > start {
                                // "let {a, ...b} = c"
                                let loc = init.loc;
                                let r = capture_into_ref(self, init, &mut emit);
                                let properties = alloc.vec_from_iter(e.properties[start..i].iter_mut().map(take));
                                let left = Expr {
                                    loc: properties[0].key.loc,
                                    data: E::EObject(alloc.new_box(EObject {
                                        properties,
                                        is_single_line,
                                        ..Default::default()
                                    })),
                                };
                                emit(self, left, identifier(alloc, loc, r));
                                init = identifier(alloc, loc, r);
                                self.record_usage(r);
                                self.record_usage(r);
                            }

                            // Call "__objRest" to clone the initializer without the keys for previous
                            // properties, then assign the result to the binding for the rest pattern
                            let items = alloc.vec_from_iter(captured_keys.into_iter().map(|key| key.value(self)));
                            let keys = Expr {
                                loc: binding.loc,
                                data: E::EArray(alloc.new_box(EArray { items, is_single_line, ..Default::default() })),
                            };
                            let right = self.call_runtime(binding.loc, "__objRest", alloc.vec_from_iter([init, keys]));
                            emit(self, binding, right);
                            continue 'visit;
                        }

                        // Save a copy of this key so the rest binding can exclude it
                        if ends_with_rest_binding {
                            let (key, captured_key) = self.capture_key_for_object_rest(property.key.take());
                            property.key = key;
                            captured_keys.push(captured_key);
                        }

                        // "let {a: {...b}, c} = d"
                        let Some(binding) = &mut property.value_or_nil else { continue };
                        if !contains_rest_binding.contains(&rest_node(binding)) {
                            continue;
                        }

                        // If there are properties after the split, store the initializer in a
                        // temporary so we can reference it multiple times
                        let loc = binding.loc;
                        let after_split_init = if i + 1 < count {
                            let init_loc = init.loc;
                            let r = capture_into_ref(self, init, &mut emit);
                            init = identifier(alloc, init_loc, r);
                            Some(identifier(alloc, init_loc, r))
                        } else {
                            None
                        };

                        // Swap the binding with a temporary
                        let split_ref = self.generate_temp_ref(declare, b"");
                        let deferred_binding = replace(binding, identifier(alloc, loc, split_ref));
                        self.record_usage(split_ref);

                        // Use a destructuring assignment to unpack everything up to and including
                        // the split point
                        let properties = alloc.vec_from_iter(e.properties[start..=i].iter_mut().map(take));
                        let left = Expr {
                            loc,
                            data: E::EObject(alloc.new_box(EObject {
                                properties,
                                is_single_line,
                                ..Default::default()
                            })),
                        };
                        emit(self, left, init);

                        // Then continue on to any properties after the split
                        if let Some(after_split_init) = after_split_init {
                            let tail = Expr {
                                loc,
                                data: E::EObject(alloc.new_box(EObject {
                                    properties: take(&mut e.properties),
                                    is_single_line,
                                    ..Default::default()
                                })),
                            };
                            stack.push(Visit(tail, after_split_init, i + 1, captured_keys));
                        }

                        // Handle any nested rest binding patterns inside the split point
                        stack.push(RecordUsage(split_ref));
                        stack.push(Visit(deferred_binding, identifier(alloc, loc, split_ref), 0, Vec::new()));
                        continue 'visit;
                    }
                    if start != 0 {
                        e.properties = alloc.vec_from_iter(take(&mut e.properties).into_iter().skip(start));
                    }
                }
                _ => {}
            }
            emit(self, expr, init);
        }
        Ok(wrap)
    }

    // Save a copy of the key for the call to "__objRest" later on. Certain
    // expressions can be converted to keys more efficiently than others.
    fn capture_key_for_object_rest(&mut self, original_key: Expr<'a>) -> (Expr<'a>, CapturedKey<'a>) {
        let loc = original_key.loc;
        let key = match &original_key.data {
            E::EString(k) => CapturedKey::String(loc, k.value),
            E::ENumber(k) => CapturedKey::Number(loc, k.value),
            E::EIdentifier(k) => CapturedKey::Identifier(loc, k.r#ref),
            _ => {
                // If it's an arbitrary expression, it probably has a side effect.
                // Stash it in a temporary reference so we don't evaluate it twice.
                let r = self.generate_temp_ref(TempRefNeedsDeclare, b"");
                let final_key = assign(self.alloc, identifier(self.alloc, loc, r), original_key);
                return (final_key, CapturedKey::Identifier(loc, r));
            }
        };
        (original_key, key)
    }
}

fn rest_node(expr: &Expr<'_>) -> *const () {
    match &expr.data {
        E::EBinary(e) => std::ptr::from_ref(&**e).cast(),
        E::EArray(e) => std::ptr::from_ref(&**e).cast(),
        E::EObject(e) => std::ptr::from_ref(&**e).cast(),
        _ => std::ptr::null(),
    }
}

// Note: Store only the data captured by the Go closures. Generate references
// and runtime imports when the exclusion list is evaluated, not before.
enum CapturedKey<'a> {
    String(Loc, &'a [u16]),
    Number(Loc, f64),
    Identifier(Loc, Ref),
}

impl<'a> CapturedKey<'a> {
    fn value(self, p: &mut Parser<'a>) -> Expr<'a> {
        let alloc = p.alloc;
        match self {
            Self::String(loc, value) => {
                Expr { loc, data: E::EString(alloc.new_box(EString { value, ..Default::default() })) }
            }
            Self::Number(loc, value) => {
                // Emit it as the number plus a string (i.e. call toString() on it).
                // It's important to do it this way instead of trying to print the
                // float as a string because Go's floating-point printer doesn't
                // behave exactly the same as JavaScript and if they are different,
                // the generated code will be wrong.
                Expr {
                    loc,
                    data: E::EBinary(alloc.new_box(EBinary {
                        op: BinOpAdd,
                        left: Expr { loc, data: E::ENumber(ENumber { value }) },
                        right: Expr { loc, data: E::EString(alloc.new_box(EString::default())) },
                        ..Default::default()
                    })),
                }
            }
            Self::Identifier(loc, r) => {
                p.record_usage(r);
                p.call_runtime(loc, "__restKey", alloc.vec_from_iter([identifier(alloc, loc, r)]))
            }
        }
    }
}

// Note: These are the iterative equivalents of js_ast::convert_binding_to_expr
// and convertExprToBinding for the patterns in this transform. The parse pass
// has already checked the bindings. Keep one owner per node and avoid recursive
// conversions when the rest binding is thousands of arrays or objects deep.
pub(super) fn binding_to_object_rest_target<'a>(alloc: Alloc<'a>, binding: &mut Binding<'a>) -> Option<Expr<'a>> {
    if !scan_binding(binding, true) {
        return None;
    }
    let mut result = Expr::default();
    let mut pending = vec![(take(binding), &mut result)];
    while let Some((binding, dest)) = pending.pop() {
        dest.loc = binding.loc;
        match binding.data {
            B::BMissing(_) => dest.data = E::EMissing(EMissing),
            B::BIdentifier(b) => *dest = identifier(alloc, binding.loc, b.r#ref),
            B::BArray(b) => {
                let b = b.into_inner();
                let len = b.items.len();
                dest.data = E::EArray(alloc.new_box(EArray {
                    items: alloc.vec_from_iter((0..len).map(|_| Expr::default())),
                    is_single_line: b.is_single_line,
                    ..Default::default()
                }));
                let E::EArray(e) = &mut dest.data else { unreachable!() };
                for (i, (item, dest)) in b.items.into_iter().zip(e.items.iter_mut()).enumerate() {
                    dest.loc = item.binding.loc;
                    let dest = if b.has_spread && i + 1 == len {
                        dest.data = E::ESpread(alloc.new_box(ESpread::default()));
                        let E::ESpread(e) = &mut dest.data else { unreachable!() };
                        &mut e.value
                    } else if let Some(right) = item.default_value_or_nil {
                        dest.data = E::EBinary(alloc.new_box(EBinary { op: BinOpAssign, right, ..Default::default() }));
                        let E::EBinary(e) = &mut dest.data else { unreachable!() };
                        &mut e.left
                    } else {
                        dest
                    };
                    pending.push((item.binding, dest));
                }
            }
            B::BObject(b) => {
                let b = b.into_inner();
                dest.data = E::EObject(alloc.new_box(EObject {
                    properties: alloc.vec_from_iter((0..b.properties.len()).map(|_| Property::default())),
                    is_single_line: b.is_single_line,
                    ..Default::default()
                }));
                let E::EObject(e) = &mut dest.data else { unreachable!() };
                for (property, dest) in b.properties.into_iter().zip(e.properties.iter_mut()) {
                    dest.kind = if property.is_spread { PropertySpread } else { PropertyField };
                    if property.is_computed {
                        dest.flags |= PROPERTY_IS_COMPUTED;
                    }
                    dest.key = property.key;
                    dest.initializer_or_nil = property.default_value_or_nil;
                    pending.push((property.value, dest.value_or_nil.insert(Expr::default())));
                }
            }
        }
    }
    Some(result)
}

impl<'a> Parser<'a> {
    fn object_rest_expr_to_binding(&mut self, expr: Expr<'a>) -> Binding<'a> {
        let alloc = self.alloc;
        let mut result = Binding::default();
        let mut pending = vec![(expr, &mut result, false)];
        while let Some((expr, dest, is_spread)) = pending.pop() {
            if is_spread && !matches!(expr.data, E::EIdentifier(_)) {
                self.mark_syntax_feature(
                    compat::NESTED_REST_BINDING,
                    self.source.range_of_operator_after(expr.loc, "["),
                );
            }
            dest.loc = expr.loc;
            match expr.data {
                E::EMissing(_) => dest.data = B::BMissing(BMissing),
                E::EIdentifier(e) => dest.data = B::BIdentifier(BIdentifier { r#ref: e.r#ref }),
                E::EArray(e) => {
                    let e = e.into_inner();
                    assert_eq!(e.comma_after_spread.start, 0, "Internal error");
                    dest.data = B::BArray(alloc.new_box(BArray {
                        items: alloc.vec_from_iter((0..e.items.len()).map(|_| ArrayBinding::default())),
                        close_bracket_loc: e.close_bracket_loc,
                        is_single_line: e.is_single_line,
                        ..Default::default()
                    }));
                    let B::BArray(b) = &mut dest.data else { unreachable!() };
                    let b = &mut **b;
                    for (mut item, dest) in e.items.into_iter().zip(b.items.iter_mut()).rev() {
                        let is_spread = matches!(item.data, E::ESpread(_));
                        if let E::ESpread(spread) = item.data {
                            b.has_spread = true;
                            item = spread.into_inner().value;
                        }
                        dest.loc = item.loc;
                        if let E::EBinary(binary) = item.data {
                            let binary = binary.into_inner();
                            assert_eq!(binary.op, BinOpAssign, "Internal error");
                            dest.default_value_or_nil = Some(binary.right);
                            item = binary.left;
                        }
                        pending.push((item, &mut dest.binding, is_spread));
                    }
                }
                E::EObject(e) => {
                    let e = e.into_inner();
                    assert_eq!(e.comma_after_spread.start, 0, "Internal error");
                    dest.data = B::BObject(alloc.new_box(BObject {
                        properties: alloc.vec_from_iter((0..e.properties.len()).map(|_| PropertyBinding::default())),
                        close_brace_loc: e.close_brace_loc,
                        is_single_line: e.is_single_line,
                    }));
                    let B::BObject(b) = &mut dest.data else { unreachable!() };
                    for (property, dest) in e.properties.into_iter().zip(b.properties.iter_mut()).rev() {
                        assert!(!property.kind.is_method_definition(), "Internal error");
                        dest.loc = property.loc;
                        dest.is_spread = property.kind == PropertySpread;
                        dest.is_computed = property.flags.has(PROPERTY_IS_COMPUTED);
                        dest.key = property.key;
                        dest.default_value_or_nil = property.initializer_or_nil;
                        let mut value = property.value_or_nil.unwrap();
                        if let E::EBinary(binary) = value.data {
                            let binary = binary.into_inner();
                            assert_eq!(binary.op, BinOpAssign, "Internal error");
                            dest.default_value_or_nil = Some(binary.right);
                            value = binary.left;
                        }
                        pending.push((value, &mut dest.value, false));
                    }
                }
                _ => panic!("Internal error"),
            }
        }
        result
    }
}

#[cfg(test)]
#[test]
fn deep_object_rest_pattern() {
    // Exercise both conversions and the visitor on alternating array/object
    // patterns without depending on the call stack of the surrounding passes.
    let depth = 20_000;
    let source = test_util::source_for_test("");
    let arena = arena::Arena::new();
    let alloc = arena.alloc();
    let log = logger::new_defer_log(logger::DeferLogAll, None);
    let lexer = js_lexer::new_lexer(log.clone(), &source, Default::default()).unwrap();
    let mut p = new_parser(alloc, log, &source, lexer, Options::default());
    p.options.unsupported_js_features = compat::OBJECT_REST_SPREAD;
    p.prepare_for_visit_pass();
    p.current_part = Some(Part::default());
    let r = p.new_symbol(ast::SymbolOther, b"x");
    let loc = Loc::default();
    let mut binding = Binding {
        loc,
        data: B::BObject(alloc.new_box(BObject {
            properties: alloc.vec_from_iter([PropertyBinding {
                is_spread: true,
                value: Binding { loc, data: B::BIdentifier(BIdentifier { r#ref: r }) },
                ..Default::default()
            }]),
            ..Default::default()
        })),
    };
    for i in 0..depth {
        let data = if i % 2 == 0 {
            B::BArray(alloc.new_box(BArray {
                items: alloc.vec_from_iter([ArrayBinding { binding, ..Default::default() }]),
                ..Default::default()
            }))
        } else {
            B::BObject(alloc.new_box(BObject {
                properties: alloc.vec_from_iter([PropertyBinding {
                    key: identifier(alloc, loc, r),
                    value: binding,
                    ..Default::default()
                }]),
                ..Default::default()
            }))
        };
        binding = Binding { loc, data };
    }
    assert!(binding_has_object_rest(&binding));
    let target = binding_to_object_rest_target(alloc, &mut binding).unwrap();
    assert!(expr_has_object_rest(&target));
    let mut decls = alloc.new_vec();
    assert!(p.lower_object_rest_to_decls(target, identifier(alloc, loc, r), &mut decls));
    assert_eq!(decls.len(), depth + 1);
    assert!(decls.iter().all(|decl| !binding_has_object_rest(&decl.binding)));
    assert!(p.runtime_imports.contains_key("__objRest"));
}
