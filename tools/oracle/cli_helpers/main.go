// Generate with tools/run_oracle.sh cli_helpers.
package main

import (
	"fmt"
	"strings"

	"github.com/evanw/esbuild/internal/cli_helpers"
)

func main() {
	seen := make(map[string]bool)
	check := func(text string) {
		if seen[text] {
			return
		}
		seen[text] = true
		loader, err := cli_helpers.ParseLoader(text)
		if err == nil {
			fmt.Printf("ok\t%x\t%d\n", text, loader)
		} else {
			// The error already quotes all control characters and invalid bytes.
			fmt.Printf("err\t%x\t%d\t%s\t%s\n", text, loader, err.Text, err.Note)
		}
	}

	for _, name := range []string{
		"base64", "binary", "copy", "css", "dataurl", "default", "empty", "file",
		"global-css", "js", "json", "jsx", "local-css", "text", "ts", "tsx",
	} {
		check(name)
		check(strings.ToUpper(name))
		for i := 0; i <= len(name); i++ {
			check(name[:i])
			if i < len(name) {
				check(name[:i] + name[i+1:])
				check(name[:i] + strings.ToUpper(name[i:i+1]) + name[i+1:])
			}
			for _, insert := range []string{" ", ".", "-", "_", "\t", "\n", "\x00", "\xff", "\"", "\\"} {
				check(name[:i] + insert + name[i:])
			}
		}
	}
	for i := 0; i < 256; i++ {
		b := string([]byte{byte(i)})
		check(b)
		check("js" + b)
		check(b + "tsx")
	}
	for _, text := range []string{
		"none", "json-with-type", "data-url", "global_css", "ts\xed\xa0\x80", "\xff\xfe",
		"\x00\a\b\f\n\r\t\v\x1b\"\\", "\xc0\x80", "\xf0\x9f", "js\u00a0", "\u00ad\u2028\u2029",
		"中文", "K", "\ufeffjs", "👋\u200d🧑", "�", "\U0010ffff", strings.Repeat("js", 8192),
	} {
		check(text)
	}

	for _, text := range []string{"", "a", "bad\nflag", "中文", "\x00\t\""} {
		for _, note := range []string{"", "hint", "a\nb", "💡"} {
			err := cli_helpers.MakeErrorWithNote(text, note)
			fmt.Printf("make\t%x\t%x\t%q\t%q\n", text, note, err.Text, err.Note)
		}
	}
}
