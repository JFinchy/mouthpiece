//! Best-effort detection of credentials in copied or recognized text. It errs
//! both ways by nature: it judges shapes, not whether a value is real.
//!
//! Two levels. `is_secret` recognizes values that are credentials on their own
//! (private keys, vendor tokens). `likely_secret` adds context: a value next
//! to a name, flag, header or URL that says it is one.

use regex::{Captures, Regex};
use std::sync::OnceLock;

fn compile(patterns: &[&str]) -> Vec<Regex> {
    patterns
        .iter()
        .map(|pattern| Regex::new(pattern).expect("valid secret regex"))
        .collect()
}

/// A credential whatever surrounds it.
pub fn is_secret(text: &str) -> bool {
    static RULES: OnceLock<Vec<Regex>> = OnceLock::new();
    let rules = RULES.get_or_init(|| {
        compile(&[
            r"-----BEGIN [A-Z0-9 ]*PRIVATE KEY-----",
            r"\b(?:ghp|gho|ghu|ghs|ghr)_[A-Za-z0-9]{20,}",
            r"\bgithub_pat_[A-Za-z0-9_]{20,}",
            r"\bglpat-[A-Za-z0-9_-]{20,}",
            r"\b(?:AKIA|ASIA)[0-9A-Z]{16}",
            r"\bAIza[0-9A-Za-z_-]{35}",
            r"\b(?:sk|rk)_(?:live|test)_[A-Za-z0-9]{16,}",
            r"\bwhsec_[A-Za-z0-9]{24,}",
            r"\bxox[baprs]-[A-Za-z0-9-]{16,}",
            r"\bxapp-[0-9]-[A-Za-z0-9-]{16,}",
            r"https://hooks\.slack\.com/services/T[A-Za-z0-9_]+/B[A-Za-z0-9_]+/[A-Za-z0-9_]+",
            r"\bnpm_[A-Za-z0-9]{36}",
            r"\bhf_[A-Za-z0-9]{30,}",
            r"\bgsk_[A-Za-z0-9]{40,}",
            r"\bSG\.[A-Za-z0-9_-]{20,}\.[A-Za-z0-9_-]{20,}",
            r"\bdop_v1_[a-f0-9]{40,}",
            r"\beyJ[A-Za-z0-9_-]{8,}\.[A-Za-z0-9_-]{8,}\.[A-Za-z0-9_-]{8,}",
        ])
    });
    // `sk-` keys always carry digits; CSS class names like
    // `sk-spinner-circle-container` don't.
    static SK: OnceLock<Regex> = OnceLock::new();
    let sk = SK.get_or_init(|| Regex::new(r"\bsk-[A-Za-z0-9_-]{20,}").unwrap());
    rules.iter().any(|rule| rule.is_match(text))
        || sk
            .find_iter(text)
            .any(|m| m.as_str().bytes().any(|b| b.is_ascii_digit()))
}

pub fn likely_secret(text: &str) -> bool {
    is_secret(text)
        || assigned(text)
        || in_url(text)
        || in_command(text)
        || in_header_or_markup(text)
}

/// The words of a name: `AWS_SECRET_ACCESS_KEY`, `dbPassword`, `api-key`.
fn words(name: &str) -> Vec<String> {
    let mut words = vec![String::new()];
    let mut lower_before = false;
    for c in name.chars() {
        if !c.is_ascii_alphanumeric() || (c.is_ascii_uppercase() && lower_before) {
            words.push(String::new());
        }
        if c.is_ascii_alphanumeric() {
            words.last_mut().unwrap().push(c.to_ascii_lowercase());
        }
        lower_before = c.is_ascii_lowercase() || c.is_ascii_digit();
    }
    words.retain(|w| !w.is_empty());
    words
}

