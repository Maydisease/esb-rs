// Writes golden data for the Rust port of "pkg/cli" by running the real Go
// implementation on exhaustive hand-written cases and thousands of generated
// argument lists and mangle cache files.
package cli

import (
	"bufio"
	"bytes"
	"encoding/hex"
	"errors"
	"fmt"
	"io"
	"os"
	"sort"
	"strconv"
	"strings"
	"testing"

	"github.com/evanw/esbuild/internal/cli_helpers"
	"github.com/evanw/esbuild/internal/fs"
	"github.com/evanw/esbuild/pkg/api"
)

type oracleRng struct{ state uint64 }

func (r *oracleRng) next() uint64 {
	r.state ^= r.state << 13
	r.state ^= r.state >> 7
	r.state ^= r.state << 17
	return r.state
}

func (r *oracleRng) intn(n int) int { return int(r.next() % uint64(n)) }

func (r *oracleRng) pick(items []string) string { return items[r.intn(len(items))] }

var oracleOut *bufio.Writer

func oh(s string) string { return hex.EncodeToString([]byte(s)) }

func oemit(fields ...string) {
	oracleOut.WriteString(strings.Join(fields, "\t"))
	oracleOut.WriteByte('\n')
}

func encodeArgs(args []string) string {
	if len(args) == 0 {
		return "0"
	}
	parts := make([]string, len(args))
	for i, a := range args {
		parts[i] = oh(a)
	}
	return strconv.Itoa(len(args)) + ":" + strings.Join(parts, ",")
}

func formatStringSlice(s []string) string {
	parts := make([]string, len(s))
	for i, v := range s {
		parts[i] = strconv.Quote(v)
	}
	return "[" + strings.Join(parts, ",") + "]"
}

func formatStringMap(m map[string]string) string {
	keys := make([]string, 0, len(m))
	for k := range m {
		keys = append(keys, k)
	}
	sort.Strings(keys)
	parts := make([]string, len(keys))
	for i, k := range keys {
		parts[i] = strconv.Quote(k) + ":" + strconv.Quote(m[k])
	}
	return "{" + strings.Join(parts, ",") + "}"
}

func formatBoolMap(m map[string]bool) string {
	keys := make([]string, 0, len(m))
	for k := range m {
		keys = append(keys, k)
	}
	sort.Strings(keys)
	parts := make([]string, len(keys))
	for i, k := range keys {
		parts[i] = strconv.Quote(k) + ":" + strconv.FormatBool(m[k])
	}
	return "{" + strings.Join(parts, ",") + "}"
}

func formatLogLevelMap(m map[string]api.LogLevel) string {
	keys := make([]string, 0, len(m))
	for k := range m {
		keys = append(keys, k)
	}
	sort.Strings(keys)
	parts := make([]string, len(keys))
	for i, k := range keys {
		parts[i] = strconv.Quote(k) + ":" + strconv.Itoa(int(m[k]))
	}
	return "{" + strings.Join(parts, ",") + "}"
}

func formatLoaderMap(m map[string]api.Loader) string {
	keys := make([]string, 0, len(m))
	for k := range m {
		keys = append(keys, k)
	}
	sort.Strings(keys)
	parts := make([]string, len(keys))
	for i, k := range keys {
		parts[i] = strconv.Quote(k) + ":" + strconv.Itoa(int(m[k]))
	}
	return "{" + strings.Join(parts, ",") + "}"
}

func formatEngines(engines []api.Engine) string {
	parts := make([]string, len(engines))
	for i, e := range engines {
		parts[i] = fmt.Sprintf("%d:%s", int(e.Name), strconv.Quote(e.Version))
	}
	return "[" + strings.Join(parts, ",") + "]"
}

func formatEntryPointsAdvanced(eps []api.EntryPoint) string {
	parts := make([]string, len(eps))
	for i, e := range eps {
		parts[i] = strconv.Quote(e.OutputPath) + "=" + strconv.Quote(e.InputPath)
	}
	return "[" + strings.Join(parts, ",") + "]"
}

func formatBuildOptions(o *api.BuildOptions) string {
	var parts []string
	add := func(k, v string) { parts = append(parts, k+"="+v) }
	if o.Color != 0 {
		add("color", strconv.Itoa(int(o.Color)))
	}
	if o.LogLevel != 0 {
		add("log_level", strconv.Itoa(int(o.LogLevel)))
	}
	if o.LogStyle != 0 {
		add("log_style", strconv.Itoa(int(o.LogStyle)))
	}
	if o.LogLimit != 0 {
		add("log_limit", strconv.Itoa(o.LogLimit))
	}
	if len(o.LogOverride) != 0 {
		add("log_override", formatLogLevelMap(o.LogOverride))
	}
	if o.AbsPaths != 0 {
		add("abs_paths", strconv.Itoa(int(o.AbsPaths)))
	}
	if o.Sourcemap != 0 {
		add("sourcemap", strconv.Itoa(int(o.Sourcemap)))
	}
	if o.SourceRoot != "" {
		add("source_root", strconv.Quote(o.SourceRoot))
	}
	if o.SourcesContent != 0 {
		add("sources_content", strconv.Itoa(int(o.SourcesContent)))
	}
	if o.Target != 0 {
		add("target", strconv.Itoa(int(o.Target)))
	}
	if len(o.Engines) != 0 {
		add("engines", formatEngines(o.Engines))
	}
	if len(o.Supported) != 0 {
		add("supported", formatBoolMap(o.Supported))
	}
	if o.MangleProps != "" {
		add("mangle_props", strconv.Quote(o.MangleProps))
	}
	if o.ReserveProps != "" {
		add("reserve_props", strconv.Quote(o.ReserveProps))
	}
	if o.MangleQuoted != 0 {
		add("mangle_quoted", strconv.Itoa(int(o.MangleQuoted)))
	}
	if o.MangleCache != nil {
		add("mangle_cache", "some")
	}
	if o.Drop != 0 {
		add("drop", strconv.Itoa(int(o.Drop)))
	}
	if len(o.DropLabels) != 0 {
		add("drop_labels", formatStringSlice(o.DropLabels))
	}
	if o.MinifyWhitespace {
		add("minify_whitespace", "true")
	}
	if o.MinifyIdentifiers {
		add("minify_identifiers", "true")
	}
	if o.MinifySyntax {
		add("minify_syntax", "true")
	}
	if o.LineLimit != 0 {
		add("line_limit", strconv.Itoa(o.LineLimit))
	}
	if o.Charset != 0 {
		add("charset", strconv.Itoa(int(o.Charset)))
	}
	if o.TreeShaking != 0 {
		add("tree_shaking", strconv.Itoa(int(o.TreeShaking)))
	}
	if o.IgnoreAnnotations {
		add("ignore_annotations", "true")
	}
	if o.LegalComments != 0 {
		add("legal_comments", strconv.Itoa(int(o.LegalComments)))
	}
	if o.JSX != 0 {
		add("jsx", strconv.Itoa(int(o.JSX)))
	}
	if o.JSXFactory != "" {
		add("jsx_factory", strconv.Quote(o.JSXFactory))
	}
	if o.JSXFragment != "" {
		add("jsx_fragment", strconv.Quote(o.JSXFragment))
	}
	if o.JSXImportSource != "" {
		add("jsx_import_source", strconv.Quote(o.JSXImportSource))
	}
	if o.JSXDev {
		add("jsx_dev", "true")
	}
	if o.JSXSideEffects {
		add("jsx_side_effects", "true")
	}
	if len(o.Define) != 0 {
		add("define", formatStringMap(o.Define))
	}
	if len(o.Pure) != 0 {
		add("pure", formatStringSlice(o.Pure))
	}
	if o.KeepNames {
		add("keep_names", "true")
	}
	if o.GlobalName != "" {
		add("global_name", strconv.Quote(o.GlobalName))
	}
	if o.Bundle {
		add("bundle", "true")
	}
	if o.PreserveSymlinks {
		add("preserve_symlinks", "true")
	}
	if o.Splitting {
		add("splitting", "true")
	}
	if o.Outfile != "" {
		add("outfile", strconv.Quote(o.Outfile))
	}
	if o.Metafile {
		add("metafile", "true")
	}
	if o.Outdir != "" {
		add("outdir", strconv.Quote(o.Outdir))
	}
	if o.Outbase != "" {
		add("outbase", strconv.Quote(o.Outbase))
	}
	if o.AbsWorkingDir != "" {
		add("abs_working_dir", strconv.Quote(o.AbsWorkingDir))
	}
	if o.Platform != 0 {
		add("platform", strconv.Itoa(int(o.Platform)))
	}
	if o.Format != 0 {
		add("format", strconv.Itoa(int(o.Format)))
	}
	if len(o.External) != 0 {
		add("external", formatStringSlice(o.External))
	}
	if o.Packages != 0 {
		add("packages", strconv.Itoa(int(o.Packages)))
	}
	if len(o.Alias) != 0 {
		add("alias", formatStringMap(o.Alias))
	}
	if o.MainFields != nil {
		add("main_fields", formatStringSlice(o.MainFields))
	}
	if o.Conditions != nil {
		add("conditions", formatStringSlice(o.Conditions))
	}
	if len(o.Loader) != 0 {
		add("loader", formatLoaderMap(o.Loader))
	}
	if o.ResolveExtensions != nil {
		add("resolve_extensions", formatStringSlice(o.ResolveExtensions))
	}
	if o.Tsconfig != "" {
		add("tsconfig", strconv.Quote(o.Tsconfig))
	}
	if o.TsconfigRaw != "" {
		add("tsconfig_raw", strconv.Quote(o.TsconfigRaw))
	}
	if len(o.OutExtension) != 0 {
		add("out_extension", formatStringMap(o.OutExtension))
	}
	if o.PublicPath != "" {
		add("public_path", strconv.Quote(o.PublicPath))
	}
	if len(o.Inject) != 0 {
		add("inject", formatStringSlice(o.Inject))
	}
	if len(o.Banner) != 0 {
		add("banner", formatStringMap(o.Banner))
	}
	if len(o.Footer) != 0 {
		add("footer", formatStringMap(o.Footer))
	}
	if len(o.NodePaths) != 0 {
		add("node_paths", formatStringSlice(o.NodePaths))
	}
	if o.EntryNames != "" {
		add("entry_names", strconv.Quote(o.EntryNames))
	}
	if o.ChunkNames != "" {
		add("chunk_names", strconv.Quote(o.ChunkNames))
	}
	if o.AssetNames != "" {
		add("asset_names", strconv.Quote(o.AssetNames))
	}
	if len(o.EntryPoints) != 0 {
		add("entry_points", formatStringSlice(o.EntryPoints))
	}
	if len(o.EntryPointsAdvanced) != 0 {
		add("entry_points_advanced", formatEntryPointsAdvanced(o.EntryPointsAdvanced))
	}
	if o.Stdin != nil {
		add("stdin", fmt.Sprintf("{contents:%s,resolve_dir:%s,sourcefile:%s,loader:%d}",
			strconv.Quote(o.Stdin.Contents),
			strconv.Quote(o.Stdin.ResolveDir),
			strconv.Quote(o.Stdin.Sourcefile),
			int(o.Stdin.Loader)))
	}
	if o.Write {
		add("write", "true")
	}
	if o.AllowOverwrite {
		add("allow_overwrite", "true")
	}
	if len(o.Plugins) != 0 {
		names := make([]string, len(o.Plugins))
		for i, p := range o.Plugins {
			names[i] = p.Name
		}
		add("plugins", formatStringSlice(names))
	}
	return strings.Join(parts, ";")
}

