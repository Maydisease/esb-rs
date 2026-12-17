package api

import (
	"fmt"
	"io"
	"os"
	"path/filepath"
	"strings"

	"github.com/evanw/esbuild/internal/fs"
	"github.com/evanw/esbuild/internal/logger"
)

func buildOptionsCases(w io.Writer) {
	mock := fs.MockFS(nil, fs.MockUnix, "/project")
	for _, mode := range []string{"none", "one", "two", "three", "advanced", "wild", "advanced-wild", "stdin", "both", "split", "split-esm", "split-dir", "split-node", "outfile", "outdir", "conflict", "external", "alias", "file", "copy", "map", "inline", "comments", "tsconfig", "write", "overwrite", "conditions"} {
		for _, platform := range []Platform{PlatformDefault, PlatformBrowser, PlatformNode, PlatformNeutral} {
			for _, bundle := range []bool{false, true} {
				opts := BuildOptions{Bundle: bundle, Platform: platform, NodePaths: []string{"node", "../lib"}}
				switch mode {
				case "one":
					opts.EntryPoints = []string{"a"}
				case "two":
					opts.EntryPoints = []string{"a", "b"}
				case "three":
					opts.EntryPoints = []string{"a", "b", "c"}
				case "advanced":
					opts.EntryPointsAdvanced = []EntryPoint{{"src.js", "out"}}
				case "wild":
					opts.EntryPoints = []string{"*.ts"}
				case "advanced-wild":
					opts.EntryPointsAdvanced = []EntryPoint{{"dir/*", "out"}}
				case "stdin", "both":
					opts.Stdin = &StdinOptions{ResolveDir: "src"}
					if mode == "both" {
						opts.EntryPoints = []string{"a"}
					}
				case "split":
					opts.Splitting = true
				case "split-esm":
					opts.Splitting = true
					opts.Format = FormatESModule
				case "split-dir":
					opts.Splitting = true
					opts.Outdir = "dist"
				case "split-node":
					opts.Splitting = true
					opts.Outdir = "dist"
					opts.Format = FormatCommonJS
				case "outfile":
					opts.Outfile = "dist/out.js"
				case "outdir":
					opts.Outdir = "dist"
					opts.EntryPoints = []string{"a", "b"}
				case "conflict":
					opts.Outfile = "out.js"
					opts.Outdir = "dist"
				case "external":
					opts.External = []string{"pkg", "./dir/*"}
				case "alias":
					opts.Alias = map[string]string{"a": "b"}
				case "file":
					opts.Loader = map[string]Loader{".bin": LoaderFile}
				case "copy":
					opts.Loader = map[string]Loader{".bin": LoaderCopy}
				case "map":
					opts.Sourcemap = SourceMapExternal
				case "inline":
					opts.Sourcemap = SourceMapInline
				case "comments":
					opts.LegalComments = LegalCommentsExternal
				case "tsconfig":
					opts.Tsconfig = "tsconfig.json"
					opts.TsconfigRaw = "{}"
				case "write", "overwrite":
					opts.Write = true
					opts.AllowOverwrite = mode == "overwrite"
				case "conditions":
					opts.Conditions = []string{}
				}
				log := logger.NewDeferLog(logger.DeferLogNoVerboseOrDebug, nil)
				o, eps := validateBuildOptions(opts, log, mock)
				entries := []string{}
				for _, e := range eps {
					entries = append(entries, e.InputPath+":"+e.OutputPath)
				}
				dir := ""
				if o.Stdin != nil {
					dir = o.Stdin.AbsResolveDir
				}
				fmt.Fprintf(w, "buildOptions\t%s\t%d\t%t\t%d/%d/%t/%t/%t/%d\t%s\t%s\t%s\t%s\t%s\t%s\t%s\n",
					mode, platform, bundle, o.Mode, o.OutputFormat, o.WriteToStdout, o.AllowOverwrite, o.TreeShaking, o.LegalComments,
					o.AbsOutputDir, o.AbsOutputFile, strings.Join(o.Conditions, ","), strings.Join(o.AbsNodePaths, ","), dir, strings.Join(entries, ","), "log="+encodeLogMsgs(log.Done()))
			}
		}
	}
}

