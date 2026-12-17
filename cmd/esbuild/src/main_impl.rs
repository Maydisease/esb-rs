//! Port of "cmd/esbuild/main.go".

use std::io::{self, Read, Write};
use std::time::{Duration, Instant};

use go_std::strconv::{quote, quote_str};
use logger::{Colors, LevelInfo, LevelSilent, OsFile};

use crate::ESBUILD_VERSION;

#[cfg_attr(target_arch = "wasm32", path = "main_wasm.rs")]
#[cfg_attr(not(target_arch = "wasm32"), path = "main_other.rs")]
mod platform;

pub fn help_text(mut colors: Colors) -> String {
    // Read "NO_COLOR" from the environment. This is a convention that some
    // software follows. See https://no-color.org/ for more information.
    if std::env::var_os("NO_COLOR").is_some() {
        colors = Colors::default();
    }

    let Colors { bold, reset, underline, dim, .. } = colors;
    format!(
        r#"
{bold}Usage:{reset}
  esbuild [options] [entry points]

{bold}Documentation:{reset}
  {underline}https://esbuild.github.io/{reset}

{bold}Repository:{reset}
  {underline}https://github.com/evanw/esbuild{reset}

{bold}Simple options:{reset}
  --bundle              Bundle all dependencies into the output files
  --define:K=V          Substitute K with V while parsing
  --external:M          Exclude module M from the bundle (can use * wildcards)
  --format=...          Output format (iife | cjs | esm, no default when not
                        bundling, otherwise default is iife when platform
                        is browser and cjs when platform is node)
  --loader:X=L          Use loader L to load file extension X, where L is
                        one of: base64 | binary | copy | css | dataurl |
                        empty | file | global-css | js | json | jsx |
                        local-css | text | ts | tsx
  --minify              Minify the output (sets all --minify-* flags)
  --outdir=...          The output directory (for multiple entry points)
  --outfile=...         The output file (for one entry point)
  --packages=...        Set to "external" to avoid bundling any package
  --platform=...        Platform target (browser | node | neutral,
                        default browser)
  --serve=...           Start a local HTTP server on this host:port for outputs
  --sourcemap           Emit a source map
  --splitting           Enable code splitting (currently only for esm)
  --target=...          Environment target (e.g. es2017, chrome58, firefox57,
                        safari11, edge16, node10, ie9, opera45, default esnext)
  --watch               Watch mode: rebuild on file system changes (stops when
                        stdin is closed, use "--watch=forever" to ignore stdin)

{bold}Advanced options:{reset}
  --abs-paths=...           Emit absolute instead of relative paths in these
                            situations (code | log | metafile)
  --allow-overwrite         Allow output files to overwrite input files
  --analyze                 Print a report about the contents of the bundle
                            (use "--analyze=verbose" for a detailed report)
  --asset-names=...         Path template to use for "file" loader files
                            (default "[name]-[hash]")
  --banner:T=...            Text to be prepended to each output file of type T
                            where T is one of: css | js
  --certfile=...            Certificate for serving HTTPS (see also "--keyfile")
  --charset=utf8            Do not escape UTF-8 code points
  --chunk-names=...         Path template to use for code splitting chunks
                            (default "[name]-[hash]")
  --color=...               Force use of color terminal escapes (true | false)
  --cors-origin=...         Allow cross-origin requests from this origin
  --drop:...                Remove certain constructs (console | debugger)
  --drop-labels=...         Remove labeled statements with these label names
  --entry-names=...         Path template to use for entry point output paths
                            (default "[dir]/[name]", can also use "[hash]")
  --footer:T=...            Text to be appended to each output file of type T
                            where T is one of: css | js
  --global-name=...         The name of the global for the IIFE format
  --ignore-annotations      Enable this to work with packages that have
                            incorrect tree-shaking annotations
  --inject:F                Import the file F into all input files and
                            automatically replace matching globals with imports
  --jsx-dev                 Use React's automatic runtime in development mode
  --jsx-factory=...         What to use for JSX instead of React.createElement
  --jsx-fragment=...        What to use for JSX instead of React.Fragment
  --jsx-import-source=...   Override the package name for the automatic runtime
                            (default "react")
  --jsx-side-effects        Do not remove unused JSX expressions
  --jsx=...                 Set to "automatic" to use React's automatic runtime
                            or to "preserve" to disable transforming JSX to JS
  --keep-names              Preserve "name" on functions and classes
  --keyfile=...             Key for serving HTTPS (see also "--certfile")
  --legal-comments=...      Where to place legal comments (none | inline |
                            eof | linked | external, default eof when bundling
                            and inline otherwise)
  --line-limit=...          Lines longer than this will be wrap onto a new line
  --log-level=...           Disable logging (verbose | debug | info | warning |
                            error | silent, default info)
  --log-limit=...           Maximum message count or 0 to disable (default 6)
  --log-override:X=Y        Use log level Y for log messages with identifier X
  --main-fields=...         Override the main file order in package.json
                            (default "browser,module,main" when platform is
                            browser and "main,module" when platform is node)
  --mangle-cache=...        Save "mangle props" decisions to a JSON file
  --mangle-props=...        Rename all properties matching a regular expression
  --mangle-quoted=...       Enable renaming of quoted properties (true | false)
  --metafile=...            Write metadata about the build to a JSON file
                            (see also: {underline}https://esbuild.github.io/analyze/{reset})
  --minify-whitespace       Remove whitespace in output files
  --minify-identifiers      Shorten identifiers in output files
  --minify-syntax           Use equivalent but shorter syntax in output files
  --out-extension:.js=.mjs  Use a custom output extension instead of ".js"
  --outbase=...             The base path used to determine entry point output
                            paths (for multiple entry points)
  --preserve-symlinks       Disable symlink resolution for module lookup
  --public-path=...         Set the base URL for the "file" loader
  --pure:N                  Mark the name N as a pure function for tree shaking
  --reserve-props=...       Do not mangle these properties
  --resolve-extensions=...  A comma-separated list of implicit extensions
                            (default ".tsx,.ts,.jsx,.js,.css,.json")
  --serve-fallback=...      Serve this HTML page when the request doesn't match
  --servedir=...            What to serve in addition to generated output files
  --source-root=...         Sets the "sourceRoot" field in generated source maps
  --sourcefile=...          Set the source file for the source map (for stdin)
  --sourcemap=external      Do not link to the source map with a comment
  --sourcemap=inline        Emit the source map with an inline data URL
  --sources-content=false   Omit "sourcesContent" in generated source maps
  --supported:F=...         Consider syntax F to be supported (true | false)
  --tree-shaking=...        Force tree shaking on or off (false | true)
  --tsconfig=...            Use this tsconfig.json file instead of other ones
  --tsconfig-raw=...        Override all tsconfig.json files with this string
  --version                 Print the current version ({ESBUILD_VERSION}) and exit
  --watch-delay=...         Wait before watch mode rebuilds (in milliseconds)

{bold}Examples:{reset}
  {dim}# Produces dist/entry_point.js and dist/entry_point.js.map{reset}
  esbuild --bundle entry_point.js --outdir=dist --minify --sourcemap

  {dim}# Allow JSX syntax in .js files{reset}
  esbuild --bundle entry_point.js --outfile=out.js --loader:.js=jsx

  {dim}# Substitute the identifier RELEASE for the literal true{reset}
  esbuild example.js --outfile=out.js --define:RELEASE=true

  {dim}# Provide input via stdin, get output via stdout{reset}
  esbuild --minify --loader=ts < input.ts > output.js

  {dim}# Automatically rebuild when input files are changed{reset}
  esbuild app.ts --bundle --watch

  {dim}# Start a local HTTP server for everything in "www"{reset}
  esbuild app.ts --bundle --servedir=www --outdir=www/js

"#
    )
}

#[derive(Default)]
struct MainArgs<'a> {
    os_args: Vec<String>,
    heap_file: &'a [u8],
    trace_file: &'a [u8],
    cpuprofile_file: &'a [u8],
    is_running_service: bool,
    send_pings: bool,
    is_watch: bool,
    is_watch_forever: bool,
    is_serve: bool,
}

