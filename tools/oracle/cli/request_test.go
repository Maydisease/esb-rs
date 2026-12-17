package cli

import (
	"encoding/json"
	"fmt"
	"os"
	"os/exec"
	"path/filepath"
	"strings"
	"testing"
)

// serveImpl's OnRequest closure isn't exported and a successful server never
// returns. Compile the assignment verbatim in an extra test using a Go overlay.
// This lets us supply arbitrary status codes and times without using a socket.
func emitRequests(t *testing.T) {
	source, err := os.ReadFile("cli_impl.go")
	if err != nil {
		t.Fatal(err)
	}
	const marker = "serveOptions.OnRequest = func("
	_, rest, ok := strings.Cut(string(source), marker)
	body, _, end := strings.Cut(rest, "// Validate build options")
	if !ok || !end {
		t.Fatal("cannot locate serveImpl request callback")
	}
	testSource := `package cli
import (
    "fmt"
    "os"
    "testing"
    "github.com/evanw/esbuild/internal/logger"
    "github.com/evanw/esbuild/pkg/api"
)
func TestZZRequest(t *testing.T) {
    out, err := os.Create(os.Getenv("REQUEST_OUT"))
    if err != nil { t.Fatal(err) }
    defer out.Close()
    for _, color := range []bool{false,true} {
        filteredArgs := []string{fmt.Sprintf("--color=%t", color)}
        var serveOptions api.ServeOptions
        ` + marker + body + `
        for _, status := range []int{-1, 0, 100, 199, 200, 201, 298, 299, 300, 301, 398, 399, 400, 404, 500, 2147483647} {
            args := api.ServeOnRequestArgs{RemoteAddress:"[::1]:8080", Method:"GET", Path:"/雪/\"a\"\\b\t\n\x00", Status:status, TimeInMS:17}
            text := captureStderr(func(){ serveOptions.OnRequest(args) })
            fmt.Fprintf(out,"request\t%t\t%s\t%s\t%s\t%d\t%d\t%s\n",color,oh(args.RemoteAddress),oh(args.Method),oh(args.Path),status,args.TimeInMS,oh(text))
        }
    }
}
`
	dir := t.TempDir()
	testPath := filepath.Join(dir, "request_test.go")
	if err := os.WriteFile(testPath, []byte(testSource), 0600); err != nil {
		t.Fatal(err)
	}
	overlay, err := json.Marshal(map[string]map[string]string{"Replace": {"zz_request_callback_test.go": testPath}})
	if err != nil {
		t.Fatal(err)
	}
	overlayPath := filepath.Join(dir, "overlay.json")
	if err := os.WriteFile(overlayPath, overlay, 0600); err != nil {
		t.Fatal(err)
	}
	output := filepath.Join(dir, "request.tsv")
	cmd := exec.Command("go", "test", "-count=1", "-overlay", overlayPath, "-run", "^TestZZRequest$", ".")
	cmd.Env = append(os.Environ(), "REQUEST_OUT="+output)
	if log, err := cmd.CombinedOutput(); err != nil {
		t.Fatalf("%v\n%s", err, log)
	}
	data, err := os.ReadFile(output)
	if err != nil {
		t.Fatal(err)
	}
	if _, err := fmt.Fprint(oracleOut, string(data)); err != nil {
		t.Fatal(err)
	}
}
