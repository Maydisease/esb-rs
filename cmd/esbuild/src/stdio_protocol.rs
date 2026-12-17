// The JavaScript API communicates with the Go child process over stdin/stdout
// using this protocol. It's a very simple binary protocol that uses primitives
// and nested arrays and maps. It's basically JSON with UTF-8 encoding and an
// additional byte array primitive. You must send a response after receiving a
// request because the other end is blocking on the response coming back.

use std::collections::HashMap;

// Note: Go returns `(uint32, []byte, bool)`; Rust returns `Option<(u32, &[u8])>`
// because callers ignore the other values when `ok` is false.
pub fn read_uint32(bytes: &[u8]) -> Option<(u32, &[u8])> {
    if bytes.len() >= 4 {
        let value = u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]);
        return Some((value, &bytes[4..]));
    }

    None
}

pub fn write_uint32(bytes: &mut Vec<u8>, value: u32) {
    bytes.extend_from_slice(&value.to_le_bytes());
}

// Note: Go returns `([]byte, []byte, bool)`; Rust returns `Option<(&[u8], &[u8])>`.
pub fn read_length_prefixed_slice(bytes: &[u8]) -> Option<(&[u8], &[u8])> {
    if let Some((length, after_length)) = read_uint32(bytes) {
        let length = length as usize;
        if after_length.len() >= length {
            return Some((&after_length[..length], &after_length[length..]));
        }
    }

    None
}

// Note: Replaces Go's untyped `interface{}` in `packet.value`. Go's `string`
// values and map keys can hold arbitrary bytes (for example generated JS/CSS
// output), so both use `Vec<u8>` here.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum PacketValue {
    #[default]
    Null,
    Bool(bool),
    Int(isize),
    String(Vec<u8>),
    Bytes(Vec<u8>),
    Array(Vec<PacketValue>),
    Map(HashMap<Vec<u8>, PacketValue>),
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Packet {
    pub value: PacketValue,
    pub id: u32,
    pub is_request: bool,
}

pub fn encode_packet(p: &Packet) -> Vec<u8> {
    fn visit(bytes: &mut Vec<u8>, value: &PacketValue) {
        // Note: Go has a `default: panic("Invalid packet")` for unknown dynamic
        // types; the closed `PacketValue` enum makes invalid variants impossible.
        match value {
            PacketValue::Null => {
                bytes.push(0);
            }

            PacketValue::Bool(v) => {
                let n = if *v { 1u8 } else { 0u8 };
                bytes.push(1);
                bytes.push(n);
            }

            PacketValue::Int(v) => {
                bytes.push(2);
                write_uint32(bytes, *v as u32);
            }

            PacketValue::String(v) => {
                bytes.push(3);
                write_uint32(bytes, v.len() as u32);
                bytes.extend_from_slice(v);
            }

            PacketValue::Bytes(v) => {
                bytes.push(4);
                write_uint32(bytes, v.len() as u32);
                bytes.extend_from_slice(v);
            }

            PacketValue::Array(v) => {
                bytes.push(5);
                write_uint32(bytes, v.len() as u32);
                for item in v {
                    visit(bytes, item);
                }
            }

            PacketValue::Map(v) => {
                // Sort keys for determinism
                let mut keys: Vec<&Vec<u8>> = v.keys().collect();
                keys.sort();
                bytes.push(6);
                write_uint32(bytes, keys.len() as u32);
                for k in keys {
                    write_uint32(bytes, k.len() as u32);
                    bytes.extend_from_slice(k);
                    visit(bytes, &v[k]);
                }
            }
        }
    }

    let mut bytes = Vec::new();
    write_uint32(&mut bytes, 0); // Reserve space for the length
    if p.is_request {
        write_uint32(&mut bytes, p.id << 1);
    } else {
        write_uint32(&mut bytes, (p.id << 1) | 1);
    }
    visit(&mut bytes, &p.value);
    let len = (bytes.len() - 4) as u32;
    bytes[..4].copy_from_slice(&len.to_le_bytes()); // Patch the length in
    bytes
}

// Note: Go returns `(packet, bool)`; Rust returns `Option<Packet>`. Matches
// Go's exact panics on empty `bytes[0]` reads and unknown kind tags (> 6).
pub fn decode_packet(bytes: &[u8]) -> Option<Packet> {
    fn visit(bytes: &mut &[u8]) -> Option<PacketValue> {
        let kind = bytes[0];
        *bytes = &bytes[1..];
        match kind {
            0 => {
                // nil
                Some(PacketValue::Null)
            }

            1 => {
                // bool
                let value = bytes[0];
                *bytes = &bytes[1..];
                Some(PacketValue::Bool(value != 0))
            }

            2 => {
                // int
                let (value, next) = read_uint32(bytes)?;
                *bytes = next;
                Some(PacketValue::Int(value as isize))
            }

            3 => {
                // string
                let (value, next) = read_length_prefixed_slice(bytes)?;
                *bytes = next;
                Some(PacketValue::String(value.to_vec()))
            }

            4 => {
                // []byte
                let (value, next) = read_length_prefixed_slice(bytes)?;
                *bytes = next;
                Some(PacketValue::Bytes(value.to_vec()))
            }

            5 => {
                // []interface{}
                let (count, next) = read_uint32(bytes)?;
                *bytes = next;
                let mut value = Vec::with_capacity(count as usize);
                for _ in 0..count {
                    let item = visit(bytes)?;
                    value.push(item);
                }
                Some(PacketValue::Array(value))
            }

            6 => {
                // map[string]interface{}
                let (count, next) = read_uint32(bytes)?;
                *bytes = next;
                let mut value = HashMap::with_capacity(count as usize);
                for _ in 0..count {
                    let (key, next) = read_length_prefixed_slice(bytes)?;
                    *bytes = next;
                    let item = visit(bytes)?;
                    value.insert(key.to_vec(), item);
                }
                Some(PacketValue::Map(value))
            }

            _ => panic!("Invalid packet"),
        }
    }

    let (id, mut bytes) = read_uint32(bytes)?;
    let is_request = (id & 1) == 0;
    let id = id >> 1;
    let value = visit(&mut bytes)?;
    if !bytes.is_empty() {
        return None;
    }
    Some(Packet { id, is_request, value })
}