func formatTransformOptions(o *api.TransformOptions) string {
	var parts []string
	add := func(k, v string) { parts = append(parts, k+"="+v) }
	if o.Color != 0 {
		add("color", strconv.Itoa(int(o.Color)))
	}
	if o.LogLevel != 0 {
		add("log_level", strconv.Itoa(int(o.LogLevel)))
	}
	if o.LogStyle != 0 {
		add("log_style", strconv.Itoa(int(o.LogStyle)))
	}
	if o.LogLimit != 0 {
		add("log_limit", strconv.Itoa(o.LogLimit))
	}
	if len(o.LogOverride) != 0 {
		add("log_override", formatLogLevelMap(o.LogOverride))
	}
	if o.AbsPaths != 0 {
		add("abs_paths", strconv.Itoa(int(o.AbsPaths)))
	}
	if o.Sourcemap != 0 {
		add("sourcemap", strconv.Itoa(int(o.Sourcemap)))
	}
	if o.SourceRoot != "" {
		add("source_root", strconv.Quote(o.SourceRoot))
	}
	if o.SourcesContent != 0 {
		add("sources_content", strconv.Itoa(int(o.SourcesContent)))
	}
	if o.Target != 0 {
		add("target", strconv.Itoa(int(o.Target)))
	}
	if len(o.Engines) != 0 {
		add("engines", formatEngines(o.Engines))
	}
	if len(o.Supported) != 0 {
		add("supported", formatBoolMap(o.Supported))
	}
	if o.Platform != 0 {
		add("platform", strconv.Itoa(int(o.Platform)))
	}
	if o.Format != 0 {
		add("format", strconv.Itoa(int(o.Format)))
	}
	if o.GlobalName != "" {
		add("global_name", strconv.Quote(o.GlobalName))
	}
	if o.MangleProps != "" {
		add("mangle_props", strconv.Quote(o.MangleProps))
	}
	if o.ReserveProps != "" {
		add("reserve_props", strconv.Quote(o.ReserveProps))
	}
	if o.MangleQuoted != 0 {
		add("mangle_quoted", strconv.Itoa(int(o.MangleQuoted)))
	}
	if o.MangleCache != nil {
		add("mangle_cache", "some")
	}
	if o.Drop != 0 {
		add("drop", strconv.Itoa(int(o.Drop)))
	}
	if len(o.DropLabels) != 0 {
		add("drop_labels", formatStringSlice(o.DropLabels))
	}
	if o.MinifyWhitespace {
		add("minify_whitespace", "true")
	}
	if o.MinifyIdentifiers {
		add("minify_identifiers", "true")
	}
	if o.MinifySyntax {
		add("minify_syntax", "true")
	}
	if o.LineLimit != 0 {
		add("line_limit", strconv.Itoa(o.LineLimit))
	}
	if o.Charset != 0 {
		add("charset", strconv.Itoa(int(o.Charset)))
	}
	if o.TreeShaking != 0 {
		add("tree_shaking", strconv.Itoa(int(o.TreeShaking)))
	}
	if o.IgnoreAnnotations {
		add("ignore_annotations", "true")
	}
	if o.LegalComments != 0 {
		add("legal_comments", strconv.Itoa(int(o.LegalComments)))
	}
	if o.JSX != 0 {
		add("jsx", strconv.Itoa(int(o.JSX)))
	}
	if o.JSXFactory != "" {
		add("jsx_factory", strconv.Quote(o.JSXFactory))
	}
	if o.JSXFragment != "" {
		add("jsx_fragment", strconv.Quote(o.JSXFragment))
	}
	if o.JSXImportSource != "" {
		add("jsx_import_source", strconv.Quote(o.JSXImportSource))
	}
	if o.JSXDev {
		add("jsx_dev", "true")
	}
	if o.JSXSideEffects {
		add("jsx_side_effects", "true")
	}
	if o.TsconfigRaw != "" {
		add("tsconfig_raw", strconv.Quote(o.TsconfigRaw))
	}
	if o.Banner != "" {
		add("banner", strconv.Quote(o.Banner))
	}
	if o.Footer != "" {
		add("footer", strconv.Quote(o.Footer))
	}
	if len(o.Define) != 0 {
		add("define", formatStringMap(o.Define))
	}
	if len(o.Pure) != 0 {
		add("pure", formatStringSlice(o.Pure))
	}
	if o.KeepNames {
		add("keep_names", "true")
	}
	if o.Sourcefile != "" {
		add("sourcefile", strconv.Quote(o.Sourcefile))
	}
	if o.Loader != 0 {
		add("loader", strconv.Itoa(int(o.Loader)))
	}
	return strings.Join(parts, ";")
}

func formatExtras(e parseOptionsExtras) string {
	var parts []string
	if e.watch {
		parts = append(parts, "watch=true")
	}
	if e.watchDelay != 0 {
		parts = append(parts, "watch_delay="+strconv.Itoa(e.watchDelay))
	}
	if e.metafile != nil {
		parts = append(parts, "metafile="+strconv.Quote(*e.metafile))
	}
	if e.mangleCache != nil {
		parts = append(parts, "mangle_cache="+strconv.Quote(*e.mangleCache))
	}
	return strings.Join(parts, ";")
}

