//! Whole-word, case-insensitive, single-pass text replacements on final text.

/// A single spoken-phrase-to-output replacement rule.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReplacementRule {
    pub find: String,
    pub replace: String,
}

/// Apply all replacement rules in a single pass, matching whole words ignoring case.
/// Longer `find` phrases are checked first so specific rules win over shorter ones.
/// Never modifies partial previews; callers must apply this to final committed text only.
pub fn apply_replacements(text: &str, rules: &[ReplacementRule]) -> String {
    if text.is_empty() || rules.is_empty() {
        return text.to_string();
    }

    let mut sorted: Vec<&ReplacementRule> =
        rules.iter().filter(|r| !r.find.trim().is_empty()).collect();
    sorted.sort_by_key(|r| std::cmp::Reverse(r.find.len()));

    let mut out = String::with_capacity(text.len());
    let mut pos = 0;

    while pos < text.len() {
        let mut matched = false;
        let rest = &text[pos..];

        // Only attempt a match at a word start boundary.
        let prev_is_word = pos > 0 && text[..pos].chars().next_back().is_some_and(is_word_char);
        if !prev_is_word {
            for rule in &sorted {
                if let Some(byte_len) = match_prefix_ci(rest, &rule.find) {
                    let after = &rest[byte_len..];
                    let next_is_word = after.chars().next().is_some_and(is_word_char);
                    if !next_is_word {
                        out.push_str(&rule.replace);
                        pos += byte_len;
                        matched = true;
                        break;
                    }
                }
            }
        }

        if !matched {
            let ch = rest.chars().next().expect("pos < text.len()");
            out.push(ch);
            pos += ch.len_utf8();
        }
    }

    out
}

fn is_word_char(ch: char) -> bool {
    ch.is_alphanumeric() || ch == '_'
}

/// If `haystack` starts with `needle` (ASCII case-insensitive), return the matched byte length.
fn match_prefix_ci(haystack: &str, needle: &str) -> Option<usize> {
    if haystack.len() < needle.len() || !haystack.is_char_boundary(needle.len()) {
        return None;
    }
    let slice = &haystack[..needle.len()];
    slice.eq_ignore_ascii_case(needle).then_some(needle.len())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rule(find: &str, replace: &str) -> ReplacementRule {
        ReplacementRule {
            find: find.to_string(),
            replace: replace.to_string(),
        }
    }

    #[test]
    fn replaces_whole_words_case_insensitively() {
        let rules = vec![rule("my signature", "Best regards, Alex")];
        assert_eq!(
            apply_replacements("Please add MY SIGNATURE at the end.", &rules),
            "Please add Best regards, Alex at the end."
        );
    }

    #[test]
    fn does_not_replace_inside_longer_words() {
        let rules = vec![rule("cat", "dog")];
        assert_eq!(
            apply_replacements("The category has a cat and cats.", &rules),
            "The category has a dog and cats."
        );
    }

    #[test]
    fn single_pass_does_not_re_expand_replacement() {
        let rules = vec![rule("a", "b"), rule("b", "c")];
        assert_eq!(apply_replacements("a b", &rules), "b c");
    }
}
