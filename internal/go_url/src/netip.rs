// Copyright 2020 The Go Authors. All rights reserved.
// Use of this source code is governed by a BSD-style
// license that can be found in the LICENSE file.

//! The part of net/netip/netip.go used by net/url's parseHost.
//! Note: Only validate and distinguish IPv4 from IPv6. The URL retains the
//! original spelling, so there is no need to construct a binary IP address.

use go_std::strconv::quote;

fn parse_addr_error(input: &[u8], msg: &str, at: &[u8]) -> String {
    let mut err = format!("ParseAddr({}): {msg}", quote(input));
    if !at.is_empty() {
        err.push_str(&format!(" (at {})", quote(at)));
    }
    err
}

// ParseAddr parses s as an IP address. The string can be in dotted decimal
// ("192.0.2.1"), IPv6 ("2001:db8::68"), or IPv6 with a scoped addressing zone.
pub(super) fn is_ipv4(s: &[u8]) -> Result<bool, String> {
    for &c in s {
        match c {
            b'.' => return parse_ipv4_fields(s, s).map(|()| true),
            b':' => return parse_ipv6(s).map(|()| false),
            // Assume that this was trying to be an IPv6 address with
            // a zone specifier, but the address is missing.
            b'%' => return Err(parse_addr_error(s, "missing IPv6 address", b"")),
            _ => {}
        }
    }
    Err(parse_addr_error(s, "unable to parse IP", b""))
}

fn parse_ipv4_fields(input: &[u8], s: &[u8]) -> Result<(), String> {
    let mut val = 0;
    let mut pos = 0;
    let mut dig_len = 0; // number of digits in current octet
    for (i, &c) in s.iter().enumerate() {
        if c.is_ascii_digit() {
            if dig_len == 1 && val == 0 {
                return Err(parse_addr_error(input, "IPv4 field has octet with leading zero", b""));
            }
            val = val * 10 + i32::from(c - b'0');
            dig_len += 1;
            if val > 255 {
                return Err(parse_addr_error(input, "IPv4 field has value >255", b""));
            }
        } else if c == b'.' {
            // .1.2.3, 1.2.3., 1..2.3
            if i == 0 || i == s.len() - 1 || s[i - 1] == b'.' {
                return Err(parse_addr_error(input, "IPv4 field must have at least one digit", &s[i..]));
            }
            // 1.2.3.4.5
            if pos == 3 {
                return Err(parse_addr_error(input, "IPv4 address too long", b""));
            }
            pos += 1;
            val = 0;
            dig_len = 0;
        } else {
            return Err(parse_addr_error(input, "unexpected character", &s[i..]));
        }
    }
    if pos < 3 {
        return Err(parse_addr_error(input, "IPv4 address too short", b""));
    }
    Ok(())
}

// parseIPv6 parses s as an IPv6 address (in form "2001:db8::68").
fn parse_ipv6(input: &[u8]) -> Result<(), String> {
    // Split off the zone right from the start. Yes it's a second scan
    // of the string, but trying to handle it inline makes a bunch of
    // other inner loop conditionals more expensive, and it ends up
    // being slower.
    let mut s = input;
    if let Some(i) = s.iter().position(|&c| c == b'%') {
        if i + 1 == s.len() {
            // Not allowed to have an empty zone if explicitly specified.
            return Err(parse_addr_error(input, "zone must be a non-empty string", b""));
        }
        s = &s[..i];
    }

    // Might have leading ellipsis
    let mut ellipsis = s.starts_with(b"::");
    if ellipsis {
        s = &s[2..];
        // Might be only ellipsis
        if s.is_empty() {
            return Ok(());
        }
    }

    // Loop, parsing hex numbers followed by colon.
    let mut i = 0;
    while i < 16 {
        let mut off = 0;
        while off < s.len() && s[off].is_ascii_hexdigit() {
            if off > 3 {
                // More than 4 digits in group, fail.
                return Err(parse_addr_error(input, "each group must have 4 or less digits", s));
            }
            off += 1;
        }
        if off == 0 {
            // No digits found, fail.
            return Err(parse_addr_error(input, "each colon-separated field must have at least one digit", s));
        }

        // If followed by dot, might be in trailing IPv4.
        if s.get(off) == Some(&b'.') {
            if !ellipsis && i != 12 {
                // Not the right place.
                return Err(parse_addr_error(
                    input,
                    "embedded IPv4 address must replace the final 2 fields of the address",
                    s,
                ));
            }
            if i + 4 > 16 {
                // Not enough room.
                return Err(parse_addr_error(
                    input,
                    "too many hex fields to fit an embedded IPv4 at the end of the address",
                    s,
                ));
            }
            parse_ipv4_fields(input, s)?;
            s = b"";
            i += 4;
            break;
        }
        i += 2;
        // Stop at end of string.
        s = &s[off..];
        if s.is_empty() {
            break;
        }

        // Otherwise must be followed by colon and more.
        if s[0] != b':' {
            return Err(parse_addr_error(input, "unexpected character, want colon", s));
        } else if s.len() == 1 {
            return Err(parse_addr_error(input, "colon must be followed by more characters", s));
        }
        s = &s[1..];

        // Look for ellipsis.
        if s[0] == b':' {
            if ellipsis {
                return Err(parse_addr_error(input, "multiple :: in address", s));
            }
            ellipsis = true;
            s = &s[1..];
            if s.is_empty() {
                break;
            } // can be at end
        }
    }

    // Must have used entire string.
    if !s.is_empty() {
        return Err(parse_addr_error(input, "trailing garbage after address", s));
    }
    if i < 16 {
        if !ellipsis {
            return Err(parse_addr_error(input, "address string too short", b""));
        }
    } else if ellipsis {
        // Ellipsis must represent at least one 0 group.
        return Err(parse_addr_error(input, "the :: must expand to at least one field of zeros", b""));
    }
    Ok(())
}