pub fn main_entry() {
    logger::set_api(logger::CLIAPI);

    // Note: Keep profile paths and host versions as bytes. The public CLI and
    // logger accept String arguments, so decode only when forwarding to them.
    let raw_args: Vec<_> = std::env::args_os().map(fs::os_bytes).collect();
    let args = match scan_args(&raw_args) {
        Ok(args) => args,
        Err(code) => std::process::exit(code),
    };

    // Run in service mode if requested
    if args.is_running_service {
        crate::run_service(args.send_pings);
        return;
    }

    // Print help text when there are no arguments
    let is_stdin_tty = logger::get_terminal_info(OsFile::Stdin).is_tty;
    if args.os_args.is_empty() && is_stdin_tty {
        logger::print_text(OsFile::Stdout, LevelSilent, &args.os_args, help_text);
        std::process::exit(0);
    }

    // Capture the defer statements below so the "done" message comes last
    let exit_code = run_cli(&args, is_stdin_tty).unwrap_or(1);
    std::process::exit(exit_code);
}

// Do an initial scan over the argument list
fn scan_args(raw_args: &[Vec<u8>]) -> Result<MainArgs<'_>, i32> {
    let mut args = MainArgs::default();
    let logger_args =
        |raw: &[Vec<u8>]| raw.iter().map(|arg| go_std::utf8::to_string_like_go(arg).into_owned()).collect::<Vec<_>>();
    for raw in raw_args.iter().skip(1) {
        let mut arg = raw.as_slice();

        // Show help if a common help flag is provided
        if matches!(arg, b"-h" | b"-help" | b"--help" | b"/?") {
            logger::print_text(OsFile::Stdout, LevelSilent, &logger_args(raw_args), help_text);
            return Err(0);
        }

        // Special-case the version flag here
        if arg == b"--version" {
            let _ = writeln!(io::stdout(), "{ESBUILD_VERSION}");
            return Err(0);
        }

        if let Some(path) = arg.strip_prefix(b"--heap=") {
            args.heap_file = path;
        } else if let Some(path) = arg.strip_prefix(b"--trace=") {
            args.trace_file = path;
        } else if arg.starts_with(b"--timing") {
            // This is a hidden flag because it's only intended for debugging esbuild
            // itself. The output is not documented and not stable.
            api_helpers::set_use_timer(true);
        } else if let Some(path) = arg.strip_prefix(b"--cpuprofile=") {
            args.cpuprofile_file = path;

        // This flag turns the process into a long-running service that uses
        // message passing with the host process over stdin/stdout
        } else if let Some(host_version) = arg.strip_prefix(b"--service=") {
            args.is_running_service = true;

            // Validate the host's version number to make sure esbuild was installed
            // correctly. This check was added because some people have reported
            // errors that appear to indicate an incorrect installation.
            if host_version != ESBUILD_VERSION.as_bytes() {
                logger::print_error_to_stderr(
                    &logger_args(&raw_args[1..]),
                    &format!(
                        "Cannot start service: Host version {} does not match binary version {}",
                        quote(host_version),
                        quote_str(ESBUILD_VERSION)
                    ),
                );
                return Err(1);
            }
        } else if arg.starts_with(b"--ping") {
            args.send_pings = true;
        } else {
            // Some people want to be able to run esbuild's watch mode such that it
            // never exits. However, esbuild ends watch mode when stdin is closed
            // because stdin is always closed when the parent process terminates, so
            // ending watch mode when stdin is closed is a good way to avoid
            // accidentally creating esbuild processes that live forever.
            //
            // Explicitly allow processes that live forever with "--watch=forever".
            // This may be a reasonable thing to do in a short-lived VM where all
            // processes in the VM are only started once and then the VM is killed
            // when the processes are no longer needed.
            if matches!(arg, b"--watch" | b"--watch=true") {
                args.is_watch = true;
            } else if arg == b"--watch=forever" {
                arg = b"--watch";
                args.is_watch = true;
                args.is_watch_forever = true;
            } else if arg == b"--serve"
                || arg.starts_with(b"--serve=")
                || arg.starts_with(b"--servedir=")
                || arg.starts_with(b"--serve-fallback=")
            {
                args.is_serve = true;
            }

            // Strip any arguments that were handled above
            args.os_args.push(go_std::utf8::to_string_like_go(arg).into_owned());
        }
    }
    Ok(args)
}