// A private directory avoids accidentally picking up the checkout's tsconfig
// or package.json. Only the machine-specific prefix is removed for replay.
func publicBuildCases(w io.Writer) {
	dir, err := os.MkdirTemp("", "esbuild-api-")
	if err != nil {
		panic(err)
	}
	defer os.RemoveAll(dir)
	dir, err = filepath.EvalSymlinks(dir)
	if err != nil {
		panic(err)
	}
	put := func(name, data string) {
		if err := os.WriteFile(filepath.Join(dir, name), []byte(data), 0644); err != nil {
			panic(err)
		}
	}
	put("lib.ts", "export const x = 123")
	put("a.ts", "import {x} from './lib'; console.log('a', x)")
	put("b.ts", "import {x} from './lib'; console.log('b', x)")
	put("blocked", "not a folder")
	if err := os.Mkdir(filepath.Join(dir, "folder.js"), 0755); err != nil {
		panic(err)
	}
	run := func(profile string, opts BuildOptions) {
		if opts.AbsWorkingDir == "" {
			opts.AbsWorkingDir = dir
		}
		r := Build(opts)
		files := []string{}
		for _, f := range r.OutputFiles {
			name := strings.TrimPrefix(f.Path, dir+string(os.PathSeparator))
			files = append(files, oh(filepath.ToSlash(name))+":"+f.Hash+":"+oh(string(f.Contents)))
		}
		for _, group := range [][]Message{r.Errors, r.Warnings} {
			for i := range group {
				group[i].Text = strings.ReplaceAll(group[i].Text, dir, "<root>")
			}
		}
		input := ""
		if opts.Stdin != nil {
			input = opts.Stdin.Contents
		}
		fmt.Fprintf(w, "buildCore\t%s\t%d\t%t\t%d\t%x\t%s\t%s\t%s\t%x\t%s\n", profile, opts.Platform, opts.Bundle, opts.Format, input, encodePublicMessages(r.Errors), encodePublicMessages(r.Warnings), strings.Join(files, ","), r.Metafile, "cache="+encodeCache(r.MangleCache))
	}
	for _, platform := range []Platform{PlatformDefault, PlatformBrowser, PlatformNode, PlatformNeutral} {
		for _, bundle := range []bool{false, true} {
			for _, format := range []Format{FormatDefault, FormatIIFE, FormatCommonJS, FormatESModule} {
				for _, profile := range []string{"base", "minify", "css"} {
					opts := BuildOptions{Platform: platform, Bundle: bundle, Format: format, Metafile: true,
						Stdin: &StdinOptions{Contents: "/*! hi */ export const π: string = process.env.NODE_ENV", Loader: LoaderTS, Sourcefile: "src/in.ts"}}
					if profile == "css" {
						opts.Stdin = &StdinOptions{Contents: "/*! hi */ .π {color: #ff0000}", Loader: LoaderCSS, Sourcefile: "src/style.css"}
						opts.Banner = map[string]string{"css": "/* start */"}
						opts.Footer = map[string]string{"css": "/* end */"}
					}
					if profile == "minify" {
						opts.MinifySyntax, opts.MinifyWhitespace, opts.MinifyIdentifiers = true, true, true
						opts.Sourcemap = SourceMapExternal
						opts.LegalComments = LegalCommentsExternal
						opts.Outfile = "dist/out.js"
						opts.Banner = map[string]string{"js": "/* start */"}
						opts.Footer = map[string]string{"js": "/* end */"}
					}
					run(profile, opts)
				}
			}
		}
	}
	run("no-input", BuildOptions{})
	run("relative", BuildOptions{AbsWorkingDir: "relative"})
	run("invalid", BuildOptions{EntryPoints: []string{"x", "y"}, External: []string{"x"}, Splitting: true})
	run("empty", BuildOptions{Stdin: &StdinOptions{}})
	run("binary", BuildOptions{Stdin: &StdinOptions{Loader: LoaderBase64, Contents: "\x00\xfe\xff"}})
	run("bad-input", BuildOptions{Stdin: &StdinOptions{Contents: "let \xff ="}, MangleCache: map[string]interface{}{}})
	run("mangle", BuildOptions{Stdin: &StdinOptions{Contents: "x.hello_ + x.reserved_ + x.used_ + x['\\uD800_']"}, MangleProps: "_$", MangleQuoted: MangleQuotedTrue, MangleCache: map[string]interface{}{"reserved_": false, "used_": "z"}})
	run("cache-error", BuildOptions{Stdin: &StdinOptions{Contents: "x.y"}, MangleCache: map[string]interface{}{"bad": "__proto__"}})
	run("defines", BuildOptions{Stdin: &StdinOptions{Contents: "console.log(OBJ, X, process.env.NODE_ENV)"}, Define: map[string]string{"OBJ": "{\"x\":42}", "X": "true", "process.env.NODE_ENV": "production"}, Bundle: true})
	run("split", BuildOptions{EntryPoints: []string{"a.ts"}, EntryPointsAdvanced: []EntryPoint{{"b.ts", "deep/b"}}, Outdir: "dist", Bundle: true, Format: FormatESModule, Splitting: true, Metafile: true})
	run("missing", BuildOptions{EntryPoints: []string{"missing.js"}, Bundle: true})
	run("overwrite", BuildOptions{EntryPoints: []string{"lib.ts"}, Outfile: "lib.ts", Write: true})
	for _, p := range []string{"blocked/out.js", "folder.js", "dist/sub/out.js"} {
		run(p, BuildOptions{Stdin: &StdinOptions{Contents: "console.log('written')"}, Write: true, Outfile: p, MangleCache: map[string]interface{}{}})
	}
}

