// Writes golden data for the Rust port of "internal/helpers" by running the
// real Go implementation on generated inputs. See the logger oracle for the
// format.
package main

import (
	"bufio"
	"encoding/hex"
	"fmt"
	"math"
	"os"
	"strings"
	"unicode/utf8"

	"github.com/evanw/esbuild/internal/helpers"
)

type rng struct{ state uint64 }

func (r *rng) next() uint64 {
	r.state ^= r.state << 13
	r.state ^= r.state >> 7
	r.state ^= r.state << 17
	return r.state
}

func (r *rng) intn(n int) int { return int(r.next() % uint64(n)) }

func (r *rng) pick(items []string) string { return items[r.intn(len(items))] }

var out = bufio.NewWriter(os.Stdout)

func h(s string) string { return hex.EncodeToString([]byte(s)) }

func b(v bool) string {
	if v {
		return "1"
	}
	return "0"
}

func emit(fields ...string) {
	out.WriteString(strings.Join(fields, "\t"))
	out.WriteByte('\n')
}

// A mix of ASCII, escapes, valid multi-byte sequences, WTF-8, and garbage
func randomText(r *rng, maxPieces int) string {
	var sb strings.Builder
	for i, n := 0, r.intn(maxPieces+1); i < n; i++ {
		switch r.intn(10) {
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
		case 6:
			// A WTF-8 encoded surrogate
			c := 0xD800 + r.next()%0x800
			sb.Write([]byte{0xE0 | byte(c>>12), 0x80 | byte(c>>6)&0x3F, 0x80 | byte(c)&0x3F})
		case 7:
			sb.WriteString(r.pick([]string{"\"", "'", "\\", "\n", "\r", "\t", "\b", "\f", "\uFEFF", "\u2028", "#", "%", "%41", "%zz", " "}))
		default:
			sb.WriteString(r.pick([]string{"a", "foo", "</script", "</SCRIPT>", "</style>", "</", "<", "/", "*", "**", "node_modules", "\\"}))
		}
	}
	return sb.String()
}

func u16s(values []uint16) string {
	parts := make([]string, len(values))
	for i, v := range values {
		parts[i] = fmt.Sprint(v)
	}
	return strings.Join(parts, ",")
}

func bits(f helpers.F64) string { return fmt.Sprintf("%016x", math.Float64bits(f.Value())) }

