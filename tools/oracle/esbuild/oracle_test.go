// Writes golden data for the Rust port of "cmd/esbuild" (stdio_protocol.go
// and version.go) by running the real Go implementation on handcrafted and
// generated inputs.
package main

import (
	"bufio"
	"encoding/hex"
	"fmt"
	"os"
	"sort"
	"strings"
	"testing"
)

type oracleRng struct{ state uint64 }

func (r *oracleRng) next() uint64 {
	r.state ^= r.state << 13
	r.state ^= r.state >> 7
	r.state ^= r.state << 17
	return r.state
}

func (r *oracleRng) intn(n int) int { return int(r.next() % uint64(n)) }

func oh(b []byte) string { return hex.EncodeToString(b) }

func serializeValue(sb *strings.Builder, value interface{}) {
	switch v := value.(type) {
	case nil:
		sb.WriteByte('N')
	case bool:
		if v {
			sb.WriteString("B1")
		} else {
			sb.WriteString("B0")
		}
	case int:
		fmt.Fprintf(sb, "I%d;", v)
	case string:
		sb.WriteByte('S')
		sb.WriteString(oh([]byte(v)))
		sb.WriteByte(';')
	case []byte:
		sb.WriteByte('Y')
		sb.WriteString(oh(v))
		sb.WriteByte(';')
	case []interface{}:
		fmt.Fprintf(sb, "A%d:", len(v))
		for _, item := range v {
			serializeValue(sb, item)
		}
	case map[string]interface{}:
		keys := make([]string, 0, len(v))
		for k := range v {
			keys = append(keys, k)
		}
		sort.Strings(keys)
		fmt.Fprintf(sb, "M%d:", len(keys))
		for _, k := range keys {
			sb.WriteString(oh([]byte(k)))
			sb.WriteByte(';')
			serializeValue(sb, v[k])
		}
	default:
		panic(fmt.Sprintf("unexpected value type %T", value))
	}
}

func valueToText(value interface{}) string {
	var sb strings.Builder
	serializeValue(&sb, value)
	return sb.String()
}

func randomBytes(r *oracleRng, maxLen int) []byte {
	n := r.intn(maxLen + 1)
	b := make([]byte, n)
	for i := range b {
		b[i] = byte(r.next())
	}
	return b
}

func randomValue(r *oracleRng, depth int) interface{} {
	// Limit nesting depth so generated packets stay bounded in size.
	maxKind := 7
	if depth <= 0 {
		maxKind = 5
	}
	switch r.intn(maxKind) {
	case 0:
		return nil
	case 1:
		return r.intn(2) == 1
	case 2:
		switch r.intn(5) {
		case 0:
			return 0
		case 1:
			return -1
		case 2:
			return int(uint32(r.next()))
		case 3:
			return -r.intn(100000)
		default:
			return r.intn(100000)
		}
	case 3:
		return string(randomBytes(r, 24))
	case 4:
		return randomBytes(r, 24)
	case 5:
		n := r.intn(5)
		arr := make([]interface{}, n)
		for i := range arr {
			arr[i] = randomValue(r, depth-1)
		}
		return arr
	default:
		n := r.intn(5)
		m := make(map[string]interface{}, n)
		for i := 0; i < n; i++ {
			k := string(randomBytes(r, 12))
			m[k] = randomValue(r, depth-1)
		}
		return m
	}
}

func safeDecodePacket(raw []byte) (p packet, status string) {
	defer func() {
		if r := recover(); r != nil {
			status = "panic"
		}
	}()
	decoded, ok := decodePacket(raw)
	if !ok {
		return packet{}, "false"
	}
	return decoded, "ok"
}

