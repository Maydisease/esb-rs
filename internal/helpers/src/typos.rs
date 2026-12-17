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
        // Check for a single deleted character
        if let Some(corrected) = self.one_char_typos.get(typo) {
            return Some(corrected);
        }

        // Check for a single misplaced character
        for (i, ch) in typo.char_indices() {
            let key = format!("{}{}", &typo[..i], &typo[i + ch.len_utf8()..]);
            if let Some(corrected) = self.one_char_typos.get(&key) {
                return Some(corrected);
            }
        }

        None
    }
}
