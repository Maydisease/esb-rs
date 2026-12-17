// Writes golden data for internal/go_std from Go's real standard library.
//
// String lines are: hex(input) TAB hex(%q) TAB runes TAB lastRune TAB base64
// where "runes" is a comma-separated list of "offset:codepoint" pairs from a
// "for range" loop and "lastRune" is "codepoint:width". Other lines start
// with the name of the operation.
package main

import (
	"bufio"
	"encoding/base32"
	"encoding/base64"
	"encoding/hex"
	"fmt"
	"math"
	"os"
	"strconv"
	"strings"
	"unicode/utf8"

	"github.com/evanw/esbuild/internal/xxhash"
)

type rng struct{ state uint64 }

func (r *rng) next() uint64 {
	r.state ^= r.state << 13
	r.state ^= r.state >> 7
	r.state ^= r.state << 17
	return r.state
}

func formatIntCase(out *bufio.Writer, value int64, base int) {
	defer func() {
		if err := recover(); err != nil {
			fmt.Fprintf(out, "fmti-panic\t%d\t%d\t%s\n", value, base, err)
		}
	}()
	fmt.Fprintf(out, "fmti\t%d\t%d\t%s\n", value, base, strconv.FormatInt(value, base))
}

func base32Cases(out *bufio.Writer, r *rng) {
	emit := func(kind string, src []byte) {
		fmt.Fprintf(out, "base32\t%x\t%s\t%s\n", src, base32.StdEncoding.EncodeToString(src), kind)
	}
	all := make([]byte, 256)
	for i := range all {
		all[i] = byte(i)
		emit("byte", all[i:i+1])
	}
	emit("all", all)
	for n := 0; n <= 64; n++ {
		buf := make([]byte, n)
		for i := range buf {
			buf[i] = byte(r.next())
		}
		emit("random", buf)
		if n > 1 {
			emit("sequence", all[:n])
		}
	}

	// Use the same eight-byte digest as bundler.HashForFileName.
	for n := 0; n < 256; n++ {
		h := xxhash.New()
		h.Write(all[:n])
		emit("xxhash", h.Sum(nil))
	}

	// The large input from encoding/base32's TestBig.
	const alpha = "0123456789abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ"
	raw := make([]byte, 3*1000+1)
	for i := range raw {
		raw[i] = alpha[i%len(alpha)]
	}
	emit("big", raw)
}

