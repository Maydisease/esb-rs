//! Port of esbuild's "internal/css_parser/css_nesting.go".

use arena::{CloneIn, Vec};
use compat::IS_PSEUDO_CLASS;
use css_ast::{
    Combinator, ComplexSelector, CompoundSelector, PseudoClassIs, RSelector, Rule, SSPseudoClass,
    SSPseudoClassWithSelectorList, SubclassSelector, R, SS,
};
use logger::{Loc, MsgData, Range, Warning, MSG_ID_CSS_UNSUPPORTED_CSS_NESTING};

use crate::css_parser::Parser;

struct LowerNestingContext<'a> {
    parent_selectors_with_pseudo: Vec<'a, ComplexSelector<'a>>,
    parent_selectors_no_pseudo: Vec<'a, ComplexSelector<'a>>,
    lowered_rules: Vec<'a, Rule<'a>>,
    lowered_rules_non_nil: bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum LeadingCombinatorStrip {
    Keep,
    Strip,
}

impl<'a> Parser<'a, '_> {
    pub(crate) fn lower_nesting_in_rule(
        &mut self,
        mut rule: Rule<'a>,
        mut results: Vec<'a, Rule<'a>>,
    ) -> Vec<'a, Rule<'a>> {
        match &mut rule.data {
            R::RSelector(r) => {
                let alloc = self.alloc;
                let mut scope = |loc: Loc| {
                    let mut subclass_selectors = alloc.vec_with_capacity(1);
                    subclass_selectors.push(
                        alloc,
                        SubclassSelector {
                            range: Range { loc, len: 0 },
                            data: SS::SSPseudoClass(
                                alloc.new_box(SSPseudoClass { name: b"scope", ..Default::default() }),
                            ),
                        },
                    );
                    let mut selectors = alloc.vec_with_capacity(1);
                    selectors.push(alloc, CompoundSelector { subclass_selectors, ..Default::default() });
                    ComplexSelector { selectors }
                };

                let r = &mut **r;
                let orig_selectors = std::mem::take(&mut r.selectors);
                let mut new_selectors = alloc.vec_with_capacity(orig_selectors.len());
                let mut parent_selectors_with_pseudo = alloc.vec_with_capacity(orig_selectors.len());
                let mut parent_selectors_no_pseudo = alloc.vec_with_capacity(orig_selectors.len());
                for sel in orig_selectors {
                    // Top-level "&" should be replaced with ":scope" to avoid recursion.
                    // From https://www.w3.org/TR/css-nesting-1/#nest-selector:
                    //
                    //   "When used in the selector of a nested style rule, the nesting
                    //   selector represents the elements matched by the parent rule. When
                    //   used in any other context, it represents the same elements as
                    //   :scope in that context (unless otherwise defined)."
                    //
                    let uses_pseudo_element = sel.uses_pseudo_element();
                    let mut substituted = alloc.vec_with_capacity(sel.selectors.len());
                    for x in sel.selectors {
                        substituted = self.substitute_ampersands_in_compound_selector(
                            x,
                            &mut scope,
                            substituted,
                            LeadingCombinatorStrip::Keep,
                        );
                    }
                    let complex = ComplexSelector { selectors: substituted };

                    // Filter out pseudo elements because they are ignored by nested style
                    // rules. This is because pseudo-elements are not valid within :is():
                    // https://www.w3.org/TR/selectors-4/#matches-pseudo. This restriction
                    // may be relaxed in the future, but this restriction has shipped so
                    // we're stuck with it: https://github.com/w3c/csswg-drafts/issues/7433.
                    //
                    // Note: This is only for the parent selector list that is used to
                    // substitute "&" within child rules. Do not filter out the pseudo
                    // element from the top-level selector list.
                    if !uses_pseudo_element {
                        // Note: Go shares the slice between r.Selectors and the parent selector lists.
                        parent_selectors_no_pseudo.push(alloc, complex.clone_in(alloc));
                    }

                    // This filtering is only done conditionally because it seems to only
                    // apply sometimes. Specifically it doesn't seem to apply when the
                    // nested rule is an at-rule. So we use the unfiltered list in that
                    // case. See: https://github.com/evanw/esbuild/issues/4265
                    // Note: Go shares the slice between r.Selectors and the parent selector lists.
                    parent_selectors_with_pseudo.push(alloc, complex.clone_in(alloc));
                    new_selectors.push(alloc, complex);
                }
                r.selectors = new_selectors;

                // Emit this selector before its nested children
                let orig_rules = std::mem::take(&mut r.rules);
                let start = results.len();
                results.push(alloc, rule);

                // Lower all children and filter out ones that become empty
                let mut context = LowerNestingContext {
                    parent_selectors_with_pseudo,
                    parent_selectors_no_pseudo,
                    lowered_rules: results,
                    lowered_rules_non_nil: true,
                };
                let remaining_rules = self.lower_nesting_in_rules_and_return_remaining(orig_rules, &mut context);

                // Omit this selector entirely if it's now empty
                if remaining_rules.is_empty() {
                    context.lowered_rules.remove(start);
                } else if let R::RSelector(r) = &mut context.lowered_rules[start].data {
                    r.rules = remaining_rules;
                }
                return context.lowered_rules;
            }

            R::RKnownAt(r) => {
                let mut rules = self.alloc.new_vec();
                let mut had_children = false;
                if let Some(orig_rules) = r.rules.take() {
                    had_children = !orig_rules.is_empty();
                    for child in orig_rules {
                        rules = self.lower_nesting_in_rule(child, rules);
                    }
                }
                r.rules = if had_children { Some(rules) } else { None };
            }

            R::RAtLayer(r) => {
                let mut rules = self.alloc.new_vec();
                let mut had_children = false;
                if let Some(orig_rules) = r.rules.take() {
                    had_children = !orig_rules.is_empty();
                    for child in orig_rules {
                        rules = self.lower_nesting_in_rule(child, rules);
                    }
                }
                r.rules = if had_children { Some(rules) } else { None };
            }

            R::RAtMedia(r) => {
                let mut rules = self.alloc.new_vec();
                for child in std::mem::take(&mut r.rules) {
                    rules = self.lower_nesting_in_rule(child, rules);
                }
                r.rules = rules;
            }

            _ => {}
        }

        results.push(self.alloc, rule);
        results
    }

    // Lower all children and filter out ones that become empty
    fn lower_nesting_in_rules_and_return_remaining(
        &mut self,
        rules: Vec<'a, Rule<'a>>,
        context: &mut LowerNestingContext<'a>,
    ) -> Vec<'a, Rule<'a>> {
        let mut remaining = self.alloc.vec_with_capacity(rules.len());
        for child in rules {
            let child = self.lower_nesting_in_rule_with_context(child, context);
            if !matches!(child.data, R::None) {
                remaining.push(self.alloc, child);
            }
        }
        remaining
    }

    fn add_expansion_error(&mut self, loc: Loc, n: usize) {
        self.log.add_error_with_notes(
            Some(&mut self.tracker),
            Range { loc, len: 0 },
            "CSS nesting is causing too much expansion",
            vec![MsgData {
                text: format!(
                    "CSS nesting expansion was terminated because a rule was generated with {n} selectors. \
                     This limit exists to prevent esbuild from using too much time and/or memory. \
                     Please change your CSS to use fewer levels of nesting."
                ),
                ..Default::default()
            }],
        );
    }

    fn lower_nesting_in_rule_with_context(
        &mut self,
        mut rule: Rule<'a>,
        context: &mut LowerNestingContext<'a>,
    ) -> Rule<'a> {
        let alloc = self.alloc;
        match &mut rule.data {
            R::RSelector(r) => {
                let r = &mut **r;
                let old_selectors_len = r.selectors.len();
                let old_selectors_complexity = complex_selector_term_count(&r.selectors);

                // "a { & b {} }" => "a b {}"
                // "a { &b {} }" => "a:is(b) {}"
                // "a { &:hover {} }" => "a:hover {}"
                // ".x { &b {} }" => "b.x {}"
                // "a, b { .c, d {} }" => ":is(a, b) :is(.c, d) {}"
                // "a, b { &.c, & d, e & {} }" => ":is(a, b).c, :is(a, b) d, e :is(a, b) {}"

                // Pass 1: Canonicalize and analyze our selectors
                for sel in &mut r.selectors {
                    // Inject the implicit "&" now for simplicity later on
                    if sel.is_relative() {
                        let mut nesting_selector_locs = alloc.vec_with_capacity(1);
                        nesting_selector_locs.push(alloc, rule.loc);
                        sel.selectors.insert(
                            alloc,
                            0,
                            CompoundSelector { nesting_selector_locs, ..Default::default() },
                        );
                    }
                }

                // Pass 2: Substitute "&" for the parent selector
                if !self.options.unsupported_css_features.has(IS_PSEUDO_CLASS)
                    || context.parent_selectors_no_pseudo.len() <= 1
                {
                    // If we can use ":is", or we don't have to because there's only one
                    // parent selector, or we are using ":is()" to match zero parent selectors
                    // (even if ":is" is unsupported), then substituting "&" for the parent
                    // selector is easy.
                    for complex in &mut r.selectors {
                        let orig = std::mem::take(&mut complex.selectors);
                        let mut results = alloc.vec_with_capacity(orig.len());
                        let mut parent = self
                            .multiple_complex_selectors_to_single_complex_selector(&context.parent_selectors_no_pseudo);
                        for compound in orig {
                            results = self.substitute_ampersands_in_compound_selector(
                                compound,
                                &mut parent,
                                results,
                                LeadingCombinatorStrip::Keep,
                            );
                        }
                        complex.selectors = results;
                    }
                } else {
                    // Otherwise if we can't use ":is", the transform is more complicated.
                    // Avoiding ":is" can lead to a combinatorial explosion of cases so we
                    // want to avoid this if possible. For example:
                    //
                    //   .first, .second, .third {
                    //     & > & {
                    //       color: red;
                    //     }
                    //   }
                    //
                    // If we can use ":is" (the easy case above) then we can do this:
                    //
                    //   :is(.first, .second, .third) > :is(.first, .second, .third) {
                    //     color: red;
                    //   }
                    //
                    // But if we can't use ":is" then we have to do this instead:
                    //
                    //   .first > .first,
                    //   .first > .second,
                    //   .first > .third,
                    //   .second > .first,
                    //   .second > .second,
                    //   .second > .third,
                    //   .third > .first,
                    //   .third > .second,
                    //   .third > .third {
                    //     color: red;
                    //   }
                    //
                    // That combinatorial explosion is what the loop below implements. Note
                    // that PostCSS's implementation of nesting gets this wrong. It generates
                    // this instead:
                    //
                    //   .first > .first,
                    //   .second > .second,
                    //   .third > .third {
                    //     color: red;
                    //   }
                    //
                    // That's not equivalent, so that's an incorrect transformation.
                    let mut selectors = alloc.new_vec();
                    let mut indices: std::vec::Vec<usize> = std::vec::Vec::new();
                    loop {
                        // Do the substitution for this particular combination
                        for complex in &r.selectors {
                            let mut offset = 0usize;
                            let mut results = alloc.vec_with_capacity(complex.selectors.len());
                            for compound in &complex.selectors {
                                // Every time we encounter another "&", add another dimension
                                let mut parent = |_loc: Loc| {
                                    if offset == indices.len() {
                                        indices.push(0);
                                    }
                                    let index = indices[offset];
                                    offset += 1;
                                    // Note: Go shares the parent selector slices across combinations.
                                    context.parent_selectors_no_pseudo[index].clone_in(alloc)
                                };
                                // Note: Go re-reads r.Selectors[i] on each iteration of the outer loop.
                                results = self.substitute_ampersands_in_compound_selector(
                                    compound.clone_in(alloc),
                                    &mut parent,
                                    results,
                                    LeadingCombinatorStrip::Keep,
                                );
                            }
                            selectors.push(alloc, ComplexSelector { selectors: results });
                        }

                        // Do addition with carry on the indices across dimensions
                        let mut carry = indices.len();
                        while carry > 0 {
                            let index = &mut indices[carry - 1];
                            if *index + 1 < context.parent_selectors_no_pseudo.len() {
                                *index += 1;
                                break;
                            }
                            *index = 0;
                            carry -= 1;
                        }
                        if carry == 0 {
                            break;
                        }
                    }
                    r.selectors = selectors;
                }

                // Put limits on the combinatorial explosion to avoid using too much time and/or memory
                let n = r.selectors.len();
                if n > old_selectors_len && n > 0xFF00 {
                    self.add_expansion_error(rule.loc, n);
                    return Rule::default();
                }
                let n = complex_selector_term_count(&r.selectors);
                if n > old_selectors_complexity && n > 0xFF00 {
                    self.add_expansion_error(rule.loc, n);
                    return Rule::default();
                }

                // Lower all child rules using our newly substituted selector
                let lowered = std::mem::take(&mut context.lowered_rules);
                context.lowered_rules = self.lower_nesting_in_rule(rule, lowered);
                context.lowered_rules_non_nil = true;
                return Rule::default();
            }

            R::RKnownAt(r) => {
                let mut child_context = LowerNestingContext {
                    // Note: Go shares these slices with the child context.
                    parent_selectors_with_pseudo: context.parent_selectors_with_pseudo.clone_in(alloc),
                    parent_selectors_no_pseudo: context.parent_selectors_no_pseudo.clone_in(alloc),
                    lowered_rules: alloc.new_vec(),
                    lowered_rules_non_nil: false,
                };
                let orig_rules = r.rules.take().unwrap_or_default();
                let remaining = self.lower_nesting_in_rules_and_return_remaining(orig_rules, &mut child_context);

                // "div { @supports (color: red) { color: red } }" "@supports (color: red) { div { color: red } }"
                if !remaining.is_empty() {
                    child_context.lowered_rules.insert(
                        alloc,
                        0,
                        Rule {
                            loc: rule.loc,
                            data: R::RSelector(alloc.new_box(RSelector {
                                selectors: context.parent_selectors_with_pseudo.clone_in(alloc),
                                rules: remaining,
                                ..Default::default()
                            })),
                        },
                    );
                    child_context.lowered_rules_non_nil = true;
                }

                // "div { @supports (color: red) { &:hover { color: red } } }" "@supports (color: red) { div:hover { color: red } }"
                if !child_context.lowered_rules.is_empty() {
                    r.rules = Some(child_context.lowered_rules);
                    context.lowered_rules.push(alloc, rule);
                    context.lowered_rules_non_nil = true;
                }

                return Rule::default();
            }

            R::RAtMedia(r) => {
                let mut child_context = LowerNestingContext {
                    // Note: Go shares these slices with the child context.
                    parent_selectors_with_pseudo: context.parent_selectors_with_pseudo.clone_in(alloc),
                    parent_selectors_no_pseudo: context.parent_selectors_no_pseudo.clone_in(alloc),
                    lowered_rules: alloc.new_vec(),
                    lowered_rules_non_nil: false,
                };
                let orig_rules = std::mem::take(&mut r.rules);
                let remaining = self.lower_nesting_in_rules_and_return_remaining(orig_rules, &mut child_context);

                // "div { @media screen { color: red } }" "@media screen { div { color: red } }"
                if !remaining.is_empty() {
                    child_context.lowered_rules.insert(
                        alloc,
                        0,
                        Rule {
                            loc: rule.loc,
                            data: R::RSelector(alloc.new_box(RSelector {
                                selectors: context.parent_selectors_with_pseudo.clone_in(alloc),
                                rules: remaining,
                                ..Default::default()
                            })),
                        },
                    );
                    child_context.lowered_rules_non_nil = true;
                }

                // "div { @media screen { &:hover { color: red } } }" "@media screen { div:hover { color: red } }"
                if !child_context.lowered_rules.is_empty() {
                    r.rules = child_context.lowered_rules;
                    context.lowered_rules.push(alloc, rule);
                    context.lowered_rules_non_nil = true;
                }

                return Rule::default();
            }

            R::RAtLayer(r) => {
                // Lower all children and filter out ones that become empty
                let mut child_context = LowerNestingContext {
                    // Note: Go shares these slices with the child context.
                    parent_selectors_with_pseudo: context.parent_selectors_with_pseudo.clone_in(alloc),
                    parent_selectors_no_pseudo: context.parent_selectors_no_pseudo.clone_in(alloc),
                    lowered_rules: alloc.new_vec(),
                    lowered_rules_non_nil: false,
                };
                let orig_rules = r.rules.take().unwrap_or_default();
                let remaining = self.lower_nesting_in_rules_and_return_remaining(orig_rules, &mut child_context);

                // "div { @layer foo { color: red } }" "@layer foo { div { color: red } }"
                if !remaining.is_empty() {
                    child_context.lowered_rules.insert(
                        alloc,
                        0,
                        Rule {
                            loc: rule.loc,
                            data: R::RSelector(alloc.new_box(RSelector {
                                selectors: context.parent_selectors_with_pseudo.clone_in(alloc),
                                rules: remaining,
                                ..Default::default()
                            })),
                        },
                    );
                    child_context.lowered_rules_non_nil = true;
                }

                // "div { @layer foo { &:hover { color: red } } }" "@layer foo { div:hover { color: red } }"
                // "div { @layer foo {} }" => "@layer foo {}" (layers have side effects, so don't remove empty ones)
                r.rules = if child_context.lowered_rules_non_nil { Some(child_context.lowered_rules) } else { None };
                context.lowered_rules.push(alloc, rule);
                context.lowered_rules_non_nil = true;
                return Rule::default();
            }

            _ => {}
        }

        rule
    }

    fn substitute_ampersands_in_compound_selector(
        &mut self,
        mut sel: CompoundSelector<'a>,
        replacement_fn: &mut dyn FnMut(Loc) -> ComplexSelector<'a>,
        mut results: Vec<'a, CompoundSelector<'a>>,
        strip: LeadingCombinatorStrip,
    ) -> Vec<'a, CompoundSelector<'a>> {
        let alloc = self.alloc;
        let nesting_selector_locs = std::mem::take(&mut sel.nesting_selector_locs);
        for nesting_selector_loc in nesting_selector_locs {
            let mut replacement = replacement_fn(nesting_selector_loc);

            // Convert the replacement to a single compound selector
            let mut single = if sel.combinator.byte == 0 && (replacement.selectors.len() == 1 || results.is_empty()) {
                // ".foo { :hover & {} }" => ":hover .foo {}"
                // ".foo .bar { &:hover {} }" => ".foo .bar:hover {}"
                let mut single = replacement.selectors.pop().unwrap();
                results.extend(alloc, replacement.selectors);
                if strip == LeadingCombinatorStrip::Strip {
                    single.combinator = Combinator::default();
                }
                sel.combinator = Combinator { ..single.combinator };
                single
            } else if replacement.selectors.len() == 1 {
                // ".foo { > &:hover {} }" => ".foo > .foo:hover {}"
                let mut single = replacement.selectors.pop().unwrap();
                if strip == LeadingCombinatorStrip::Strip {
                    single.combinator = Combinator::default();
                }
                single
            } else {
                // ".foo .bar { :hover & {} }" => ":hover :is(.foo .bar) {}"
                // ".foo .bar { > &:hover {} }" => ".foo .bar > :is(.foo .bar):hover {}"
                self.report_nesting_with_generated_pseudo_class_is(nesting_selector_loc);
                let mut is_selectors = alloc.vec_with_capacity(1);
                is_selectors.push(alloc, replacement);
                let mut subclass_selectors = alloc.vec_with_capacity(1);
                subclass_selectors.push(
                    alloc,
                    SubclassSelector {
                        range: Range { loc: nesting_selector_loc, len: 0 },
                        data: SS::SSPseudoClassWithSelectorList(alloc.new_box(SSPseudoClassWithSelectorList {
                            kind: PseudoClassIs,
                            selectors: is_selectors,
                            ..Default::default()
                        })),
                    },
                );
                CompoundSelector { subclass_selectors, ..Default::default() }
            };

            let mut subclass_selector_prefix = alloc.new_vec();

            // Insert the type selector
            if let Some(single_type_selector) = single.type_selector {
                if let Some(sel_type_selector) = sel.type_selector {
                    self.report_nesting_with_generated_pseudo_class_is(nesting_selector_loc);
                    let range = sel_type_selector.range();
                    let mut inner_compounds = alloc.vec_with_capacity(1);
                    inner_compounds
                        .push(alloc, CompoundSelector { type_selector: Some(sel_type_selector), ..Default::default() });
                    let mut inner_complex = alloc.vec_with_capacity(1);
                    inner_complex.push(alloc, ComplexSelector { selectors: inner_compounds });
                    subclass_selector_prefix.push(
                        alloc,
                        SubclassSelector {
                            range,
                            data: SS::SSPseudoClassWithSelectorList(alloc.new_box(SSPseudoClassWithSelectorList {
                                kind: PseudoClassIs,
                                selectors: inner_complex,
                                ..Default::default()
                            })),
                        },
                    );
                }
                sel.type_selector = Some(single_type_selector);
            }

            // Insert the subclass selectors
            subclass_selector_prefix.append(alloc, &mut single.subclass_selectors);

            // Write the changes back
            if !subclass_selector_prefix.is_empty() {
                subclass_selector_prefix.append(alloc, &mut sel.subclass_selectors);
                sel.subclass_selectors = subclass_selector_prefix;
            }
        }

        // "div { :is(&.foo) {} }" => ":is(div.foo) {}"
        for ss in &mut sel.subclass_selectors {
            if let SS::SSPseudoClassWithSelectorList(class) = &mut ss.data {
                let class = &mut **class;
                let orig = std::mem::take(&mut class.selectors);
                let mut outer = alloc.vec_with_capacity(orig.len());
                for complex in orig {
                    let mut inner = alloc.vec_with_capacity(complex.selectors.len());
                    for s in complex.selectors {
                        inner = self.substitute_ampersands_in_compound_selector(
                            s,
                            replacement_fn,
                            inner,
                            LeadingCombinatorStrip::Strip,
                        );
                    }
                    outer.push(alloc, ComplexSelector { selectors: inner });
                }
                class.selectors = outer;
            }
        }

        results.push(alloc, sel);
        results
    }

    // Turn the list of selectors into a single selector by wrapping lists
    // without a single element with ":is(...)". Note that this may result
    // in an empty ":is()" selector (which matches nothing).
    fn multiple_complex_selectors_to_single_complex_selector<'s>(
        &self,
        selectors: &'s [ComplexSelector<'a>],
    ) -> impl FnMut(Loc) -> ComplexSelector<'a> + 's
    where
        'a: 's,
    {
        let alloc = self.alloc;
        let single = selectors.len() == 1;
        let mut leading_combinator = Combinator::default();
        if !single {
            for sel in selectors {
                // "> a, > b" => "> :is(a, b)" (the caller should have already checked that all leading combinators are the same)
                leading_combinator = Combinator { ..sel.selectors[0].combinator };
            }
        }

        move |loc: Loc| {
            if single {
                // Note: Go returns selectors[0] directly; here each substitution owns its copy.
                return selectors[0].clone_in(alloc);
            }

            let mut clones = alloc.vec_with_capacity(selectors.len());
            for sel in selectors {
                clones.push(alloc, sel.clone_in(alloc));
            }

            let mut subclass_selectors = alloc.vec_with_capacity(1);
            subclass_selectors.push(
                alloc,
                SubclassSelector {
                    range: Range { loc, len: 0 },
                    data: SS::SSPseudoClassWithSelectorList(alloc.new_box(SSPseudoClassWithSelectorList {
                        kind: PseudoClassIs,
                        selectors: clones,
                        ..Default::default()
                    })),
                },
            );
            let mut outer = alloc.vec_with_capacity(1);
            outer.push(
                alloc,
                CompoundSelector {
                    combinator: Combinator { ..leading_combinator },
                    subclass_selectors,
                    ..Default::default()
                },
            );
            ComplexSelector { selectors: outer }
        }
    }

    fn report_nesting_with_generated_pseudo_class_is(&mut self, nesting_selector_loc: Loc) {
        if self.options.unsupported_css_features.has(IS_PSEUDO_CLASS) {
            if !self.nesting_warnings.insert(nesting_selector_loc) {
                // Only warn at each location once
                return;
            }
            let text = if !self.options.original_target_env.is_empty() {
                format!(
                    "Transforming this CSS nesting syntax is not supported in the configured target environment ({})",
                    self.options.original_target_env
                )
            } else {
                "Transforming this CSS nesting syntax is not supported in the configured target environment".to_string()
            };
            let r = Range { loc: nesting_selector_loc, len: 1 };
            self.log.add_id_with_notes(
                MSG_ID_CSS_UNSUPPORTED_CSS_NESTING,
                Warning,
                Some(&mut self.tracker),
                r,
                text,
                vec![MsgData {
                    text: "The nesting transform for this case must generate an \":is(...)\" but the configured target environment does not support the \":is\" pseudo-class.".to_string(),
                    ..Default::default()
                }],
            );
        }
    }
}

fn compound_selector_term_count(sel: &CompoundSelector<'_>) -> usize {
    let mut count = 0;
    for ss in &sel.subclass_selectors {
        count += 1;
        if let SS::SSPseudoClassWithSelectorList(list) = &ss.data {
            count += complex_selector_term_count(&list.selectors);
        }
    }
    count
}

fn complex_selector_term_count(selectors: &[ComplexSelector<'_>]) -> usize {
    let mut count = 0;
    for sel in selectors {
        for inner in &sel.selectors {
            count += compound_selector_term_count(inner);
        }
    }
    count
}
