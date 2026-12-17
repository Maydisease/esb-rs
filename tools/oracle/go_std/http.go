package main

import (
	"bufio"
	"encoding/binary"
	"fmt"
	"net/http"
	"strings"
)

func sniffCases(out *bufio.Writer, r *rng) {
	seen := make(map[string]bool)
	emit := func(s string) {
		if !seen[s] {
			seen[s] = true
			fmt.Fprintf(out, "sniff\t%x\t%s\n", s, http.DetectContentType([]byte(s)))
		}
	}

	// Exercise every byte both as text and in the two syntactic positions
	// whose whitespace and tag-terminator rules differ.
	for i := 0; i < 256; i++ {
		b := string([]byte{byte(i)})
		emit(b)
		emit("a" + b + "z")
		emit(b + "<html>")
		emit("<html" + b)
	}

	for _, tag := range []string{
		"<!DOCTYPE HTML", "<HTML", "<HEAD", "<SCRIPT", "<IFRAME", "<H1",
		"<DIV", "<FONT", "<TABLE", "<A", "<STYLE", "<TITLE", "<B", "<BODY", "<BR", "<P", "<!--",
	} {
		emit(tag[:len(tag)-1])
		emit(tag)
		emit(tag + ">")
		emit(tag + " x>")
		emit(tag + "/>")
		emit(tag + "x>")
		emit("\t\n\f\r " + strings.ToLower(tag) + ">\x00")
		for i := range tag {
			mixed := []byte(tag + ">")
			mixed[i] ^= 0x20
			emit(string(mixed))
		}
	}

	// All exact and masked signatures, including nonzero wildcard bytes.
	// EOT matches at offset 34, so it can also overlap earlier signatures.
	for _, sig := range []string{
		"<?xml", "%PDF-", "%!PS-Adobe-", "\xfe\xff\x00\x00", "\xff\xfe\x00\x00", "\xef\xbb\xbf\x00",
		"\x00\x00\x01\x00", "\x00\x00\x02\x00", "BM", "GIF87a", "GIF89a", "RIFF1234WEBPVP",
		"\x89PNG\r\n\x1a\n", "\xff\xd8\xff", "FORM1234AIFF", "ID3", "OggS\x00", "MThd\x00\x00\x00\x06",
		"RIFF1234AVI ", "RIFF1234WAVE", "\x1a\x45\xdf\xa3", strings.Repeat("X", 34) + "LP",
		"\x00\x01\x00\x00", "OTTO", "ttcf", "wOFF", "wOF2", "\x1f\x8b\x08", "PK\x03\x04",
		"Rar!\x1a\x07\x00", "Rar!\x1a\x07\x01\x00", "\x00asm",
	} {
		emit(sig)
		emit(sig + "\x00")
		emit(" \t\n" + sig)
		if len(sig) <= 34 {
			emit(sig + strings.Repeat("\x00", 34-len(sig)) + "LP")
		}
		for i := 0; i < len(sig); i++ {
			emit(sig[:i])
			changed := []byte(sig)
			changed[i] ^= 0xff
			emit(string(changed))
		}
	}

	// A .snd header has no audio/basic signature in Go 1.26.1.
	for _, s := range []string{
		".snd", ".snd\x00\x00\x00\x18", "<?XML", "\v<?xml", "\f<?xml", "\r\n<?xml",
		"\xff\xfeAB", "\xfe\xffAB", "\xef\xbb\xbfX\x00", "\xc0\x80", "\xed\xa0\x80", "\xf4\x90\x80\x80",
		"\t\r\n \f", " \t<html>" + strings.Repeat(" ", 26) + "LP", strings.Repeat("\x00", 34) + "LP",
	} {
		emit(s)
	}

	// MP4: vary the declared size independently of the available data. A
	// matching brand can be the major brand or any compatible brand, but
	// the version at offset 12 is ignored. Only the first three bytes count.
	box := func(size uint32, body string) string {
		data := []byte("\x00\x00\x00\x00" + body)
		binary.BigEndian.PutUint32(data, size)
		return string(data)
	}
	for _, body := range []string{
		"ftypmp42", "ftypmp4\x00isom", "ftypisommp41avc1", "ftypisom0000mp4a",
		"ftypisom0000avc1mp42", "ftypisom0000xmp4", "ftypMP42", "ftyp3gp4", "ftYpmp42",
	} {
		for size := 0; size <= len(body)+5; size++ {
			emit(box(uint32(size), body))
		}
	}
	for _, size := range []uint32{12, 16, 20, 24, 28, 0x7fffffff, 0x80000000, 0xfffffffc, 0xffffffff} {
		data := box(size, "ftypmp42isommp41avc1mp4a!")
		for n := 8; n <= len(data); n++ {
			emit(data[:n])
		}
	}

	// Last byte inside and first byte outside the sniffing window.
	for _, n := range []int{511, 512, 513} {
		emit(strings.Repeat("a", n-1) + "\x00")
		emit(strings.Repeat(" ", n))
		emit(strings.Repeat(" ", n-3) + "<p>")
		emit(strings.Repeat(" ", n-5) + "<?xml")
		emit(box(512, "ftyp"+strings.Repeat("x", 500)+"mp42!")[:n])
	}
	emit(box(516, "ftypmp42"+strings.Repeat("x", 504)))

	// Deterministic random buffers, including some beyond the sniff limit.
	for i := 0; i < 256; i++ {
		n := int(r.next() % 80)
		if i%32 == 0 {
			n += 512
		}
		buf := make([]byte, n)
		for j := range buf {
			buf[j] = byte(r.next())
		}
		emit(string(buf))
	}
}