// Capture real streams. Disable the elapsed time in summaries just as Yarn 1 does.
func streamCases(w io.Writer) {
	for _, mode := range []string{"summary", "stdout", "zero", "failure", "validation", "negative", "unlimited", "limited", "mixed", "transform"} {
		for _, level := range []LogLevel{LogLevelDebug, LogLevelInfo, LogLevelWarning, LogLevelError, LogLevelSilent} {
			opts := BuildOptions{LogLevel: level, Color: ColorNever, Stdin: &StdinOptions{Contents: "console.log(123)"}}
			switch mode {
			case "negative", "unlimited", "limited", "mixed", "transform":
				opts.LogLimit = map[string]int{"unlimited": 0, "limited": 1, "negative": -1, "mixed": -2, "transform": -1}[mode]
				opts.Stdin.Contents = "let x = {a:1,a:2,b:3,b:4}"
				if mode == "mixed" {
					opts.Define = map[string]string{"process.env.NODE_ENV": "production"}
					opts.Outfile = "out.js"
					opts.Outdir = "out"
					opts.External = []string{"pkg"}
				}
			case "summary":
				opts.Outfile = "dist/out.js"
			case "stdout":
				opts.Write = true
			case "zero":
				opts.Write = true
				opts.Stdin = nil
			case "failure":
				opts.Write = true
				opts.Stdin.Contents = "const ="
			case "validation":
				opts.Outdir = "dist"
				opts.Outfile = "out.js"
			}
			out, err := os.Stdout, os.Stderr
			ro, wo, e := os.Pipe()
			if e != nil {
				panic(e)
			}
			re, we, e := os.Pipe()
			if e != nil {
				panic(e)
			}
			os.Stdout, os.Stderr = wo, we
			var r BuildResult
			if mode == "transform" {
				t := Transform(opts.Stdin.Contents, TransformOptions{LogLevel: level, LogLimit: opts.LogLimit, Color: ColorNever})
				r.Errors = t.Errors
			} else {
				r = Build(opts)
			}
			os.Stdout, os.Stderr = out, err
			wo.Close()
			we.Close()
			stdout, e := io.ReadAll(ro)
			if e != nil {
				panic(e)
			}
			stderr, e := io.ReadAll(re)
			if e != nil {
				panic(e)
			}
			ro.Close()
			re.Close()
			fmt.Fprintf(w, "streams\t%s\t%d\t%x\t%x\t%d\n", mode, level, stdout, stderr, len(r.Errors))
		}
	}
}
