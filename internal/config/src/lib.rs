//! Port of esbuild's Go package "internal/config".
//!
//! TODO: Only the TypeScript-related settings that the lexer depends on have
//! been ported so far. The rest of "config.go" and all of "globals.go" depend
//! on the JavaScript AST.

use go_std::go_flags;

// Go constants are package-level names (e.g. "config.TSJSXReact"). Enum
// variants keep their Go names and are re-exported here so that they can be
// referred to the same way (e.g. "config::TSJSXReact").
pub use MaybeBool::*;
pub use TSImportsNotUsedAsValues::*;
pub use TSTarget::*;
pub use TSJSX::*;

#[repr(u8)]
#[derive(Clone, Copy, PartialEq, Eq, Hash, Default, Debug)]
pub enum TSJSX {
    #[default]
    TSJSXNone,
    TSJSXPreserve,
    TSJSXReactNative,
    TSJSXReact,
    TSJSXReactJSX,
    TSJSXReactJSXDev,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Default, Debug)]
pub struct TSOptions {
    pub config: TSConfig,
    pub parse: bool,
    pub no_ambiguous_less_than: bool,
}

/// Note: This can currently only contain primitive values. It's compared
/// for equality using a structural equality comparison by the JS parser.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Default, Debug)]
pub struct TSConfig {
    pub experimental_decorators: MaybeBool,
    pub imports_not_used_as_values: TSImportsNotUsedAsValues,
    pub preserve_value_imports: MaybeBool,
    pub target: TSTarget,
    pub use_define_for_class_fields: MaybeBool,
    pub verbatim_module_syntax: MaybeBool,
}

impl TSConfig {
    /// This is used for "extends" in "tsconfig.json"
    pub fn apply_extended_config(&mut self, base: TSConfig) {
        if base.experimental_decorators != Unspecified {
            self.experimental_decorators = base.experimental_decorators;
        }
        if base.imports_not_used_as_values != TSImportsNotUsedAsValues_None {
            self.imports_not_used_as_values = base.imports_not_used_as_values;
        }
        if base.preserve_value_imports != Unspecified {
            self.preserve_value_imports = base.preserve_value_imports;
        }
        if base.target != TSTargetUnspecified {
            self.target = base.target;
        }
        if base.use_define_for_class_fields != Unspecified {
            self.use_define_for_class_fields = base.use_define_for_class_fields;
        }
        if base.verbatim_module_syntax != Unspecified {
            self.verbatim_module_syntax = base.verbatim_module_syntax;
        }
    }

    pub fn unused_import_flags(&self) -> TSUnusedImportFlags {
        let mut flags = TSUnusedImportFlags(0);
        if self.verbatim_module_syntax == True {
            return TS_UNUSED_IMPORT_KEEP_STMT | TS_UNUSED_IMPORT_KEEP_VALUES;
        }
        if self.preserve_value_imports == True {
            flags |= TS_UNUSED_IMPORT_KEEP_VALUES;
        }
        if self.imports_not_used_as_values == TSImportsNotUsedAsValues_Preserve
            || self.imports_not_used_as_values == TSImportsNotUsedAsValues_Error
        {
            flags |= TS_UNUSED_IMPORT_KEEP_STMT;
        }
        flags
    }
}

#[repr(u8)]
#[derive(Clone, Copy, PartialEq, Eq, Hash, Default, Debug)]
pub enum MaybeBool {
    #[default]
    Unspecified,
    True,
    False,
}

#[repr(u8)]
#[derive(Clone, Copy, PartialEq, Eq, Hash, Default, Debug)]
#[allow(non_camel_case_types)] // These are the names used in the Go code
pub enum TSImportsNotUsedAsValues {
    #[default]
    TSImportsNotUsedAsValues_None,
    TSImportsNotUsedAsValues_Remove,
    TSImportsNotUsedAsValues_Preserve,
    TSImportsNotUsedAsValues_Error,
}

go_flags! {
    /// These flags represent the following separate "tsconfig.json" settings:
    ///
    /// - importsNotUsedAsValues
    /// - preserveValueImports
    /// - verbatimModuleSyntax
    ///
    /// TypeScript prefers for people to use "verbatimModuleSyntax" and has
    /// deprecated the other two settings, but we must still support them.
    /// All settings are combined into these two behavioral flags for us.
    ///
    /// With !TSUnusedImport_KeepStmt && !TSUnusedImport_KeepValues:
    ///
    ///   "import 'foo'"                      => "import 'foo'"
    ///   "import * as unused from 'foo'"     => ""
    ///   "import { unused } from 'foo'"      => ""
    ///   "import { type unused } from 'foo'" => ""
    ///
    /// With TSUnusedImport_KeepStmt && !TSUnusedImport_KeepValues:
    ///
    ///   "import 'foo'"                      => "import 'foo'"
    ///   "import * as unused from 'foo'"     => "import 'foo'"
    ///   "import { unused } from 'foo'"      => "import 'foo'"
    ///   "import { type unused } from 'foo'" => "import 'foo'"
    ///
    /// With !TSUnusedImport_KeepStmt && TSUnusedImport_KeepValues:
    ///
    ///   "import 'foo'"                      => "import 'foo'"
    ///   "import * as unused from 'foo'"     => "import * as unused from 'foo'"
    ///   "import { unused } from 'foo'"      => "import { unused } from 'foo'"
    ///   "import { type unused } from 'foo'" => ""
    ///
    /// With TSUnusedImport_KeepStmt && TSUnusedImport_KeepValues:
    ///
    ///   "import 'foo'"                      => "import 'foo'"
    ///   "import * as unused from 'foo'"     => "import * as unused from 'foo'"
    ///   "import { unused } from 'foo'"      => "import { unused } from 'foo'"
    ///   "import { type unused } from 'foo'" => "import {} from 'foo'"
    pub struct TSUnusedImportFlags(u8);

    /// "importsNotUsedAsValues" != "remove"
    const TS_UNUSED_IMPORT_KEEP_STMT = 1 << 0;

    /// "preserveValueImports" == true
    const TS_UNUSED_IMPORT_KEEP_VALUES = 1 << 1;
}

#[repr(u8)]
#[derive(Clone, Copy, PartialEq, Eq, Hash, Default, Debug)]
pub enum TSTarget {
    #[default]
    TSTargetUnspecified,

    /// "useDefineForClassFields" defaults to false
    TSTargetBelowES2022,

    /// "useDefineForClassFields" defaults to true
    TSTargetAtOrAboveES2022,
}
