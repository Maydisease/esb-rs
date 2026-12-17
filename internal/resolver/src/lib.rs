//! Port of esbuild's Go package "internal/resolver".

pub mod dataurl;
pub mod package_json;
pub mod resolver;
pub mod tsconfig_json;
pub mod yarnpnp;

pub use dataurl::*;
pub use package_json::*;
pub use resolver::*;
pub use tsconfig_json::*;
pub use yarnpnp::*;
