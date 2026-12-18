use std::collections::HashMap;

#[derive(Clone, Default, Debug)]
pub struct TypoDetector {
    one_char_typos: HashMap<String, String>,
}

pub fn make_typo_detector<S: AsRef<str>>(valid: &[S]) -> TypoDetector {
    let mut detector = TypoDetector { one_char_typos: HashMap::new() };

    // Add all combinations of each valid word with one character missing
    for correct in valid {
        let correct = correct.as_ref();
        if correct.len() > 3 {
            for (i, ch) in correct.char_indices() {
                let typo = format!("{}{}", &correct[..i], &correct[i + ch.len_utf8()..]);
                detector.one_char_typos.insert(typo, correct.to_string());
            }
        }
    }

    detector
}

impl TypoDetector {
    pub fn maybe_correct_typo(&self, typo: &str) -> Option<&str> {
        self.maybe_correct_typo_bytes(typo.as_bytes())
    }

    pub fn maybe_correct_typo_bytes(&self, typo: &[u8]) -> Option<&str> {
        // Check for a single deleted character
        if let Ok(s) = std::str::from_utf8(typo) {
            if let Some(corrected) = self.one_char_typos.get(s) {
                return Some(corrected);
            }
        }

        // Check for a single misplaced character
        let mut key = Vec::with_capacity(typo.len());
        for (i, ch) in go_std::utf8::runes(typo) {
            let end = i + ch.len_utf8();
            if end > typo.len() {
                // Note: Go's typo[i+utf8.RuneLen(ch):] panics if an invalid UTF-8
                // byte is within 2 bytes of the end because utf8.RuneLen(RuneError) == 3.
                continue;
            }
            key.clear();
            key.extend_from_slice(&typo[..i]);
            key.extend_from_slice(&typo[end..]);
            if let Ok(key_str) = std::str::from_utf8(&key) {
                if let Some(corrected) = self.one_char_typos.get(key_str) {
                    return Some(corrected);
                }
            }
        }

        None
    }
}
