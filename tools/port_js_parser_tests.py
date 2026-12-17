#!/usr/bin/env python3
"""Port the pinned Go parser and printer tests. Run with python3 tools/port_js_parser_tests.py.

An overlay instruments the common helpers without writing into the Go checkout.
Go evaluates loops, closures, string expressions, and options, and still runs all
its original assertions. Record the arguments (including the upstream expected
strings), then check the number of recorded calls against the number of passing
Go subtests for each test function. For the additional runtime print checks,
set ORACLE_TRANSCRIPT to a feature name (or "default") to see the full Go JS.
"""
import base64
import collections
import json
import os
from pathlib import Path
import re
import subprocess
import tempfile

ROOT = Path(__file__).resolve().parents[1]
GO = ROOT / 'reference/esbuild'
OUT = ROOT / 'internal/js_parser/tests'
SUITES = ('js_printer', 'js_parser_lower', 'ts_parser', 'js_parser')
TEST = re.compile(r'^func (Test\w+)\(t \*testing.T\) \{', re.M)
TARGET = re.compile(r'Target\w*\(t, (\d+),')

# Go's JSON encoder would replace invalid UTF-8 in a string. []byte uses base64.
CAPTURE = r'''
package PACKAGE

import (
    "encoding/json"
    "os"
    "reflect"
    "runtime"
    "strings"
    "testing"

    "github.com/evanw/esbuild/internal/compat"
    "github.com/evanw/esbuild/internal/config"
)

var cases = func() *json.Encoder {
    f, err := os.Create(os.Getenv("PORT_CASES") + "/PACKAGE.jsonl")
    if err != nil { panic(err) }
    return json.NewEncoder(f)
}()

// Record every non-zero option. The translator rejects unrecognized fields.
func fields(v reflect.Value, path string, out map[string]interface{}) {
    if v.IsZero() { return }
    if v.Kind() != reflect.Struct {
        out[path] = v.Interface()
        return
    }
    if path != "" { path += "." }
    for i := 0; i < v.NumField(); i++ {
        fields(v.Field(i), path + v.Type().Field(i).Name, out)
    }
}

func capture(t *testing.T, kind, contents, expected string, options config.Options) {
    var pcs [32]uintptr
    frames := runtime.CallersFrames(pcs[:runtime.Callers(2, pcs[:])])
    for {
        frame, more := frames.Next()
        if strings.HasSuffix(frame.Function, "." + t.Name()) {
            opts := make(map[string]interface{})
            if mask := options.UnsupportedJSFeatures; mask != 0 {
                for name, feature := range compat.StringToJSFeature {
                    if mask & feature != 0 {
                        opts["Feature." + name] = true
                        options.UnsupportedJSFeatures &^= feature
                    }
                }
            }
            fields(reflect.ValueOf(options), "", opts)
            if err := cases.Encode([]interface{}{t.Name(), frame.Line, kind, []byte(contents), []byte(expected), opts}); err != nil {
                t.Fatal(err)
            }
            return
        }
        if !more { t.Fatal("missing test frame") }
    }
}
'''


# Go's runtime test just parses. Extend it with printing and the default target.
RUNTIME = r'''
package runtime_test

import (
    "encoding/json"
    "hash/fnv"
    "os"
    "testing"

    "github.com/evanw/esbuild/internal/ast"
    "github.com/evanw/esbuild/internal/compat"
    "github.com/evanw/esbuild/internal/config"
    "github.com/evanw/esbuild/internal/js_parser"
    "github.com/evanw/esbuild/internal/js_printer"
    "github.com/evanw/esbuild/internal/logger"
    "github.com/evanw/esbuild/internal/renamer"
    "github.com/evanw/esbuild/internal/runtime"
)

func TestCaptureRuntime(t *testing.T) {
    out, err := os.Create(os.Getenv("PORT_CASES") + "/runtime.jsonl")
    if err != nil { t.Fatal(err) }
    defer out.Close()
    record := func(key string, feature compat.JSFeature) {
        log := logger.NewDeferLog(logger.DeferLogAll, nil)
        tree, ok := js_parser.Parse(log, runtime.Source(feature), js_parser.OptionsFromConfig(&config.Options{
            UnsupportedJSFeatures: feature,
            TreeShaking: true,
        }))
        if !ok || log.HasErrors() { t.Fatal(key, log.Done()) }
        symbols := ast.NewSymbolMap(1)
        symbols.SymbolsForSource[0] = tree.Symbols
        r := renamer.NewNoOpRenamer(symbols)
        js := js_printer.Print(tree, symbols, r, js_printer.Options{UnsupportedFeatures: feature}).JS
        h := fnv.New64a()
        h.Write(js)
        if err := json.NewEncoder(out).Encode([]interface{}{key, h.Sum64(), js}); err != nil { t.Fatal(err) }
    }
    record("default", 0)
    for key, feature := range compat.StringToJSFeature { record(key, feature) }
}
'''


