//! Deterministic developer transforms on a clip's text. No model involved.

use base64::Engine;
use serde::Deserialize;
use std::sync::OnceLock;

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Transform {
    PrettyJson,
    StripAnsi,
    Decode,
    CodeFence,
    Flatten,
}

pub fn apply(transform: Transform, text: &str) -> Result<String, String> {
    match transform {
        Transform::PrettyJson => pretty_json(text),
        Transform::StripAnsi => Ok(strip_ansi(text)),
        Transform::Decode => decode(text),
        Transform::CodeFence => Ok(code_fence(text)),
        Transform::Flatten => Ok(text.split_whitespace().collect::<Vec<_>>().join(" ")),
    }
}

/// Reformats without parsing into a map, so key order and number spelling
/// stay exactly as written.
fn pretty_json(text: &str) -> Result<String, String> {
    serde_json::from_str::<serde::de::IgnoredAny>(text)
        .map_err(|e| format!("That isn't valid JSON: {e}"))?;
    let mut out = String::new();
    let (mut depth, mut in_string, mut escaped) = (0usize, false, false);
    let mut chars = text.chars().peekable();
    let newline = |out: &mut String, depth: usize| {
        out.push('\n');
        out.push_str(&"  ".repeat(depth));
    };
    while let Some(c) = chars.next() {
        if in_string {
            out.push(c);
            in_string = escaped || c != '"';
            escaped = !escaped && c == '\\';
            continue;
        }
        match c {
            c if c.is_ascii_whitespace() => {}
            '"' => {
                in_string = true;
                out.push(c);
            }
            '{' | '[' => {
                out.push(c);
                while chars.peek().is_some_and(char::is_ascii_whitespace) {
                    chars.next();
                }
                // Empty containers stay on one line.
                if let Some(close) = chars.next_if(|n| matches!(n, '}' | ']')) {
                    out.push(close);
                } else {
                    depth += 1;
                    newline(&mut out, depth);
                }
            }
            '}' | ']' => {
                depth = depth.saturating_sub(1);
                newline(&mut out, depth);
                out.push(c);
            }
            ',' => {
                out.push(c);
                newline(&mut out, depth);
            }
            ':' => out.push_str(": "),
            c => out.push(c),
        }
    }
    Ok(out)
}

fn strip_ansi(text: &str) -> String {
    static ANSI: OnceLock<regex::Regex> = OnceLock::new();
    ANSI.get_or_init(|| {
        // CSI sequences, OSC sequences (titles, links) and two-byte escapes.
        regex::Regex::new(r"\x1b(?:\[[0-?]*[ -/]*[@-~]|\][^\x07\x1b]*(?:\x07|\x1b\\)|[@-_])")
            .unwrap()
    })
    .replace_all(text, "")
    .into_owned()
}

fn base64_text(part: &str) -> Option<String> {
    use base64::engine::general_purpose::{STANDARD, STANDARD_NO_PAD, URL_SAFE, URL_SAFE_NO_PAD};
    [STANDARD, URL_SAFE, STANDARD_NO_PAD, URL_SAFE_NO_PAD]
        .iter()
        .find_map(|engine| engine.decode(part).ok())
        .and_then(|bytes| String::from_utf8(bytes).ok())
}

/// A JWT shows its header and claims (the signature isn't checked); anything
/// else is read as Base64 text.
fn decode(text: &str) -> Result<String, String> {
    let compact: String = text.split_whitespace().collect();
    let parts: Vec<&str> = compact.split('.').collect();
    if let [header, claims, _signature] = parts[..] {
        if let (Some(header), Some(claims)) = (base64_text(header), base64_text(claims)) {
            if let (Ok(header), Ok(claims)) = (pretty_json(&header), pretty_json(&claims)) {
                return Ok(format!("{header}\n{claims}"));
            }
        }
    }
    base64_text(&compact)
        .filter(|out| !out.is_empty())
        .ok_or_else(|| "That isn't Base64 text or a JWT.".to_string())
}

fn code_fence(text: &str) -> String {
    // A fence longer than any run of backticks inside.
    let longest = text.split(|c| c != '`').map(str::len).max().unwrap_or(0);
    let fence = "`".repeat((longest + 1).max(3));
    let body = text.strip_suffix('\n').unwrap_or(text);
    format!("{fence}\n{body}\n{fence}")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(t: Transform, text: &str) -> String {
        apply(t, text).unwrap()
    }

    #[test]
    fn pretty_json_keeps_order_numbers_and_strings() {
        assert_eq!(
            run(Transform::PrettyJson, r#"{"b":1.50,"a":["x,{}\"", {}]}"#),
            "{\n  \"b\": 1.50,\n  \"a\": [\n    \"x,{}\\\"\",\n    {}\n  ]\n}"
        );
        assert!(apply(Transform::PrettyJson, "{nope").is_err());
    }

    #[test]
    fn ansi_colors_and_links_are_removed() {
        assert_eq!(
            run(
                Transform::StripAnsi,
                "\x1b[32m✓\x1b[0m ok \x1b]8;;http://x\x07link\x1b]8;;\x07"
            ),
            "✓ ok link"
        );
    }

    #[test]
    fn decodes_base64_and_jwt() {
        assert_eq!(run(Transform::Decode, "aGVsbG8="), "hello");
        let jwt = "eyJhbGciOiJub25lIn0.eyJzdWIiOiIxIn0.c2ln";
        let out = run(Transform::Decode, jwt);
        assert!(out.contains("\"alg\": \"none\"") && out.contains("\"sub\": \"1\""));
        assert!(apply(Transform::Decode, "not base64!").is_err());
    }

    #[test]
    fn code_fence_outgrows_inner_backticks_and_flatten_joins_lines() {
        assert_eq!(run(Transform::CodeFence, "a\n"), "```\na\n```");
        assert!(run(Transform::CodeFence, "```sh\nls\n```").starts_with("````\n"));
        assert_eq!(run(Transform::Flatten, " a\n\n  b \n"), "a b");
    }
}