func main() {
	defer out.Flush()
	r := &rng{state: 0xD1B54A32D192ED03}

	for i := 0; i < 3000; i++ {
		// Note: "QuoteForJSON" loops forever in Go if the text ends in the middle
		// of a multi-byte sequence (i.e. there are fewer bytes left than the
		// lead byte calls for), so make sure that never happens
		text := randomText(r, 10) + "..."
		asciiOnly := r.intn(2) == 0
		emit("quote", h(text), b(asciiOnly), h(string(helpers.QuoteSingle(text, asciiOnly))), h(string(helpers.QuoteForJSON(text, asciiOnly))))
	}

	for i := 0; i < 2000; i++ {
		text := randomText(r, 10)
		utf16 := helpers.StringToUTF16(text)
		emit("utf16", h(text), u16s(utf16), h(helpers.UTF16ToString(utf16)), b(helpers.ContainsNonBMPCodePoint(text)),
			b(helpers.ContainsNonBMPCodePointUTF16(utf16)), fmt.Sprint(helpers.HashCombineString(uint32(r.next()>>40), text)),
			fmt.Sprint(uint32(r.state>>40)))
	}

	for i := 0; i < 2000; i++ {
		var utf16 []uint16
		for j, n := 0, r.intn(8); j < n; j++ {
			switch r.intn(4) {
			case 0:
				utf16 = append(utf16, uint16(0xD800+r.next()%0x400))
			case 1:
				utf16 = append(utf16, uint16(0xDC00+r.next()%0x400))
			case 2:
				utf16 = append(utf16, uint16(r.next()%0x80))
			default:
				utf16 = append(utf16, uint16(r.next()))
			}
		}
		text := helpers.UTF16ToString(utf16)
		valid, bad, ok := helpers.UTF16ToStringWithValidation(utf16)
		other := randomText(r, 3)
		emit("utf16raw", u16s(utf16), h(text), b(ok), h(valid), fmt.Sprint(bad), b(helpers.UTF16EqualsString(utf16, text)),
			h(other), b(helpers.UTF16EqualsString(utf16, other)), b(helpers.UTF16EqualsString(utf16, text+"x")))

		// Decode the WTF-8 back into code points
		var decoded []string
		for j := 0; j < len(text); {
			c, width := helpers.DecodeWTF8Rune(text[j:])
			decoded = append(decoded, fmt.Sprintf("%d:%d", c, width))
			if width == 0 {
				break
			}
			j += width
		}
		emit("wtf8", h(text), strings.Join(decoded, ","))
	}

	for i := 0; i < 1500; i++ {
		text := randomText(r, 12)
		var decoded []string
		for j := 0; j < len(text); {
			c, width := helpers.DecodeWTF8Rune(text[j:])
			decoded = append(decoded, fmt.Sprintf("%d:%d", c, width))
			if width == 0 {
				break
			}
			j += width
		}
		emit("wtf8", h(text), strings.Join(decoded, ","))

		tag := r.pick([]string{"/script", "/style", ""})
		emit("closingtag", h(text), h(tag), h(helpers.EscapeClosingTag(text, tag)))

		percent, ok := helpers.EncodeStringAsPercentEscapedDataURL("text/plain", text)
		emit("dataurl", h(text), h(helpers.EncodeStringAsShortestDataURL("text/plain", text)), b(ok), h(percent))
	}

	for i := 0; i < 600; i++ {
		var sb strings.Builder
		for j, n := 0, r.intn(8); j < n; j++ {
			sb.WriteString(r.pick([]string{"/", "\\", "*", "**", "***", "a", "src", ".js", "node_modules", "é"}))
		}
		text := sb.String()
		pattern := helpers.ParseGlobPattern(text)
		var parts []string
		for _, part := range pattern {
			parts = append(parts, fmt.Sprintf("%s:%d", h(part.Prefix), part.Wildcard))
		}
		emit("glob", h(text), strings.Join(parts, ","), h(helpers.GlobPatternToString(pattern)), b(helpers.IsInsideNodeModules(text)))
	}

	for _, ext := range []string{".js", ".JS", ".Css", ".png", ".woff2", ".unknown", "", "js", ".WEBMANIFEST", ".g\u0130f", ".\u212Aml", ".HTM\u0141"} {
		emit("mime", h(ext), h(helpers.MimeTypeByExtension(ext)))
	}

	valid := []string{"background", "color", "margin", "abc", "abcd", "padding-left", "naïve", "width", "widths"}
	detector := helpers.MakeTypoDetector(valid)
	for _, typo := range []string{"backgroud", "bckground", "backgroundd", "colr", "collor", "color", "abc", "ab", "abd", "abcde", "acbd",
		"paddingleft", "padding_left", "nave", "naïïve", "naive", "widt", "widthss", "widths", "", "x"} {
		corrected, ok := detector.MaybeCorrectTypo(typo)
		emit("typo", h(strings.Join(valid, ",")), h(typo), b(ok), h(corrected))
	}

	floats := []float64{0, math.Copysign(0, -1), 1, -1, 0.5, -0.5, 1.5, 2.5, -2.5, 1e300, -1e300, math.Inf(1), math.Inf(-1), math.NaN(),
		0.1, 0.2, 0.3, 1.0 / 3.0, 255, 4.35, 100.5, 5e-324}
	for i := 0; i < 600; i++ {
		x := helpers.NewF64(floats[r.intn(len(floats))])
		y := helpers.NewF64(floats[r.intn(len(floats))])
		z := helpers.NewF64(floats[r.intn(len(floats))])
		emit("float", bits(x), bits(y), bits(z),
			bits(helpers.Min2(x, y)), bits(helpers.Max2(x, y)), bits(helpers.Min3(x, y, z)), bits(helpers.Max3(x, y, z)),
			bits(helpers.Lerp(x, y, z)), bits(x.Round()), bits(x.Floor()), bits(x.Ceil()), bits(x.Abs().Sqrt()), bits(x.Neg()),
			bits(x.WithSignFrom(y)), bits(x.Add(y).Mul(z)), bits(x.Sub(y).Div(z)), bits(x.Squared()), bits(x.Cubed()),
			b(x.IsNaN()))
	}

	floatBlocks()

	for i := 0; i < 100; i++ {
		var items []string
		fields := []string{"quotedlist"}
		for j, n := 0, r.intn(4); j < n; j++ {
			// These are always valid UTF-8 in practice
			item := strings.ToValidUTF8(randomText(r, 4), "?")
			items = append(items, item)
			fields = append(fields, h(item))
		}
		emit(append(fields, h(helpers.StringArrayToQuotedCommaSeparatedString(items)))...)
	}

	for i := 0; i < 200; i++ {
		var j helpers.Joiner
		fields := []string{"joiner"}
		count := r.intn(6)
		fields = append(fields, fmt.Sprint(count))
		for k := 0; k < count; k++ {
			text := randomText(r, 4)
			isString := r.intn(2) == 0
			if isString {
				j.AddString(text)
			} else {
				j.AddBytes([]byte(text))
			}
			if r.intn(4) == 0 {
				j.EnsureNewlineAtEnd()
				fields = append(fields, b(isString), h(text), "1")
			} else {
				fields = append(fields, b(isString), h(text), "0")
			}
		}
		emit(append(fields, fmt.Sprint(j.Length()), fmt.Sprint(j.LastByte()), b(j.Contains("foo", []byte("foo"))), h(string(j.Done())))...)
	}

	for i := 0; i < 100; i++ {
		count := uint(1 + r.intn(40))
		a := helpers.NewBitSet(count)
		var set []string
		for j, n := 0, r.intn(6); j < n; j++ {
			bit := uint(r.intn(int(count)))
			a.SetBit(bit)
			set = append(set, fmt.Sprint(bit))
		}
		var has []string
		for bit := uint(0); bit < count; bit++ {
			has = append(has, b(a.HasBit(bit)))
		}
		emit("bitset", fmt.Sprint(count), strings.Join(set, ","), strings.Join(has, ""), h(a.String()))
	}

	fileURLCases()
}