func main() {
	inputs := []string{
		"", "abc", "a\"b\\c", "\a\b\f\n\r\t\v", "\x00\x1f\x7f", "\xff\x80", "\xed\xa0\x80",
		"café 世界 😀", "\u00ad\u2028\ufeff", "\U000e0001", "\ufffd", "\xe2\x82", "\xe2\x82a",
		"a\xe2\x82b\u20acc", "\xc0\x80", "\xf4\x90\x80\x80", "\xf0\x9f\x98", "'single'", "`tick`",
		"\u0378\u0379\u200b\u00a0\u3000\U0001F1E6", "\U0010FFFF\uE000\uFFFE\uFFFF",
	}

	// Random strings that mix ASCII, valid multi-byte sequences, and garbage
	r := rng{state: 0x9E3779B97F4A7C15}
	for i := 0; i < 3000; i++ {
		var sb strings.Builder
		n := int(r.next() % 12)
		for j := 0; j < n; j++ {
			switch r.next() % 6 {
			case 0:
				sb.WriteByte(byte(r.next()))
			case 1:
				sb.WriteByte(byte(r.next() % 0x80))
			case 2:
				sb.WriteRune(rune(r.next() % 0x800))
			case 3:
				sb.WriteRune(rune(r.next() % 0x10000))
			case 4:
				sb.WriteRune(rune(r.next() % 0x110000))
			case 5:
				// A truncated multi-byte sequence
				var buf [4]byte
				w := utf8.EncodeRune(buf[:], rune(0x80+r.next()%0x10FF80))
				sb.Write(buf[:w-1])
			}
		}
		inputs = append(inputs, sb.String())
	}

	out := bufio.NewWriter(os.Stdout)
	defer out.Flush()

	// Formatting numbers
	floats := []float64{0, math.Copysign(0, -1), 1, -1, 0.5, 100000, 999999, 1000000, 1234567, 1234567.5, 0.0001, 0.00001, 0.000123456, 123456.7,
		1e21, 1e-7, 1.5e300, 5e-324, math.MaxFloat64, math.Inf(1), math.Inf(-1), math.NaN(), 0.1, 0.3, 1.0 / 3, 255, 4294967296, 9007199254740993,
		12345678, 123456789012, 1e5, 1e6, 99999.9, 0.1 + 0.2, 3.14159, 2.5e-5, 123e-20}
	for i := 0; i < 3000; i++ {
		bits := r.next()
		switch i % 4 {
		case 0:
			floats = append(floats, math.Float64frombits(bits))
		case 1:
			floats = append(floats, float64(int64(bits%2000000))-1000000)
		case 2:
			floats = append(floats, float64(bits%100000000)/float64(uint64(1)<<(bits>>32%40)))
		default:
			floats = append(floats, float64(bits%1000)*math.Pow(10, float64(int(bits>>20%60)-30)))
		}
	}
	for _, f := range floats {
		fmt.Fprintf(out, "fmtg\t%016x\t%s\n", math.Float64bits(f), strconv.FormatFloat(f, 'g', -1, 64))
	}

	// Numbers that are exactly halfway between two shorter decimals.
	// These are all finite. Their shortest decimal round-trips to the exact
	// input bits, so store it only once to keep the golden file under 3 MB.
	for i := 0; i < 20000; i++ {
		bits := r.next()
		a := float64(bits%(1<<53)) / float64(uint64(1)<<(bits>>53%64))
		b := (float64(bits%100000000000) + 0.5) / float64(uint64(1)<<(bits>>40%30))
		for _, f := range [...]float64{a, b} {
			fmt.Fprintf(out, "fmtgr\t%s\n", strconv.FormatFloat(f, 'g', -1, 64))
		}
	}

	// Case folding and case conversion. These lines start with a letter so
	// they can be told apart from the lines below, which start with hex.
	letters := []string{"a", "A", "k", "K", "\u212A", "s", "S", "\u017F", "\u03C3", "\u03C2", "\u03A3", "\u00DF", "\u1E9E", "i", "I",
		"\u0130", "\u0131", "\u01C4", "\u01C5", "\u01C6", "\u00E9", "\u00C9", "e\u0301", "\u4E16", "1", "-", "\U00010400", "\U00010428",
		"\u1E60", "\u1E61", "\u1E9B", "\u0345", "\u0399", "\u03B9", "\u1FBE", "ss", "SS", "\uFB00", "ff"}
	for i := 0; i < 4000; i++ {
		var a, b strings.Builder
		for j, n := 0, int(r.next()%4); j < n; j++ {
			a.WriteString(letters[r.next()%uint64(len(letters))])
			b.WriteString(letters[r.next()%uint64(len(letters))])
		}
		if r.next()%3 == 0 {
			b.Reset()
			b.WriteString(strings.ToUpper(a.String()))
		}
		fmt.Fprintf(out, "fold\t%s\t%s\t%t\t%s\t%s\n", hex.EncodeToString([]byte(a.String())), hex.EncodeToString([]byte(b.String())),
			strings.EqualFold(a.String(), b.String()), hex.EncodeToString([]byte(strings.ToLower(a.String()))),
			hex.EncodeToString([]byte(strings.ToUpper(a.String()))))
	}
	for _, input := range inputs {
		var runes []string
		for i, c := range input {
			runes = append(runes, fmt.Sprintf("%d:%d", i, c))
		}
		last, width := utf8.DecodeLastRuneInString(input)
		fmt.Fprintf(out, "%s\t%s\t%s\t%d:%d\t%s\n",
			hex.EncodeToString([]byte(input)),
			hex.EncodeToString([]byte(fmt.Sprintf("%q", input))),
			strings.Join(runes, ","),
			last, width,
			base64.StdEncoding.EncodeToString([]byte(input)))
	}

	// All bases, including the sign and the points where the digit count changes.
	for base := 2; base <= 36; base++ {
		b := int64(base)
		for _, value := range []int64{math.MinInt64, math.MinInt32, -b, -1, 0, 1, b - 1, b, b + 1, b*b - 1, b * b,
			99, 100, math.MaxInt32, math.MaxUint32, math.MaxInt64} {
			formatIntCase(out, value, base)
		}
		for i := 0; i < 64; i++ {
			formatIntCase(out, int64(r.next()), base)
		}
	}
	for _, base := range []int{math.MinInt32, -1, 0, 1, 37, math.MaxInt32} {
		formatIntCase(out, 0, base)
	}

	mathCases(out, &r)
	pathCases(out, &r)
	sniffCases(out, &r)
	base32Cases(out, &r)
}
