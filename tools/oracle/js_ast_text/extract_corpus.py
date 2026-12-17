#!/usr/bin/env python3
"""Extracts parser test inputs and options from reference/esbuild's
js_parser_test.go and ts_parser_test.go into tools/oracle/js_ast_text/corpus.go.
"""

import os
import re
import sys

ROOT = os.path.abspath(os.path.join(os.path.dirname(__file__), "..", "..", ".."))
FILES = [
    os.path.join(ROOT, "reference/esbuild/internal/js_parser/js_parser_test.go"),
    os.path.join(ROOT, "reference/esbuild/internal/js_parser/ts_parser_test.go"),
]
OUT = os.path.join(os.path.dirname(__file__), "corpus.go")

# Map helper function name -> (arg_index_of_source, es_version_arg_index_or_None, option_headers)
HELPERS = {
    "expectPrinted": (1, None, ["default"]),
    "expectPrintedMangle": (1, None, ["minify_syntax"]),
    "expectPrintedNormalAndMangle": (1, None, ["default", "minify_syntax"]),
    "expectPrintedTarget": (2, 1, ["default"]),
    "expectPrintedMangleTarget": (2, 1, ["minify_syntax"]),
    "expectPrintedASCII": (1, None, ["ascii"]),
    "expectPrintedTargetASCII": (2, 1, ["ascii"]),
    "expectPrintedJSX": (1, None, ["jsx=preserve", "jsx=transform"]),
    "expectPrintedJSXSideEffects": (1, None, ["jsx=transform"]),
    "expectPrintedMangleJSX": (1, None, ["jsx=transform,minify_syntax"]),
    "expectPrintedTS": (1, None, ["ts"]),
    "expectPrintedAssignSemanticsTS": (1, None, ["ts,ts_assign"]),
    "expectPrintedAssignSemanticsTargetTS": (2, 1, ["ts,ts_assign"]),
    "expectPrintedExperimentalDecoratorTS": (1, None, ["ts,ts_exp_dec"]),
    "expectPrintedMangleTS": (1, None, ["ts,minify_syntax"]),
    "expectPrintedMangleAssignSemanticsTS": (1, None, ["ts,ts_assign,minify_syntax"]),
    "expectPrintedTargetTS": (2, 1, ["ts"]),
    "expectPrintedTargetExperimentalDecoratorTS": (2, 1, ["ts,ts_exp_dec"]),
    "expectPrintedTSNoAmbiguousLessThan": (1, None, ["ts,ts_no_ambig_lt"]),
    "expectPrintedTSX": (1, None, ["ts,jsx=preserve", "ts,jsx=transform"]),
}


def decode_go_interpreted_string(raw: str) -> bytes:
    """Decode the contents inside Go double quotes to exact bytes."""
    out = bytearray()
    i = 0
    n = len(raw)
    while i < n:
        c = raw[i]
        if c != "\\":
            out.extend(c.encode("utf-8"))
            i += 1
            continue
        i += 1
        if i >= n:
            raise ValueError("dangling backslash")
        esc = raw[i]
        i += 1
        if esc == "a":
            out.append(0x07)
        elif esc == "b":
            out.append(0x08)
        elif esc == "f":
            out.append(0x0C)
        elif esc == "n":
            out.append(0x0A)
        elif esc == "r":
            out.append(0x0D)
        elif esc == "t":
            out.append(0x09)
        elif esc == "v":
            out.append(0x0B)
        elif esc == "\\":
            out.append(0x5C)
        elif esc == '"':
            out.append(0x22)
        elif esc == "x":
            out.append(int(raw[i : i + 2], 16))
            i += 2
        elif esc == "u":
            cp = int(raw[i : i + 4], 16)
            out.extend(chr(cp).encode("utf-8"))
            i += 4
        elif esc == "U":
            cp = int(raw[i : i + 8], 16)
            out.extend(chr(cp).encode("utf-8"))
            i += 8
        elif esc in "01234567":
            oct_str = esc + raw[i : i + 2]
            out.append(int(oct_str, 8))
            i += 2
        else:
            raise ValueError(f"unknown Go escape \\{esc}")
    return bytes(out)


