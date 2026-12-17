# Rules for an agent working on this port

You are one of several agents porting esbuild from Go to Rust in this workspace, under a lead who
reviews everything. Read `AGENTS.md` first and follow it exactly: it has the conventions, the memory
model, the testing method and the known differences from Go. The Go source is in `reference/esbuild`
(never modify it; `tools/run_oracle.sh` copies files in and removes them again).

## What "done" means

1. The Go file(s) in your task are ported completely, top to bottom, with the Go comments carried
   over. No `todo!()`, no `unimplemented!()`, no ignored tests, no stubs. If something really can't be
   ported yet, stop and say so in your report instead of faking it.
2. Behavior is checked against the real Go code: a Go oracle in `tools/oracle/<crate>/` writes golden
   data, and a Rust test compares against it (see "Testing against Go" in `AGENTS.md` and the existing
   crates). Port the Go tests of the package too. Cover every function and every branch that you can
   reach, including error paths and odd inputs (invalid UTF-8, empty input, huge values).
3. You have broken the Rust code on purpose in at least five different places, one at a time, and
   seen a test fail each time. List them in your report. If a mutation isn't caught, add cases.
   Boundaries are where agents' tests have had gaps before: for every `<`, `<=`, `>`, `>=` and every
   numeric threshold or length limit in your code, the golden data needs cases at the boundary, one
   below and one above. Check that by swapping the comparison (`<` and `<=`, `>` and `>=`) and by
   changing the constant by one.
4. Port in the order and the shape of the Go code, so that the two can be read side by side. Don't
   restructure a function because another way is more idiomatic.
5. `tools/accept.sh <your crate>` passes completely.
6. Deviations from Go are deliberate, marked with a `Note:` comment in the code, and listed in your
   report. Output and diagnostics have to match Go byte for byte.

## What you may touch

Only the files listed in your task. In particular do NOT edit `Cargo.toml` in the root, `AGENTS.md`,
`tools/progress.py`, `tools/run_oracle.sh`, `tools/accept.sh`, `internal/arena`, or another agent's
crate. If you need a change there, describe it in your report. Do not add external dependencies.
Do not run `git commit`, `git checkout`, `git stash` or anything else that changes Git state.

Other agents are building at the same time. Use your own build directory so you don't wait on them:
`export CARGO_TARGET_DIR=$PWD/target/agent-<your task name>` (but run `tools/accept.sh` without it).
If Go can't write its build cache, `export GOCACHE=$PWD/target/gocache`.

## How to work

- Work through the Go file in order, in pieces of a few hundred lines. After each piece: build, extend
  the oracle and the test, run them. Don't write thousands of lines before the first test.
- You may use sub-agents for independent pieces, but you are responsible for their output: review it
  and run the tests yourself.
- Prefer being right over being fast. When Go's behavior is surprising, keep it and add a test.

## Your report (the last message)

Write it for the lead, who will verify it: what was ported (Go files and line ranges), the test
counts, the mutations you tried and which test caught each, every deviation from Go, anything that
isn't finished, and any change you need outside your files.
