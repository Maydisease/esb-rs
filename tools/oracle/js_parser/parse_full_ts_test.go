package js_parser

import "strings"

// These cases exercise the emitted closures, in addition to the pre-closure
// visitor state independently checked by visit_stmts_ts_test.go.
func parseFullTS(add func(flags, src string)) {
	for _, flags := range []string{"t", "tm", "tA", "tmA", "tB", "tmBTI", "tmq"} {
		for _, src := range []string{
			// Empty, single-expression and multi-expression closures.
			"enum E {}",
			"enum E { A }",
			"enum E { A, B }",
			"enum E { A = -1, B, C = 1e100, D } use(E.A, E.B, E.C, E.D)",
			"enum E { A = 'foo', B = A, C = 0, D } use(E.A, E.B, E.C)",
			"enum E { A = foo(), B, C = 'foo' }",
			"enum E { A = 1 << 2, B = A + 1 } use(E.B)",
			"const enum E { A = 0, B = 1 } use(E.A, E.B)",
			"enum E { 'a b' = 1, '2' = 2 } use(E['a b'], E['2'])",
			"enum E { '\\ud800' = 1, '\\udfff' = 'b' } use(E['\\ud800'], E['\\udfff'])",
			"enum E { '*' = 1, '/' = 2, '*/' = 3, 'a*/b' = 4 } use(E['*'], E['/'], E['*/'], E['a*/b'])",
			"enum E { a_ = 1, b_ = a_ } use(E.b_)",
			// Sibling declarations, merged symbols and duplicate exports.
			"enum E { A } enum E { B = 1 } use(E.A, E.B)",
			"export enum E { A } export enum E { B = 1 }",
			"export enum E { A = 1 } export enum E { B = A, C } use(E.C)",
			"enum E { A } namespace E { export let b = 2 } use(E.A, E.b)",
			"namespace E { export let b = 2 } enum E { A } use(E.A, E.b)",
			"function N(){} namespace N { export let x = 1 } use(N.x)",
			"class N {} namespace N { export let x = 1 } use(N.x)",
			"namespace N { export let a = 1 } namespace N { export let b = a + 2 }",
			"export namespace N { export let x = 1 } export namespace N { x++ }",
			"namespace N { export enum E { A } } namespace N { export enum E { B = 1 } } use(N.E.A, N.E.B)",
			"namespace N { export enum E { A = 1 } } namespace N { use(E.A) }",
			// Top-level var vs. nested let, public vs. private, expression vs. block.
			"namespace N {}",
			"namespace N { export interface T {} }",
			"namespace N { foo() }",
			"namespace N { foo(); bar() }",
			"namespace N { foo(); let x = bar(); use(x) }",
			"namespace N { export let x = 1 }",
			"namespace N { export const a = 1, b = 2; use(a, b) }",
			"namespace N { export var [x, y] = a }",
			"namespace N { export function f(a: number) { return a } }",
			"namespace N { export enum E {} }",
			"namespace N { export enum E { A } }",
			"namespace N { export enum E { A, B } }",
			"namespace N { enum E {} use(E) }",
			"namespace N { enum E { A, B } use(E.B) }",
			"namespace N { export namespace M { export let x = 1 } }",
			"namespace N { namespace M { foo() } use(M) }",
			"namespace A.B.C { export enum D { X = 1, Y } } use(A.B.C.D.Y)",
			"namespace A_ { export namespace B_ { export let x_ = 1 } } use(A_.B_.x_)",
			"namespace A_ { export enum E_ { A, B } } use(A_.E_.A)",
			"function f() { enum E { A, B } return E.A }",
			"function f() { enum E {} return E }",
		} {
			// Bundled top-level classes go through lowerClass even on ESNext.
			if strings.Contains(flags, "B") && strings.HasPrefix(src, "class ") {
				continue
			}
			add(flags, src)
		}
	}

	// Exercise import-equals elision to a fixed point in both directions. Cover
	// all combinations of keeping the import statement and keeping value names.
	for _, flags := range []string{"t", "tv", "tb", "tP", "tE", "tvP", "tB", "tBT", "tmBT", "tbBT", "tvBT", "tPBT"} {
		for _, src := range []string{
			"import X = A.B",
			"import X = A.B; X()",
			"import X = A.B; type T = X",
			"import X = A.B; export {X}",
			"export import X = A.B",
			"import X = A.B; import Y = X.C",
			"import X = Y.C; import Y = A.B",
			"import X = A.B; import Y = X.C; import Z = Y.D",
			"import X = A.B; import Y = X.C; import Z = Y.D; use(Y)",
			"import X = A.B; import Y = X.C; import Z = Y.D; use(Z)",
			"import X = A.B; import Y = X.C; export import Z = Y.D",
			"import X = require('x')",
			"import X = require('x'); export = X",
			"import X = require('x'); import Y = X.C",
			"import {X} from 'x'; import Y = X.C",
			"import * as X from 'x'; import Y = X.C; use(Y)",
			"import X from 'x'; type T = X",
			"import * as X from 'x'; type T = X.T",
			"import X, {Y, Z} from 'x'; type T = Y; use(Z)",
			"import X, * as Y from 'x'; use(Y.z)",
			"import {type X} from 'x'",
			"import {type X, Y} from 'x'; let x: X = Y",
			"import type {X} from 'x'; export type {X}",
			"import {X} from 'x'; export {X}",
			"import {X} from 'x'; if (false) use(X)",
			"import {} from 'x'; export {}",
			"import 'x'; export {type T} from 'y'",
			"import {X} from 'x'; namespace N { export import Y = X.Z } use(N.Y)",
		} {
			add(flags, src)
		}
	}
}