def parse_go_string_expr(text: str, pos: int):
    """Parse a Go string literal (possibly concatenated with '+') starting at pos.
    Returns (bytes_value, new_pos) or None if not a pure string literal expression.
    """
    n = len(text)
    result = bytearray()
    parts = 0
    while True:
        while pos < n and text[pos] in " \t\r\n":
            pos += 1
        if pos >= n:
            break
        ch = text[pos]
        if ch == '"':
            pos += 1
            start = pos
            while pos < n:
                if text[pos] == "\\":
                    pos += 2
                elif text[pos] == '"':
                    break
                else:
                    pos += 1
            if pos >= n:
                return None
            try:
                result.extend(decode_go_interpreted_string(text[start:pos]))
            except Exception:
                return None
            pos += 1
            parts += 1
        elif ch == "`":
            pos += 1
            start = pos
            end = text.find("`", pos)
            if end < 0:
                return None
            # Go raw strings discard '\r'
            result.extend(text[start:end].replace("\r", "").encode("utf-8"))
            pos = end + 1
            parts += 1
        else:
            return None

        save = pos
        while pos < n and text[pos] in " \t\r\n":
            pos += 1
        if pos < n and text[pos] == "+":
            pos += 1
            continue
        pos = save
        break

    if parts == 0:
        return None
    return bytes(result), pos


def split_call_args(text: str, open_paren: int):
    """Split top-level arguments of a Go function call starting at '('."""
    n = len(text)
    pos = open_paren + 1
    args = []
    depth = 0
    start = pos
    while pos < n:
        c = text[pos]
        if c == '"':
            pos += 1
            while pos < n:
                if text[pos] == "\\":
                    pos += 2
                elif text[pos] == '"':
                    pos += 1
                    break
                else:
                    pos += 1
        elif c == "`":
            end = text.find("`", pos + 1)
            if end < 0:
                return None
            pos = end + 1
        elif c == "'":
            pos += 1
            while pos < n:
                if text[pos] == "\\":
                    pos += 2
                elif text[pos] == "'":
                    pos += 1
                    break
                else:
                    pos += 1
        elif c == "/" and pos + 1 < n and text[pos + 1] == "/":
            nl = text.find("\n", pos)
            pos = n if nl < 0 else nl + 1
        elif c == "/" and pos + 1 < n and text[pos + 1] == "*":
            end = text.find("*/", pos + 2)
            pos = n if end < 0 else end + 2
        elif c in "([{":
            depth += 1
            pos += 1
        elif c in ")]}":
            if depth == 0:
                if c == ")":
                    args.append(text[start:pos].strip())
                    return args
                return None
            depth -= 1
            pos += 1
        elif c == "," and depth == 0:
            args.append(text[start:pos].strip())
            pos += 1
            start = pos
        else:
            pos += 1
    return None


def go_quote_bytes(b: bytes) -> str:
    out = ['"']
    for byte in b:
        if byte == 0x22:
            out.append('\\"')
        elif byte == 0x5C:
            out.append("\\\\")
        elif byte == 0x0A:
            out.append("\\n")
        elif byte == 0x0D:
            out.append("\\r")
        elif byte == 0x09:
            out.append("\\t")
        elif 0x20 <= byte <= 0x7E:
            out.append(chr(byte))
        else:
            out.append(f"\\x{byte:02x}")
    out.append('"')
    return "".join(out)


def main():
    seen = set()
    cases = []
    call_re = re.compile(r"\b(" + "|".join(HELPERS.keys()) + r")\s*\(")

    for path in FILES:
        with open(path, "r", encoding="utf-8") as f:
            text = f.read()
        for m in call_re.finditer(text):
            name = m.group(1)
            # Skip function definitions ("func expectPrinted...")
            prefix = text[max(0, m.start() - 10) : m.start()]
            if "func " in prefix:
                continue
            args = split_call_args(text, m.end() - 1)
            if not args:
                continue
            src_idx, es_idx, opt_list = HELPERS[name]
            if len(args) <= src_idx:
                continue
            es_suffix = ""
            if es_idx is not None:
                if not re.fullmatch(r"\d+", args[es_idx]):
                    continue
                es_suffix = f"es={args[es_idx]}"
            parsed = parse_go_string_expr(args[src_idx], 0)
            if parsed is None:
                continue
            src_bytes, end_pos = parsed
            if args[src_idx][end_pos:].strip() != "":
                continue
            for base_opt in opt_list:
                if es_suffix:
                    opt = es_suffix if base_opt == "default" else f"{base_opt},{es_suffix}"
                else:
                    opt = base_opt
                key = (opt, src_bytes)
                if key not in seen:
                    seen.add(key)
                    cases.append((opt, src_bytes))

    with open(OUT, "w", encoding="utf-8") as f:
        f.write("// Code generated by extract_corpus.py; DO NOT EDIT.\n\n")
        f.write("package main\n\n")
        f.write("type corpusCase struct {\n")
        f.write("\topts string\n")
        f.write("\tsrc  string\n")
        f.write("}\n\n")
        f.write("var extractedCorpus = []corpusCase{\n")
        for opt, src_bytes in cases:
            f.write(f"\t{{{go_quote_bytes(opt.encode('ascii'))}, {go_quote_bytes(src_bytes)}}},\n")
        f.write("}\n")

    print(f"Extracted {len(cases)} unique (options, source) cases to {OUT}", file=sys.stderr)


if __name__ == "__main__":
    main()
