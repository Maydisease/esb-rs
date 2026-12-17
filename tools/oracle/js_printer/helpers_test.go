package js_printer

import (
	"fmt"
	"github.com/evanw/esbuild/internal/compat"
	"github.com/evanw/esbuild/internal/helpers"
)

func helperCases() {
	names := []string{"", "foo", "0bar", "$", "a\u200cb", "💐", "𐐀", "a𐐀", "a\xffz", "\xed\xa0\x80", "\xc2z", "\xf0\x80\x80\x80", "ab\x00cd", "\uFFFF", "\U00010000", "\U00010001", "\U0010FFFF"}
	for c := 0; c <= 256; c++ {
		names = append(names, "a"+string(rune(c))+"z")
	}
	for _, name := range names {
		for i := 0; i < 4; i++ {
			var unsupported compat.JSFeature
			if i&1 != 0 {
				unsupported = compat.UnicodeEscapes
			}
			ascii := i&2 != 0
			quoted := "-"
			if i&1 == 0 || !helpers.ContainsNonBMPCodePoint(name) {
				quoted = fmt.Sprintf("%x", QuoteIdentifier([]byte(":"), name, unsupported))
			}
			row++
			fmt.Fprintf(output, "H\ti\t%d\t%x\t%s\t%t\t%x\n", i, name, quoted, CanEscapeIdentifier(name, unsupported, ascii), helpers.QuoteForJSON(name, ascii))
		}
	}
}
