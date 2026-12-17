// Port of "pkg/cli/cli.go"

use crate::cli_impl::{
    new_build_options, new_transform_options, parse_options_impl, parse_serve_options_impl, ParseOptionsKind,
};

/// This parses an array of strings into an options object suitable for passing
/// to `api::Build()`. Use this if you need to reuse the same argument parsing
/// logic as the esbuild CLI.
///
/// Example usage (Go):
///
/// ```go
/// options, err := cli.ParseBuildOptions([]string{
///     "input.js",
///     "--bundle",
///     "--minify",
/// })
///
/// result := api.Build(options)
/// ```
pub fn parse_build_options(os_args: &[String]) -> Result<api::BuildOptions, String> {
    let mut options = new_build_options();
    if let Err(err_with_note) = parse_options_impl(os_args, Some(&mut options), None, ParseOptionsKind::KindExternal) {
        return Err(err_with_note.text);
    }
    Ok(options)
}

/// This parses an array of strings into an options object suitable for passing
/// to `api::Transform()`. Use this if you need to reuse the same argument
/// parsing logic as the esbuild CLI.
///
/// Example usage (Go):
///
/// ```go
/// options, err := cli.ParseTransformOptions([]string{
///     "--minify",
///     "--loader=tsx",
///     "--define:DEBUG=false",
/// })
///
/// result := api.Transform(input, options)
/// ```
pub fn parse_transform_options(os_args: &[String]) -> Result<api::TransformOptions, String> {
    let mut options = new_transform_options();
    if let Err(err_with_note) = parse_options_impl(os_args, None, Some(&mut options), ParseOptionsKind::KindExternal) {
        return Err(err_with_note.text);
    }
    Ok(options)
}

/// This parses an array of strings into an options object suitable for passing
/// to `api::Serve()`. The remaining non-serve arguments are returned in another
/// array to then be passed to `cli::parse_build_options()`. Use this if you need
/// to reuse the same argument parsing logic as the esbuild CLI.
///
/// Example usage (Go):
///
/// ```go
/// serveOptions, args, err := cli.ParseServeOptions([]string{
///     "--serve=8000",
/// })
///
/// buildOptions, err := cli.ParseBuildOptions(args)
///
/// result := api.Serve(serveOptions, buildOptions)
/// ```
pub fn parse_serve_options(os_args: &[String]) -> Result<(api::ServeOptions, Vec<String>), String> {
    parse_serve_options_impl(os_args)
}

/// This function invokes the esbuild CLI. It takes an array of command-line
/// arguments (excluding the executable argument itself) and returns an exit
/// code. There are some minor differences between this CLI and the actual
/// "esbuild" executable such as the lack of auxiliary flags (e.g. "--help" and
/// "--version") but it is otherwise exactly the same code.
pub fn run(os_args: &[String]) -> i32 {
    run_with_plugins(os_args, Vec::new())
}

/// This is similar to `run()` but also takes an array of plugins to be used
/// during the build process.
pub fn run_with_plugins(_os_args: &[String], _plugins: Vec<api::Plugin>) -> i32 {
    // Temporary stub so cmd/esbuild can compile in parallel with cli_run.
    1
}
