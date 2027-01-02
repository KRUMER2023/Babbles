//! User-defined voice command matching (never executes recognized speech in a shell).

/// Action performed when a user-defined command phrase matches exactly.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CommandAction {
    /// Launch an executable path directly (never via a shell).
    OpenApp { path: String },
    /// Open an `http://` or `https://` URL only.
    OpenUrl { url: String },
    /// Press a named key combination (e.g. `"Ctrl+C"`).
    Keys { shortcut: String },
}

/// A user-defined command entry.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CommandRule {
    pub phrase: String,
    pub action: CommandAction,
}

/// Normalize an utterance for exact command matching (lowercase, strip outer/trailing punctuation).
pub fn normalize_phrase(text: &str) -> String {
    text.to_lowercase()
        .split(|c: char| !c.is_alphanumeric() && c != '\'')
        .filter(|w| !w.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}

/// Validate that a URL uses only `http://` or `https://`.
pub fn is_safe_url(url: &str) -> bool {
    let trimmed = url.trim().to_ascii_lowercase();
    trimmed.starts_with("http://") || trimmed.starts_with("https://")
}

/// Match a complete normalized utterance against user-defined commands.
/// Returns `None` if no user-defined rule matches ("unknown command").
pub fn match_command<'a>(utterance: &str, rules: &'a [CommandRule]) -> Option<&'a CommandAction> {
    let norm = normalize_phrase(utterance);
    if norm.is_empty() {
        return None;
    }
    rules
        .iter()
        .find(|r| normalize_phrase(&r.phrase) == norm)
        .map(|r| &r.action)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matches_exact_normalized_command() {
        let rules = vec![CommandRule {
            phrase: "Open terminal".to_string(),
            action: CommandAction::OpenApp {
                path: "wt.exe".to_string(),
            },
        }];
        assert_eq!(
            match_command("  open terminal! ", &rules),
            Some(&CommandAction::OpenApp {
                path: "wt.exe".to_string()
            })
        );
        assert_eq!(
            match_command("Open Terminal.", &rules),
            Some(&CommandAction::OpenApp {
                path: "wt.exe".to_string()
            })
        );
        assert_eq!(
            match_command("open   terminal?", &rules),
            Some(&CommandAction::OpenApp {
                path: "wt.exe".to_string()
            })
        );
        assert_eq!(match_command("open terminal and run ls", &rules), None);
    }

    #[test]
    fn only_allows_http_and_https_urls() {
        assert!(is_safe_url("https://example.com"));
        assert!(is_safe_url("http://localhost:3000"));
        assert!(!is_safe_url("javascript:alert(1)"));
        assert!(!is_safe_url("file:///C:/Windows/System32/cmd.exe"));
    }
}