func formatServeOptions(o api.ServeOptions) string {
	var parts []string
	add := func(k, v string) { parts = append(parts, k+"="+v) }
	if o.Port != 0 {
		add("port", strconv.Itoa(o.Port))
	}
	if o.Host != "" {
		add("host", strconv.Quote(o.Host))
	}
	if o.Servedir != "" {
		add("servedir", strconv.Quote(o.Servedir))
	}
	if o.Keyfile != "" {
		add("keyfile", strconv.Quote(o.Keyfile))
	}
	if o.Certfile != "" {
		add("certfile", strconv.Quote(o.Certfile))
	}
	if o.Fallback != "" {
		add("fallback", strconv.Quote(o.Fallback))
	}
	if len(o.CORS.Origin) != 0 {
		add("cors_origin", formatStringSlice(o.CORS.Origin))
	}
	return strings.Join(parts, ";")
}

func formatMangleCache(mc map[string]interface{}, order []string) string {
	if mc == nil {
		return "nil"
	}
	keys := make([]string, 0, len(mc))
	for k := range mc {
		keys = append(keys, k)
	}
	sort.Strings(keys)
	entries := make([]string, len(keys))
	for i, k := range keys {
		if v, ok := mc[k].(string); ok {
			entries[i] = strconv.Quote(k) + "=" + strconv.Quote(v)
		} else {
			entries[i] = strconv.Quote(k) + "=false"
		}
	}
	return "{" + strings.Join(entries, ",") + "}|" + formatStringSlice(order)
}

func emitBuildExternal(args []string) {
	opts, err := ParseBuildOptions(args)
	if err != nil {
		oemit("build_ext", encodeArgs(args), "err", oh(err.Error()))
	} else {
		oemit("build_ext", encodeArgs(args), "ok", oh(formatBuildOptions(&opts)))
	}
}

func emitTransformExternal(args []string) {
	opts, err := ParseTransformOptions(args)
	if err != nil {
		oemit("transform_ext", encodeArgs(args), "err", oh(err.Error()))
	} else {
		oemit("transform_ext", encodeArgs(args), "ok", oh(formatTransformOptions(&opts)))
	}
}

func emitImpl(isBuild bool, kind parseOptionsKind, args []string) {
	mode := "t"
	if isBuild {
		mode = "b"
	}
	kindStr := "int"
	if kind == kindExternal {
		kindStr = "ext"
	}
	var extras parseOptionsExtras
	var err *cli_helpers.ErrorWithNote
	var out string
	if isBuild {
		opts := newBuildOptions()
		extras, err = parseOptionsImpl(args, &opts, nil, kind)
		if err == nil {
			out = formatBuildOptions(&opts)
		}
	} else {
		opts := newTransformOptions()
		extras, err = parseOptionsImpl(args, nil, &opts, kind)
		if err == nil {
			out = formatTransformOptions(&opts)
		}
	}
	if err != nil {
		oemit("impl", mode, kindStr, encodeArgs(args), "err", oh(err.Text), oh(err.Note))
	} else {
		oemit("impl", mode, kindStr, encodeArgs(args), "ok", oh(out), oh(formatExtras(extras)))
	}
}

func emitRun(args []string) {
	b, t, extras, err := parseOptionsForRun(args)
	switch {
	case err != nil:
		oemit("run", encodeArgs(args), "err", oh(err.Text), oh(err.Note))
	case b != nil:
		oemit("run", encodeArgs(args), "build", oh(formatBuildOptions(b)), oh(formatExtras(extras)))
	default:
		oemit("run", encodeArgs(args), "transform", oh(formatTransformOptions(t)), oh(formatExtras(extras)))
	}
}

func emitAnalyze(args []string) {
	cp := append([]string{}, args...)
	filtered, mode := filterAnalyzeFlags(cp)
	oemit("analyze", encodeArgs(args), strconv.Itoa(int(mode)), encodeArgs(filtered))
}

func emitServe(args []string) {
	opts, rem, err := ParseServeOptions(args)
	if err != nil {
		oemit("serve", encodeArgs(args), "err", oh(err.Error()))
	} else {
		oemit("serve", encodeArgs(args), "ok", oh(formatServeOptions(opts)), encodeArgs(rem))
	}
}

// A thin wrapper around MockFS that returns a deterministic non-ENOENT error
// for paths ending in "/read-error.json" so we can test the ReadFile error path
// identically across platforms.
type errorMockFS struct {
	fs.FS
}

func (e errorMockFS) ReadFile(path string) (string, error, error) {
	if strings.HasSuffix(path, "/read-error.json") || strings.HasSuffix(path, "\\read-error.json") {
		err := errors.New("permission denied")
		return "", err, err
	}
	return e.FS.ReadFile(path)
}

func captureStderr(fn func()) string {
	orig := os.Stderr
	r, w, err := os.Pipe()
	if err != nil {
		panic(err)
	}
	os.Stderr = w
	done := make(chan string, 1)
	go func() {
		var buf bytes.Buffer
		_, _ = io.Copy(&buf, r)
		done <- buf.String()
	}()
	fn()
	_ = w.Close()
	os.Stderr = orig
	out := <-done
	_ = r.Close()
	return out
}

