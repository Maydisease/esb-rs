//! Port of esbuild's "internal/js_parser/global_name_parser.go".

use js_lexer::{LexResult, T::*};
use logger::{Log, Source};

/// Note: A quoted index may contain lone surrogates. Keep the WTF-8 bytes
/// returned by utf16_to_string, as in sourcemap::SourceMap::names.
pub fn parse_global_name(log: Log, source: &Source) -> (Vec<Vec<u8>>, bool) {
    // Note: The named Go result keeps all components appended before a
    // syntax error, including the one that failed the next expectation.
    let mut result = Vec::new();
    let parse = || -> LexResult<()> {
        let mut lexer = js_lexer::new_lexer_global_name(log, source)?;

        // Start off with an identifier or a keyword that results in an object
        result.push(if lexer.token == THashbang {
            // Note: The lexer stores a lossy UTF-8 copy for hashbangs.
            lexer.raw().to_vec()
        } else {
            lexer.identifier.string.as_bytes().to_vec()
        });
        match lexer.token {
            TThis => lexer.next()?,
            TImport => {
                // Handle "import.meta"
                lexer.next()?;
                lexer.expect(TDot)?;
                result.push(lexer.identifier.string.as_bytes().to_vec());
                lexer.expect_contextual_keyword("meta")?;
            }
            _ => lexer.expect(TIdentifier)?,
        }

        // Follow with dot or index expressions
        while lexer.token != TEndOfFile {
            match lexer.token {
                TDot => {
                    lexer.next()?;
                    if !lexer.is_identifier_or_keyword() {
                        lexer.expect(TIdentifier)?;
                    }
                    result.push(lexer.identifier.string.as_bytes().to_vec());
                    lexer.next()?;
                }
                TOpenBracket => {
                    lexer.next()?;
                    result.push(helpers::utf16_to_string(lexer.string_literal()?));
                    lexer.expect(TStringLiteral)?;
                    lexer.expect(TCloseBracket)?;
                }
                _ => lexer.expect(TDot)?,
            }
        }
        Ok(())
    };
    let ok = parse().is_ok();
    (result, ok)
}
