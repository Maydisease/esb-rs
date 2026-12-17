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

// TODO: Port the CLI execution entry points from "pkg/cli/cli.go" once
// "runImpl" / "serveImpl" and the build/transform/context APIs in "pkg/api"
// are ported:
// - run (Go: Run, lines 25-32)
// - run_with_plugins (Go: RunWithPlugins, lines 34-38)
