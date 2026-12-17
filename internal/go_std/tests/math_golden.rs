//! Replay the arm64 blocks in tools/oracle/go_std/math.go. Set
//! ORACLE_TRANSCRIPT to the block number on both sides to diff the raw bits.

use esbuild_go_std::math;

fn next(state: &mut u64) -> u64 {
    *state ^= *state << 13;
    *state ^= *state >> 7;
    *state ^= *state << 17;
    *state
}

#[test]
fn math_matches_go() {
    let trace = std::env::var("ORACLE_TRANSCRIPT").unwrap_or_default();
    let mut cases = 0;
    let mut blocks = 0;
    for line in include_str!("golden/go_std.tsv").lines().filter(|line| line.starts_with("math\t")) {
        let fields: Vec<_> = line.split('\t').collect();
        let (id, kind) = (fields[1], fields[2]);
        blocks += 1;
        assert_eq!(id.parse::<usize>().unwrap(), blocks);
        let n = fields[3].parse::<usize>().unwrap();
        let hex = |s: &str| u64::from_str_radix(s, 16).unwrap();
        let params: Vec<_> = fields[5..].iter().map(|s| hex(s)).collect();
        let mut h = 14695981039346656037_u64;
        let mut count = 0;
        let mut emit = |x: f64, y: f64| {
            let flags = u8::from(x.is_sign_negative())
                | (u8::from(x.is_nan()) << 1)
                | (u8::from(x.is_infinite()) << 2)
                | (u8::from(x == f64::INFINITY) << 3)
                | (u8::from(x == f64::NEG_INFINITY) << 4);
            let results = [
                x,
                y,
                math::modulo(x, y),
                math::log10(x),
                math::pow(x, y),
                math::log(x),
                math::log2(x),
                math::exp(x),
                math::cbrt(x),
                math::hypot(x, y),
                math::min(x, y),
                math::max(x, y),
                math::trunc(x),
                math::round(x),
                math::floor(x),
                math::ceil(x),
                math::sqrt(x),
                x.abs(),
                x.copysign(y),
                math::atan(x),
                math::atan2(x, y),
                math::sin(x),
                math::cos(x),
                f64::from(flags),
            ];
            for value in results {
                if id == trace {
                    eprint!("{:016x} ", value.to_bits());
                }
                for byte in value.to_le_bytes() {
                    h = (h ^ u64::from(byte)).wrapping_mul(1099511628211);
                }
            }
            if id == trace {
                eprintln!();
            }
            count += 1;
        };
        match kind {
            "grid" => {
                for &x in &params {
                    for &y in &params {
                        emit(f64::from_bits(x), f64::from_bits(y));
                    }
                }
            }
            "neighbors" => {
                for bits in params {
                    let x = f64::from_bits(bits);
                    let (below, above) = if x == 0.0 {
                        (-f64::from_bits(1), f64::from_bits(1))
                    } else if x.is_sign_negative() {
                        (f64::from_bits(bits + 1), f64::from_bits(bits - 1))
                    } else {
                        (f64::from_bits(bits - 1), f64::from_bits(bits + 1))
                    };
                    for f in [below, x, above] {
                        emit(f, 3.0);
                    }
                }
            }
            "bits" | "finite" | "mixed" => {
                let mut state = params[0];
                for i in 0..n {
                    let (x, y) = (next(&mut state), next(&mut state));
                    match kind {
                        "bits" => emit(f64::from_bits(x), f64::from_bits(y)),
                        "finite" => {
                            emit(x as i64 as f64 / (1_u64 << 53) as f64, y as i64 as f64 / (1_u64 << 53) as f64)
                        }
                        _ => match i % 4 {
                            0 => emit(f64::from_bits(x), f64::from_bits(y)),
                            1 => emit(f64::from_bits(x & i64::MAX as u64), y as i64 as f64 / (1_u64 << 63) as f64),
                            2 => emit((x % 10000) as f64 / 100.0, y as i64 as f64 / (1_u64 << 59) as f64),
                            _ => emit(x as i64 as f64 / (1_u64 << 61) as f64, (y % 2048) as f64 - 1024.0),
                        },
                    }
                }
            }
            _ => panic!("unknown math block {kind}"),
        }
        assert_eq!(count, n);
        assert_eq!(h, hex(fields[4]), "{kind} block {id}, rerun with ORACLE_TRANSCRIPT={id}");
        cases += count;
    }
    assert!(cases >= 800_000);
}