def runtime_test(tmp, passed):
    rows = [json.loads(line) for line in (tmp / 'runtime.jsonl').read_text().splitlines()]
    if len(rows) != passed['runtime', 'TestUnsupportedFeatures'] + 1:
        raise ValueError('incomplete runtime coverage')
    print(f'runtime: {len(rows)} parse and print checks')
    output = ['#[path = "upstream/runtime.rs"]', 'mod runtime_test;', '',
              '#[test]', 'fn test_unsupported_features() {']
    for key, checksum, js in sorted(rows):
        if os.getenv('ORACLE_TRANSCRIPT') == key:
            print(base64.b64decode(js).decode())
        output.append(f'    runtime_test::check("{key}", 0x{checksum:016x});')
    output.append('}')
    return '\n'.join(output) + '\n'


def capture(tmp, sources):
    overlay = {}
    tests = {}
    for suite, source in sources.items():
        package = 'js_printer' if suite == 'js_printer' else 'js_parser'
        for name in TEST.findall(source):
            assert (package, name) not in tests
            tests[package, name] = suite
        if suite != package:
            continue
        directory = GO / 'internal' / package
        hook = tmp / f'{package}_capture_test.go'
        hook.write_text(CAPTURE.replace('PACKAGE', package))
        overlay[str(directory / hook.name)] = str(hook)
        # Keep the original line numbers for runtime.CallersFrames.
        def inject(m):
            return m[0] + f' capture(t, "{m[1]}", contents, expected, options);'

        patched, n = re.subn(r'^func expect(Printed|ParseError)Common\(.*\) \{', inject, source, flags=re.M)
        assert n == (1 if package == 'js_printer' else 2)
        # A 70 KB subtest name overflows test2json's line buffer. Only shorten
        # the display name, leaving the input and the assertion untouched.
        patched = patched.replace('t.Run(name, func(', 't.Run("case", func(')
        path = tmp / f'{package}_test.go'
        path.write_text(patched)
        overlay[str(directory / path.name)] = str(path)

    hook = tmp / 'runtime_capture_test.go'
    hook.write_text(RUNTIME)
    overlay[str(GO / 'internal/runtime' / hook.name)] = str(hook)
    path = tmp / 'overlay.json'
    path.write_text(json.dumps({'Replace': overlay}))
    passed = collections.Counter()
    result = subprocess.run(['go', 'test', '-overlay', str(path), '-json', '-count=1',
                             './internal/js_printer', './internal/js_parser', './internal/runtime'],
                            cwd=GO, env={**os.environ, 'PORT_CASES': str(tmp)}, stdout=subprocess.PIPE)
    for line in result.stdout.splitlines():
        event = json.loads(line)
        if event['Action'] == 'skip' and event.get('Test'):
            raise ValueError(f"skipped Go test: {event['Test']}")
        if event['Action'] == 'pass' and '/' in event.get('Test', ''):
            key = event['Package'].split('/')[-1], event['Test'].split('/')[0]
            passed[key] += 1
        if result.returncode and event['Action'] in ('output', 'build-output') and '--- PASS' not in event['Output']:
            print(event['Output'], end='')
    result.check_returncode()

    groups = collections.defaultdict(list)
    for package in ('js_printer', 'js_parser'):
        with (tmp / f'{package}.jsonl').open() as f:
            for line in f:
                name, lineno, kind, src, expected, options = json.loads(line)
                groups[tests[package, name], name].append(
                    (lineno, kind, base64.b64decode(src), base64.b64decode(expected), options))
    for key, suite in tests.items():
        count = len(groups[suite, key[1]])
        if not count or count != passed[key]:
            raise ValueError(f'{key}: captured {count} calls for {passed[key]} passing subtests')
    return groups, runtime_test(tmp, passed)


def read_sources():
    return {suite: (GO / 'internal' / ('js_printer' if suite == 'js_printer' else 'js_parser') /
                    f'{suite}_test.go').read_text() for suite in SUITES}


FLAGS = {
    'MinifySyntax': 'MinifySyntax', 'MinifyWhitespace': 'MinifyWhitespace', 'ASCIIOnly': 'AsciiOnly',
    'TS.Parse': 'Ts', 'TS.NoAmbiguousLessThan': 'NoAmbiguousLessThan',
    'JSX.Parse': 'Jsx', 'JSX.Preserve': 'Preserve', 'JSX.AutomaticRuntime': 'AutomaticRuntime',
    'JSX.Development': 'Development', 'JSX.SideEffects': 'SideEffects', 'OmitJSXRuntimeForTests': 'OmitJsxRuntime',
}