fn run_cli(args: &MainArgs<'_>, is_stdin_tty: bool) -> Result<i32, ()> {
    let os_args = &args.os_args;

    // To view a CPU trace, use "go tool trace [file]". Note that the trace
    // viewer doesn't work under Windows Subsystem for Linux for some reason.
    let _trace;
    if !args.trace_file.is_empty() {
        _trace = platform::create_trace_file(os_args, args.trace_file)?;
    }

    // To view a heap trace, use "go tool pprof [file]" and type "top". You can
    // also drop it into https://speedscope.app and use the "left heavy" or
    // "sandwich" view modes.
    let _heap;
    if !args.heap_file.is_empty() {
        _heap = platform::create_heap_file(os_args, args.heap_file)?;
    }

    // To view a CPU profile, drop the file into https://speedscope.app.
    // Note: Running the CPU profiler doesn't work under Windows subsystem for
    // Linux. The profiler has to be built for native Windows and run using the
    // command prompt instead.
    if !args.cpuprofile_file.is_empty() {
        let _cpuprofile = platform::create_cpuprofile_file(os_args, args.cpuprofile_file)?;
        let start = Instant::now();
        return Ok(run_cpu_profile(|| start.elapsed(), || cli::run(os_args)));
    }

    if should_watch_stdin(args, is_stdin_tty) {
        let options = logger::output_options_for_args(os_args);
        let is_watch = args.is_watch;
        std::thread::spawn(move || {
            let exit_code = read_stdin(io::stdin(), std::thread::sleep);
            if let Some(message) = stop_message(options.log_level, is_watch) {
                logger::print_text_with_color(OsFile::Stderr, options.color, |colors| {
                    format!("{}{message}{}\n", colors.dim, colors.reset)
                });
            }
            std::process::exit(exit_code);
        });
    }
    Ok(cli::run(os_args))
}

