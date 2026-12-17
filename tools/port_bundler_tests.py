#!/usr/bin/env python3
"""Port the pinned Go bundler tests. Run with python3 tools/port_bundler_tests.py.

Use a Go overlay to record arguments before the harness applies its defaults
and Windows path conversions. Go still runs every assertion against the pinned
snapshots. Check both the platform subtests and the set of snapshot keys.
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
SRC = GO / 'internal/bundler_tests'
OUT = ROOT / 'internal/bundler_tests/tests'
TEST = re.compile(r'^func (Test\w+)\(t \*testing.T\) \{', re.M)

CAPTURE = r'''
package bundler_tests

import (
    "encoding/json"
    "os"
    "reflect"
    "testing"

    "github.com/evanw/esbuild/internal/compat"
    "github.com/evanw/esbuild/internal/config"
)

var cases = func() *json.Encoder {
    f, err := os.Create(os.Getenv("PORT_CASES"))
    if err != nil { panic(err) }
    return json.NewEncoder(f)
}()

// Record raw user defines before ProcessDefines adds the predefined globals.
var userDefines = make(map[string][]config.DefineData)
func processDefines(t *testing.T, data []config.DefineData) config.ProcessedDefines {
    userDefines[t.Name()] = data
    return config.ProcessDefines(data)
}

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

func capture(t *testing.T, suite, kind string, args bundled) {
    opts := make(map[string]interface{})
    if data, ok := userDefines[t.Name()]; ok {
        if args.options.Defines == nil { t.Fatal("missing defines") }
        opts["UserDefines"] = data
        args.options.Defines = nil
    }
    if plugins := args.options.Plugins; plugins != nil {
        if len(plugins) != 1 || len(plugins[0].OnResolve) != 1 { t.Fatal("unexpected plugins") }
        opts["PluginFilter"] = plugins[0].OnResolve[0].Filter.String()
        args.options.Plugins = nil
    }
    if mask := args.options.UnsupportedJSFeatures; mask != 0 {
        for _, version := range []int{5, 2015, 2016, 2017, 2018, 2019, 2020, 2021, 2022} {
            if mask == es(version) {
                opts["ES"] = version
                args.options.UnsupportedJSFeatures = 0
                break
            }
        }
        if args.options.UnsupportedJSFeatures != 0 {
            for name, feature := range compat.StringToJSFeature {
                if mask & feature != 0 {
                    opts["JSFeature." + name] = true
                    args.options.UnsupportedJSFeatures &^= feature
                }
            }
        }
    }
    for name, feature := range compat.StringToCSSFeature {
        if args.options.UnsupportedCSSFeatures & feature != 0 {
            opts["CSSFeature." + name] = true
            args.options.UnsupportedCSSFeatures &^= feature
        }
    }
    fields(reflect.ValueOf(args.options), "", opts)
    files := make(map[string][]byte)
    for k, v := range args.files { files[k] = []byte(v) }
    if err := cases.Encode([]interface{}{suite, t.Name(), kind, files, args.entryPaths,
        args.entryPathsAdvanced, args.expectedScanLog, args.expectedCompileLog, opts,
        args.debugLogs, args.absWorkingDir}); err != nil { t.Fatal(err) }
}
'''


def capture(tmp, sources):
    overlay = {}

    def replace(name, data):
        path = tmp / name
        path.write_text(data)
        overlay[str(SRC / name)] = str(path)

    replace('capture_test.go', CAPTURE)
    harness = (SRC / 'bundler_test.go').read_text()
    harness, count = re.subn(r'^func \(s \*suite\) expectBundled(Unix|Windows)?\(.*\) \{',
                             lambda m: m[0] + f' capture(t, s.name, "{m[1] or "Both"}", args);',
                             harness, flags=re.M)
    assert count == 3
    harness = harness.replace('s.compareSnapshot(t, testName, generated)',
                              'if err := cases.Encode([]string{s.name, testName, "Snapshot"}); err != nil { t.Fatal(err) }; '
                              's.compareSnapshot(t, testName, generated)')
    replace('bundler_test.go', harness)
    for suite, source in sources.items():
        if 'config.ProcessDefines(' in source:
            replace(f'bundler_{suite}_test.go', source.replace('config.ProcessDefines(', 'processDefines(t, '))

    path = tmp / 'overlay.json'
    path.write_text(json.dumps({'Replace': overlay}))
    data = tmp / 'cases.jsonl'
    env = dict(os.environ, PORT_CASES=str(data))
    env.pop('UPDATE_SNAPSHOTS', None)
    result = subprocess.run(['go', 'test', '-overlay', str(path), '-json', '-count=1', './internal/bundler_tests'],
                            cwd=GO, env=env, stdout=subprocess.PIPE)
    passed = collections.Counter()
    for line in result.stdout.splitlines():
        event = json.loads(line)
        if event['Action'] == 'skip' and event.get('Test'):
            raise ValueError(f"skipped Go test: {event['Test']}")
        if event['Action'] == 'pass' and '/' in event.get('Test', ''):
            passed[event['Test']] += 1
        if result.returncode and event['Action'] in ('output', 'build-output') and '--- PASS' not in event['Output']:
            print(event['Output'], end='')
    result.check_returncode()

    groups = collections.defaultdict(list)
    recorded = collections.Counter()
    snapshots = collections.defaultdict(set)
    for line in data.read_text().splitlines():
        suite, name, kind, *args = json.loads(line)
        if kind == 'Snapshot':
            snapshots[suite].add(name)
            continue
        # Two tests in bundler_default_test.go actually use css_suite.
        groups[name].append((suite, kind, *args))
        for platform in (['Unix', 'Windows'] if kind == 'Both' else [kind]):
            recorded[f'{name}/{platform}'] += 1
    if recorded != passed:
        raise ValueError(f'platform mismatch: {recorded - passed}, {passed - recorded}')
    tests = {name for source in sources.values() for name in TEST.findall(source)}
    if tests != groups.keys():
        raise ValueError(f'test mismatch: {tests ^ groups.keys()}')
    print(f'{len(groups)} Go tests, {sum(passed.values())} passing platform subtests')
    return groups, snapshots


def read_sources():
    return {path.name[8:-8]: path.read_text() for path in sorted(SRC.glob('bundler_*_test.go'))}


def snake(name):
    name = re.sub('([A-Z]+)([A-Z][a-z])', r'\1_\2', name)
    return re.sub('([a-z0-9])([A-Z])', r'\1_\2', name).lower()


def literal(text):
    return re.sub(r'\\(?:u([0-9a-f]{4})|([bf])|.)',
                  lambda m: ('\\u{' + m[1] + '}' if m[1] else
                             {'b': r'\x08', 'f': r'\x0c'}.get(m[2], m[0])),
                  json.dumps(text, ensure_ascii=False))


def byte_literal(data):
    escapes = {9: r'\t', 10: r'\n', 13: r'\r', 34: r'\"', 92: r'\\'}
    return 'b"' + ''.join(escapes.get(b, chr(b) if 32 <= b < 127 else r'\x%02x' % b) for b in data) + '"'


def vector(items):
    return 'vec![' + ', '.join(items) + ']'


def strings(items):
    return vector(literal(s) + '.into()' for s in items or [])


def mapping(items, value):
    pairs = (f'({literal(k)}.into(), {value(v)})' for k, v in (items or {}).items())
    return '[' + ', '.join(pairs) + '].into()'


def constant(data):
    if data == {}:
        expr = 'ENull(js_ast::ENull)'
    elif isinstance(data['Value'], list):
        expr = 'EString(js_ast::EString { value: &' + str(data['Value']) + ', ..Default::default() })'
    else:
        expr = 'ENumber(js_ast::ENumber { value: ' + repr(float(data['Value'])) + ' })'
    return f'Some(config::DefineConstant::{expr})'


def define(data):
    fields = []
    if data['KeyParts']:
        fields.append('key_parts: ' + strings(data['KeyParts']))
    if expr := data['DefineExpr']:
        if expr['Constant'] is not None:
            value = 'constant: ' + constant(expr['Constant'])
        else:
            value = 'parts: ' + strings(expr['Parts'])
        fields.append('define_expr: Some(Arc::new(config::DefineExpr { ' + value + ', ..Default::default() }))')
    if data['Flags']:
        assert data['Flags'] == 2
        fields.append('flags: config::CALL_CAN_BE_UNWRAPPED_IF_UNUSED')
    return 'config::DefineData { ' + ', '.join(fields) + ', ..Default::default() }'


ENUMS = {
    'Mode': ('ModePassThrough', 'ModeConvertFormat', 'ModeBundle'),
    'OutputFormat': ('FormatPreserve', 'FormatIIFE', 'FormatCommonJS', 'FormatESModule'),
    'Platform': ('PlatformBrowser', 'PlatformNode', 'PlatformNeutral'),
    'LegalComments': ('LegalCommentsInline', 'LegalCommentsNone', 'LegalCommentsEndOfFile',
                      'LegalCommentsLinkedWithComment', 'LegalCommentsExternalWithoutComment'),
    'SourceMap': ('SourceMapNone', 'SourceMapInline', 'SourceMapLinkedWithComment',
                  'SourceMapExternalWithoutComment', 'SourceMapInlineAndExternal'),
    'TS.Config.UseDefineForClassFields': ('Unspecified', 'True', 'False'),
}
LOADERS = ('None', 'Base64', 'Binary', 'Copy', 'CSS', 'DataURL', 'Default', 'Empty', 'File', 'GlobalCSS',
           'JS', 'JSON', 'WithTypeJSON', 'JSX', 'LocalCSS', 'Text', 'TS', 'TSNoAmbiguousLessThan', 'TSX')
PLACEHOLDERS = ('No', 'Dir', 'Name', 'Hash', 'Ext')


def option(key, value):
    if key in ENUMS:
        return 'config::' + ENUMS[key][value]
    if key in ('MangleProps', 'ReserveProps'):
        return f'Some(config::Regexp::compile({literal(value)}).unwrap())'
    if key == 'ExtensionToLoader':
        return mapping(value, lambda v: 'config::Loader' + LOADERS[v])
    if key == 'PackageAliases':
        return mapping(value, lambda v: literal(v) + '.into()')
    if key in ('ExternalSettings.PreResolve.Exact', 'ExternalSettings.PostResolve.Exact'):
        return mapping(value, lambda v: str(v).lower())
    if key == 'ExternalSettings.PreResolve.Patterns':
        return vector('config::WildcardPattern { prefix: ' + literal(v['Prefix']) + '.into(), suffix: ' +
                      literal(v['Suffix']) + '.into() }' for v in value)
    if key in ('EntryPathTemplate', 'ChunkPathTemplate', 'AssetPathTemplate'):
        return vector('config::PathTemplate { data: ' + literal(v['Data']) + '.into(), placeholder: config::' +
                      PLACEHOLDERS[v['Placeholder']] + 'Placeholder }' for v in value)
    if key == 'Stdin':
        return ('Some(Arc::new(config::StdinInfo { contents: ' + literal(value['Contents']) +
                '.into(), source_file: ' + literal(value['SourceFile']) + '.into(), abs_resolve_dir: ' +
                literal(value['AbsResolveDir']) + '.into(), loader: config::Loader' + LOADERS[value['Loader']] + ' }))')
    if key == 'JSX.Fragment.Constant':
        return constant(value)
    if key == 'UserDefines':
        return 'Some(config::process_defines(&[' + ', '.join(map(define, value)) + ']))'
    if key == 'Defines':
        ids = mapping(value['IdentifierDefines'], define)
        dots = mapping(value['DotDefines'], lambda items: vector(map(define, items)))
        return ('Some(Arc::new(config::ProcessedDefines { identifier_defines: ' + ids + ', dot_defines: ' + dots + ' }))')
    if key == 'PluginFilter':
        return 'vec![node_modules_plugin(' + literal(value) + ')]'
    if key == 'ES':
        return f'es({value})'
    if key == 'LineLimit' or isinstance(value, bool):
        return str(value).lower()
    if isinstance(value, str):
        return literal(value) + '.into()'
    if isinstance(value, list) and all(isinstance(s, str) for s in value):
        return strings(value)
    raise ValueError(f'unhandled Go option {key}: {value}')


def options(opts):
    fields = {'UserDefines': 'defines', 'PluginFilter': 'plugins', 'ES': 'unsupported_js_features'}
    for language in ('JS', 'CSS'):
        features = sorted(k for k in opts if k.startswith(language + 'Feature.'))
        if features:
            flags = ['compat::' + k.split('.')[1].replace('-', '_').upper() for k in features]
            yield f'o.unsupported_{language.lower()}_features = ' + ' | '.join(flags) + ';'
    for key, v in sorted(opts.items()):
        if key.startswith(('JSFeature.', 'CSSFeature.')):
            continue
        field = fields.get(key, '.'.join(map(snake, key.split('.'))))
        yield f'o.{field} = {option(key, v)};'
        if key == 'MainFields':
            yield 'o.main_fields_explicit = true;'


def generate_case(name, suite, kind, files, entries, advanced, scan, compile_log, opts, debug, cwd):
    method = {'Both': 'expect_bundled', 'Unix': 'expect_bundled_unix', 'Windows': 'expect_bundled_windows'}[kind]
    yield f'    {suite.upper()}.{method}("{name}", || Bundled {{'
    yield '        files: &['
    for path, contents in files.items():
        yield f'            ({literal(path)}, {byte_literal(base64.b64decode(contents))}),'
    yield '        ],'
    if entries:
        yield '        entry_paths: &[' + ', '.join(map(literal, entries)) + '],'
    if advanced:
        yield '        entry_paths_advanced: vec!['
        for entry in advanced:
            yield '            bundler::EntryPoint {'
            for key in ('InputPath', 'OutputPath'):
                yield f'                {snake(key)}: {byte_literal(entry[key].encode())}.to_vec(),'
            yield '                input_path_in_file_namespace: ' + str(entry['InputPathInFileNamespace']).lower() + ','
            yield '            },'
        yield '        ],'
    if scan:
        yield f'        expected_scan_log: {literal(scan)},'
    if compile_log:
        yield f'        expected_compile_log: {literal(compile_log)},'
    if opts:
        yield '        options: options(|o| {'
        for line in options(opts):
            yield '            ' + line
        yield '        }),'
    if debug:
        yield '        debug_logs: true,'
    if cwd:
        yield f'        abs_working_dir: {literal(cwd)},'
    yield '        ..Default::default()'
    yield '    });'


# Don't mistake comments inside the JS snippets for Go comments.
TOKEN = re.compile(r'`[^`]*`|"(?:[^"\\]|\\.)*"|//[^\n]*|/\*.*?\*/', re.S)
HEADER = '//! Generated by tools/port_bundler_tests.py. DO NOT EDIT.'


def generate(suite, source, groups):
    out = [f'//! Port of internal/bundler_tests/bundler_{suite}_test.go.', HEADER, '', 'use super::*;']
    comments = collections.deque((m.start(), m[0].rstrip()) for m in TOKEN.finditer(source) if m[0].startswith('/'))
    tests = list(TEST.finditer(source))
    for test in tests:
        name = test[1]
        out.append('')
        while comments and comments[0][0] < test.start():
            out.append(comments.popleft()[1])
        out.extend(['#[test]', '#[rustfmt::skip]', f'fn {snake(name)}() {{'])
        end = source.index('\n}', test.end())
        while comments and comments[0][0] < end:
            out.append('    ' + comments.popleft()[1])
        for case in groups[name]:
            out.extend(generate_case(name, *case))
        out.append('}')
    out.extend(comment for _, comment in comments)
    print(f'{suite}: {len(tests)} tests')
    return '\n'.join(out) + '\n'


def main():
    sources = read_sources()
    with tempfile.TemporaryDirectory() as tmp:
        groups, snapshots = capture(Path(tmp), sources)
    directory = OUT / 'upstream'
    directory.mkdir(parents=True, exist_ok=True)
    index = [HEADER, '', 'use super::*;', '']
    for suite, source in sources.items():
        (directory / f'{suite}.rs').write_text(generate(suite, source, groups))
        index.append(f'mod {suite};')
    index.append('')
    for suite in sources:
        path = f'../../../../reference/esbuild/internal/bundler_tests/snapshots/snapshots_{suite}.txt'
        index.append(f'static {suite.upper()}: Suite = Suite::new(include_str!("{path}"));')
    index.extend(['', '#[test]', 'fn validate_snapshots() {'])
    for suite, names in sorted(snapshots.items()):
        index.append(f'    {suite.upper()}.validate_snapshots(&[')
        index.extend(f'        "{name}",' for name in sorted(names))
        index.append('    ]);')
    index.append('}')
    (directory / 'mod.rs').write_text('\n'.join(index) + '\n')


if __name__ == '__main__':
    main()
