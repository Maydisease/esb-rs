use std::collections::HashMap;
use std::panic;

use esbuild_cmd::{
    decode_packet, encode_packet, read_length_prefixed_slice, read_uint32, write_uint32, Packet, PacketValue,
    ESBUILD_VERSION,
};

fn unhex(s: &str) -> Vec<u8> {
    assert!(s.len() % 2 == 0, "odd hex length: {s}");
    (0..s.len()).step_by(2).map(|i| u8::from_str_radix(&s[i..i + 2], 16).unwrap()).collect()
}

fn parse_value(s: &str) -> PacketValue {
    let (val, rest) = parse_value_prefix(s);
    assert!(rest.is_empty(), "trailing serialized value text: {rest:?}");
    val
}

fn parse_value_prefix(s: &str) -> (PacketValue, &str) {
    let bytes = s.as_bytes();
    match bytes[0] {
        b'N' => (PacketValue::Null, &s[1..]),
        b'B' => match bytes[1] {
            b'0' => (PacketValue::Bool(false), &s[2..]),
            b'1' => (PacketValue::Bool(true), &s[2..]),
            other => panic!("unexpected bool char {other}"),
        },
        b'I' => {
            let semi = s[1..].find(';').unwrap() + 1;
            let n: isize = s[1..semi].parse().unwrap();
            (PacketValue::Int(n), &s[semi + 1..])
        }
        b'S' => {
            let semi = s[1..].find(';').unwrap() + 1;
            (PacketValue::String(unhex(&s[1..semi])), &s[semi + 1..])
        }
        b'Y' => {
            let semi = s[1..].find(';').unwrap() + 1;
            (PacketValue::Bytes(unhex(&s[1..semi])), &s[semi + 1..])
        }
        b'A' => {
            let colon = s[1..].find(':').unwrap() + 1;
            let count: usize = s[1..colon].parse().unwrap();
            let mut rest = &s[colon + 1..];
            let mut arr = Vec::with_capacity(count);
            for _ in 0..count {
                let (item, next) = parse_value_prefix(rest);
                arr.push(item);
                rest = next;
            }
            (PacketValue::Array(arr), rest)
        }
        b'M' => {
            let colon = s[1..].find(':').unwrap() + 1;
            let count: usize = s[1..colon].parse().unwrap();
            let mut rest = &s[colon + 1..];
            let mut map = HashMap::with_capacity(count);
            for _ in 0..count {
                let semi = rest.find(';').unwrap();
                let key = unhex(&rest[..semi]);
                let (val, next) = parse_value_prefix(&rest[semi + 1..]);
                map.insert(key, val);
                rest = next;
            }
            (PacketValue::Map(map), rest)
        }
        other => panic!("unexpected serialized tag {other}"),
    }
}

fn normalize_decoded_value(value: &PacketValue) -> PacketValue {
    match value {
        PacketValue::Null => PacketValue::Null,
        PacketValue::Bool(b) => PacketValue::Bool(*b),
        // Encoding truncates Go int to u32; decoding widens u32 back to int.
        PacketValue::Int(v) => PacketValue::Int((*v as u32) as isize),
        PacketValue::String(s) => PacketValue::String(s.clone()),
        PacketValue::Bytes(b) => PacketValue::Bytes(b.clone()),
        PacketValue::Array(items) => PacketValue::Array(items.iter().map(normalize_decoded_value).collect()),
        PacketValue::Map(map) => {
            PacketValue::Map(map.iter().map(|(k, v)| (k.clone(), normalize_decoded_value(v))).collect())
        }
    }
}