def flags(options, line, targets):
    opts = dict(options)
    result = []
    features = tuple(sorted(k for k in opts if k.startswith('Feature.')))
    if features:
        for key in features:
            del opts[key]
        target = TARGET.search(line)
        if target or features in targets:
            result.append(f'Target({target[1] if target else targets[features]})')
        else:
            names = [k.split('.')[1].replace('-', '_').upper() for k in features]
            result.append('Unsupported(' + ' | '.join('compat::' + name for name in names) + ')')
    for key, name in FLAGS.items():
        if opts.get(key) is True:
            result.append(name)
            del opts[key]
    if opts.get('TS.Config.UseDefineForClassFields') == 2:
        result.append('AssignSemantics')
        del opts['TS.Config.UseDefineForClassFields']
    if opts.get('TS.Config.ExperimentalDecorators') == 1:
        result.append('ExperimentalDecorators')
        del opts['TS.Config.ExperimentalDecorators']
    if 'JSX.ImportSource' in opts:
        result.append('ImportSource(' + json.dumps(opts.pop('JSX.ImportSource')) + ')')
    if opts:
        raise ValueError(f'unhandled Go options: {opts}')
    return '&[' + ', '.join(result) + ']'


def literal(data):
    # All literals in the pinned suites are UTF-8. Never decode lossily.
    text = json.dumps(data.decode(), ensure_ascii=False)
    text = re.sub(r'\\(?:u([0-9a-f]{4})|([bf])|.)',
                  lambda m: ('\\u{' + m[1] + '}' if m[1] else
                             {'b': r'\x08', 'f': r'\x0c'}.get(m[2], m[0])), text)
    return ''.join(ch if 32 <= ord(ch) < 127 else r'\u{%x}' % ord(ch) for ch in text)


def snake(name):
    name = re.sub('([A-Z]+)([A-Z][a-z])', r'\1_\2', name)
    return re.sub('([a-z0-9])([A-Z])', r'\1_\2', name).lower()


# Don't mistake comments inside the JS snippets for Go comments.
TOKEN = re.compile(r'`[^`]*`|"(?:[^"\\]|\\.)*"|//[^\n]*|/\*.*?\*/', re.S)


def generate(suite, source, groups, targets):
    lines = source.split('\n')
    comments = collections.deque()
    lineno, pos = 1, 0
    for token in TOKEN.finditer(source):
        lineno += source.count('\n', pos, token.start())
        pos = token.start()
        if token[0].startswith('/'):
            comments.append((lineno, token[0].rstrip()))

    package = 'js_printer' if suite == 'js_printer' else 'js_parser'
    output = [f'//! Port of internal/{package}/{suite}_test.go.',
              '//! Generated by tools/port_js_parser_tests.py. DO NOT EDIT.',
              '', 'mod upstream;', '', 'use upstream::{expect, Check::*, Flag::*};', '',
              f'const GO_FILE: &str = "{suite}_test.go";',
              f'const PRINTER: bool = {str(suite == "js_printer").lower()};']

    def emit_comments(before, indent):
        while comments and comments[0][0] <= before:
            output.append(indent + comments.popleft()[1])

    count = 0
    for test in TEST.finditer(source):
        name = test[1]
        output.append('')
        emit_comments(source.count('\n', 0, test.start()) + 1, '')
        output.extend(['#[test]', '#[rustfmt::skip]', f'fn {snake(name)}() {{'])
        cases = groups[suite, name]
        for line, kind, src, expected, options in cases:
            emit_comments(line, '    ')
            args = flags(options, lines[line - 1], targets)
            if src == b'x = f()' + b' || f()' * 10_000 + b';\n':
                if src != expected:
                    raise ValueError('deep binary expression no longer round-trips')
                output.append(r'    let x = "x = f()".to_owned() + &" || f()".repeat(10_000) + ";\n";')
                pair = '&x, &x'
            else:
                pair = literal(src) + ', ' + literal(expected)
            output.append(f'    expect({line}, {kind}, {args}, {pair});')
        count += len(cases)
        output.append('}')
    emit_comments(len(lines), '')
    print(f'{suite}: {len(TEST.findall(source))} tests, {count} assertions')
    return '\n'.join(output) + '\n'


def main():
    sources = read_sources()
    with tempfile.TemporaryDirectory() as tmp:
        groups, runtime = capture(Path(tmp), sources)

    # Also recognize ES targets in local closures (the call site just says "test").
    targets = {}
    lines = {suite: source.split('\n') for suite, source in sources.items()}
    for (suite, _), cases in groups.items():
        for line, _, _, _, options in cases:
            if target := TARGET.search(lines[suite][line - 1]):
                targets[tuple(sorted(k for k in options if k.startswith('Feature.')))] = target[1]
    for suite, source in sources.items():
        rust = generate(suite, source, groups, targets)
        if suite == 'js_parser':
            rust += '\n' + runtime
        (OUT / f'{suite}_test.rs').write_text(rust)


if __name__ == '__main__':
    main()
