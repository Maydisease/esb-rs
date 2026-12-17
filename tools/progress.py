#!/usr/bin/env python3
"""Reports how much of the Go code has been ported, by lines of Go.

The measure is the number of lines of non-test Go code in the files that have
been ported, out of all non-test Go code in the reference. It's a rough guide:
a ported file counts in full once its Rust version passes its tests, and
nothing here accounts for Go tests and snapshots that still have to be ported
or for end-to-end work once all packages exist.

Update "PORTED" below when a file is finished, then run this after every
completed task and report the result.

Usage: python3 tools/progress.py
"""
import os

ROOT = os.path.join(os.path.dirname(os.path.dirname(os.path.abspath(__file__))), 'reference', 'esbuild')

# Go package directory -> "all", or a map of file name -> fraction ported
PORTED = {
    'internal/logger': 'all',
    'internal/helpers': 'all',
    'internal/ast': 'all',
    'internal/compat': 'all',
    'internal/css_lexer': 'all',
    'internal/js_lexer': 'all',
    'internal/fs': 'all',
    'internal/test': 'all',
    'internal/css_ast': 'all',
    'internal/js_ast': 'all',
    'internal/config': 'all',
    'internal/sourcemap': 'all',
    'internal/renamer': 'all',
    'internal/css_printer': 'all',
    'internal/js_printer': 'all',
    'internal/css_parser': 'all',
    'internal/api_helpers': 'all',
    # js_parser.go: lines 1-16597, newParser, ParseDefineExpr and whyESModule (16,770 of 18,846 lines)
    # ts_parser.go: lines 1-1821 (1,821 of 2,086 lines)
    'internal/js_parser': {
        'json_parser.go': 1.0,
        'sourcemap_parser.go': 1.0,
        'global_name_parser.go': 1.0,
        'js_parser.go': 0.89,
        'ts_parser.go': 0.873,
    },
    # cache_fs.go (52/52), cache.go (115/115), cache_ast.go CSSCache+JSONCache (137/190); JSCache awaits js_parser::parse
    'internal/cache': {'cache_fs.go': 1.0, 'cache.go': 1.0, 'cache_ast.go': 0.72},
    # dataurl.go, tsconfig_json.go, package_json.go complete; yarnpnp.go without tryToExtractYarnPnPDataFromJS (654/684)
    'internal/resolver': {
        'dataurl.go': 1.0,
        'tsconfig_json.go': 1.0,
        'package_json.go': 1.0,
        'yarnpnp.go': 0.956,
    },
    'cmd/esbuild': {'stdio_protocol.go': 1.0, 'version.go': 1.0},
    # api.go: the types; the functions at the end need api_impl.go
    # api_impl.go: lines 1-900, 1201-1253 and 2216-2591 (1,329 of 2,591 lines)
    'pkg/api': {'api.go': 0.9, 'api_js_table.go': 1.0, 'favicon.go': 1.0, 'api_impl.go': 0.51},
    # cli.go without Run; cli_impl.go without runImpl and serveImpl (1,304 of 1,594 lines)
    'pkg/cli': {'cli.go': 0.8, 'cli_impl.go': 0.82, 'mangle_cache.go': 1.0, 'cli_js_table.go': 1.0},
    'internal/xxhash': 'all',
    'internal/runtime': 'all',
    'internal/cli_helpers': 'all',
    'internal/graph': 'all',
}


def go_files(package):
    directory = os.path.join(ROOT, package)
    for name in sorted(os.listdir(directory)):
        if name.endswith('.go') and not name.endswith('_test.go'):
            with open(os.path.join(directory, name), encoding='utf-8') as f:
                yield name, sum(1 for _ in f)


def packages():
    for top in ['internal', 'pkg', 'cmd']:
        for directory, _, files in os.walk(os.path.join(ROOT, top)):
            if 'zz_' in directory or 'snapshots' in directory:
                continue
            if any(name.endswith('.go') and not name.endswith('_test.go') for name in files):
                yield os.path.relpath(directory, ROOT)


def main():
    rows = []
    for package in sorted(packages()):
        files = dict(go_files(package))
        total = sum(files.values())
        spec = PORTED.get(package)
        if spec == 'all':
            done = total
        elif spec:
            done = sum(lines * spec.get(name, spec.get('*', 0.0)) for name, lines in files.items())
            unknown = set(spec) - set(files) - {'*'}
            assert not unknown, '%s: no such file: %s' % (package, sorted(unknown))
        else:
            done = 0
        rows.append((package, total, done))
    unknown = set(PORTED) - {package for package, _, _ in rows}
    assert not unknown, 'no such package: %s' % sorted(unknown)

    total = sum(row[1] for row in rows)
    done = sum(row[2] for row in rows)
    print('%-28s %8s %8s %6s' % ('Go package', 'lines', 'ported', ''))
    for package, lines, ported in sorted(rows, key=lambda row: -row[1]):
        print('%-28s %8d %8d %5.0f%%' % (package, lines, ported, 100 * ported / lines if lines else 0))
    print('%-28s %8d %8d %5.1f%%' % ('total', total, done, 100 * done / total))
    print('remaining: %.1f%% (%d lines of Go)' % (100 - 100 * done / total, total - done))


if __name__ == '__main__':
    main()