fn run_cpu_profile(mut elapsed: impl FnMut() -> Duration, mut run: impl FnMut() -> i32) -> i32 {
    // The CPU profiler in Go only runs at 100 Hz, which is far too slow to
    // return useful information for esbuild, since it's so fast. Let's keep
    // running for 30 seconds straight, which should give us 3,000 samples.
    let mut exit_code = 1;
    while elapsed() < Duration::from_secs(30) {
        exit_code = run();
    }
    exit_code
}

fn should_watch_stdin(args: &MainArgs<'_>, is_stdin_tty: bool) -> bool {
    if !args.is_watch && !args.is_serve {
        // If this is not a long-running process and there is at most a single
        // entry point, then disable the GC since we're just going to allocate
        // a bunch of memory and then exit anyway. This speedup is not
        // insignificant. We don't do this when there are multiple entry points
        // since otherwise esbuild could unnecessarily use much more memory
        // than it might otherwise need to process many entry points.
        // Note: Rust has no garbage collector to disable.
        return false;
    }
    if args.is_serve && platform::is_serve_unsupported() {
        // The development server isn't supported on WebAssembly, so we will
        // immediately call "os.Exit(1)" below, which will call "process.exit(1)"
        // in node. However, node has a bug/feature where any pending calls to
        // "fs.read(process.stdin.fd)" hold up "process.exit()" without seemingly
        // any way to stop this from happening. So to avoid this bug/feature,
        // we explicitly avoid listening to stdin in this case (when we know
        // that we are about to exit due to an invalid flag).
        return false;
    }

    // If stdin isn't a TTY, watch stdin and abort in case it is closed.
    // This is necessary when the esbuild binary executable is invoked via
    // the Erlang VM, which doesn't provide a way to exit a child process.
    // See: https://github.com/brunch/brunch/issues/920.
    //
    // We don't do this when stdin is a TTY because that interferes with
    // the Unix background job system. If we read from stdin then Ctrl+Z
    // to move the process to the background will incorrectly cause the
    // job to stop. See: https://github.com/brunch/brunch/issues/998.
    !is_stdin_tty && !args.is_watch_forever
}

fn read_stdin(mut stdin: impl Read, mut sleep: impl FnMut(Duration)) -> i32 {
    // This just discards information from stdin because we don't use
    // it and we can avoid unnecessarily allocating space for it
    let mut buffer = [0u8; 512];
    loop {
        // Only exit cleanly if stdin was closed cleanly
        match stdin.read(&mut buffer) {
            Ok(0) => return 0,
            Err(err) if err.kind() == io::ErrorKind::Interrupted => continue,
            Err(_) => return 1,
            Ok(_) => {}
        }

        // Some people attempt to keep esbuild's watch mode open by piping
        // an infinite stream of data to stdin such as with "< /dev/zero".
        // This will make esbuild spin at 100% CPU. To avoid this, put a
        // small delay after we read some data from stdin.
        sleep(Duration::from_millis(4));
    }
}