func TestZZOracle(t *testing.T) {
	file, err := os.Create(os.Getenv("ORACLE_OUT"))
	if err != nil {
		t.Fatal(err)
	}
	defer file.Close()
	out := bufio.NewWriter(file)
	defer out.Flush()

	r := &oracleRng{state: 0xD1B54A32D192ED03}

	// Version check
	fmt.Fprintf(out, "version\t%s\n", esbuildVersion)

	// readUint32 boundary and random cases
	u32Inputs := [][]byte{
		{},
		{0x01},
		{0x01, 0x02},
		{0x01, 0x02, 0x03},
		{0x00, 0x00, 0x00, 0x00},
		{0x01, 0x00, 0x00, 0x00},
		{0xff, 0xff, 0xff, 0x7f},
		{0x00, 0x00, 0x00, 0x80},
		{0xff, 0xff, 0xff, 0xff},
		{0x12, 0x34, 0x56, 0x78, 0x9a},
		{0xef, 0xbe, 0xad, 0xde, 0x00, 0x11, 0x22, 0x33},
	}
	for i := 0; i < 60; i++ {
		u32Inputs = append(u32Inputs, randomBytes(r, 10))
	}
	for _, b := range u32Inputs {
		val, left, ok := readUint32(b)
		okFlag := "0"
		if ok {
			okFlag = "1"
		}
		fmt.Fprintf(out, "readu32\t%s\t%s\t%d\t%s\n", oh(b), okFlag, val, oh(left))
	}

	// writeUint32 boundary and random cases
	writeVals := []uint32{0, 1, 0x7f, 0x80, 0xff, 0x100, 0xffff, 0x10000, 0x7fffffff, 0x80000000, 0xffffffff, 0x12345678}
	for _, v := range writeVals {
		res := writeUint32(nil, v)
		fmt.Fprintf(out, "writeu32\t\t%d\t%s\n", v, oh(res))
		prefix := []byte{0xaa, 0xbb}
		res2 := writeUint32(append([]byte{}, prefix...), v)
		fmt.Fprintf(out, "writeu32\t%s\t%d\t%s\n", oh(prefix), v, oh(res2))
	}

	// readLengthPrefixedSlice boundary and random cases
	sliceInputs := [][]byte{
		{},
		{0x00},
		{0x00, 0x00},
		{0x00, 0x00, 0x00},
		{0x00, 0x00, 0x00, 0x00},             // len 0, afterLen 0 (==)
		{0x00, 0x00, 0x00, 0x00, 0xaa},       // len 0, afterLen 1 (>)
		{0x01, 0x00, 0x00, 0x00},             // len 1, afterLen 0 (<)
		{0x01, 0x00, 0x00, 0x00, 0xaa},       // len 1, afterLen 1 (==)
		{0x01, 0x00, 0x00, 0x00, 0xaa, 0xbb}, // len 1, afterLen 2 (>)
		{0x04, 0x00, 0x00, 0x00, 1, 2, 3},    // len 4, afterLen 3 (<)
		{0x04, 0x00, 0x00, 0x00, 1, 2, 3, 4}, // len 4, afterLen 4 (==)
		{0x04, 0x00, 0x00, 0x00, 1, 2, 3, 4, 5},
		{0xff, 0xff, 0xff, 0xff, 1, 2, 3, 4}, // huge length
		{0xff, 0xff, 0xff, 0x7f, 1, 2, 3, 4}, // 2^31-1 length
	}
	for i := 0; i < 80; i++ {
		body := randomBytes(r, 12)
		lenVal := uint32(len(body))
		if i%3 == 1 {
			lenVal++ // one too long
		} else if i%3 == 2 && lenVal > 0 {
			lenVal-- // one shorter (leaves leftover)
		}
		buf := writeUint32(nil, lenVal)
		buf = append(buf, body...)
		sliceInputs = append(sliceInputs, buf)
	}
	for _, b := range sliceInputs {
		sl, left, ok := readLengthPrefixedSlice(b)
		okFlag := "0"
		if ok {
			okFlag = "1"
		}
		fmt.Fprintf(out, "readslice\t%s\t%s\t%s\t%s\n", oh(b), okFlag, oh(sl), oh(left))
	}

	emitPacket := func(p packet) []byte {
		encoded := encodePacket(p)
		reqFlag := "0"
		if p.isRequest {
			reqFlag = "1"
		}
		fmt.Fprintf(out, "packet\t%d\t%s\t%s\t%s\n", p.id, reqFlag, valueToText(p.value), oh(encoded))
		return encoded
	}

	emitDecode := func(raw []byte) {
		p, status := safeDecodePacket(raw)
		if status != "ok" {
			fmt.Fprintf(out, "decode\t%s\t%s\n", oh(raw), status)
			return
		}
		reqFlag := "0"
		if p.isRequest {
			reqFlag = "1"
		}
		reencoded := encodePacket(p)
		fmt.Fprintf(out, "decode\t%s\tok\t%d\t%s\t%s\t%s\n", oh(raw), p.id, reqFlag, valueToText(p.value), oh(reencoded))
	}

	// Handcrafted packets: every type, ID boundaries, large payloads, deep nesting, key sorting
	idBoundaries := []uint32{0, 1, 2, 3, 0x3fffffff, 0x7fffffff, 0x80000000, 0x80000001, 0xffffffff}
	for _, id := range idBoundaries {
		for _, isReq := range []bool{true, false} {
			emitPacket(packet{id: id, isRequest: isReq, value: nil})
		}
	}

	handcraftedValues := []interface{}{
		nil,
		false,
		true,
		0,
		1,
		-1,
		127,
		128,
		255,
		256,
		65535,
		65536,
		0x7fffffff,
		0x80000000,
		0xffffffff,
		-2147483648,
		"",
		"hello",
		"café 🚀",
		string([]byte{0x00, 0x7f, 0x80, 0xfe, 0xff}),
		strings.Repeat("large-string-data-\xff-", 200),
		[]byte{},
		[]byte{0x00, 0x01, 0x7f, 0x80, 0xff},
		[]byte(strings.Repeat("large-bytes-\x00\xff-", 200)),
		[]interface{}{},
		[]interface{}{nil, false, true, 42, "str", []byte{1, 2, 3}},
		map[string]interface{}{},
		map[string]interface{}{
			"z":    1,
			"a":    2,
			"aa":   3,
			"":     4,
			"\x00": 5,
			"\xff": 6,
			"A":    7,
			"B":    8,
		},
		// Deeply nested (6 levels)
		map[string]interface{}{
			"command": "build",
			"key":     7,
			"plugins": []interface{}{
				map[string]interface{}{
					"name": "p1",
					"nested": []interface{}{
						map[string]interface{}{
							"deep": []interface{}{
								map[string]interface{}{
									"leaf":  []byte{0xde, 0xad, 0xbe, 0xef},
									"empty": nil,
									"flag":  true,
								},
							},
						},
					},
				},
			},
		},
	}

	var encodedSamples [][]byte
	for idx, v := range handcraftedValues {
		enc := emitPacket(packet{id: uint32(idx), isRequest: idx%2 == 0, value: v})
		encodedSamples = append(encodedSamples, enc)
	}

	// 450 randomly generated packets with nested arrays & maps
	for i := 0; i < 450; i++ {
		id := uint32(r.next())
		isReq := r.intn(2) == 1
		depth := r.intn(5)
		val := randomValue(r, depth)
		enc := emitPacket(packet{id: id, isRequest: isReq, value: val})
		if i < 60 {
			encodedSamples = append(encodedSamples, enc)
		}
	}

	// Handcrafted decode edge cases (valid non-canonical, false, and panic)
	rawDecodeCases := [][]byte{
		// Truncated header (< 4 bytes -> false)
		{},
		{0x00},
		{0x00, 0x00},
		{0x00, 0x00, 0x00},
		// Header only, missing kind byte (-> panic on bytes[0])
		{0x00, 0x00, 0x00, 0x00},
		// Valid nil, plus trailing bytes
		{0x00, 0x00, 0x00, 0x00, 0},
		{0x01, 0x00, 0x00, 0x00, 0},
		{0x00, 0x00, 0x00, 0x00, 0, 0x99},
		{0x00, 0x00, 0x00, 0x00, 0, 1, 2, 3, 4},
		// Bool: valid (0, 1, non-canonical 2, 127, 255), missing byte (panic), trailing byte (false)
		{0x02, 0x00, 0x00, 0x00, 1, 0},
		{0x02, 0x00, 0x00, 0x00, 1, 1},
		{0x02, 0x00, 0x00, 0x00, 1, 2},
		{0x02, 0x00, 0x00, 0x00, 1, 127},
		{0x02, 0x00, 0x00, 0x00, 1, 255},
		{0x02, 0x00, 0x00, 0x00, 1},
		{0x02, 0x00, 0x00, 0x00, 1, 1, 0},
		// Int: truncated (0, 1, 2, 3 bytes -> false), valid (4 bytes), trailing (5 bytes -> false)
		{0x00, 0x00, 0x00, 0x00, 2},
		{0x00, 0x00, 0x00, 0x00, 2, 1},
		{0x00, 0x00, 0x00, 0x00, 2, 1, 2},
		{0x00, 0x00, 0x00, 0x00, 2, 1, 2, 3},
		{0x00, 0x00, 0x00, 0x00, 2, 1, 2, 3, 4},
		{0x00, 0x00, 0x00, 0x00, 2, 1, 2, 3, 4, 5},
		// String: truncated length, length > remaining, huge length, valid, trailing
		{0x00, 0x00, 0x00, 0x00, 3},
		{0x00, 0x00, 0x00, 0x00, 3, 1, 0},
		{0x00, 0x00, 0x00, 0x00, 3, 2, 0, 0, 0, 'a'},
		{0x00, 0x00, 0x00, 0x00, 3, 0xff, 0xff, 0xff, 0xff, 'a'},
		{0x00, 0x00, 0x00, 0x00, 3, 2, 0, 0, 0, 'a', 'b', 'c'},
		// Bytes: truncated length, length > remaining, huge length, trailing
		{0x00, 0x00, 0x00, 0x00, 4},
		{0x00, 0x00, 0x00, 0x00, 4, 1, 0, 0},
		{0x00, 0x00, 0x00, 0x00, 4, 3, 0, 0, 0, 1, 2},
		{0x00, 0x00, 0x00, 0x00, 4, 0xff, 0xff, 0xff, 0xff},
		{0x00, 0x00, 0x00, 0x00, 4, 1, 0, 0, 0, 1, 2},
		// Array: truncated count, count > 0 missing element (panic), element read failure (false), trailing
		{0x00, 0x00, 0x00, 0x00, 5},
		{0x00, 0x00, 0x00, 0x00, 5, 1, 0},
		{0x00, 0x00, 0x00, 0x00, 5, 1, 0, 0, 0},           // panic on missing element kind
		{0x00, 0x00, 0x00, 0x00, 5, 2, 0, 0, 0, 0},        // 2nd element missing -> panic
		{0x00, 0x00, 0x00, 0x00, 5, 1, 0, 0, 0, 2, 1, 2},  // element int truncated -> false
		{0x00, 0x00, 0x00, 0x00, 5, 0, 0, 0, 0, 0},        // empty array + trailing byte -> false
		// Map: truncated count, truncated key, missing value (panic), value read failure (false),
		// unsorted keys, duplicate keys (last wins)
		{0x00, 0x00, 0x00, 0x00, 6},
		{0x00, 0x00, 0x00, 0x00, 6, 1, 0, 0},
		{0x00, 0x00, 0x00, 0x00, 6, 1, 0, 0, 0},                         // missing key len -> false
		{0x00, 0x00, 0x00, 0x00, 6, 1, 0, 0, 0, 3, 0, 0, 0, 'a', 'b'},   // key truncated -> false
		{0x00, 0x00, 0x00, 0x00, 6, 1, 0, 0, 0, 1, 0, 0, 0, 'a'},        // value missing -> panic
		{0x00, 0x00, 0x00, 0x00, 6, 1, 0, 0, 0, 1, 0, 0, 0, 'a', 2, 1},  // value truncated -> false
		// Unsorted keys ("b" before "a")
		{0x00, 0x00, 0x00, 0x00, 6, 2, 0, 0, 0, 1, 0, 0, 0, 'b', 0, 1, 0, 0, 0, 'a', 1, 1},
		// Duplicate key ("k" = false, then "k" = true -> last wins)
		{0x00, 0x00, 0x00, 0x00, 6, 2, 0, 0, 0, 1, 0, 0, 0, 'k', 1, 0, 1, 0, 0, 0, 'k', 1, 1},
		// Invalid kind tags (-> panic("Invalid packet"))
		{0x00, 0x00, 0x00, 0x00, 7},
		{0x00, 0x00, 0x00, 0x00, 8},
		{0x00, 0x00, 0x00, 0x00, 127},
		{0x00, 0x00, 0x00, 0x00, 128},
		{0x00, 0x00, 0x00, 0x00, 255},
		// Nested invalid kind inside array & map
		{0x00, 0x00, 0x00, 0x00, 5, 1, 0, 0, 0, 7},
		{0x00, 0x00, 0x00, 0x00, 6, 1, 0, 0, 0, 1, 0, 0, 0, 'a', 99},
	}
	for _, raw := range rawDecodeCases {
		emitDecode(raw)
	}

	// Truncations and extensions of real encoded packet payloads
	for _, enc := range encodedSamples {
		payload, _, ok := readLengthPrefixedSlice(enc)
		if !ok {
			t.Fatal("failed to read length prefix of encoded packet")
		}
		// Exact payload
		emitDecode(payload)
		// Truncated at several cut points (including 1 byte before end)
		if len(payload) > 0 {
			emitDecode(payload[:len(payload)-1])
		}
		if len(payload) > 4 {
			cut := r.intn(len(payload))
			emitDecode(payload[:cut])
		}
		// Extended with 1 trailing byte
		ext := append(append([]byte{}, payload...), byte(r.next()))
		emitDecode(ext)
	}
}
