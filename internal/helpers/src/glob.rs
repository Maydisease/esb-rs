#[repr(u8)]
#[derive(Clone, Copy, PartialEq, Eq, Hash, Default, Debug)]
pub enum GlobWildcard {
    #[default]
    GlobNone,
    GlobAllExceptSlash,
    GlobAllIncludingSlash,
}

#[derive(Clone, PartialEq, Eq, Hash, Default, Debug)]
pub struct GlobPart {
    pub prefix: String,
    pub wildcard: GlobWildcard,
}

/// The returned array will always be at least one element. If there are no
/// wildcards then it will be exactly one element, and if there are wildcards
/// then it will be more than one element.
pub fn parse_glob_pattern(text: &str) -> Vec<GlobPart> {
    let mut text = text;
    let mut pattern = Vec::new();
    loop {
        let Some(star) = text.find('*') else {
            pattern.push(GlobPart { prefix: text.to_string(), wildcard: GlobWildcard::GlobNone });
            break;
        };
        let bytes = text.as_bytes();
        let mut count = 1;
        while star + count < bytes.len() && bytes[star + count] == b'*' {
            count += 1;
        }
        let mut wildcard = GlobWildcard::GlobAllExceptSlash;

        // Allow both "/" and "\" as slashes
        if count > 1
            && (star == 0 || bytes[star - 1] == b'/' || bytes[star - 1] == b'\\')
            && (star + count == bytes.len() || bytes[star + count] == b'/' || bytes[star + count] == b'\\')
        {
            wildcard = GlobWildcard::GlobAllIncludingSlash; // A "globstar" path segment
        }

        pattern.push(GlobPart { prefix: text[..star].to_string(), wildcard });
        text = &text[star + count..];
    }
    pattern
}

pub fn glob_pattern_to_string(pattern: &[GlobPart]) -> String {
    let mut sb = String::new();
    for part in pattern {
        sb.push_str(&part.prefix);
        match part.wildcard {
            GlobWildcard::GlobAllExceptSlash => sb.push('*'),
            GlobWildcard::GlobAllIncludingSlash => sb.push_str("**"),
            GlobWildcard::GlobNone => {}
        }
    }
    sb
}