fn names_a_secret(name: &str) -> bool {
    let words = words(name);
    // `TOKEN_EXPIRY`, `PASSWORD_MIN_LENGTH`: about a secret, not one.
    const ABOUT: &[&str] = &[
        "expiry",
        "expires",
        "expiration",
        "ttl",
        "count",
        "length",
        "len",
        "min",
        "max",
        "limit",
        "policy",
        "hint",
        "field",
        "label",
        "type",
        "url",
        "uri",
        "file",
        "path",
        "dir",
        "name",
        "header",
        "prefix",
        "pattern",
        "regex",
        "required",
        "enabled",
        "timeout",
    ];
    if words
        .last()
        .is_some_and(|last| ABOUT.contains(&last.as_str()))
    {
        return false;
    }
    const WORDS: &[&str] = &[
        "password",
        "passwd",
        "pwd",
        "pass",
        "secret",
        "token",
        "apikey",
        "secretkey",
        "accountkey",
        "pgpassword",
        "secretaccesskey",
        "passphrase",
        "credential",
    ];
    const PAIRS: &[(&str, &str)] = &[
        ("api", "key"),
        ("access", "key"),
        ("secret", "key"),
        ("private", "key"),
        ("account", "key"),
    ];
    words.iter().any(|w| WORDS.contains(&w.as_str()))
        || words
            .windows(2)
            .any(|pair| PAIRS.contains(&(pair[0].as_str(), pair[1].as_str())))
}

/// Whether what sits where a secret would go could be one, rather than a
/// variable, a template, a type or a placeholder.
fn literal(value: &str) -> bool {
    let value = value.trim_matches(|c| c == '"' || c == '\'');
    if value.chars().count() < 4 || value.starts_with(['$', '<', '{', '%', '-']) {
        return false;
    }
    let lower = value.to_ascii_lowercase();
    const NOT_VALUES: &[&str] = &[
        "string",
        "str",
        "string?",
        "number",
        "boolean",
        "none",
        "null",
        "nil",
        "undefined",
        "true",
        "false",
        "token",
        "secret",
        "secretstr",
    ];
    if NOT_VALUES.contains(&lower.as_str())
        || lower.starts_with("your-")
        || lower.starts_with("your_")
        || lower.chars().all(|c| matches!(c, '*' | 'x' | '.' | '•'))
    {
        return false;
    }
    // Calls, generics and property access: `get("x")`, `Option<String>`,
    // `response.data.token`.
    static CODE: OnceLock<Regex> = OnceLock::new();
    let code = CODE.get_or_init(|| {
        Regex::new(r"\(|^[A-Za-z_]+<|^[a-z_]\w*(\.[A-Za-z_]\w*)+$|^process\.env").unwrap()
    });
    // `passwordInput`, `tokenValue`: a variable named after what it holds.
    let variable = value.chars().all(|c| c.is_ascii_alphabetic() || c == '_')
        && words(value)
            .iter()
            .any(|w| matches!(w.as_str(), "password" | "token" | "secret" | "key"));
    !code.is_match(value) && !variable
}

/// `name = value`, `name: value`, `"name": "value"`, `define('name', 'value')`.
fn assigned(text: &str) -> bool {
    static RULE: OnceLock<Regex> = OnceLock::new();
    let rule = RULE.get_or_init(|| {
        Regex::new(concat!(
            r#"(?P<name>[A-Za-z_][A-Za-z0-9_.-]*)(?P<quote>["']?)[ \t]*"#,
            r#"(?P<sep>=>|:=|=|:|,)[ \t]*"#,
            r#"(?P<value>"[^"\n]*"|'[^'\n]*'|[^\s;,&]+)(?P<rest>[^\n]*)"#,
        ))
        .unwrap()
    });
    // Every name is a candidate, including one inside an earlier match
    // (`Uid=sa;Pwd=…`), so search again from just after each name.
    let mut from = 0;
    while let Some(found) = rule.captures_at(text, from) {
        if assignment_is_secret(&found) {
            return true;
        }
        from = found.name("name").map_or(text.len(), |m| m.end());
    }
    false
}

fn assignment_is_secret(found: &Captures) -> bool {
    let value = &found["value"];
    if !names_a_secret(&found["name"]) || !literal(value) {
        return false;
    }
    let quoted = value.starts_with(['"', '\'']);
    match &found["sep"] {
        // Only `'name', 'value'` pairs, not any list of words.
        "," => quoted && !found["quote"].is_empty(),
        // Unquoted after a colon, a value ends its line; otherwise it's prose
        // ("the secret: practice daily").
        ":" if !quoted && found["quote"].is_empty() => {
            matches!(found["rest"].trim(), "" | ",")
        }
        _ => true,
    }
}

