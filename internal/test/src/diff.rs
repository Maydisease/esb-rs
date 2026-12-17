//! Port of esbuild's "internal/test/diff.go".

pub fn diff(old: &str, new: &str, color: bool) -> String {
    let old: Vec<&str> = old.split('\n').collect();
    let new: Vec<&str> = new.split('\n').collect();
    let mut result = Vec::new();
    diff_rec(&mut result, &old, &new, color);
    result.join("\n")
}

// This is a simple recursive line-by-line diff implementation
fn diff_rec(result: &mut Vec<String>, old: &[&str], new: &[&str], color: bool) {
    let (o, n, common) = lc_substr(old, new);

    if common == 0 {
        // Everything changed
        for line in old {
            if color {
                result.push(format!("{}-{}{}", logger::TERMINAL_COLORS.red, line, logger::TERMINAL_COLORS.reset));
            } else {
                result.push(format!("-{line}"));
            }
        }
        for line in new {
            if color {
                result.push(format!("{}+{}{}", logger::TERMINAL_COLORS.green, line, logger::TERMINAL_COLORS.reset));
            } else {
                result.push(format!("+{line}"));
            }
        }
    } else {
        // Something in the middle stayed the same
        diff_rec(result, &old[..o], &new[..n], color);
        for line in &old[o..o + common] {
            if color {
                result.push(format!("{} {}{}", logger::TERMINAL_COLORS.dim, line, logger::TERMINAL_COLORS.reset));
            } else {
                result.push(format!(" {line}"));
            }
        }
        diff_rec(result, &old[o + common..], &new[n + common..], color);
    }
}

// From: https://en.wikipedia.org/wiki/Longest_common_substring_problem
#[allow(clippy::needless_range_loop)] // This is written the way the Go code is
fn lc_substr(s: &[&str], t: &[&str]) -> (usize, usize, usize) {
    let r = s.len();
    let n = t.len();
    let mut l_prev = vec![0usize; n];
    let mut l_next = vec![0usize; n];
    let mut z = 0;
    let mut ret_i = 0;
    let mut ret_j = 0;

    for i in 0..r {
        for j in 0..n {
            if s[i] == t[j] {
                if j == 0 {
                    l_next[j] = 1;
                } else {
                    l_next[j] = l_prev[j - 1] + 1;
                }
                if l_next[j] > z {
                    z = l_next[j];
                    ret_i = i + 1;
                    ret_j = j + 1;
                }
            } else {
                l_next[j] = 0;
            }
        }
        std::mem::swap(&mut l_prev, &mut l_next);
    }

    (ret_i - z, ret_j - z, z)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn line_diff() {
        assert_eq!(diff("a\nb\nc", "a\nx\nc", false), " a\n-b\n+x\n c");
        assert_eq!(diff("a", "a", false), " a");
        assert_eq!(diff("a", "b", false), "-a\n+b");
    }
}
