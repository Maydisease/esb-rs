package css_parser

import (
	"fmt"
	"strings"

	"github.com/evanw/esbuild/internal/config"
	"github.com/evanw/esbuild/internal/css_ast"
	"github.com/evanw/esbuild/internal/css_lexer"
	"github.com/evanw/esbuild/internal/logger"
	"github.com/evanw/esbuild/internal/test"
)

func tokenLooksLikeColorLex(tok css_lexer.Token, input string) bool {
	text := tok.DecodedText(input)
	switch tok.Kind {
	case css_lexer.TIdent:
		_, ok := colorNameToHex[strings.ToLower(text)]
		return ok
	case css_lexer.THash:
		switch len(text) {
		case 3, 4, 6, 8:
			_, ok := parseHex(text)
			return ok
		}
	case css_lexer.TFunction:
		switch strings.ToLower(text) {
		case "color-mix", "color", "hsl", "hsla", "hwb", "lab", "lch", "oklab", "oklch", "rgb", "rgba":
			return true
		}
	}
	return false
}

func tokenIsGradientLex(tok css_lexer.Token, input string) bool {
	return tok.Kind == css_lexer.TFunction && strings.HasSuffix(strings.ToLower(tok.DecodedText(input)), "-gradient")
}

// reachesColorSeam reports whether input reaches any stand-in function in
// seam_decls.rs (lowerAndMinifyColor, lowerAndMinifyGradient, or looksLikeColor
// returning true).
func reachesColorSeam(input string, loader config.Loader, flags uint32) bool {
	_ = loader
	_ = flags
	log := logger.NewDeferLog(logger.DeferLogNoVerboseOrDebug, nil)
	res := css_lexer.Tokenize(log, test.SourceForTest(input), css_lexer.Options{})

	for i, tok := range res.Tokens {
		if tok.Kind != css_lexer.TIdent {
			continue
		}
		j := i + 1
		for j < len(res.Tokens) && res.Tokens[j].Kind == css_lexer.TWhitespace {
			j++
		}
		if j >= len(res.Tokens) || res.Tokens[j].Kind != css_lexer.TColon {
			continue
		}

		lower := strings.ToLower(tok.DecodedText(input))
		d := css_ast.KnownDeclarations[lower]
		switch d {
		case css_ast.DBackground,
			css_ast.DBackgroundImage, css_ast.DBorderImage, css_ast.DMaskImage,
			css_ast.DBoxShadow,
			css_ast.DBackgroundColor, css_ast.DBorderBlockEndColor, css_ast.DBorderBlockStartColor,
			css_ast.DBorderBottomColor, css_ast.DBorderColor, css_ast.DBorderInlineEndColor,
			css_ast.DBorderInlineStartColor, css_ast.DBorderLeftColor, css_ast.DBorderRightColor,
			css_ast.DBorderTopColor, css_ast.DCaretColor, css_ast.DColor, css_ast.DColumnRuleColor,
			css_ast.DFill, css_ast.DFloodColor, css_ast.DLightingColor, css_ast.DOutlineColor,
			css_ast.DStopColor, css_ast.DStroke, css_ast.DTextDecorationColor, css_ast.DTextEmphasisColor:

			depth := 0
			for k := j + 1; k < len(res.Tokens); k++ {
				vt := res.Tokens[k]
				if depth == 0 && (vt.Kind == css_lexer.TSemicolon || vt.Kind == css_lexer.TCloseBrace) {
					break
				}
				switch vt.Kind {
				case css_lexer.TFunction, css_lexer.TOpenParen, css_lexer.TOpenBracket, css_lexer.TOpenBrace:
					if depth == 0 {
						if tokenIsGradientLex(vt, input) && (d == css_ast.DBackground || d == css_ast.DBackgroundImage || d == css_ast.DBorderImage || d == css_ast.DMaskImage) {
							return true
						}
						if tokenLooksLikeColorLex(vt, input) && d != css_ast.DBackgroundImage && d != css_ast.DBorderImage && d != css_ast.DMaskImage {
							return true
						}
					}
					depth++
				case css_lexer.TCloseParen, css_lexer.TCloseBracket, css_lexer.TCloseBrace:
					if depth > 0 {
						depth--
					}
				default:
					if depth == 0 && d != css_ast.DBackgroundImage && d != css_ast.DBorderImage && d != css_ast.DMaskImage {
						if tokenLooksLikeColorLex(vt, input) {
							// Keep harmless "color: red" / "color: green" used across core/composes/nth-child tests.
							if d == css_ast.DColor && vt.Kind == css_lexer.TIdent {
								val := vt.DecodedText(input)
								if val == "red" || val == "green" {
									continue
								}
							}
							return true
						}
					}
				}
			}
		}
	}
	return false
}