func TestZZOracle(t *testing.T) {
	file, err := os.Create(os.Getenv("ORACLE_OUT"))
	if err != nil {
		t.Fatal(err)
	}
	defer file.Close()
	oracleOut = bufio.NewWriter(file)
	defer oracleOut.Flush()
	r := &oracleRng{state: 0x9E3779B97F4A7C15}

	// 1. Empty args in all modes
	emitBuildExternal([]string{})
	emitTransformExternal([]string{})
	emitImpl(true, kindInternal, []string{})
	emitImpl(false, kindInternal, []string{})
	emitRun([]string{})
	emitServe([]string{})
	emitAnalyze([]string{})

	// 2. Every flag in parseOptionsImpl: valid forms, invalid forms, wrong mode,
	// internal vs external, repeated flags, and boundary values.
	singleFlags := []string{
		// Boolean flags (build-only and shared)
		"--bundle", "--bundle=true", "--bundle=false", "--bundle=", "--bundle=1", "--bundle=TRUE", "--bundle=yes", "--bundle=foo=bar",
		"--preserve-symlinks", "--preserve-symlinks=true", "--preserve-symlinks=false", "--preserve-symlinks=invalid",
		"--splitting", "--splitting=true", "--splitting=false", "--splitting=no",
		"--allow-overwrite", "--allow-overwrite=true", "--allow-overwrite=false", "--allow-overwrite=2",
		"--watch", "--watch=true", "--watch=false", "--watch=forever",
		"--watch-delay=0", "--watch-delay=1", "--watch-delay=-1", "--watch-delay=+5", "--watch-delay=-0",
		"--watch-delay=2147483647", "--watch-delay=-2147483648",
		"--watch-delay=9223372036854775807", "--watch-delay=-9223372036854775808",
		"--watch-delay=9223372036854775808", "--watch-delay=", "--watch-delay=abc", "--watch-delay= 1", "--watch-delay=1 ",
		"--minify", "--minify=true", "--minify=false", "--minify=bad",
		"--minify-syntax", "--minify-syntax=true", "--minify-syntax=false", "--minify-syntax=x",
		"--minify-whitespace", "--minify-whitespace=true", "--minify-whitespace=false", "--minify-whitespace=x",
		"--minify-identifiers", "--minify-identifiers=true", "--minify-identifiers=false", "--minify-identifiers=x",
		"--mangle-quoted", "--mangle-quoted=true", "--mangle-quoted=false", "--mangle-quoted=maybe",
		"--mangle-props=_$", "--mangle-props=", "--mangle-props=^[a-z]+$",
		"--reserve-props=^__$", "--reserve-props=",
		"--mangle-cache=cache.json", "--mangle-cache=",
		// Drop and drop-labels
		"--drop:console", "--drop:debugger", "--drop:", "--drop:alert", "--drop:CONSOLE",
		"--drop-labels=", "--drop-labels=DEV", "--drop-labels=DEV,TEST,PROD", "--drop-labels=a,,b",
		// Legal comments
		"--legal-comments=none", "--legal-comments=inline", "--legal-comments=eof",
		"--legal-comments=linked", "--legal-comments=external", "--legal-comments=", "--legal-comments=bad",
		// Charset
		"--charset=ascii", "--charset=utf8", "--charset=", "--charset=utf-8", "--charset=ASCII",
		// Tree shaking, ignore-annotations, keep-names
		"--tree-shaking", "--tree-shaking=true", "--tree-shaking=false", "--tree-shaking=bad",
		"--ignore-annotations", "--ignore-annotations=true", "--ignore-annotations=false", "--ignore-annotations=bad",
		"--keep-names", "--keep-names=true", "--keep-names=false", "--keep-names=bad",
		// Sourcemap, source-root, sources-content, sourcefile
		"--sourcemap", "--sourcemap=linked", "--sourcemap=inline", "--sourcemap=external", "--sourcemap=both",
		"--sourcemap=", "--sourcemap=true", "--sourcemap=false", "--sourcemap=none",
		"--source-root=https://example.com/", "--source-root=",
		"--sources-content", "--sources-content=true", "--sources-content=false", "--sources-content=bad",
		"--sourcefile=app.tsx", "--sourcefile=",
		// Build-only lists and strings
		"--resolve-extensions=.ts,.tsx,.js", "--resolve-extensions=", "--resolve-extensions=.a,,.b",
		"--main-fields=browser,module,main", "--main-fields=",
		"--conditions=custom,dev", "--conditions=",
		"--public-path=https://cdn.example.com/", "--public-path=",
		"--global-name=My.Global", "--global-name=",
		// Metafile (external vs internal)
		"--metafile", "--metafile=meta.json", "--metafile=", "--metafile=true",
		// Output paths and tsconfig
		"--outfile=out.js", "--outfile=",
		"--outdir=dist", "--outdir=",
		"--outbase=src", "--outbase=",
		"--tsconfig=tsconfig.json", "--tsconfig=",
		"--tsconfig-raw={\"compilerOptions\":{}}", "--tsconfig-raw=",
		"--entry-names=[dir]/[name]-[hash]", "--entry-names=",
		"--chunk-names=chunks/[name]-[hash]", "--chunk-names=",
		"--asset-names=assets/[name]-[hash]", "--asset-names=",
		// Define, log-override, abs-paths, supported, pure
		"--define:DEBUG=true", "--define:A=B=C", "--define:=val", "--define:KEY=", "--define:NOEQUALS", "--define:",
		"--log-override:css-syntax-error=error", "--log-override:a=verbose", "--log-override:a=debug",
		"--log-override:a=info", "--log-override:a=warning", "--log-override:a=silent",
		"--log-override:a=bad", "--log-override:a=", "--log-override:noequals", "--log-override:",
		"--abs-paths=", "--abs-paths=code", "--abs-paths=log", "--abs-paths=metafile",
		"--abs-paths=code,log,metafile", "--abs-paths=code,bad", "--abs-paths=code,",
		"--supported:arrow=true", "--supported:arrow=false", "--supported:arrow=bad",
		"--supported:arrow=a=b", "--supported:noequals", "--supported:", "--supported:=true",
		"--pure:console.log", "--pure:", "--pure:a.b.c",
		// Loaders
		"--loader:.js=jsx", "--loader:.png=file", "--loader:.txt=copy", "--loader:.a=base64",
		"--loader:.b=binary", "--loader:.c=css", "--loader:.d=dataurl", "--loader:.e=default",
		"--loader:.f=empty", "--loader:.g=global-css", "--loader:.h=js", "--loader:.i=json",
		"--loader:.j=local-css", "--loader:.k=text", "--loader:.l=ts", "--loader:.m=tsx",
		"--loader:.x=invalid", "--loader:.x=", "--loader:noequals", "--loader:",
		"--loader=js", "--loader=jsx", "--loader=ts", "--loader=tsx", "--loader=css",
		"--loader=json", "--loader=text", "--loader=base64", "--loader=binary", "--loader=dataurl",
		"--loader=empty", "--loader=default", "--loader=global-css", "--loader=local-css",
		"--loader=file", "--loader=copy", "--loader=invalid", "--loader=",
		// Targets
		"--target=", "--target=esnext", "--target=es5", "--target=es6", "--target=es2015",
		"--target=es2016", "--target=es2017", "--target=es2018", "--target=es2019",
		"--target=es2020", "--target=es2021", "--target=es2022", "--target=es2023",
		"--target=es2024", "--target=es2025", "--target=es2026",
		"--target=ES2020", "--target=EsNext", "--target=ES6",
		"--target=chrome58,deno1,edge16,firefox57,hermes0.7,ie11,ios11,node12,opera45,rhino1.7,safari11",
		"--target=chrome", "--target=deno", "--target=edge", "--target=firefox", "--target=hermes",
		"--target=ie", "--target=ios", "--target=node", "--target=opera", "--target=rhino", "--target=safari",
		"--target=Chrome90", "--target=es4", "--target=es2027", "--target=es2020,", "--target=,es2020",
		"--target=es2020,chrome90,es2022,node18.1.0",
		"--target=e\u017f5", "--target=\u03a3", "--target=foo\nbar",
		// Out extension, platform, format, packages, external, inject, alias
		"--out-extension:.js=.mjs", "--out-extension:.css=.min.css", "--out-extension:noequals", "--out-extension:",
		"--platform=browser", "--platform=node", "--platform=neutral", "--platform=", "--platform=deno",
		"--format=iife", "--format=cjs", "--format=esm", "--format=", "--format=umd",
		"--packages=bundle", "--packages=external", "--packages=", "--packages=all",
		"--external:react", "--external:*.png", "--external:",
		"--inject:./polyfill.js", "--inject:",
		"--alias:old=new", "--alias:a=b=c", "--alias:noequals", "--alias:",
		// JSX
		"--jsx=transform", "--jsx=preserve", "--jsx=automatic", "--jsx=", "--jsx=react",
		"--jsx-factory=h", "--jsx-factory=",
		"--jsx-fragment=Fragment", "--jsx-fragment=",
		"--jsx-import-source=preact", "--jsx-import-source=",
		"--jsx-dev", "--jsx-dev=true", "--jsx-dev=false", "--jsx-dev=bad",
		"--jsx-side-effects", "--jsx-side-effects=true", "--jsx-side-effects=false", "--jsx-side-effects=bad",
		// Banner & footer (build colon vs transform equals)
		"--banner=/*top*/", "--banner=",
		"--footer=/*bot*/", "--footer=",
		"--banner:js=/*js*/", "--banner:css=/*css*/", "--banner:noequals", "--banner:",
		"--footer:js=/*js*/", "--footer:css=/*css*/", "--footer:noequals", "--footer:",
		// Log limit, line limit, color, log-level, log-style
		"--log-limit=0", "--log-limit=1", "--log-limit=-1", "--log-limit=+0", "--log-limit=-0",
		"--log-limit=100", "--log-limit=9223372036854775807", "--log-limit=9223372036854775808",
		"--log-limit=", "--log-limit=abc", "--log-limit=1.5",
		"--line-limit=0", "--line-limit=1", "--line-limit=-1", "--line-limit=+0", "--line-limit=-0",
		"--line-limit=80", "--line-limit=9223372036854775807", "--line-limit=9223372036854775808",
		"--line-limit=", "--line-limit=abc",
		"--color", "--color=true", "--color=false", "--color=always", "--color=",
		"--log-level=verbose", "--log-level=debug", "--log-level=info", "--log-level=warning",
		"--log-level=error", "--log-level=silent", "--log-level=", "--log-level=warn",
		"--log-style=default", "--log-style=clang", "--log-style=visualstudio", "--log-style=", "--log-style=gcc",
		// Single quote error
		"'--bundle", "'--minify=true", "'--unknown'", "'not-a-flag", "'",
		// Entry points (normal and advanced)
		"index.js", "out=in.js", "=in.js", "out=", "a=b=c", "",
		// Serve flags passed to build/transform (wrong mode)
		"--serve", "--serve=8000", "--servedir=www", "--keyfile=k", "--certfile=c", "--serve-fallback=index.html", "--cors-origin=*",
		// Analyze flags passed directly to parseOptionsImpl
		"--analyze", "--analyze=verbose",
		// Helpful error hints: -o, -v, double dash wrong separator, single dash bare/equals/colon
		"-o", "-v", "-o=out.js", "-v=1", "-", "--", "---", "-unknown", "--unknown",
		"-allow-overwrite", "-bundle", "-ignore-annotations", "-jsx-dev", "-jsx-side-effects",
		"-keep-names", "-minify-identifiers", "-minify-syntax", "-minify-whitespace", "-minify",
		"-preserve-symlinks", "-sourcemap", "-splitting", "-watch",
		// Flags NOT in bare map with single dash
		"-color", "-tree-shaking", "-mangle-quoted", "-sources-content", "-metafile",
		// Double-dash colon flags written with '='
		"--alias=a:b", "--banner=js=hi", "--define=A=1", "--drop=console", "--external=react",
		"--footer=js=bye", "--inject=p.js", "--loader=.js=jsx", "--log-override=a=error",
		"--out-extension=.js=.mjs", "--pure=foo", "--supported=arrow=false",
		// Double-dash equals flags written with ':'
		"--abs-paths:code", "--allow-overwrite:true", "--asset-names:a", "--banner:a=b", "--bundle:true",
		"--certfile:c", "--charset:utf8", "--chunk-names:c", "--color:true", "--conditions:dev",
		"--cors-origin:*", "--drop-labels:DEV", "--entry-names:e", "--footer:a=b", "--format:esm",
		"--global-name:G", "--ignore-annotations:true", "--jsx-factory:h", "--jsx-fragment:F",
		"--jsx-import-source:p", "--jsx:automatic", "--keep-names:true", "--keyfile:k",
		"--legal-comments:none", "--loader:js", "--log-level:info", "--log-limit:5",
		"--main-fields:main", "--mangle-cache:c.json", "--mangle-props:_", "--mangle-quoted:true",
		"--metafile:m.json", "--minify-identifiers:true", "--minify-syntax:true", "--minify-whitespace:true",
		"--minify:true", "--outbase:src", "--outdir:dist", "--outfile:out.js", "--packages:external",
		"--platform:node", "--preserve-symlinks:true", "--public-path:/", "--reserve-props:_",
		"--resolve-extensions:.js", "--serve-fallback:i.html", "--serve:8000", "--servedir:www",
		"--source-root:/", "--sourcefile:a.js", "--sourcemap:inline", "--sources-content:false",
		"--splitting:true", "--target:es2020", "--tree-shaking:true", "--tsconfig-raw:{}",
		"--tsconfig:t.json", "--watch:true", "--watch-delay:10",
		// Flags NOT in equals map with ':'
		"--line-limit:80", "--log-style:clang",
		// Single-dash with '=' or ':' (all 4 branches + mixed '=' and ':')
		"-outfile=out.js", "-outfile:out.js", "-outfile:a=b", "-outfile=a:b",
		"-define=a=b", "-define:a=b", "-define=foo", "-define:foo",
		"-banner=foo", "-banner:foo", "-banner:js=1", "-banner=js:1",
		"-loader=js", "-loader:js", "-loader:.js=jsx", "-loader=.js:jsx",
		"-unknown=foo", "-unknown:foo", "-line-limit=80", "-line-limit:80",
		// Special characters & quoting edge cases
		"--unknown=\"quoted\"\\\t\n\x00\x1f\x7f\u00ad\u2028\ufeffé🚀",
		"--format=\"bad\"\n\t\x00",
		"--define:A",
		"--banner=a:b",
	}

	for _, flag := range singleFlags {
		args := []string{flag}
		emitBuildExternal(args)
		emitTransformExternal(args)
		emitImpl(true, kindInternal, args)
		emitImpl(false, kindInternal, args)
	}

	// 3. Multi-flag interaction cases (repeated flags, sourcemap bare vs explicit + outfile/outdir, stdin, etc.)
	multiCases := [][]string{
		{"--bundle", "--bundle=false"},
		{"--bundle=false", "--bundle"},
		{"--minify", "--minify-syntax=false"},
		{"--minify-whitespace", "--minify=false"},
		{"--minify-identifiers", "--minify-syntax", "--minify-whitespace", "--minify=false"},
		{"--mangle-quoted", "--mangle-quoted=false"},
		{"--tree-shaking=false", "--tree-shaking=true"},
		{"--sources-content=false", "--sources-content=true"},
		{"--color=true", "--color=false"},
		{"--drop:console", "--drop:debugger"},
		{"--drop:console", "--drop:console"},
		{"--abs-paths=code", "--abs-paths=log"},
		{"--abs-paths=code,log", "--abs-paths="},
		{"--define:A=1", "--define:B=2", "--define:A=3"},
		{"--log-override:a=error", "--log-override:a=silent", "--log-override:b=warning"},
		{"--supported:arrow=true", "--supported:arrow=false", "--supported:bigint=true"},
		{"--pure:a", "--pure:b", "--pure:a"},
		{"--loader:.js=jsx", "--loader:.js=ts", "--loader:.css=local-css"},
		{"--out-extension:.js=.mjs", "--out-extension:.js=.cjs", "--out-extension:.css=.c"},
		{"--external:a", "--external:b"},
		{"--inject:a.js", "--inject:b.js"},
		{"--alias:a=b", "--alias:a=c", "--alias:d=e"},
		{"--banner:js=1", "--banner:js=2", "--banner:css=3"},
		{"--footer:js=1", "--footer:js=2", "--footer:css=3"},
		{"--banner=1", "--banner=2", "--footer=3", "--footer=4"},
		{"--target=es2020,chrome90", "--target=es2022,node18"},
		{"--target=es2020,chrome90", "--target="},
		{"--resolve-extensions=.ts", "--resolve-extensions="},
		{"--main-fields=main", "--main-fields="},
		{"--conditions=dev", "--conditions="},
		{"--drop-labels=A,B", "--drop-labels="},
		// Sourcemap bare vs explicit interactions
		{"--sourcemap"},
		{"--sourcemap", "--outfile=out.js"},
		{"--sourcemap", "--outdir=dist"},
		{"--sourcemap", "--outfile=out.js", "--outfile="},
		{"--sourcemap", "--outdir=dist", "--outdir="},
		{"--sourcemap", "--outfile=out.js", "--outdir=dist", "--outfile="},
		{"--sourcemap", "--sourcemap=linked"},
		{"--sourcemap=external", "--sourcemap"},
		{"--sourcemap=external", "--sourcemap", "--outfile=out.js"},
		{"--sourcemap=both", "--sourcemap=inline"},
		// Stdin combined sourcefile + loader
		{"--sourcefile=a.ts", "--loader=ts"},
		{"--loader=tsx", "--sourcefile=b.tsx"},
		// Entry points mixed
		{"a.js", "b=c.js", "d.js", "e=f.js"},
		// Metafile + mangle-cache repeated
		{"--metafile=a.json", "--metafile=b.json"},
		{"--mangle-cache=a.json", "--mangle-cache=b.json"},
		{"--watch", "--watch=false", "--watch-delay=50", "--watch-delay=0"},
	}
	for _, args := range multiCases {
		emitImpl(true, kindInternal, args)
		emitImpl(true, kindExternal, args)
		emitImpl(false, kindInternal, args)
		emitImpl(false, kindExternal, args)
	}

	// 4. parseOptionsForRun cases
	runCases := [][]string{
		{"--minify"},
		{"--bundle"},
		{"--bundle=true"},
		{"--bundle=false"},
		{"index.js"},
		{"out=index.js"},
		{""},
		{"--minify", "index.js"},
		{"--sourcemap"},
		{"--sourcemap=inline"},
		{"--sourcemap=linked"},
		{"--sourcemap=external"},
		{"--sourcemap=both"},
		{"--sourcemap=external", "--sourcemap=inline"},
		{"--sourcemap=external", "--bundle"},
		{"--sourcemap=both", "index.js"},
		{"--sourcemap", "index.js"},
		{"--sourcemap", "index.js", "--outfile=out.js"},
		{"--metafile=m.json", "index.js"},
		{"--metafile=m.json"},
		{"--mangle-cache=c.json", "--bundle"},
		{"--mangle-cache=c.json"},
		{"--watch", "--watch-delay=100", "index.js"},
		{"--log-limit=0", "--log-level=silent"},
		{"--log-limit=0", "--log-level=silent", "index.js"},
		{"--banner=/*hi*/"},
		{"--banner:js=/*hi*/", "index.js"},
		{"--invalid"},
		{"--invalid", "index.js"},
	}
	for _, args := range runCases {
		emitRun(args)
	}

	// 5. filterAnalyzeFlags cases
	analyzeCases := [][]string{
		{"--analyze"},
		{"--analyze=verbose"},
		{"--analyze", "index.js"},
		{"--analyze=verbose", "index.js"},
		{"--bundle", "--analyze"},
		{"--bundle=true", "--analyze"},
		{"index.js", "--analyze", "--analyze=verbose"},
		{"index.js", "--analyze=verbose", "--analyze"},
		{"--analyze", "--minify", "a.js", "--analyze=verbose", "--outfile=b.js"},
		{"index.js", "--analyze=false", "--analyze=other"},
		{"", "--analyze"},
	}
	for _, args := range analyzeCases {
		emitAnalyze(args)
	}

	// 6. ParseServeOptions exhaustive + boundary cases
	serveCases := [][]string{
		{"--serve"},
		{"--serve="},
		{"--serve=0"},
		{"--serve=-0"},
		{"--serve=+0"},
		{"--serve=-1"},
		{"--serve=1"},
		{"--serve=80"},
		{"--serve=8000"},
		{"--serve=65535"},
		{"--serve=65536"},
		{"--serve=+65535"},
		{"--serve=+65536"},
		{"--serve=2147483647"},
		{"--serve=2147483648"},
		{"--serve=-2147483648"},
		{"--serve=-2147483649"},
		{"--serve=4294967295"},
		{"--serve=4294967296"},
		{"--serve=4294967295a"},
		{"--serve=4294967296a"},
		{"--serve=2147483648a"},
		{"--serve=9999999999999999999999"},
		{"--serve=9999999999999999999999a"},
		{"--serve=abc"},
		{"--serve=+"},
		{"--serve=-"},
		{"--serve= 8000"},
		{"--serve=8000 "},
		{"--serve=0080"},
		{"--serve=00000"},
		{"--serve=localhost:8000"},
		{"--serve=127.0.0.1:0"},
		{"--serve=127.0.0.1:65535"},
		{"--serve=127.0.0.1:65536"},
		{"--serve=127.0.0.1:-1"},
		{"--serve=localhost:"},
		{"--serve=:8080"},
		{"--serve=:0"},
		{"--serve=:-1"},
		{"--serve=:65535"},
		{"--serve=:65536"},
		{"--serve=:"},
		{"--serve=::"},
		{"--serve=::1"},
		{"--serve=[::1]:8000"},
		{"--serve=[::1]:0"},
		{"--serve=[::1]:"},
		{"--serve=[::1%lo0]:8080"},
		{"--serve=[::1]"},
		{"--serve=[::1"},
		{"--serve=[::1]foo:80"},
		{"--serve=[::1]:a:80"},
		{"--serve=a[b:80"},
		{"--serve=a]b:80"},
		{"--serve=[a[b]:80"},
		{"--serve=[a]b]:80"},
		{"--serve=[a]:8[0"},
		{"--serve=[a]:8]0"},
		{"--serve=[]:8080"},
		{"--serve=[]:0"},
		{"--serve=localhost:abc"},
		{"--serve=a:b\n\t\"c"},
		{"--servedir=www"},
		{"--servedir="},
		{"--keyfile=key.pem", "--certfile=cert.pem"},
		{"--serve-fallback=index.html"},
		{"--cors-origin=*"},
		{"--cors-origin=https://a.com,https://b.com"},
		{"--cors-origin="},
		{"--cors-origin=a,,b"},
		// Repeated serve flags (last wins) + pass-through args
		{"--serve=8000", "--serve", "--serve=9000", "--bundle", "app.js"},
		{"--serve=bad", "--serve=8000"},
		{"--serve=8000", "--serve="},
		{"--servedir=a", "--servedir=b", "--keyfile=k1", "--keyfile=k2", "--certfile=c1", "--certfile=c2",
			"--serve-fallback=f1", "--serve-fallback=f2", "--cors-origin=x", "--cors-origin=y,z", "--minify", "in.js"},
		{"--serve=8000", "--servedir=www", "--keyfile=k", "--certfile=c", "--serve-fallback=fb", "--cors-origin=http://localhost", "--outfile=out.js"},
	}
	for _, args := range serveCases {
		emitServe(args)
	}

	// 7. Thousands of generated mixed argument lists
	validBuildPool := []string{
		"--bundle", "--bundle=true", "--bundle=false",
		"--preserve-symlinks", "--preserve-symlinks=false",
		"--splitting", "--splitting=false",
		"--allow-overwrite", "--allow-overwrite=false",
		"--watch", "--watch=false", "--watch-delay=0", "--watch-delay=250", "--watch-delay=-5",
		"--minify", "--minify=false", "--minify-syntax", "--minify-whitespace=false", "--minify-identifiers",
		"--mangle-quoted", "--mangle-quoted=false", "--mangle-props=_$", "--reserve-props=^__$",
		"--drop:console", "--drop:debugger", "--drop-labels=DEV,TEST", "--drop-labels=",
		"--legal-comments=none", "--legal-comments=inline", "--legal-comments=eof", "--legal-comments=linked", "--legal-comments=external",
		"--charset=ascii", "--charset=utf8",
		"--tree-shaking", "--tree-shaking=false", "--ignore-annotations", "--keep-names",
		"--sourcemap", "--sourcemap=linked", "--sourcemap=inline", "--sourcemap=external", "--sourcemap=both",
		"--source-root=/src", "--sources-content", "--sources-content=false", "--sourcefile=in.ts",
		"--resolve-extensions=.ts,.js", "--resolve-extensions=",
		"--main-fields=browser,main", "--main-fields=",
		"--conditions=dev,node", "--conditions=",
		"--public-path=/static/", "--global-name=App.Main",
		"--outfile=out.js", "--outfile=", "--outdir=dist", "--outdir=", "--outbase=src",
		"--tsconfig=tsconfig.json", "--tsconfig-raw={}",
		"--entry-names=[name]", "--chunk-names=[hash]", "--asset-names=[name]",
		"--define:FOO=1", "--define:BAR=\"x\"", "--log-override:direct-eval=silent",
		"--abs-paths=code,log", "--abs-paths=metafile", "--abs-paths=",
		"--supported:arrow=false", "--supported:bigint=true", "--pure:fn",
		"--loader:.js=jsx", "--loader:.png=file", "--loader=tsx",
		"--target=es2020,chrome90,node18", "--target=esnext", "--target=es6,safari14",
		"--out-extension:.js=.mjs", "--platform=node", "--platform=browser", "--platform=neutral",
		"--format=esm", "--format=cjs", "--format=iife",
		"--packages=bundle", "--packages=external",
		"--external:react", "--inject:./shim.js", "--alias:old=new",
		"--jsx=automatic", "--jsx=preserve", "--jsx=transform",
		"--jsx-factory=h", "--jsx-fragment=Frag", "--jsx-import-source=react",
		"--jsx-dev", "--jsx-side-effects",
		"--banner:js=//hi", "--footer:css=/*end*/",
		"--log-limit=0", "--log-limit=10", "--line-limit=80", "--line-limit=0",
		"--color", "--color=false", "--log-level=debug", "--log-level=warning",
		"--log-style=clang", "--log-style=visualstudio", "--log-style=default",
		"src/index.js", "out/main=src/main.ts",
	}
	validTransformPool := []string{
		"--minify", "--minify=false", "--minify-syntax", "--minify-whitespace", "--minify-identifiers=false",
		"--mangle-quoted", "--mangle-quoted=false", "--mangle-props=_$", "--reserve-props=^_$",
		"--drop:console", "--drop:debugger", "--drop-labels=DEV", "--drop-labels=",
		"--legal-comments=none", "--legal-comments=eof", "--legal-comments=external",
		"--charset=ascii", "--charset=utf8",
		"--tree-shaking", "--tree-shaking=false", "--ignore-annotations", "--keep-names",
		"--sourcemap", "--sourcemap=linked", "--sourcemap=inline", "--sourcemap=external", "--sourcemap=both",
		"--source-root=/", "--sources-content=false", "--sourcefile=f.tsx", "--global-name=G",
		"--tsconfig-raw={}", "--define:X=1", "--log-override:empty-import-meta=error",
		"--abs-paths=code", "--abs-paths=log,metafile", "--supported:arrow=false", "--pure:p",
		"--loader=ts", "--loader=tsx", "--loader=css", "--loader=json",
		"--target=es2018,firefox70", "--target=es2024",
		"--platform=browser", "--platform=node", "--platform=neutral",
		"--format=iife", "--format=cjs", "--format=esm",
		"--jsx=automatic", "--jsx=preserve", "--jsx-factory=h", "--jsx-fragment=F",
		"--jsx-import-source=preact", "--jsx-dev", "--jsx-side-effects=false",
		"--banner=//top", "--footer=//bot",
		"--log-limit=3", "--line-limit=100", "--color=false", "--log-level=error", "--log-style=clang",
	}
	invalidPool := []string{
		"--bundle=maybe", "--drop:bad", "--legal-comments=bad", "--charset=latin1",
		"--sourcemap=bad", "--define:noeq", "--log-override:noeq", "--log-override:a=bad",
		"--abs-paths=bad", "--supported:noeq", "--supported:a=bad", "--loader:.js=bad",
		"--loader=file", "--loader=copy", "--target=chrome", "--target=bad",
		"--out-extension:noeq", "--platform=bad", "--format=bad", "--packages=bad",
		"--alias:noeq", "--jsx=bad", "--banner:noeq", "--footer:noeq",
		"--log-limit=-1", "--line-limit=-1", "--color=bad", "--log-level=bad", "--log-style=bad",
		"'--bundle", "-o", "-v", "-bundle", "--define=a=b", "--outfile:a", "--unknown",
		"--metafile=m.json", "--mangle-cache=c.json", "--metafile", "--banner=hi", "--footer=hi",
	}
	servePool := []string{
		"--serve", "--serve=", "--serve=8000", "--serve=0", "--serve=65535", "--serve=127.0.0.1:3000",
		"--serve=[::1]:8080", "--serve=localhost:", "--serve=:4000",
		"--servedir=public", "--keyfile=k.pem", "--certfile=c.pem",
		"--serve-fallback=index.html", "--cors-origin=*", "--cors-origin=a,b", "--cors-origin=",
		"--bundle", "--minify", "app.js", "--outfile=out.js",
		"--serve=-1", "--serve=65536", "--serve=bad", "--serve=::1", "--serve=[::1]", "--serve=[::1",
	}

	// 1000 generated build lists (external + internal)
	for i := 0; i < 1000; i++ {
		n := 1 + r.intn(7)
		args := make([]string, n)
		for j := 0; j < n; j++ {
			if r.intn(6) == 0 {
				args[j] = r.pick(invalidPool)
			} else {
				args[j] = r.pick(validBuildPool)
			}
		}
		if i%2 == 0 {
			emitBuildExternal(args)
		} else {
			emitImpl(true, kindInternal, args)
		}
	}

	// 700 generated transform lists (external + internal)
	for i := 0; i < 700; i++ {
		n := 1 + r.intn(7)
		args := make([]string, n)
		for j := 0; j < n; j++ {
			if r.intn(5) == 0 {
				args[j] = r.pick(invalidPool)
			} else {
				args[j] = r.pick(validTransformPool)
			}
		}
		if i%2 == 0 {
			emitTransformExternal(args)
		} else {
			emitImpl(false, kindInternal, args)
		}
	}

	// 400 generated parseOptionsForRun lists
	for i := 0; i < 400; i++ {
		n := 1 + r.intn(6)
		args := make([]string, n)
		for j := 0; j < n; j++ {
			switch r.intn(5) {
			case 0:
				args[j] = r.pick(invalidPool)
			case 1, 2:
				args[j] = r.pick(validTransformPool)
			default:
				args[j] = r.pick(validBuildPool)
			}
		}
		emitRun(args)
	}

	// 400 generated serve lists
	for i := 0; i < 400; i++ {
		n := 1 + r.intn(6)
		args := make([]string, n)
		for j := 0; j < n; j++ {
			args[j] = r.pick(servePool)
		}
		emitServe(args)
	}

	// 8. Mangle cache: parseMangleCache (valid & invalid JSON, missing, read error, log styles/levels)
	type mcParseCase struct {
		osArgs   []string
		mockKind fs.MockKind
		cwd      string
		path     string
		contents string
		present  bool
	}
	mcParseCases := []mcParseCase{
		// Missing file (ENOENT) -> empty map, empty order, no stderr
		{[]string{"--color=false"}, fs.MockUnix, "/work", "/work/missing.json", "", false},
		// Read error (non-ENOENT) -> relative path, absolute path, and Windows backslashes
		{[]string{"--color=false"}, fs.MockUnix, "/work", "/work/sub/read-error.json", "", false},
		{[]string{"--color=false"}, fs.MockUnix, "/work", "/other/read-error.json", "", false},
		{[]string{"--color=false"}, fs.MockWindows, `C:\work`, `C:\work\sub\read-error.json`, "", false},
		// The path must be resolved and quoted as bytes, even on Windows.
		{[]string{"--color=false"}, fs.MockUnix, "/work", "/work/\xff/read-error.json", "", false},
		{[]string{"--color=false"}, fs.MockWindows, "C:\\work", "C:\\work\\\xed\xa0\x80\\read-error.json", "", false},
		// A successful read with a warning also checks that the non-UTF-8 prefix
		// shared with the working directory is removed before formatting.
		{[]string{"--color=false"}, fs.MockUnix, "/work/\xff", "/work/\xff/cache.json", "{\"k\":false,\"k\":\"v\"}", true},
		{[]string{"--color=false"}, fs.MockWindows, "C:\\work\\\xfe", "C:\\work\\\xfe\\sub\\cache.json", "{\"k\":\"v\",\"k\":false}", true},
		// Valid JSON files
		{[]string{"--color=false"}, fs.MockUnix, "/work", "/work/cache.json", `{}`, true},
		{[]string{"--color=false"}, fs.MockUnix, "/work", "/work/cache.json", `{"foo": "a"}`, true},
		{[]string{"--color=false"}, fs.MockUnix, "/work", "/work/cache.json", `{"foo": false}`, true},
		{[]string{"--color=false"}, fs.MockUnix, "/work", "/work/cache.json", `{"z": "a", "a": false, "m": ""}`, true},
		{[]string{"--color=false"}, fs.MockUnix, "/work", "/work/cache.json", "{\"a\\nb\\\"c\\\\d\": \"\\t\\r\\u0000\\u001f\\u007f\\u00ad\\ufeff\", \"é🚀\": \"\\uD83D\\uDE00\"}", true},
		{[]string{"--color=false"}, fs.MockUnix, "/work", "/work/cache.json", "{\n  \"a\": \"1\",\n  \"a\": \"2\"\n}\n", true},
		{[]string{"--color=false"}, fs.MockUnix, "/work", "/work/cache.json", `{"a": false, "a": "x", "b": "y"}`, true},
		// Invalid JSON syntax
		{[]string{"--color=false"}, fs.MockUnix, "/work", "/work/bad.json", ``, true},
		{[]string{"--color=false"}, fs.MockUnix, "/work", "/work/bad.json", `{`, true},
		{[]string{"--color=false"}, fs.MockUnix, "/work", "/work/bad.json", `{"a": "b",}`, true},
		{[]string{"--color=false"}, fs.MockUnix, "/work", "/work/bad.json", `{} {}`, true},
		{[]string{"--color=false"}, fs.MockUnix, "/work", "/work/bad.json", `{a: "b"}`, true},
		{[]string{"--color=false"}, fs.MockUnix, "/work", "/work/bad.json", "\xff\xfe", true},
		// Non-object top-level JSON
		{[]string{"--color=false"}, fs.MockUnix, "/work", "/work/arr.json", `[]`, true},
		{[]string{"--color=false"}, fs.MockUnix, "/work", "/work/str.json", `"hello"`, true},
		{[]string{"--color=false"}, fs.MockUnix, "/work", "/work/num.json", `123`, true},
		{[]string{"--color=false"}, fs.MockUnix, "/work", "/work/true.json", `true`, true},
		{[]string{"--color=false"}, fs.MockUnix, "/work", "/work/false.json", `false`, true},
		{[]string{"--color=false"}, fs.MockUnix, "/work", "/work/null.json", `null`, true},
		// Invalid property values (true uses RangeOfIdentifier; others use Range{Loc})
		{[]string{"--color=false"}, fs.MockUnix, "/work", "/work/val.json", `{"a": true}`, true},
		{[]string{"--color=false"}, fs.MockWindows, `C:\work`, `C:\work\sub\val.json`, `{"a": true}`, true},
		{[]string{"--color=false"}, fs.MockUnix, "/work", "/work/val.json", `{"a": null}`, true},
		{[]string{"--color=false"}, fs.MockUnix, "/work", "/work/val.json", `{"a": 42}`, true},
		{[]string{"--color=false"}, fs.MockUnix, "/work", "/work/val.json", `{"a": -1}`, true},
		{[]string{"--color=false"}, fs.MockUnix, "/work", "/work/val.json", `{"a": []}`, true},
		{[]string{"--color=false"}, fs.MockUnix, "/work", "/work/val.json", `{"a": {}}`, true},
		{[]string{"--color=false"}, fs.MockUnix, "/work", "/work/val.json", "{\n  \"ok\": \"a\",\n  \"bad1\": true,\n  \"ok2\": false,\n  \"bad2\": 123,\n  \"bad3\": null\n}\n", true},
		// Different osArgs controlling stderr formatting
		{[]string{"--color=false", "--log-level=silent"}, fs.MockUnix, "/work", "/work/val.json", `{"a": true}`, true},
		{[]string{"--color=false", "--log-style=clang"}, fs.MockUnix, "/work", "/work/val.json", `{"a": true, "b": 1}`, true},
		{[]string{"--color=false", "--log-style=visualstudio"}, fs.MockUnix, "/work", "/work/val.json", `{"a": true}`, true},
		{[]string{"--color=false", "--log-limit=1"}, fs.MockUnix, "/work", "/work/val.json", `{"a": true, "b": 1, "c": null}`, true},
		// Lone surrogate key on invalid value (tests Go %q on WTF-8 key)
		{[]string{"--color=false"}, fs.MockUnix, "/work", "/work/surr.json", `{"\uD800": true}`, true},
		// Lone surrogates in names that are kept (Go keeps them as bytes that aren't UTF-8)
		{[]string{"--color=false"}, fs.MockUnix, "/work", "/work/surr.json", `{"\uD800": "x", "a\uDFFF": false, "b": "\uD83D", "\uD800\uD800": "\uDC00\uD800"}`, true},
		{[]string{"--color=false"}, fs.MockUnix, "/work", "/work/surr.json", `{"\uD800": "1", "\uD801": "2", "\uFFFD": "3", "\uFFFD\uFFFD\uFFFD": "4"}`, true},
	}
	for _, tc := range mcParseCases {
		files := map[string]string{}
		if tc.present {
			files[tc.path] = tc.contents
		}
		mock := errorMockFS{fs.MockFS(files, tc.mockKind, tc.cwd)}
		var mc map[string]interface{}
		var order []string
		stderr := captureStderr(func() {
			mc, order = parseMangleCache(tc.osArgs, mock, tc.path)
		})
		presentStr := "0"
		if tc.present {
			presentStr = "1"
		}
		oemit("mc_parse", encodeArgs(tc.osArgs), strconv.Itoa(int(tc.mockKind)), oh(tc.cwd), oh(tc.path), presentStr, oh(tc.contents), oh(formatMangleCache(mc, order)), oh(stderr))
	}

	// 9. Mangle cache: printMangleCache (hand-crafted + generated)
	emitPrintMC := func(entries [][2]string, isFalse []bool, origOrder []string, asciiOnly bool) {
		mc := make(map[string]interface{}, len(entries))
		var encEntries []string
		for i, kv := range entries {
			if isFalse[i] {
				mc[kv[0]] = false
				encEntries = append(encEntries, oh(kv[0])+":f:")
			} else {
				mc[kv[0]] = kv[1]
				encEntries = append(encEntries, oh(kv[0])+":s:"+oh(kv[1]))
			}
		}
		out := printMangleCache(mc, origOrder, asciiOnly)
		asciiStr := "0"
		if asciiOnly {
			asciiStr = "1"
		}
		oemit("mc_print", strings.Join(encEntries, ","), encodeArgs(origOrder), asciiStr, oh(string(out)))
	}

	// Hand-crafted boundary cases for printMangleCache
	for _, ascii := range []bool{false, true} {
		// Empty
		emitPrintMC(nil, nil, nil, ascii)
		// Single entry, order same length
		emitPrintMC([][2]string{{"foo", "a"}}, []bool{false}, []string{"foo"}, ascii)
		emitPrintMC([][2]string{{"foo", ""}}, []bool{true}, []string{"foo"}, ascii)
		// Exact equal length, unsorted order -> preserve order
		emitPrintMC([][2]string{{"b", "1"}, {"a", "2"}}, []bool{false, true}, []string{"b", "a"}, ascii)
		// len(mc) < len(origOrder) (duplicate in origOrder) -> preserve order
		emitPrintMC([][2]string{{"a", "2"}}, []bool{false}, []string{"a", "a"}, ascii)
		// len(mc) == len(origOrder) with duplicate in origOrder + new key -> boundary between > and >=
		emitPrintMC([][2]string{{"a", "1"}, {"b", "2"}}, []bool{false, false}, []string{"a", "a"}, ascii)
		emitPrintMC([][2]string{{"a", "1"}, {"b", "2"}, {"c", "3"}}, []bool{false, false, false}, []string{"b", "a", "b"}, ascii)
		// len(mc) > len(origOrder) with sorted origOrder -> sorts all keys
		emitPrintMC([][2]string{{"c", "1"}, {"a", "2"}, {"b", "3"}}, []bool{false, true, false}, []string{"a", "c"}, ascii)
		emitPrintMC([][2]string{{"c", "1"}, {"a", "2"}, {"b", "3"}}, []bool{false, true, false}, []string{}, ascii)
		emitPrintMC([][2]string{{"c", "1"}, {"a", "2"}, {"b", "3"}}, []bool{false, true, false}, []string{"a", "a"}, ascii)
		// len(mc) > len(origOrder) with unsorted origOrder -> preserve origOrder, append new sorted
		emitPrintMC([][2]string{{"c", "1"}, {"a", "2"}, {"d", "4"}, {"b", "3"}}, []bool{false, true, false, false}, []string{"c", "a"}, ascii)
		// Special characters, unicode, emoji, BOM, control chars
		emitPrintMC(
			[][2]string{
				{"a\"b\\c\n\r\t\b\f\x00\x1f\x7f", "v\"\\/\x08\x0c\n\r\t"},
				{"café\ufeff🚀", "世界\u2028\u2029\x7f"},
			},
			[]bool{false, false},
			[]string{},
			ascii,
		)
	}

	// Names with lone surrogates the way "helpers.UTF16ToString" writes them
	for _, ascii := range []bool{false, true} {
		emitPrintMC([][2]string{{"\xed\xa0\x80", "\xed\xbf\xbf"}, {"a\xed\xa0\x80", ""}, {"b", "x\xed\xa0\x80y"}}, []bool{false, true, false}, []string{"b", "\xed\xa0\x80"}, ascii)
		emitPrintMC([][2]string{{"\xed\xa0\x80", "1"}, {"\xed\xa0\x81", "2"}, {"\ufffd", "3"}}, []bool{false, false, false}, []string{}, ascii)
		emitPrintMC([][2]string{{"\xed\xa0\x80", "1"}, {"\xed\xa0\x81", "2"}}, []bool{false, false}, []string{"\xed\xa0\x81", "\xed\xa0\x80"}, ascii)
	}

	// 150 generated printMangleCache cases
	keyPool := []string{"alpha", "beta", "gamma", "delta", "epsilon", "zeta", "a", "b", "c", "A", "Z", "_priv", "$x", "café", "🚀", "a\"b", "x\ny", "k\\1"}
	valPool := []string{"a", "b", "c", "", "x_1", "é", "🚀", "\"q\"", "\n\t\x00"}
	for i := 0; i < 150; i++ {
		nKeys := r.intn(8)
		seen := map[string]bool{}
		var entries [][2]string
		var isFalse []bool
		for j := 0; j < nKeys; j++ {
			k := r.pick(keyPool)
			if seen[k] {
				continue
			}
			seen[k] = true
			if r.intn(3) == 0 {
				entries = append(entries, [2]string{k, ""})
				isFalse = append(isFalse, true)
			} else {
				entries = append(entries, [2]string{k, r.pick(valPool)})
				isFalse = append(isFalse, false)
			}
		}
		var origOrder []string
		if len(entries) > 0 {
			m := r.intn(len(entries) + 1)
			for j := 0; j < m; j++ {
				origOrder = append(origOrder, entries[j][0])
			}
			if r.intn(2) == 0 {
				sort.Strings(origOrder)
			}
		}
		emitPrintMC(entries, isFalse, origOrder, i%2 == 1)
	}

	emitExecutions(t)
	emitRequests(t)
}