fn in_url(text: &str) -> bool {
    static RULE: OnceLock<Regex> = OnceLock::new();
    let rule =
        RULE.get_or_init(|| Regex::new(r"\b[a-z][a-z0-9+.-]*://[^/\s:@]*:([^\s@]+)@").unwrap());
    rule.captures_iter(text).any(|found| {
        let password = &found[1];
        // `localhost:3000/@scope` is a port and a path.
        let port = password
            .split('/')
            .next()
            .is_some_and(|p| !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit()))
            && password.contains('/');
        !port && literal(password)
    })
}

fn in_command(text: &str) -> bool {
    static RULES: OnceLock<Vec<Regex>> = OnceLock::new();
    let rules = RULES.get_or_init(|| {
        compile(&[
            r"(?:^|\s)--(?:password|passwd|token|api-?key|secret|client-secret|access-token)(?:=|[ \t]+)(\S+)",
            r"\bmysql(?:dump|admin)?\b[^\n]*\s-p([^\s]+)",
            r"\bcurl\b[^\n]*\s(?:-u|--user)[ \t]+['\x22]?[^\s:'\x22]+:([^\s'\x22]+)",
            r"\b(?:docker[ \t]+login|sshpass)\b[^\n]*\s-p[ \t]*(\S+)",
            r"\bredis-cli\b[^\n]*\s-a[ \t]+(\S+)",
            r"\bmachine[ \t]+\S+\s+login[ \t]+\S+\s+password[ \t]+(\S+)",
        ])
    });
    rules
        .iter()
        .any(|rule| rule.captures_iter(text).any(|found| literal(&found[1])))
}