func declsCases() []oracleCase {
	var cases []oracleCase
	add := func(input string, loader config.Loader, flags uint32) {
		if reachesColorSeam(input, loader, flags) {
			panic(fmt.Sprintf("decls case unexpectedly hits color seam: %q (flags=%d)", input, flags))
		}
		cases = append(cases, oracleCase{input: input, loader: loader, flags: flags})
	}
	addColorSeam := func(input string, loader config.Loader, flags uint32) {
		if !reachesColorSeam(input, loader, flags) {
			panic(fmt.Sprintf("expected color seam case did not hit color seam: %q", input))
		}
		cases = append(cases, oracleCase{input: input, loader: loader, flags: flags})
	}

	// 1. Margin, padding, inset (every loop-expanded case from css_parser_test.go + extra boundaries)
	for _, x := range []string{"margin", "padding", "inset"} {
		xTop := x + "-top"
		xRight := x + "-right"
		xBottom := x + "-bottom"
		xLeft := x + "-left"
		if x == "inset" {
			xTop = "top"
			xRight = "right"
			xBottom = "bottom"
			xLeft = "left"
		}

		add("a { "+x+": 0 1px 0 1px }", config.LoaderCSS, 0)
		add("a { "+x+": 0 1px 0px 1px }", config.LoaderCSS, 0)

		mangleInputs := []string{
			"a { " + xTop + ": 0px }",
			"a { " + xRight + ": 0px }",
			"a { " + xBottom + ": 0px }",
			"a { " + xLeft + ": 0px }",
			"a { " + xTop + ": 1px }",
			"a { " + xRight + ": 1px }",
			"a { " + xBottom + ": 1px }",
			"a { " + xLeft + ": 1px }",
			"a { " + x + ": 0 1px 0 0 }",
			"a { " + x + ": 0 1px 2px 1px }",
			"a { " + x + ": 0 1px 0 1px }",
			"a { " + x + ": 0 0 0 0 }",
			"a { " + x + ": 0 0 0 0 !important }",
			"a { " + x + ": 0 1px 0px 1px }",
			"a { " + x + ": 0 1 0px 1px }",
			"a { " + x + ": 1px 2px 3px 4px; " + xTop + ": 5px }",
			"a { " + x + ": 1px 2px 3px 4px; " + xRight + ": 5px }",
			"a { " + x + ": 1px 2px 3px 4px; " + xBottom + ": 5px }",
			"a { " + x + ": 1px 2px 3px 4px; " + xLeft + ": 5px }",
			"a { " + xTop + ": 5px; " + x + ": 1px 2px 3px 4px }",
			"a { " + xRight + ": 5px; " + x + ": 1px 2px 3px 4px }",
			"a { " + xBottom + ": 5px; " + x + ": 1px 2px 3px 4px }",
			"a { " + xLeft + ": 5px; " + x + ": 1px 2px 3px 4px }",
			"a { " + xTop + ": 1px; " + xTop + ": 2px }",
			"a { " + xRight + ": 1px; " + xRight + ": 2px }",
			"a { " + xBottom + ": 1px; " + xBottom + ": 2px }",
			"a { " + xLeft + ": 1px; " + xLeft + ": 2px }",
			"a { " + x + ": 1px; " + x + ": 2px !important }",
			"a { " + xTop + ": 1px; " + xTop + ": 2px !important }",
			"a { " + xRight + ": 1px; " + xRight + ": 2px !important }",
			"a { " + xBottom + ": 1px; " + xBottom + ": 2px !important }",
			"a { " + xLeft + ": 1px; " + xLeft + ": 2px !important }",
			"a { " + x + ": 1px !important; " + x + ": 2px }",
			"a { " + xTop + ": 1px !important; " + xTop + ": 2px }",
			"a { " + xRight + ": 1px !important; " + xRight + ": 2px }",
			"a { " + xBottom + ": 1px !important; " + xBottom + ": 2px }",
			"a { " + xLeft + ": 1px !important; " + xLeft + ": 2px }",
			"a { " + xTop + ": 1px; " + xTop + ": }",
			"a { " + xTop + ": 1px; " + xTop + ": 2px 3px }",
			"a { " + x + ": 1px 2px 3px 4px; " + xLeft + ": -4px; " + xRight + ": -2px }",
			"a { " + x + ": 1px 2px; " + xTop + ": 5px }",
			"a { " + x + ": 1px; " + xTop + ": 5px }",
			"a { " + x + ": 1px 2px 3px 4px; " + xRight + ": calc(1px + var(--x)) }",
			"a { " + xLeft + ": 1px; " + xRight + ": 2px; " + xTop + ": 3px; " + xBottom + ": 4px }",
			"a { " + xLeft + ": 1px; " + xTop + ": 2px; " + xRight + ": 3px; " + xBottom + ": 4px; " + xTop + ": 5px }",
			"a { " + x + ": 1px 2px 3px 4px; " + xRight + ": 5px !important }",
			"a { " + x + ": 1px 2px 3px 4px !important; " + xRight + ": 5px }",
			"a { " + xLeft + ": 1px !important; " + xRight + ": 2px; " + xTop + ": 3px !important; " + xBottom + ": 4px }",
			"a { " + x + ": var(--x) var(--y) var(--z) var(--y) }",
			"a { " + x + ": 1px; " + x + ": 2px; }",
			"a { " + x + ": 1px; " + x + ": 2vw; }",
			"a { " + xLeft + ": 1px; " + xLeft + ": 2px; }",
			"a { " + xLeft + ": 1px; " + xLeft + ": 2vw; }",
			"a { " + x + ": 0 1px 2cm 3%; " + x + ": 4px; }",
			"a { " + x + ": 0 1px 2cm 3%; " + x + ": 4vw; }",
			"a { " + x + ": 0 1px 2cm 3%; " + xLeft + ": 4px; }",
			"a { " + x + ": 0 1px 2cm 3%; " + xLeft + ": 4vw; }",
			"a { " + xLeft + ": 1Q; " + xRight + ": 2Q; " + xTop + ": 3Q; " + xBottom + ": 4Q; }",
			"a { " + xLeft + ": 1Q; " + xRight + ": 2Q; " + xTop + ": 3Q; " + xBottom + ": 0; }",
			// Boundaries: 0, 1, 2, 3, 4, 5 tokens; mixed unsafe units; same unsafe unit; safe units
			"a { " + x + ": ; }",
			"a { " + x + ": 1px 2px 3px 4px 5px; }",
			"a { " + x + ": 1vw 2vw 1vw 2vw; }",
			"a { " + x + ": 1vw 2vh 1vw 2vh; }",
			"a { " + x + ": 0vw 1vw 0vw 1vw; }",
			"a { " + x + ": 1em 2in 3mm 4pc; " + xTop + ": 5pt; }",
			"a { " + x + ": 1% 2% 1% 2%; }",
			"a { " + xTop + ": AUTO; " + xRight + ": auto; " + xBottom + ": auto; " + xLeft + ": auto; }",
			"a { " + x + ": AUTO auto auto auto; }",
			"a { " + x + ": 1vw auto 1vw auto; }",
			"a { " + x + ": 1px; " + xTop + ": 2vw; " + xRight + ": 3px; }",
		}
		for _, css := range mangleInputs {
			add(css, config.LoaderCSS, flagMinifySyntax)
		}
		add("a { "+x+": 1px 2px 3px 4px; "+xTop+": 1px; }", config.LoaderCSS, flagMinifySyntax|flagMinifyWhitespace)
	}

	// Inset lowering with and without minifySyntax / minifyWhitespace
	for _, css := range []string{
		"a { inset: 0; }",
		"a { inset: 0px; }",
		"a { inset: 1px 2px; }",
		"a { inset: 1px 2px 3px; }",
		"a { inset: 1px 2px 3px 4px; }",
		"a { inset: 1px 2px 3px 4px !important; }",
		"a { inset: 1px 2px 3px 4px 5px; }",
		"a { inset: auto; }",
		"a { inset: var(--x); }",
		"a { top: 0; right: 0; bottom: 0; left: 0; }",
		"a { top: 0px; right: 0px; bottom: 0px; left: 0px; }",
		"a { inset: 0px; top: 1px; }",
		"a { top: 1px; inset: 0px; }",
	} {
		for _, flags := range []uint32{
			flagCompatInsetProperty,
			flagCompatInsetProperty | flagMinifySyntax,
			flagCompatInsetProperty | flagMinifyWhitespace,
			flagCompatInsetProperty | flagMinifySyntax | flagMinifyWhitespace,
		} {
			add(css, config.LoaderCSS, flags)
		}
	}

	// 2. Border radius (including loop cases from TestBorderRadius + boundaries)
	for _, x := range []string{"", "-top-left", "-top-right", "-bottom-left", "-bottom-right"} {
		y := "border" + x + "-radius"
		for _, css := range []string{
			"a { " + y + ": 1px; " + y + ": 2px }",
			"a { " + y + ": 1px !important; " + y + ": 2px }",
			"a { " + y + ": 1px; " + y + ": 2px !important }",
			"a { " + y + ": 1px !important; " + y + ": 2px !important }",
			"a { border-radius: 1px; " + y + ": 2px !important; }",
			"a { border-radius: 1px !important; " + y + ": 2px; }",
		} {
			add(css, config.LoaderCSS, flagMinifySyntax)
		}
	}
	for _, css := range []string{
		"a { border-radius: 1px / 2px / 3px }",
		"a { border-radius: 1px / }",
		"a { border-radius: / 1px }",
		"a { border-radius: 1px 2px 3px 4px 5px / 1px }",
		"a { border-radius: 1px / 1px 2px 3px 4px 5px }",
		"a { border-radius: 0px 0px / 0px 0px }",
		"a { border-radius: 1vw 2vw / 1vw 2vw }",
		"a { border-radius: 1vw 2vh / 1vw 2vh }",
		"a { border-radius: 0vw / 0vw }",
		"a { border-top-left-radius: 1px 2px 3px }",
		"a { border-top-left-radius: 0rem 0rem }",
		"a { border-top-left-radius: 1Q 2Q; border-top-right-radius: 1Q 2Q; border-bottom-right-radius: 1Q 2Q; border-bottom-left-radius: 1Q 2Q }",
		"a { border-top-left-radius: 1px 2px; border-top-right-radius: 3px 4px; border-bottom-right-radius: 5px 6px; border-bottom-left-radius: 7px 8px }",
		"a { border-bottom-left-radius: 1px; border-top-left-radius: 2px; border-top-right-radius: 3px; border-bottom-right-radius: 4px; border-top-left-radius: 5px }",
		"a { border-radius: 1px; border-top-left-radius: 2vw; border-top-right-radius: 3px }",
	} {
		add(css, config.LoaderCSS, flagMinifySyntax)
		add(css, config.LoaderCSS, flagMinifySyntax|flagMinifyWhitespace)
	}

	// 3. Box shadow (non-color cases verified; color cases marked with colorSeam=1)
	for _, css := range []string{
		"a { box-shadow: 0px 0px }",
		"a { box-shadow: 0px 0px 0px }",
		"a { box-shadow: 0px 0px 0px 0px }",
		"a { box-shadow: 0px 0px 0px 0px 0px }",
		"a { box-shadow: 1px 2px 0px 0px }",
		"a { box-shadow: 1px 2px 3px 0px }",
		"a { box-shadow: 1px 2px 0px 3px }",
		"a { box-shadow: inset 0px 0px 0px 0px }",
		"a { box-shadow: INSET 0px 0px 0px 0px }",
		"a { box-shadow: 0px 0px 0px 0px inset }",
		"a { box-shadow: inset 0px 0px 0px inset }",
		"a { box-shadow: 0px inset 0px 0px }",
		"a { box-shadow: 0px 0px 0px var(--x) }",
		"a { box-shadow: 1px 2px 0px 0px, 0px 0px 0px 0px inset }",
		"a { box-shadow: 1px 2px 0px , 3px 4px 0px 0px }",
		"a { box-shadow: none }",
		"a { box-shadow: 0px }",
	} {
		for _, flags := range []uint32{0, flagMinifySyntax, flagMinifyWhitespace, flagMinifySyntax | flagMinifyWhitespace} {
			add(css, config.LoaderCSS, flags)
		}
	}
	// Color-seam marker examples
	addColorSeam("a { box-shadow: inset 0px 0px 0px 0px black }", config.LoaderCSS, flagMinifySyntax)
	addColorSeam("a { color: #ffffff }", config.LoaderCSS, flagMinifySyntax)
	addColorSeam("a { background: linear-gradient(red, blue) }", config.LoaderCSS, flagMinifySyntax)
	addColorSeam("a { mask-image: linear-gradient(black, transparent) }", config.LoaderCSS, flagMinifySyntax)

	// 4. Prefixes (all loop-expanded cases from TestPrefixInsertion + custom -moz- width/height)
	webkitKeys := []string{
		"backdrop-filter",
		"box-decoration-break",
		"clip-path",
		"font-kerning",
		"initial-letter",
		"mask",
		"mask-image",
		"mask-origin",
		"mask-position",
		"mask-repeat",
		"mask-size",
		"print-color-adjust",
		"text-decoration-skip",
		"text-emphasis-color",
		"text-emphasis-position",
		"text-emphasis-style",
		"text-orientation",
	}
	for _, key := range webkitKeys {
		add("a { "+key+": url(x.png) }", config.LoaderCSS, flagAllPrefixes)
		add("a { before: value; "+key+": url(x.png); after: value }", config.LoaderCSS, flagAllPrefixes)
		add("a { -webkit-"+key+": url(x.png); "+key+": url(y.png) }", config.LoaderCSS, flagAllPrefixes)
		add("a { "+key+": url(y.png); -webkit-"+key+": url(x.png) }", config.LoaderCSS, flagAllPrefixes)
		add("a { "+key+": url(x.png); "+key+": url(y.png) }", config.LoaderCSS, flagAllPrefixes)
	}
	for _, css := range []string{
		"a { background-clip: TEXT }",
		"a { background-clip: text border-box }",
		"a { background-clip: 123 }",
		"a { position: STICKY }",
		"a { position: sticky absolute }",
		"a { position: -webkit-sticky; position: sticky }",
		"a { width: STRETCH }",
		"a { width: stretch 1px }",
		"a { width: 100px }",
		"a { min-width: stretch; max-width: stretch; height: stretch; min-height: stretch; max-height: stretch }",
		"a { user-select: NONE }",
		"a { user-select: text }",
		"a { user-select: none all }",
		"a { mask-composite: add, subtract, intersect, exclude, ADD, 1px }",
		"a { background-clip: ; position: ; width: ; user-select: ; }",
	} {
		add(css, config.LoaderCSS, flagAllPrefixes)
	}
	// Custom -moz- prefix for width/height -> "-moz-available"
	add("a { width: stretch; height: stretch }", config.LoaderCSS, flagCustomMozWidth)
	add("a { width: -moz-available; width: stretch }", config.LoaderCSS, flagCustomMozWidth)

	// 5. Composes (every form, error, warning deduplication, loader modes)
	composesInputs := []string{
		".foo { composes: bar; color: red }",
		".foo { composes: bar baz qux; color: red }",
		".foo, .bar { composes: baz; display: block }",
		".foo { composes: bar from global; color: red }",
		".foo { composes: bar from GLOBAL; color: red }",
		".foo { composes: bar baz from \"file.css\"; color: red }",
		".foo { composes: bar from url(file.css); color: red }",
		".foo { composes: bar from url(\"file.css\"); color: red }",
		".foo { composes: bar from github; color: red }",
		".foo { composes: from; color: red }",
		".foo { composes: a from; color: red }",
		".foo { composes: a from b c; color: red }",
		".foo { composes: a from 123; color: red }",
		".foo { composes: 123; color: red }",
		".foo { composes: \"str\"; color: red }",
		".foo { composes: url(x.css); color: red }",
		".foo { composes: url(a b); color: red }",
		".foo { composes: 'unterminated\n }",
		".foo { composes: a + b; color: red }",
		".foo { composes: a, b; color: red }",
		".foo { composes: a; composes: b; color: red }",
		".foo { & { composes: bar; color: red } }",
		".foo { :local { composes: bar; color: red } }",
		".foo { :global { composes: bar; color: red } }",
		"& { composes: bar; composes: baz; color: red }",
		".foo& { composes: bar; color: red }",
		".foo.bar { composes: bar; composes: baz; color: red }",
		".foo:hover { composes: bar; color: red }",
		".foo[href] { composes: bar; color: red }",
		".foo .bar { composes: bar; color: red }",
		".foo, div { composes: bar; color: red }",
		".foo { .bar { composes: foo; color: red } }",
		"@page { composes: bar; composes: baz; color: red }",
		"@keyframes k { from { composes: bar; } }",
	}
	for _, css := range composesInputs {
		for _, loader := range []config.Loader{config.LoaderCSS, config.LoaderGlobalCSS, config.LoaderLocalCSS} {
			add(css, loader, 0)
		}
	}

	// 6. Animation & @keyframes
	animationInputs := []string{
		"a { animation: slidein }",
		"a { animation: 3s ease-in 1s 2 reverse both paused slidein }",
		"a { animation: 3s linear 1s infinite alternate running slidein }",
		"a { animation: 3s ease 1s 2.5 normal forwards slidein }",
		"a { animation: ease-out alternate-reverse backwards slidein }",
		"a { animation: ease-in-out step-start slidein }",
		"a { animation: step-end slidein }",
		"a { animation: ease ease }",
		"a { animation: 1 infinite }",
		"a { animation: normal reverse }",
		"a { animation: forwards backwards }",
		"a { animation: running paused }",
		"a { animation: foo bar }",
		"a { animation: 'foo' bar }",
		"a { animation: foo 'bar' }",
		"a { animation: 1s foo, 2s 'bar', 3s none, 4s 'none', 5s inherit, 6s 'inherit' }",
		"a { animation: LINEAR INFINITE NORMAL NONE RUNNING myAnim }",
		"a { animation-name: foo, 'bar', none, 'none', initial, inherit, unset, default, revert, revert-layer, 'initial', 'revert-layer', 123 }",
		"@keyframes none { from { opacity: 0 } }",
		"@keyframes inherit { from { opacity: 0 } }",
		"@keyframes 'none' { from { opacity: 0 } }",
		"@keyframes 'initial' { from { opacity: 0 } }",
		"@keyframes 'revert-layer' { from { opacity: 0 } }",
		"@keyframes foo { from { opacity: 0 } }",
	}
	for _, css := range animationInputs {
		for _, loader := range []config.Loader{config.LoaderCSS, config.LoaderGlobalCSS, config.LoaderLocalCSS} {
			add(css, loader, 0)
		}
	}

	// 7. Container & container-name
	containerInputs := []string{
		"a { container: sidebar / inline-size }",
		"a { container: sidebar card / size }",
		"a { container: none / inline-size }",
		"a { container: initial inherit unset default revert revert-layer / size }",
		"a { container: sidebar }",
		"a { container: sidebar / }",
		"a { container: / inline-size }",
		"a { container: sidebar / inline-size size }",
		"a { container: sidebar 123 / inline-size }",
		"a { container: sidebar / 123 }",
		"a { container-name: sidebar }",
		"a { container-name: sidebar card }",
		"a { container-name: none }",
		"a { container-name: NONE initial inherit unset default revert revert-layer }",
		"a { container-name: sidebar 123 }",
		"a { container-name: 'sidebar' }",
	}
	for _, css := range containerInputs {
		for _, loader := range []config.Loader{config.LoaderCSS, config.LoaderGlobalCSS, config.LoaderLocalCSS} {
			add(css, loader, 0)
		}
	}

	// 8. List style & list-style-type
	listStyleInputs := []string{
		"a { list-style: ; }",
		"a { list-style: custom }",
		"a { list-style: inside custom }",
		"a { list-style: outside custom }",
		"a { list-style: url(a.png) custom }",
		"a { list-style: url(a.png) inside custom }",
		"a { list-style: url(a.png) inside custom extra }",
		"a { list-style: url(a.png) url(b.png) custom }",
		"a { list-style: src('a.png') custom }",
		"a { list-style: linear-gradient(a, b) custom }",
		"a { list-style: repeating-linear-gradient(a, b) custom }",
		"a { list-style: radial-gradient(a, b) custom }",
		"a { list-style: radial-linear-gradient(a, b) custom }",
		"a { list-style: repeating-radial-gradient(a, b) custom }",
		"a { list-style: unknown(a) custom }",
		"a { list-style: src('a.png') src('b.png') custom }",
		"a { list-style: 'bullet' inside }",
		"a { list-style: none custom }",
		"a { list-style: none none custom }",
		"a { list-style: url(a.png) none custom }",
		"a { list-style: inside none custom }",
		"a { list-style: inside outside custom }",
		"a { list-style: foo bar }",
		"a { list-style: decimal }",
		"a { list-style: DECIMAL }",
		"a { list-style: disc }",
		"a { list-style: circle }",
		"a { list-style: square }",
		"a { list-style: ethiopic-numeric }",
		"a { list-style: initial }",
		"a { list-style: revert-layer }",
		"a { list-style: 123 }",
		"a { list-style-type: custom }",
		"a { list-style-type: none }",
		"a { list-style-type: NONE }",
		"a { list-style-type: decimal }",
		"a { list-style-type: lower-roman }",
		"a { list-style-type: trad-chinese-formal }",
		"a { list-style-type: initial }",
		"a { list-style-type: revert-layer }",
		"a { list-style-type: 'bullet' }",
		"a { list-style-type: foo bar }",
	}
	for _, css := range listStyleInputs {
		for _, loader := range []config.Loader{config.LoaderCSS, config.LoaderGlobalCSS, config.LoaderLocalCSS} {
			add(css, loader, 0)
		}
	}

	// 9. Font, font-family, font-weight (boundaries & all keywords)
	fontInputs := []string{
		"a { font-weight: normal; font-weight: NORMAL; font-weight: bold; font-weight: BOLD; font-weight: bolder; font-weight: lighter; font-weight: 400; font-weight: normal bold }",
		"a { font-family: serif, sans-serif, cursive, fantasy, monospace, system-ui, emoji, math, fangsong, ui-serif, ui-sans-serif, ui-monospace, ui-rounded }",
		"a { font-family: SERIF, 'SERIF', 'sans-serif', 'ui-rounded' }",
		"a { font-family: 'Arial', 'Times New Roman', '123foo', '-1foo', '--foo', '', 'a  b', 'a!b', 'café bar' }",
		"a { font-family: foo bar, baz }",
		"a { font-family: initial }",
		"a { font-family: foo initial }",
		"a { font-family: 123 }",
		"a { font-family: 'a' 'b' }",
		// Font weight numeric boundaries: 1 and 1000
		"a { font: 0.999 12px 'Arial' }",
		"a { font: 1 12px 'Arial' }",
		"a { font: 1.5 12px 'Arial' }",
		"a { font: 1000 12px 'Arial' }",
		"a { font: 1000.001 12px 'Arial' }",
		"a { font: 0 12px 'Arial' }",
		"a { font: -1 12px 'Arial' }",
		"a { font: 1e500 12px 'Arial' }",
		// Font stretch, style, variant, weight, sizes
		"a { font: italic small-caps bold ultra-condensed xx-small 'Arial' }",
		"a { font: extra-condensed x-small 'Arial' }",
		"a { font: condensed small 'Arial' }",
		"a { font: semi-condensed medium 'Arial' }",
		"a { font: semi-expanded large 'Arial' }",
		"a { font: expanded x-large 'Arial' }",
		"a { font: extra-expanded xx-large 'Arial' }",
		"a { font: ultra-expanded xxx-large 'Arial' }",
		"a { font: bolder larger 'Arial' }",
		"a { font: lighter smaller 'Arial' }",
		"a { font: oblique 14deg 100% 'Arial' }",
		"a { font: oblique 1rad 12px / 1.5 'Arial' }",
		"a { font: oblique 200grad 12px 'Arial' }",
		"a { font: oblique 0.5turn 12px 'Arial' }",
		"a { font: oblique 12px / }",
		"a { font: oblique }",
		"a { font: normal normal 12px / 24px 'Arial', 'Times New Roman', serif }",
		"a { font: 12px '123' }",
		"a { font: 12px 'Arial' }",
		"a { font: 12px/1.5 'Arial' }",
		"a { font: 12px / 1.5 'Arial' }",
	}
	for _, css := range fontInputs {
		add(css, config.LoaderCSS, flagMinifySyntax)
		add(css, config.LoaderCSS, flagMinifySyntax|flagMinifyWhitespace)
	}

	// 10. Transform (extra boundaries + every matrix3d mask bit + case sensitivity)
	transformInputs := []string{
		"a { transform: MATRIX(2, 0, 0, 2, 0, 0) TRANSLATEX(0px) ROTATEZ(0deg) SKEWX(0deg) }",
		"a { transform: matrix(1, 0, 0, 1, 0) }",
		"a { transform: translate(0px) }",
		"a { transform: translate(1px 2px) }",
		"a { transform: translate(1px, 2px, 3px) }",
		"a { transform: scale(0%) scale(5%) scale(10%) scale(99%) scale(100%) scale(12.5%) scale(12.55%) scale(1e2%) }",
		"a { transform: scale(1, 2, 3) }",
		"a { transform: scale() }",
		"a { transform: scaleX(10%) scaleY(10%) scaleZ(10%) }",
		"a { transform: skew(1deg, 2deg, 3deg) }",
		"a { transform: skewX(1deg, 2deg) skewY(1deg, 2deg) }",
		"a { transform: rotate(0deg, 1deg) rotateX(0deg, 1deg) rotateY(0deg, 1deg) rotateZ(0deg, 1deg) }",
		"a { transform: translate3d(0px, 0px, 0%) }",
		"a { transform: translate3d(1px, 2px) }",
		"a { transform: translateZ(0%) translateZ(0px) }",
		"a { transform: scale3d(100%, 100%, 200%) }",
		"a { transform: scale3d(1, 2) }",
		"a { transform: rotate3d(1, 0, 0, 0deg) rotate3d(0, 1, 0, 0deg) rotate3d(0, 0, 1, 0deg) }",
		"a { transform: rotate3d(1, 0, 0) }",
		"a { transform: perspective(0%) perspective(0px) perspective(1px, 2px) }",
		"a { transform: unknown( 1 , 2 ) }",
		"a { transform: matrix3d(1, 0, 0) }",
	}
	// Test flipping each of the 16 entries in matrix3d(2,0,0,0, 0,3,0,0, 0,0,4,0, 0,0,0,1)
	for idx := 0; idx < 16; idx++ {
		vals := []string{"2", "0", "0", "0", "0", "3", "0", "0", "0", "0", "4", "0", "0", "0", "0", "1"}
		if idx == 0 || idx == 5 || idx == 10 {
			vals[idx] = "1"
		} else if idx == 15 {
			vals[idx] = "0"
		} else {
			vals[idx] = "1"
		}
		transformInputs = append(transformInputs, "a { transform: matrix3d("+strings.Join(vals, ", ")+") }")
	}
	for _, css := range transformInputs {
		add(css, config.LoaderCSS, flagMinifySyntax)
		add(css, config.LoaderCSS, flagMinifySyntax|flagMinifyWhitespace)
	}

	// 11. Calc reduction (all operators, units, precision, rounding, reciprocals, overflow/underflow, invalid)
	calcInputs := []string{
		"a { b: calc() }",
		"a { b: CALC(1px + 2PX) }",
		"a { b: calc(1PX + 2px) }",
		"a { b: calc(10px + 20% + 5px - 10%) }",
		"a { b: calc(2 * 3 * 4) }",
		"a { b: calc(2 * 3px) }",
		"a { b: calc(3px * 2) }",
		"a { b: calc(10px / 2) }",
		"a { b: calc(10px / 0.5) }",
		"a { b: calc(100% * 0.5) }",
		"a { b: calc(x * 0.5) }",
		"a { b: calc(x * 0.1) }",
		"a { b: calc(x * 0.25) }",
		"a { b: calc(x * 0.125) }",
		"a { b: calc(x * 0.05) }",
		"a { b: calc(x * 0.01) }",
		"a { b: calc(x * 2) }",
		"a { b: calc(x / 0.5) }",
		"a { b: calc(x / 0.1) }",
		"a { b: calc(a * b / c * d / e) }",
		"a { b: calc(a + b - c + d - e) }",
		"a { b: calc(a * b + c * d) }",
		"a { b: calc(a * b - c * d) }",
		"a { b: calc(x - (0 - y)) }",
		"a { b: calc(x / (1 / 2)) }",
		"a { b: calc(x / (1 / y)) }",
		"a { b: calc(x / (1px / 2)) }",
		"a { b: calc(2 / 100% * 3) }",
		"a { b: calc(100% * 0.125px) }",
		"a { b: calc(0.00001 + 0) }",
		"a { b: calc(0.000001 + 0) }",
		"a { b: calc(0.015625 + 0) }",
		"a { b: calc(70368744177664.015625 + 0) }",
		"a { b: calc(70368744177664.046875 + 0) }",
		"a { b: calc(-0 + 0) }",
		"a { b: calc(-0 * 1) }",
		"a { b: calc(x + -0) }",
		"a { b: calc(x - -0) }",
		"a { b: calc(1e500 + 1) }",
		"a { b: calc(1e500% + 1%) }",
		"a { b: calc(1e500px + 1px) }",
		"a { b: calc(1e-500 + 1) }",
		"a { b: calc(Infinity + 1) }",
		"a { b: calc(-Infinity + 1) }",
		"a { b: calc(Infinity - Infinity) }",
		"a { b: calc(NaN + 1) }",
		"a { b: calc(1 / Infinity) }",
		"a { b: calc(1 / -Infinity) }",
		"a { b: calc(1+2) }",
		"a { b: calc(1+ 2) }",
		"a { b: calc(1 +2) }",
		"a { b: calc(1- 2) }",
		"a { b: calc(1 -2) }",
		"a { b: calc(2*3) }",
		"a { b: calc(6/2) }",
		"a { b: calc(1 2) }",
		"a { b: calc(1 + ) }",
		"a { b: calc(+ 1) }",
		"a { b: calc(VAR(--x) + 1px) }",
		"a { b: calc((1px + 2px) * (3 + 4)) }",
		"a { b: calc(1px + calc(2px + calc(3px))) }",
	}
	for _, css := range calcInputs {
		add(css, config.LoaderCSS, flagMinifySyntax)
		add(css, config.LoaderCSS, flagMinifySyntax|flagMinifyWhitespace)
	}

	return cases
}
