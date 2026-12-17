// Copyright 2009 The Go Authors. All rights reserved.
// Use of this source code is governed by a BSD-style
// license that can be found in the LICENSE file.

//! Go 1.26.1 encoding/base32/base32_test.go, standard padded encoding.

use esbuild_go_std::base32::std_encode_to_string;

#[test]
fn test_encode() {
    let pairs = [
        // RFC 4648 examples
        ("", ""),
        ("f", "MY======"),
        ("fo", "MZXQ===="),
        ("foo", "MZXW6==="),
        ("foob", "MZXW6YQ="),
        ("fooba", "MZXW6YTB"),
        ("foobar", "MZXW6YTBOI======"),
        // Wikipedia examples, converted to base32
        ("sure.", "ON2XEZJO"),
        ("sure", "ON2XEZI="),
        ("sur", "ON2XE==="),
        ("su", "ON2Q===="),
        ("leasure.", "NRSWC43VOJSS4==="),
        ("easure.", "MVQXG5LSMUXA===="),
        ("asure.", "MFZXK4TFFY======"),
        ("sure.", "ON2XEZJO"),
        ("Twas brillig, and the slithy toves", "KR3WC4ZAMJZGS3DMNFTSYIDBNZSCA5DIMUQHG3DJORUHSIDUN53GK4Y="),
    ];
    for (decoded, encoded) in pairs {
        assert_eq!(std_encode_to_string(decoded.as_bytes()), encoded, "Encode({decoded:?})");
    }
}

#[test]
fn test_encoded_len() {
    for (n, want) in [(0, 0), (1, 8), (2, 8), (3, 8), (4, 8), (5, 8), (6, 16), (10, 16), (11, 24)] {
        assert_eq!(std_encode_to_string(&vec![0; n]).len(), want, "EncodedLen({n})");
    }
}
