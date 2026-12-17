// Compare the public CLI entry points in child processes so the actual OS
// streams, cwd and NODE_PATH are isolated from the parser oracle.
package cli

import (
	"bufio"
	"bytes"
	"context"
	"fmt"
	"os"
	"os/exec"
	"path/filepath"
	"sort"
	"strconv"
	"strings"
	"testing"
	"time"

	"github.com/evanw/esbuild/pkg/api"
)

func TestZZRunChild(t *testing.T) {
	if os.Getenv("ESBUILD_CLI_CHILD") == "" {
		return
	}
	args := os.Args[3:] // skip the test binary, -test.run and --
	for i := range args {
		args[i] = strings.ReplaceAll(args[i], "<NUL>", "\x00")
	}
	if os.Getenv("ESBUILD_CLI_CHILD") == "plugin" {
		os.Exit(RunWithPlugins(args, []api.Plugin{{
			Name: "custom",
			Setup: func(build api.PluginBuild) {
				build.InitialOptions.Define = map[string]string{"PLUGIN": "42"}
				build.OnEnd(func(result *api.BuildResult) (api.OnEndResult, error) {
					if result.MangleCache != nil {
						result.MangleCache["fromPlugin"] = "p"
					}
					if len(result.Errors) != 0 {
						return api.OnEndResult{}, fmt.Errorf("custom failure")
					}
					return api.OnEndResult{}, nil
				})
			},
		}}))
	}
	os.Exit(Run(args))
}

// Pairs of filename and raw file contents, in lexicographic path order.
func runFiles(t *testing.T, root string) []string {
	var files []string
	err := filepath.Walk(root, func(path string, info os.FileInfo, err error) error {
		if err != nil {
			return err
		}
		if !info.IsDir() {
			name, err := filepath.Rel(root, path)
			if err != nil {
				return err
			}
			files = append(files, filepath.ToSlash(name))
		}
		return nil
	})
	if err != nil {
		t.Fatal(err)
	}
	sort.Strings(files)
	var pairs []string
	for _, file := range files {
		contents, err := os.ReadFile(filepath.Join(root, file))
		if err != nil {
			t.Fatal(err)
		}
		pairs = append(pairs, file, string(contents))
	}
	return pairs
}

