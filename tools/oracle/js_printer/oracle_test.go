// This runs inside the package to exercise the printer at precedence levels
// and with flags which cannot all be selected via Print.
package js_printer

import (
	"bufio"
	"io"
	"os"
	"testing"
)

var traceOutput io.Writer = io.Discard

func TestZZOracle(t *testing.T) {
	file, err := os.Create(os.Getenv("ORACLE_OUT"))
	if err != nil {
		t.Fatal(err)
	}
	defer file.Close()
	output = bufio.NewWriter(file)
	if filename := os.Getenv("ORACLE_TRANSCRIPT_OUT"); filename != "" {
		trace, err := os.Create(filename)
		if err != nil {
			t.Fatal(err)
		}
		defer trace.Close()
		traceOutput = trace
	}
	printerCases()
	helperCases()
	privateCases()
	if err := output.Flush(); err != nil {
		t.Fatal(err)
	}
}
