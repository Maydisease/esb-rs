//! Port of esbuild's "internal/css_parser/css_decls_animation.go".

use css_ast::Token;
use css_lexer::{TComma, TIdent, TNumber, TString, TSymbol};
use go_std::{strings::to_lower, utf8::to_string_like_go};

use crate::css_decls_font_family::is_css_wide_and_reserved_keyword;
use crate::css_parser::{bytes_to_arena_str, Parser};

impl<'a> Parser<'a, '_> {
    // Scan for animation names in the "animation" shorthand property
    pub(crate) fn process_animation_shorthand(&mut self, tokens: &mut [Token<'a>]) {
        #[derive(Default)]
        struct FoundFlags {
            timing_function: bool,
            iteration_count: bool,
            direction: bool,
            fill_mode: bool,
            play_state: bool,
            name: bool,
        }

        let mut found = FoundFlags::default();

        for t in tokens.iter_mut() {
            match t.kind {
                TComma => {
                    // Reset the flags when we encounter a comma
                    found = FoundFlags::default();
                }

                TNumber => {
                    if !found.iteration_count {
                        found.iteration_count = true;
                        continue;
                    }
                }

                TIdent => {
                    let lower = to_lower(&to_string_like_go(t.text));
                    if !found.timing_function {
                        match lower.as_str() {
                            "linear" | "ease" | "ease-in" | "ease-out" | "ease-in-out" | "step-start" | "step-end" => {
                                found.timing_function = true;
                                continue;
                            }
                            _ => {}
                        }
                    }

                    if !found.iteration_count && lower == "infinite" {
                        found.iteration_count = true;
                        continue;
                    }

                    if !found.direction {
                        match lower.as_str() {
                            "normal" | "reverse" | "alternate" | "alternate-reverse" => {
                                found.direction = true;
                                continue;
                            }
                            _ => {}
                        }
                    }

                    if !found.fill_mode {
                        match lower.as_str() {
                            "none" | "forwards" | "backwards" | "both" => {
                                found.fill_mode = true;
                                continue;
                            }
                            _ => {}
                        }
                    }

                    if !found.play_state {
                        match lower.as_str() {
                            "running" | "paused" => {
                                found.play_state = true;
                                continue;
                            }
                            _ => {}
                        }
                    }

                    if !found.name {
                        self.handle_single_animation_name(t);
                        found.name = true;
                        continue;
                    }
                }

                TString => {
                    if !found.name {
                        self.handle_single_animation_name(t);
                        found.name = true;
                        continue;
                    }
                }

                _ => {}
            }
        }
    }

    pub(crate) fn process_animation_name(&mut self, tokens: &mut [Token<'a>]) {
        for t in tokens.iter_mut() {
            if t.kind == TIdent || t.kind == TString {
                self.handle_single_animation_name(t);
            }
        }
    }

    fn handle_single_animation_name(&mut self, token: &mut Token<'a>) {
        // Do not transform CSS keywords into symbols because they have special
        // meaning in declarations. For example, "animation-name: none" clears
        // the animation name. It does not set it to the animation named "none".
        // You need to use "animation-name: 'none'" to do that.
        //
        // Also don't transform strings containing CSS keywords into global symbols
        // because global symbols are passed through without being renamed, which
        // will print them as keywords. However, we still want to unconditionally
        // transform strings into local symbols because local symbols are always
        // renamed, so they will never be printed as keywords.
        let name = bytes_to_arena_str(self.alloc, token.text);
        if (token.kind == TIdent || (token.kind == TString && !self.make_local_symbols))
            && is_invalid_animation_name(name)
        {
            return;
        }

        token.kind = TSymbol;
        token.payload_index = self.symbol_for_name(token.loc, name).r#ref.inner_index;
    }
}

pub(crate) fn is_invalid_animation_name(text: &str) -> bool {
    let lower = to_lower(text);
    lower == "none" || is_css_wide_and_reserved_keyword(&lower)
}
