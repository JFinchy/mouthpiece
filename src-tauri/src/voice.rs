//! Speaking to a clip in the popup: "tag dev, auth", or one of the "fix
//! paste" edits ("replace staging with production") applied to the clip.

use crate::paste_edit::Edit;

#[derive(Debug, PartialEq)]
pub enum Command {
    Tag(Vec<String>),
    Edit(Edit),
}

/// `None` when it's neither.
pub fn parse(heard: &str, disabled: &[String]) -> Option<Command> {
    let heard = heard.trim().trim_end_matches(['.', '!', '?']);
    let mut words = heard.split_whitespace();
    let first = words
        .next()?
        .trim_end_matches([',', ':'])
        .to_ascii_lowercase();
    if first == "tag" {
        let rest = words.collect::<Vec<_>>().join(" ");
        let tags: Vec<String> = rest
            .to_lowercase()
            .split(',')
            .flat_map(|part| part.split(" and "))
            .map(|tag| {
                tag.trim()
                    .trim_start_matches("this as ")
                    .trim_start_matches("it as ")
                    .trim_start_matches("as ")
                    .trim_start_matches("hashtag ")
                    .trim_matches(['.', '#'])
                    .split_whitespace()
                    .collect::<Vec<_>>()
                    .join("-")
            })
            .filter(|tag| !tag.is_empty() && tag != "and")
            .collect();
        return (!tags.is_empty()).then_some(Command::Tag(tags));
    }
    crate::paste_edit::parse(&format!("fix paste, {heard}"), disabled).map(Command::Edit)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spoken_tags_are_split_and_edits_are_recognized() {
        for heard in ["Tag dev, auth.", "tag as dev and auth"] {
            assert_eq!(
                parse(heard, &[]),
                Some(Command::Tag(vec!["dev".into(), "auth".into()])),
                "{heard}"
            );
        }
        assert!(matches!(
            parse("Replace staging with production.", &[]),
            Some(Command::Edit(_))
        ));
        assert_eq!(parse("tag", &[]), None);
        assert_eq!(parse("what a nice day", &[]), None);
    }
}
