//! A Markdown bundle of clips for a coding agent or a chat. Vault clips,
//! markers, pictures and anything that looks like a secret are left out.

use crate::clipstore::Clip;

pub const MAX_BYTES: usize = 100 * 1024;

/// The bundle and how many clips went into it.
pub fn bundle(clips: &[Clip]) -> (String, usize) {
    let mut out = String::from("# Clipboard context (from Mouthpiece)\n");
    let mut count = 0;
    for clip in clips {
        if clip.vault || clip.sensitive || clip.kind == "image" {
            continue;
        }
        // Checked again here: this leaves the app.
        let Some(body) = clip
            .body
            .as_deref()
            .filter(|b| !crate::secrets::likely_secret(b))
        else {
            continue;
        };
        let mut heading = format!("\n## Clip {}: {}", count + 1, clip.kind);
        if let Some(source) = &clip.source {
            heading.push_str(&format!(" from {}", source.app_name));
        }
        for tag in &clip.tags {
            heading.push_str(&format!(" #{tag}"));
        }
        let fenced = crate::transforms::apply(crate::transforms::Transform::CodeFence, body)
            .unwrap_or_default();
        let section = format!("{heading}\n\n{fenced}\n");
        if out.len() + section.len() > MAX_BYTES {
            break;
        }
        out.push_str(&section);
        count += 1;
    }
    (out, count)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn clip(body: Option<&str>, vault: bool) -> Clip {
        Clip {
            id: "a".into(),
            kind: "code".into(),
            body: body.map(str::to_string),
            updated_ms: 0,
            source: None,
            sensitive: false,
            vault,
            pinned: false,
            tags: vec!["dev".into()],
            ai_tags: Vec::new(),
        }
    }

    #[test]
    fn secrets_and_vault_clips_never_leave() {
        let (out, count) = bundle(&[
            clip(Some("ls -la"), false),
            clip(Some("in the vault"), true),
            clip(Some("DB_PASSWORD=canary-value"), false),
            clip(None, false),
        ]);
        assert_eq!(count, 1);
        assert!(out.contains("## Clip 1: code #dev\n\n```\nls -la\n```"));
        assert!(!out.contains("vault") && !out.contains("canary"));
    }
}