fn stop_message(level: logger::LogLevel, is_watch: bool) -> Option<&'static str> {
    if level <= LevelInfo {
        if is_watch {
            // Mention why watch mode was stopped to reduce confusion, and
            // call out "--watch=forever" to get the alternative behavior
            return Some("[watch] stopped automatically because stdin was closed (use \"--watch=forever\" to keep watching even after stdin is closed)");
        }
        return Some("[serve] stopped automatically because stdin was closed (keep stdin open to continue serving)");
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn argv(args: &[&str]) -> Vec<Vec<u8>> {
        std::iter::once(b"esbuild".to_vec()).chain(args.iter().map(|arg| arg.as_bytes().to_vec())).collect()
    }

    #[test]
    fn hidden_flags_and_forwarded_args() {
        let raw = argv(&[
            "before.js",
            "--heap=a",
            "--trace=b",
            "--cpuprofile=c",
            "--heap=d",
            "--trace=",
            "--timing-extra",
            "--ping-extra",
            "--watch=forever",
            "--serve",
            "--bundle",
            "after.js",
        ]);
        let previous_timer = api_helpers::use_timer();
        api_helpers::set_use_timer(false);
        let args = scan_args(&raw).unwrap();
        let use_timer = api_helpers::use_timer();
        api_helpers::set_use_timer(previous_timer);

        assert!(use_timer && args.send_pings && !args.is_running_service);
        assert_eq!(args.heap_file, b"d");
        assert!(args.trace_file.is_empty());
        assert_eq!(args.cpuprofile_file, b"c");
        assert_eq!(args.os_args, ["before.js", "--watch", "--serve", "--bundle", "after.js"]);
        assert!(args.is_watch && args.is_watch_forever && args.is_serve);
        assert!(!should_watch_stdin(&args, false));

        let flags = [
            "--heap",
            "--trace",
            "--cpuprofile",
            "--timin",
            "--pin",
            "--service",
            "--watch=false",
            "--serve-fallback",
            "--servedir",
            "--serve-extra",
            "-v",
            "--version=1",
            "--help=true",
        ];
        let raw = argv(&flags);
        let args = scan_args(&raw).unwrap();
        assert_eq!(args.os_args, flags);
        assert!(!args.send_pings && !args.is_running_service && !args.is_watch && !args.is_serve);
        assert!(!should_watch_stdin(&args, false));
    }

    #[test]
    fn watch_and_serve_flags() {
        for flag in ["--watch", "--watch=true", "--watch=forever"] {
            let raw = argv(&[flag]);
            let args = scan_args(&raw).unwrap();
            let forever = flag == "--watch=forever";
            assert!(args.is_watch && !args.is_serve);
            assert_eq!(args.is_watch_forever, forever);
            assert_eq!(args.os_args, [if forever { "--watch" } else { flag }]);
            assert_eq!(should_watch_stdin(&args, false), !forever);
            assert!(!should_watch_stdin(&args, true));
        }
        for flag in ["--serve", "--serve=", "--serve=8080", "--servedir=www", "--serve-fallback=index.html"] {
            let raw = argv(&[flag]);
            let args = scan_args(&raw).unwrap();
            assert!(args.is_serve && !args.is_watch);
            assert_eq!(args.os_args, [flag]);
            assert_eq!(should_watch_stdin(&args, false), !cfg!(target_arch = "wasm32"));
            assert!(!should_watch_stdin(&args, true));
        }
    }

    #[test]
    fn watch_stdin_eof_and_error() {
        for (size, expected_sleeps) in [(0, 0), (1, 1), (511, 1), (512, 1), (513, 2)] {
            let mut sleeps = Vec::new();
            assert_eq!(read_stdin(&vec![0; size][..], |delay| sleeps.push(delay)), 0);
            assert_eq!(sleeps, vec![Duration::from_millis(4); expected_sleeps]);
        }

        struct FailedRead(usize);
        impl Read for FailedRead {
            fn read(&mut self, _: &mut [u8]) -> io::Result<usize> {
                self.0 += 1;
                match self.0 {
                    1 => Err(io::ErrorKind::Interrupted.into()),
                    2 => Err(io::ErrorKind::BrokenPipe.into()),
                    _ => panic!("continued after read error"),
                }
            }
        }
        let mut input = FailedRead(0);
        assert_eq!(read_stdin(&mut input, |_| panic!("unexpected delay")), 1);
        assert_eq!(input.0, 2);
    }

    #[test]
    fn watch_stop_message_level() {
        for (watch, text) in [
            (true, "[watch] stopped automatically because stdin was closed (use \"--watch=forever\" to keep watching even after stdin is closed)"),
            (false, "[serve] stopped automatically because stdin was closed (keep stdin open to continue serving)"),
        ] {
            assert_eq!(stop_message(logger::LevelDebug, watch), Some(text));
            assert_eq!(stop_message(LevelInfo, watch), Some(text));
            assert_eq!(stop_message(logger::LevelWarning, watch), None);
        }
    }

    #[test]
    fn cpu_profile_cutoff() {
        let limit = Duration::from_secs(30);
        let ns = Duration::from_nanos(1);
        let mut times = [Duration::ZERO, limit - ns, limit, limit + ns].into_iter();
        let mut codes = [1, 7, 9].into_iter();
        assert_eq!(run_cpu_profile(|| times.next().unwrap(), || codes.next().unwrap()), 7);
        assert_eq!(run_cpu_profile(|| limit + ns, || panic!("ran after cutoff")), 1);
    }
}