fn in_header_or_markup(text: &str) -> bool {
    static RULES: OnceLock<Vec<Regex>> = OnceLock::new();
    let rules = RULES.get_or_init(|| {
        compile(&[
            r"(?i)\bBearer\s+([A-Za-z0-9._~+/-]{16,}=*)",
            r"(?i)\bauthorization\s*:\s*(?:basic|token|apikey)\s+([A-Za-z0-9._~+/=-]{8,})",
            r"(?i)\bcookie\s*:[^\n]*(?:session|token|auth)[A-Za-z0-9_.-]*=([^;\s]{8,})",
            r"(?i)<(?:password|secret|token|apikey)>([^<\n]+)</",
            // Kubernetes and Compose: the name and value on separate lines.
            r"\bname:[ \t]*\S*(?:PASSWORD|SECRET|TOKEN|API_?KEY)\S*[ \t]*\r?\n[ \t]*value:[ \t]*(\S+)",
        ])
    });
    rules
        .iter()
        .any(|rule| rule.captures_iter(text).any(|found| literal(&found[1])))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Joined at run time so no scanner reads these as real credentials.
    fn token(prefix: &str, length: usize) -> String {
        format!("{prefix}{}", "a1B2".repeat(length / 4 + 1))
    }

    #[test]
    fn credentials_in_common_shapes_are_detected() {
        let mut secrets: Vec<String> = [
            "api_key = \"canary-value\"",
            "-----BEGIN PRIVATE KEY-----\nabc",
            "Bearer abcdefghijklmnop123456",
            "AKIA1234567890ABCDEF",
            "AWS_SECRET_ACCESS_KEY=AKIAIOSFODNN7EXAMPLE9928",
            "aws_secret_access_key = wJalrXUtnFEMI/K7MDENG/bPxRfiCY",
            "aws_session_token = IQoJb3JpZ2luX2VjEXAMPLE",
            "secretAccessKey: wJalrXUtnFEMIK7MDENG",
            "refreshToken=canary-value",
            "{\"refresh_token\": \"canary-value\"}",
            "dbPassword: \"canary-value\"",
            "secret_key = 'canary-value'",
            "token=abcd1234efgh5678",
            "\"private_key\": \"canary-value\"",
            "DB_PASS=canary-value",
            "DB_PWD=canary-value",
            "DB_PASSWORD=canary-value",
            "export GITHUB_TOKEN=canary-value",
            "STRIPE_API_KEY=\"canary-value\"",
            "PGPASSWORD=canary-value psql",
            "MYSQL_PWD=canary-value",
            "Server=db;Uid=sa;Pwd=canary-value;",
            "SECRETKEY=canary-value",
            "AccountKey=Y2FuYXJ5LXZhbHVl",
            "password: canary-value",
            "{\"password\": \"canary-value\"}",
            "define('DB_PASSWORD', 'canary-value');",
            "<password>canary-value</password>",
            "tool --password canary-value",
            "tool --token canary-value",
            "tool --api-key=canary-value",
            "mysql -u root -pcanary99",
            "curl -u admin:canary-value https://example.com",
            "docker login -u me -p canary-value",
            "sshpass -p canary-value ssh host",
            "redis-cli -a canary-value ping",
            "machine example.com login me password canary-value",
            "redis://:canary-value@cache:6379",
            "postgres://admin:canary-value@db.example.com/app",
            "postgres://admin:can/ary-value@db.example.com/app",
            "Authorization: Basic Y2FuYXJ5OnZhbHVl",
            "Authorization: token canary-value-123",
            "Cookie: session=canary-value-123",
            "- name: DB_PASSWORD\n  value: canary-value",
            "sk-proj-abcdefghij1234567890",
        ]
        .map(String::from)
        .to_vec();
        secrets.push("https://hooks.slack.com/services/T000/B000/canaryvalue".into());
        for (prefix, length) in [
            ("ghp_", 36),
            ("sk_live_", 24),
            ("rk_live_", 24),
            ("whsec_", 32),
            ("AIza", 36),
            ("ASIA", 16),
            ("glpat-", 20),
            ("npm_", 36),
            ("hf_", 34),
            ("gsk_", 48),
            ("xapp-1-", 24),
            ("dop_v1_", 64),
        ] {
            let value = token(prefix, length);
            // The AWS and DigitalOcean shapes restrict the alphabet.
            let value = match prefix {
                "ASIA" => format!("ASIA{}", "A1B2".repeat(4)),
                "dop_v1_" => format!("dop_v1_{}", "a1b2".repeat(16)),
                _ => value,
            };
            secrets.push(value);
        }
        secrets.push(format!("SG.{}.{}", "a1B2".repeat(6), "c3D4".repeat(6)));
        for secret in &secrets {
            assert!(likely_secret(secret), "should detect {secret}");
        }
    }

    #[test]
    fn ordinary_developer_text_is_left_alone() {
        for ordinary in [
            "let password_policy = \"at least 12 characters\";",
            "https://example.com",
            "fix the secret handling",
            "const apiKeyName = 'API_KEY';",
            "MAX_TOKENS=4096",
            "TOKEN_EXPIRY=3600",
            "MAX_TOKEN_COUNT=100",
            "PASSWORD_MIN_LENGTH = 8",
            "GITHUB_TOKEN: ${{ github.token }}",
            "TOKEN: ${{ secrets.GITHUB_TOKEN }}",
            "DB_PASSWORD=$DB_PASSWORD",
            "DB_PASSWORD=your-password-here",
            "NEXT_TOKEN: Token = lex()",
            "let token = lexer.next();",
            "const token = response.data.token",
            "const password = formData.get(\"password\");",
            "const token = process.env.TOKEN;",
            "password: string;",
            "password: Option<String>,",
            "this.password = passwordInput",
            "The secret: practice daily",
            "Compass: north-facing",
            "bypass=true",
            "class=\"sk-spinner-circle-container-large\"",
            "ssh://git@github.com/org/repo.git",
            "http://localhost:3000/@scope/pkg",
            "mysql -u root -p",
            "docker login --password-stdin",
            "curl -u \"$USER:$PASS\" https://example.com",
            "git commit -m \"rotate the token\"",
            "primary_key = id_column",
        ] {
            assert!(!likely_secret(ordinary), "false positive: {ordinary}");
        }
    }

    #[test]
    fn only_self_evident_credentials_count_without_context() {
        assert!(is_secret("-----BEGIN RSA PRIVATE KEY-----"));
        assert!(is_secret(&token("ghp_", 36)));
        assert!(!is_secret("DB_PASSWORD=canary-value"));
        assert!(!is_secret("postgres://user:password@localhost/db"));
    }
}