#[test]
fn golden() {
    let data = include_str!("golden/esbuild.tsv");
    let mut count = 0usize;
    for (line_no, line) in data.lines().enumerate() {
        let fields: Vec<&str> = line.split('\t').collect();
        match fields[0] {
            "version" => {
                assert_eq!(ESBUILD_VERSION, fields[1], "line {}", line_no + 1);
            }
            "readu32" => {
                let input = unhex(fields[1]);
                let expected_ok = fields[2] == "1";
                let expected_val: u32 = fields[3].parse().unwrap();
                let expected_left = unhex(fields[4]);
                match read_uint32(&input) {
                    Some((val, left)) => {
                        assert!(expected_ok, "line {}: expected None", line_no + 1);
                        assert_eq!(val, expected_val, "line {}: read_uint32 value", line_no + 1);
                        assert_eq!(left, expected_left.as_slice(), "line {}: read_uint32 leftover", line_no + 1);
                    }
                    None => {
                        assert!(!expected_ok, "line {}: expected Some", line_no + 1);
                    }
                }
            }
            "writeu32" => {
                let mut buf = unhex(fields[1]);
                let val: u32 = fields[2].parse().unwrap();
                let expected = unhex(fields[3]);
                write_uint32(&mut buf, val);
                assert_eq!(buf, expected, "line {}: write_uint32", line_no + 1);
            }
            "readslice" => {
                let input = unhex(fields[1]);
                let expected_ok = fields[2] == "1";
                let expected_slice = unhex(fields[3]);
                let expected_left = unhex(fields[4]);
                match read_length_prefixed_slice(&input) {
                    Some((sl, left)) => {
                        assert!(expected_ok, "line {}: expected None", line_no + 1);
                        assert_eq!(sl, expected_slice.as_slice(), "line {}: slice", line_no + 1);
                        assert_eq!(left, expected_left.as_slice(), "line {}: leftover", line_no + 1);
                    }
                    None => {
                        assert!(!expected_ok, "line {}: expected Some", line_no + 1);
                    }
                }
            }
            "packet" => {
                let id: u32 = fields[1].parse().unwrap();
                let is_request = fields[2] == "1";
                let value = parse_value(fields[3]);
                let expected_bytes = unhex(fields[4]);

                let pkt = Packet { id, is_request, value };
                let encoded = encode_packet(&pkt);
                assert_eq!(encoded, expected_bytes, "line {}: encode_packet mismatch", line_no + 1);

                // Round-trip via read_length_prefixed_slice + decode_packet
                let (payload, leftover) =
                    read_length_prefixed_slice(&encoded).expect("encoded packet must have valid length prefix");
                assert!(leftover.is_empty(), "line {}: leftover after encoded packet", line_no + 1);
                let decoded = decode_packet(payload).expect("encoded packet must decode");
                let expected_decoded =
                    Packet { id: (id << 1) >> 1, is_request, value: normalize_decoded_value(&pkt.value) };
                assert_eq!(decoded, expected_decoded, "line {}: decoded packet mismatch", line_no + 1);
                assert_eq!(encode_packet(&decoded), expected_bytes, "line {}: re-encode mismatch", line_no + 1);
            }
            "decode" => {
                let raw = unhex(fields[1]);
                let expected_status = fields[2];
                let result = panic::catch_unwind(|| decode_packet(&raw));
                match (expected_status, result) {
                    ("panic", Err(_)) => {}
                    ("false", Ok(None)) => {}
                    ("ok", Ok(Some(pkt))) => {
                        let expected_id: u32 = fields[3].parse().unwrap();
                        let expected_is_request = fields[4] == "1";
                        let expected_value = parse_value(fields[5]);
                        let expected_reencoded = unhex(fields[6]);
                        assert_eq!(pkt.id, expected_id, "line {}: decoded id", line_no + 1);
                        assert_eq!(pkt.is_request, expected_is_request, "line {}: decoded is_request", line_no + 1);
                        assert_eq!(pkt.value, expected_value, "line {}: decoded value", line_no + 1);
                        assert_eq!(encode_packet(&pkt), expected_reencoded, "line {}: reencoded", line_no + 1);
                    }
                    (status, got) => {
                        panic!("line {}: expected decode status {status}, got {got:?}", line_no + 1);
                    }
                }
            }
            other => panic!("unexpected record type {other} on line {}", line_no + 1),
        }
        count += 1;
    }
    assert!(count >= 1000, "expected at least 1000 golden cases, got {count}");
}
