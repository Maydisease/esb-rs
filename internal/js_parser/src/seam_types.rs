//! Calls from ts_parser.go into the expression and statement parsers.
use super::*;

type ParsedPath = (Range, Vec<u8>, Option<Arc<ast::ImportAssertOrWith>>, ast::ImportRecordFlags);

impl<'a> Parser<'a> {
    // TODO: parseArrowBody, js_parser.go:2929.
    pub(super) fn parse_arrow_body(
        &mut self,
        _args: arena::Vec<'a, js_ast::Arg<'a>>,
        _data: FnOrArrowDataParse,
    ) -> LexResult<arena::Box<'a, js_ast::EArrow<'a>>> {
        Err(self.lexer.syntax_error())
    }

    // TODO: parseClauseAlias, js_parser.go:5711.
    pub(super) fn parse_clause_alias(&mut self, _kind: &str) -> LexResult<js_lexer::MaybeSubstring<'a>> {
        Err(self.lexer.syntax_error())
    }

    // TODO: parseExportClause, js_parser.go:5856.
    pub(super) fn parse_export_clause(&mut self) -> LexResult<(arena::Vec<'a, js_ast::ClauseItem<'a>>, bool)> {
        Err(self.lexer.syntax_error())
    }

    // TODO: parsePath, js_parser.go:6648.
    pub(super) fn parse_path(&mut self) -> LexResult<ParsedPath> {
        Err(self.lexer.syntax_error())
    }
}
