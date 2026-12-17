// Writes golden data for the Rust port of "internal/resolver" by
// running the real Go implementation on handcrafted and generated inputs.
// This is a test inside package resolver so it can also check unexported
// DataURL fields (mimeType, data, isBase64).
package resolver

import (
	"bufio"
	"encoding/base64"
	"encoding/hex"
	"fmt"
	"os"
	"strings"
	"testing"

	"github.com/evanw/esbuild/internal/logger"
)

type oracleRng struct{ state uint64 }

func (r *oracleRng) next() uint64 {
	r.state ^= r.state << 13
	r.state ^= r.state >> 7
	r.state ^= r.state << 17
	return r.state
}

func (r *oracleRng) intn(n int) int { return int(r.next() % uint64(n)) }

func oh(s string) string { return hex.EncodeToString([]byte(s)) }

func TestZZOracle(t *testing.T) {
	file, err := os.Create(os.Getenv("ORACLE_OUT"))
	if err != nil {
		t.Fatal(err)
	}
	defer file.Close()
	out := bufio.NewWriter(file)
	defer out.Flush()

	emit := func(url string) {
		parsed, ok := ParseDataURL(url)
		if !ok {
			fmt.Fprintf(out, "dataurl\t%s\t0\n", oh(url))
			return
		}
		mimeEnum := parsed.DecodeMIMEType()
		decoded, decErr := parsed.DecodeData()
		b64Flag := "0"
		if parsed.isBase64 {
			b64Flag = "1"
		}
		if decErr != nil {
			fmt.Fprintf(out, "dataurl\t%s\t1\t%s\t%s\t%s\t%d\terr\t%s\n",
				oh(url), oh(parsed.mimeType), oh(parsed.data), b64Flag, int(mimeEnum), oh(decErr.Error()))
		} else {
			fmt.Fprintf(out, "dataurl\t%s\t1\t%s\t%s\t%s\t%d\tok\t%s\n",
				oh(url), oh(parsed.mimeType), oh(parsed.data), b64Flag, int(mimeEnum), oh(decoded))
		}
	}

	// Non-data URLs and missing commas
	for _, s := range []string{
		"", "d", "da", "dat", "data", "data;", "DATA:,", "DATA:text/css,a",
		" data:,a", "http://example.com/a,b", "data:", "data:text/css",
		"data:text/css;base64", "data:;base64", "data:text/javascript;charset=utf-8",
	} {
		emit(s)
	}

	// MIME types, parameters, and ;base64 suffix boundaries
	mimes := []string{
		"",
		"text/css",
		"text/javascript",
		"application/json",
		"text/plain",
		"image/png",
		"TEXT/CSS",
		"Text/JavaScript",
		"APPLICATION/JSON",
		"text/css ",
		" text/css",
		"text/css;",
		"text/css;charset=utf-8",
		"text/css;charset=utf-8;foo=bar",
		"text/javascript;charset=utf-8",
		"application/json;charset=utf-8",
		"text/css;base64",
		"text/javascript;base64",
		"application/json;base64",
		"text/css;charset=utf-8;base64",
		"text/css;base64;charset=utf-8",
		"text/css;base64;base64",
		";base64",
		";base64;base64",
		"base64",
		";BASE64",
		"text/css;BASE64",
		"text/css;base64 ",
		"text/javascript;a=1;b=2;base64",
		"application/json;;base64",
		";charset=utf-8",
		"text/css;\xff\xfe",
		"\xff/css",
	}
	for _, m := range mimes {
		emit("data:" + m + ",")
		emit("data:" + m + ",YQ==")
		emit("data:" + m + ",hello%20world+1,2")
	}

	// Base64 valid edge cases (all 256 bytes, padding lengths, newlines, non-strict bits)
	allBytes := make([]byte, 256)
	for i := range allBytes {
		allBytes[i] = byte(i)
	}
	emit("data:;base64," + base64.StdEncoding.EncodeToString(allBytes))
	for n := 0; n <= 16; n++ {
		emit("data:;base64," + base64.StdEncoding.EncodeToString(allBytes[:n]))
	}
	emit("data:;base64," + base64.StdEncoding.EncodeToString([]byte(strings.Repeat("0123456789abcdef\xff\x00", 80))))

	base64Cases := []string{
		"",
		"\n",
		"\r",
		"\r\n\r\n",
		"Zg==",
		"Zm8=",
		"Zm9v",
		"Zh==",       // non-canonical trailing bits (non-strict)
		"Zm9=",       // non-canonical trailing bits (non-strict)
		"Z\ng=\r=\n", // newlines everywhere including between ==
		"\r\nZ\rg\n=\r=\r\n",
		"Z\nm\r8\n=",
		"AAAA\r\nBBBB\nCCCC\r",
		"+/+/",
		"///+",
		// Error cases covering every CorruptInputError branch and boundary
		"=",
		"==",
		"A",
		"AB",
		"ABC",
		"A=",
		"A==",
		"A===",
		"AA=",
		"AA=\n",
		"AA=\r\n",
		"AA=A",
		"AA=\nA",
		"AA=\r\n!",
		"AA= ",
		"AA==A",
		"AA==AAAA",
		"AA==\r\nAAAA",
		"AA==\nA",
		"AA==\r\n=",
		"AA===",
		"AAA=A",
		"AAA=AAAA",
		"AAA=\n!",
		"AAA==",
		"AAA= ",
		"A\n",
		"A\nB",
		"\rA\nB\rC",
		"AAAA\nA\rB",
		"AAAAA",
		"AAAAAB",
		"AAAAABC",
		"AAAA=",
		"AAAAA=",
		"AAAAAA=",
		"AAAAAA=B",
		"AAAAAA=\nB",
		"AAAAAA==B",
		"AAAAAAA=B",
		" ",
		"\t",
		"Zg== ",
		" Zg==",
		"Z g==",
		"Zg ==",
		"Zg= =",
		"-_==", // URL-safe alphabet chars are illegal in StdEncoding
		"AA!A",
		"AAA!",
		"\x00AAA",
		"A\x7fAA",
		"AA\x80A",
		"AAA\xff",
		"é==",
	}
	for _, b := range base64Cases {
		emit("data:application/json;base64," + b)
	}

	// Percent-escaped valid & invalid edge cases
	// All 256 byte escapes in upper and lower case
	var upperAll, lowerAll strings.Builder
	for i := 0; i < 256; i++ {
		fmt.Fprintf(&upperAll, "%%%02X", i)
		fmt.Fprintf(&lowerAll, "%%%02x", i)
	}
	emit("data:text/css," + upperAll.String())
	emit("data:text/css," + lowerAll.String())

	percentCases := []string{
		"",
		"plain text without escapes",
		"a+b+c",
		"a+b%20c%2Bd",
		"%25",
		"%2520",
		"%00%0a%0A%0f%0F%10%7f%80%aF%Fa%ff%FF",
		"hello,world,with,commas",
		"café 🚀",
		"\x00\x01\x7f\x80\xfe\xff",
		// Boundary characters adjacent to hex digits: '/', ':', '@', 'G', '`', 'g'
		"%",
		"a%",
		"%0",
		"%a",
		"%F",
		"%G",
		"a%0",
		"%/0",
		"%:0",
		"%@0",
		"%G0",
		"%`0",
		"%g0",
		"%0/",
		"%0:",
		"%0@",
		"%0G",
		"%0`",
		"%0g",
		"ok%20%G0rest",
		"ok%20%0Grest",
		"%%20",
		"%2%20",
		"%+0",
		"% 0",
		"%0 ",
		"%\n0",
		"%é",
		"%\xff",
		"%\xff\xfe",
		"%\xff\xfe\xfd",
		"%0\xff",
		"%\x00\x07\x1b",
		"%\"\\",
	}
	for _, p := range percentCases {
		emit("data:text/javascript," + p)
	}

	// Randomly generated cases (deterministic PRNG)
	r := &oracleRng{state: 0x9E3779B97F4A7C15}
	prefixes := []string{"data:", "data:", "data:", "data:", "DATA:", "http:", ""}
	b64Alphabet := "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/=\r\n -_!\xff"
	pctAlphabet := "abcXYZ0123456789%+-_.,;/:#?@Gg`/\r\n\t \xff\xfe\x00"

	// 500 random valid base64 payloads (with occasional newlines inserted)
	for i := 0; i < 500; i++ {
		n := r.intn(64)
		raw := make([]byte, n)
		for j := range raw {
			raw[j] = byte(r.intn(256))
		}
		enc := base64.StdEncoding.EncodeToString(raw)
		if r.intn(3) == 0 && len(enc) > 0 {
			pos := r.intn(len(enc) + 1)
			nl := "\n"
			if r.intn(2) == 0 {
				nl = "\r\n"
			}
			enc = enc[:pos] + nl + enc[pos:]
		}
		m := mimes[r.intn(len(mimes))]
		if !strings.HasSuffix(m, ";base64") {
			m += ";base64"
		}
		emit("data:" + m + "," + enc)
	}

	// 500 random noisy base64 inputs (tests error offsets and malformed padding)
	for i := 0; i < 500; i++ {
		n := r.intn(24)
		buf := make([]byte, n)
		for j := range buf {
			buf[j] = b64Alphabet[r.intn(len(b64Alphabet))]
		}
		m := mimes[r.intn(len(mimes))]
		if !strings.HasSuffix(m, ";base64") {
			m += ";base64"
		}
		emit("data:" + m + "," + string(buf))
	}

	// 500 random percent-encoded / mixed data URLs
	for i := 0; i < 500; i++ {
		p := prefixes[r.intn(len(prefixes))]
		m := mimes[r.intn(len(mimes))]
		sep := ","
		if r.intn(15) == 0 {
			sep = ""
		}
		n := r.intn(32)
		var sb strings.Builder
		for j := 0; j < n; j++ {
			if r.intn(4) == 0 {
				fmt.Fprintf(&sb, "%%%02x", r.intn(256))
			} else {
				sb.WriteByte(pctAlphabet[r.intn(len(pctAlphabet))])
			}
		}
		emit(p + m + sep + sb.String())
	}

	oracleESM(out)
	oraclePackage(out)
	oracleTSConfig(out)
	yarnOracle(out)
	oracleResolver(out)
	oracleDirectories(out)
	oraclePackages(out)
	oracleFiles(out)
}

// Use a dash for an empty trailing hex field so the TSV ends in visible text.
func trailingHex(s string) string {
	if s == "" {
		return "-"
	}
	return oh(s)
}

func oracleMessages(msgs []logger.Msg) string {
	if len(msgs) == 0 {
		return "-"
	}
	var out strings.Builder
	for _, msg := range msgs {
		fmt.Fprintf(&out, "|%d,%d,%x", msg.Kind, msg.ID, msg.PluginName)
		for _, data := range append([]logger.MsgData{msg.Data}, msg.Notes...) {
			fmt.Fprintf(&out, ";%x,%t", data.Text, data.DisableMaximumWidth)
			if loc := data.Location; loc != nil {
				fmt.Fprintf(&out, ",%x,%x,%x,%d,%d,%d,%x,%x", loc.File.Abs, loc.File.Rel, loc.Namespace, loc.Line, loc.Column, loc.Length, loc.LineText, loc.Suggestion)
			}
		}
	}
	return out.String()
}