func emitExecutions(t *testing.T) {
	bin, err := os.Executable()
	if err != nil {
		t.Fatal(err)
	}
	run := func(mode string, files []string, input string, flags ...string) {
		dir, err := filepath.EvalSymlinks(t.TempDir())
		if err != nil {
			t.Fatal(err)
		}
		for i := 0; i < len(files); i += 2 {
			path := filepath.Join(dir, files[i])
			if err := os.MkdirAll(filepath.Dir(path), 0755); err != nil {
				t.Fatal(err)
			}
			if err := os.WriteFile(path, []byte(files[i+1]), 0666); err != nil {
				t.Fatal(err)
			}
		}
		ctx, cancel := context.WithTimeout(context.Background(), 10*time.Second)
		defer cancel()
		// Avoid the non-deterministic elapsed time in the build summary.
		args := append([]string{"--log-level=warning", "--color=false"}, flags...)
		cmd := exec.CommandContext(ctx, bin, append([]string{"-test.run=^TestZZRunChild$", "--"}, args...)...)
		cmd.Dir = dir
		cmd.Env = append(cmd.Environ(), "ESBUILD_CLI_CHILD="+mode, "NODE_PATH=absent:modules")
		if mode == "read-error" {
			f, err := os.Open(dir)
			if err != nil {
				t.Fatal(err)
			}
			defer f.Close()
			cmd.Stdin = f
		} else {
			cmd.Stdin = strings.NewReader(input)
		}
		var stdout, stderr bytes.Buffer
		cmd.Stdout = &stdout
		cmd.Stderr = &stderr
		if err := cmd.Run(); err != nil && (ctx.Err() != nil || cmd.ProcessState == nil || cmd.ProcessState.ExitCode() != 1) {
			t.Fatalf("Run(%q): %v\n%s", args, err, stderr.String())
		}
		// Only absolute error paths depend on the temporary working directory.
		diagnostic := strings.ReplaceAll(stderr.String(), dir, "<cwd>")
		oemit("exec", mode, encodeArgs(args), encodeArgs(files), oh(input), strconv.Itoa(cmd.ProcessState.ExitCode()),
			oh(stdout.String()), oh(diagnostic), encodeArgs(runFiles(t, dir)))
	}

	// Transform and build with real stdin/stdout, including arbitrary bytes.
	run("run", nil, "")
	run("run", nil, "const x: number = 42; console.log(x)", "--loader=ts", "--minify")
	run("run", nil, "let a = '雪'", "--sourcefile=in.js", "--sourcemap")
	run("run", nil, "\x00\xff\xc0\x80hello", "--loader=base64")
	run("run", nil, "/*!\xff*/x()", "--charset=utf8")
	run("run", nil, "let = ;")
	run("run", nil, "x()", "--sourcemap=external")
	run("run", nil, "", "--bad-flag")
	run("run", nil, "", "--format=bad", "--color=true")
	run("run", nil, "", "--analyze")
	run("run", nil, "", "--bad-flag", "--log-level=silent")
	run("read-error", nil, "")
	run("read-error", nil, "", "--bundle")
	run("run", nil, "console.log('hello')", "--bundle", "--minify")
	run("run", nil, "\x00\xff\x80", "--bundle", "--loader=binary", "--outfile=dist/out.js")
	run("run", []string{"dep.ts", "export let foo=123"}, "import {foo} from './dep'; console.log(foo as number)",
		"--bundle", "--loader=ts", "--sourcefile=in.ts", "--outfile=app.js", "--metafile=stats/meta.json")
	run("run", []string{"modules/pkg/index.js", "export default 'resolved'"}, "import x from 'pkg'; console.log(x)",
		"--bundle", "--minify")
	files := []string{"in.js", "import {foo} from './dep'; console.log(foo, PLUGIN)", "dep.js", "export const foo = 123"}
	run("run", files, "", "in.js", "--bundle", "--outfile=build/out.js", "--sourcemap", "--metafile=info/sub/meta.json")
	run("run", files, "", "in.js", "dep.js", "--outdir=dist", "--minify", "--sourcemap=external")
	run("run", files, "", "renamed=in.js", "--outdir=dist", "--bundle", "--minify")
	run("run", files, "", "in.js", "--bundle", "--analyze")
	run("run", files, "", "in.js", "--bundle", "--analyze=verbose", "--color=true", "--outdir=dist")
	run("run", files, "", "in.js", "--bundle", "--analyze=verbose", "--analyze", "--metafile=m", "--outfile=out.js")
	run("plugin", files, "", "in.js", "--bundle", "--outfile=out.js", "--mangle-cache=cache.json", "--analyze")
	run("plugin", nil, "console.log(PLUGIN)")
	run("plugin", nil, "", "missing.js", "--metafile=meta.json", "--outfile=out.js")
	run("run", nil, "", "missing.js")
	run("run", files, "", "in.js", "--loader=js")
	run("run", files, "", "in.js", "--sourcefile=a.js")
	run("run", files, "", "in.js", "--metafile=meta.json")
	run("run", []string{"bad.js", "const =", "cache", "{}", "meta", "unchanged"}, "", "bad.js", "--outfile=out.js",
		"--metafile=meta", "--mangle-cache=cache", "--analyze")

	// Failed post-build writes are logged but do not change the exit code.
	for _, path := range []string{"in.js/child", "dir", "invalid<NUL>path", ""} {
		run("run", []string{"in.js", "x()", "dir/keep", ""}, "", "in.js", "--outfile=out.js", "--metafile="+path)
	}
	for _, path := range []string{"in.js/child", "dir", "invalid<NUL>path", ""} {
		run("run", []string{"in.js", "x()", "dir/keep", ""}, "", "in.js", "--outfile=out.js", "--mangle-cache="+path)
	}
	mangle := []string{"in.js", "console.log(obj.foo_, obj.bar_, obj.keep_)"}
	run("run", mangle, "", "in.js", "--mangle-props=_$", "--mangle-cache=deep/sub/cache.json", "--outfile=out.js")
	for _, cache := range []string{"{}", "{\"keep_\":false,\"foo_\":\"abc\",\"雪\":\"é\"}", "{", "null", "{\"x\":true}", "\xff"} {
		run("run", append(mangle, "cache.json", cache), "", "in.js", "--mangle-props=_$", "--mangle-cache=cache.json",
			"--charset=ascii", "--outfile=out.js", "--metafile=meta.json")
	}
	run("run", append(mangle, "cache.json", "{\"雪\":\"é\"}"), "", "in.js", "--mangle-cache=cache.json", "--charset=utf8")
	// The build itself creates a file where the cache's parent should go.
	run("run", mangle, "", "in.js", "--mangle-cache=out.js/cache", "--outfile=out.js")
	run("run", mangle, "", "in.js", "--mangle-cache=dist", "--outdir=dist")

	// Cases on both sides of serveImpl's default log limit of five.
	for _, n := range []int{4, 5, 6} {
		flags := []string{"--serve"}
		for i := 0; i < n; i++ {
			flags = append(flags, fmt.Sprintf("--define:bad%d=!", i))
		}
		run("run", nil, "", flags...)
	}

	emitWatch(t, bin)

	// Each serve dispatch spelling, and failures before the infinite wait.
	for _, flags := range [][]string{
		{"--serve=65536"}, {"--serve=-1"}, {"--serve=bad"}, {"--serve=localhost:2147483648"},
		{"--serve", "--format=bad"}, {"--servedir=www", "--keyfile=key"},
		{"--serve-fallback=index.html", "--cors-origin=*x*"},
		{"--serve", "in.js", "--analyze"}, {"--serve", "in.js", "--outdir=dist", "--outfile=o"},
		{"--serve=0", "--servedir=web", "in.js", "--outdir=dist", "--watch"},
		{"in.js", "--watch", "--watch-delay=1", "--outfile=o", "--outdir=dist"},
	} {
		run("run", files, "", flags...)
	}
}

// Wait for the actual watch notifications, not a fixed sleep. Capture both
// builds, including the post-build files, before stopping the parked process.
func emitWatch(t *testing.T, bin string) {
	ctx, cancel := context.WithTimeout(context.Background(), 10*time.Second)
	defer cancel()
	dir := t.TempDir()
	const before = "console.log(obj.first_)"
	const after = "console.log(obj.second_, 12345)"
	path := filepath.Join(dir, "in.js")
	if err := os.WriteFile(path, []byte(before), 0666); err != nil {
		t.Fatal(err)
	}
	args := []string{"in.js", "--watch", "--watch-delay=23", "--outfile=out.js", "--color=false",
		"--metafile=meta.json", "--mangle-props=_$", "--mangle-cache=cache.json"}
	cmd := exec.CommandContext(ctx, bin, append([]string{"-test.run=^TestZZRunChild$", "--"}, args...)...)
	cmd.Dir = dir
	cmd.Env = append(cmd.Environ(), "ESBUILD_CLI_CHILD=watch", "NODE_PATH=")
	stderr, err := cmd.StderrPipe()
	if err != nil {
		t.Fatal(err)
	}
	if err := cmd.Start(); err != nil {
		t.Fatal(err)
	}
	defer func() { cmd.Process.Kill(); cmd.Wait() }()
	reader := bufio.NewReader(stderr)
	readLine := func() string {
		line, err := reader.ReadString('\n')
		if err != nil {
			t.Fatalf("watch: %v, got %q", err, line)
		}
		return line
	}
	first := readLine()
	initial := runFiles(t, dir)
	if err := os.WriteFile(path, []byte(after), 0666); err != nil {
		t.Fatal(err)
	}
	second := readLine() + readLine()
	oemit("watch", "run", encodeArgs(args), oh(before), oh(after), oh(first), oh(second), encodeArgs(initial), encodeArgs(runFiles(t, dir)))
}
