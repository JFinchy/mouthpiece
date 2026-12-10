//! "Fix paste, …": edit the last Mouthpiece paste by voice.
//!
//! The whole dictation is a trigger ("fix paste", "fix the paste") followed
//! by one edit from [`CATALOG`]: "fix paste, delete all after the
//! database", "fix paste, replace staging with production", "fix paste,
//! make it a code block". Anything that doesn't parse as an edit is
//! ordinary dictation, so prose that happens to start with "fix paste"
//! still pastes.
//!
//! Applying an edit reuses `undo.rs`'s safety rules: the same app must be in
//! front, within the same time window, and the paste wasn't submitted.
//! Editors get Cmd+Z then the new text; terminals get backspaces for the
//! part that changed and then the new ending, so a cut from the end never
//! re-pastes anything (see [`terminal_steps`]).
//!
//! Words are matched ignoring case and punctuation, so "fix paste, delete
//! all after database" finds "database." in the paste.

use serde::Serialize;

/// One edit, parsed from what was said after the trigger.
#[derive(Debug, Clone, PartialEq)]
pub enum Edit {
    /// Keep everything up to and including the last match.
    DeleteAfter(String),
    /// Drop the last match and everything after it.
    DeleteFrom(String),
    /// Keep everything from the first match on.
    DeleteBefore(String),
    /// Drop every match.
    Remove(String),
    /// Replace every match.
    Replace(String, String),
    Wrap(Wrap),
    /// Re-case the whole paste ("snake case", see `syntax.rs`).
    Recase(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Wrap {
    Backticks,
    CodeBlock,
    Quotes,
    Parentheses,
}

impl Edit {
    /// The catalogue entry this edit belongs to, for turning it off.
    pub fn id(&self) -> &'static str {
        match self {
            Edit::DeleteAfter(_) => "delete_after",
            Edit::DeleteFrom(_) => "delete_from",
            Edit::DeleteBefore(_) => "delete_before",
            Edit::Remove(_) => "remove",
            Edit::Replace(..) => "replace",
            Edit::Wrap(Wrap::Backticks) => "backticks",
            Edit::Wrap(Wrap::CodeBlock) => "code_block",
            Edit::Wrap(Wrap::Quotes | Wrap::Parentheses) => "wrap",
            Edit::Recase(_) => "recase",
        }
    }
}

/// An entry in Settings → Clipboard.
#[derive(Debug, Clone, Serialize)]
pub struct CatalogEntry {
    pub id: &'static str,
    pub name: &'static str,
    /// What to say, and what the paste becomes, using one running example.
    pub say: &'static str,
    pub result: &'static str,
    pub description: &'static str,
}

/// The paste every example edits.
pub const EXAMPLE_PASTE: &str = "Deploy the staging build and run the tests, then ping the team.";

/// "Scratch that" (`undo.rs`) comes first: it's the same family, and it
/// can be turned off here too.
pub const CATALOG: &[CatalogEntry] = &[
    CatalogEntry {
        id: "undo",
        name: "Take back the paste",
        say: "Scratch that",
        result: "(the paste is removed)",
        description: "Also \"undo that\". Said on its own; mid-sentence it corrects what you're saying instead.",
    },
    CatalogEntry {
        id: "delete_after",
        name: "Delete everything after",
        say: "Fix paste, delete all after the tests",
        result: "Deploy the staging build and run the tests",
        description: "Keeps the words you name. Also \"delete everything after\". Uses the last place they appear.",
    },
    CatalogEntry {
        id: "delete_from",
        name: "Delete from a word on",
        say: "Fix paste, delete from then on",
        result: "Deploy the staging build and run the tests,",
        description: "Removes the words you name too. Also \"delete from … onward\".",
    },
    CatalogEntry {
        id: "delete_before",
        name: "Delete everything before",
        say: "Fix paste, delete all before run",
        result: "Run the tests, then ping the team.",
        description: "Keeps the words you name. Uses the first place they appear.",
    },
    CatalogEntry {
        id: "remove",
        name: "Delete a word or phrase",
        say: "Fix paste, delete staging",
        result: "Deploy the build and run the tests, then ping the team.",
        description: "Also \"remove …\". Removes every place it appears.",
    },
    CatalogEntry {
        id: "replace",
        name: "Replace a word or phrase",
        say: "Fix paste, replace staging with production",
        result: "Deploy the production build and run the tests, then ping the team.",
        description: "Also \"change … to …\". Replaces every place it appears.",
    },
    CatalogEntry {
        id: "backticks",
        name: "Wrap in backticks",
        say: "Fix paste, wrap it in backticks",
        result: "`Deploy the staging build and run the tests, then ping the team`",
        description: "Inline code. Also \"make it code\".",
    },
    CatalogEntry {
        id: "code_block",
        name: "Make it a code block",
        say: "Fix paste, make it a code block",
        result: "```\nDeploy the staging build and run the tests, then ping the team.\n```",
        description: "Not in terminals, where a new line could run a command.",
    },
    CatalogEntry {
        id: "wrap",
        name: "Wrap in quotes or parentheses",
        say: "Fix paste, wrap it in quotes",
        result: "\"Deploy the staging build and run the tests, then ping the team.\"",
        description: "Also \"wrap it in parentheses\".",
    },
    CatalogEntry {
        id: "recase",
        name: "Change the casing",
        say: "Fix paste, snake case",
        result: "deploy_the_staging_build_and_run_the_tests_then_ping_the_team",
        description: "Snake, camel, Pascal, kebab, constant or title case. Also \"make it camel case\".",
    },
];

const TRIGGERS: &[&str] = &[
    "fix the last paste",
    "fix last paste",
    "fix that paste",
    "fix the paste",
    "fix paste",
    "fixpaste",
];

/// The edit in `text`, if the whole dictation is a "fix paste" command
/// whose edit isn't in `disabled`.
pub fn parse(text: &str, disabled: &[String]) -> Option<Edit> {
    let edit = parse_any(text)?;
    (!disabled.iter().any(|d| d == edit.id())).then_some(edit)
}

fn parse_any(text: &str) -> Option<Edit> {
    let text = text.trim();
    let lower = text.to_lowercase();
    // ASCII triggers, so byte offsets agree between `lower` and `text`.
    let trigger = TRIGGERS
        .iter()
        .find(|t| lower.starts_with(*t) && !starts_with_letter(&lower[t.len()..]))?;
    let mut rest = clean(&text[trigger.len()..]);
    // A spoken separator ("fix paste comma …"): punctuation commands run
    // after this check.
    for word in ["comma", "colon"] {
        if let Some(after_word) = after(&rest, word) {
            rest = clean(after_word);
        }
    }
    parse_edit(&rest)
}

/// Strips the separators Whisper puts around a command: leading ",:-" and
/// a trailing ".!?".
fn clean(text: &str) -> String {
    text.trim()
        .trim_start_matches([',', ':', ';', '-', '.'])
        .trim()
        .trim_end_matches(['.', '!', '?', ','])
        .trim()
        .to_string()
}

fn starts_with_letter(text: &str) -> bool {
    text.chars().next().is_some_and(char::is_alphanumeric)
}

/// `rest` without a leading `prefix` (a whole word or words,
/// case-insensitive), trimmed.
fn after<'a>(rest: &'a str, prefix: &str) -> Option<&'a str> {
    let head = rest.get(..prefix.len())?;
    (head.eq_ignore_ascii_case(prefix) && !starts_with_letter(&rest[prefix.len()..]))
        .then(|| rest[prefix.len()..].trim_start_matches([',', ':']).trim())
        .filter(|r| !r.is_empty())
}

/// `rest` without a trailing `suffix` (case-insensitive), trimmed.
fn before<'a>(rest: &'a str, suffix: &str) -> Option<&'a str> {
    let cut = rest.len().checked_sub(suffix.len())?;
    let tail = rest.get(cut..)?;
    tail.eq_ignore_ascii_case(suffix)
        .then(|| rest[..cut].trim_end_matches(',').trim())
        .filter(|r| !r.is_empty())
}

/// Splits "staging with production" at the first `word` surrounded by
/// spaces.
fn split_on<'a>(text: &'a str, word: &str) -> Option<(&'a str, &'a str)> {
    let needle = format!(" {word} ");
    let at = text.to_lowercase().find(&needle)?;
    let (from, to) = (text[..at].trim(), text[at + needle.len()..].trim());
    (!from.is_empty() && !to.is_empty()).then_some((from, to))
}

fn quoted(text: &str) -> String {
    text.trim()
        .trim_matches(|c: char| matches!(c, '"' | '\'' | '“' | '”' | '‘' | '’'))
        .trim_end_matches(['.', ','])
        .trim()
        .to_string()
}

fn parse_edit(rest: &str) -> Option<Edit> {
    let lower = rest.to_lowercase();
    let wrap_target = ["wrap it in", "wrap that in", "wrap in", "put it in"]
        .iter()
        .find_map(|p| after(rest, p));
    if let Some(target) = wrap_target {
        return match target.to_lowercase().trim_end_matches('s') {
            "backtick" | "back tick" | "tick" => Some(Edit::Wrap(Wrap::Backticks)),
            "quote" | "double quote" | "quotation mark" => Some(Edit::Wrap(Wrap::Quotes)),
            "parenthese" | "parens" | "paren" | "bracket" => Some(Edit::Wrap(Wrap::Parentheses)),
            "a code block" | "code block" | "a code fence" | "code fence" => {
                Some(Edit::Wrap(Wrap::CodeBlock))
            }
            _ => None,
        };
    }
    for phrase in [
        "make it a code block",
        "make that a code block",
        "code block",
    ] {
        if lower == phrase {
            return Some(Edit::Wrap(Wrap::CodeBlock));
        }
    }
    for phrase in ["make it code", "make that code", "backticks", "backtick it"] {
        if lower == phrase {
            return Some(Edit::Wrap(Wrap::Backticks));
        }
    }
    let casing = [
        "make it",
        "make that",
        "change it to",
        "change that to",
        "convert it to",
        "convert to",
    ]
    .iter()
    .find_map(|p| after(rest, p))
    .unwrap_or(rest);
    if crate::syntax::try_apply_casing_command(&format!("{casing} x")).is_some() {
        return Some(Edit::Recase(casing.to_lowercase()));
    }

    for prefix in [
        "delete all after",
        "delete everything after",
        "remove all after",
        "remove everything after",
        "cut everything after",
        "cut all after",
    ] {
        if let Some(anchor) = after(rest, prefix) {
            return Some(Edit::DeleteAfter(quoted(anchor)));
        }
    }
    for prefix in [
        "delete all before",
        "delete everything before",
        "remove all before",
        "remove everything before",
        "cut everything before",
        "cut all before",
    ] {
        if let Some(anchor) = after(rest, prefix) {
            return Some(Edit::DeleteBefore(quoted(anchor)));
        }
    }
    for prefix in ["delete from", "remove from", "cut from"] {
        if let Some(tail) = after(rest, prefix) {
            for suffix in ["onwards", "onward", "on"] {
                if let Some(anchor) = before(tail, suffix) {
                    return Some(Edit::DeleteFrom(quoted(anchor)));
                }
            }
        }
    }
    for prefix in ["replace", "change", "swap"] {
        if let Some(tail) = after(rest, prefix) {
            let split = if prefix == "change" {
                split_on(tail, "to")
            } else {
                split_on(tail, "with").or_else(|| split_on(tail, "for"))
            };
            if let Some((from, to)) = split {
                return Some(Edit::Replace(quoted(from), quoted(to)));
            }
        }
    }
    for prefix in ["delete the word", "delete", "remove the word", "remove"] {
        if let Some(phrase) = after(rest, prefix) {
            return Some(Edit::Remove(quoted(phrase)));
        }
    }
    None
}

/// A word of the paste: where it is, and its letters for matching.
struct Word {
    start: usize,
    end: usize,
    key: String,
}

/// Lowercased letters and digits of a word; `_` and `@` count too, so a
/// spoken "error_handler" still finds the identifier.
fn key(word: &str) -> String {
    word.chars()
        .filter(|c| c.is_alphanumeric() || *c == '_' || *c == '@')
        .flat_map(char::to_lowercase)
        .collect()
}

/// The paste's words, each spanning its letters only (not the punctuation
/// around them).
fn words(text: &str) -> Vec<Word> {
    let mut out = Vec::new();
    let mut offset = 0;
    for token in text.split_inclusive(char::is_whitespace) {
        let start_in = token
            .char_indices()
            .find(|(_, c)| c.is_alphanumeric() || *c == '_' || *c == '@')
            .map(|(i, _)| i);
        if let Some(start_in) = start_in {
            let end_in = token
                .char_indices()
                .rev()
                .find(|(_, c)| c.is_alphanumeric() || *c == '_' || *c == '@')
                .map(|(i, c)| i + c.len_utf8())
                .unwrap_or(token.len());
            out.push(Word {
                start: offset + start_in,
                end: offset + end_in,
                key: key(&token[start_in..end_in]),
            });
        }
        offset += token.len();
    }
    out
}

/// Byte ranges of every place `phrase` appears in `text`, word for word.
fn matches(text: &str, phrase: &str) -> Vec<(usize, usize)> {
    let wanted: Vec<String> = phrase
        .split_whitespace()
        .map(key)
        .filter(|k| !k.is_empty())
        .collect();
    if wanted.is_empty() {
        return Vec::new();
    }
    let words = words(text);
    let mut found = Vec::new();
    let mut i = 0;
    while i + wanted.len() <= words.len() {
        if words[i..i + wanted.len()]
            .iter()
            .zip(&wanted)
            .all(|(w, k)| &w.key == k)
        {
            found.push((words[i].start, words[i + wanted.len() - 1].end));
            i += wanted.len();
        } else {
            i += 1;
        }
    }
    found
}

/// Why an edit couldn't be applied, as the widget says it.
#[derive(Debug, Clone, PartialEq)]
pub enum Miss {
    NotFound(String),
    Unchanged,
    Empty,
}

impl Miss {
    pub fn note(&self) -> String {
        match self {
            Miss::NotFound(phrase) => {
                format!("Couldn't find \u{201c}{phrase}\u{201d} in the last paste")
            }
            Miss::Unchanged => "That wouldn't change the paste".to_string(),
            Miss::Empty => {
                "That would delete the whole paste. Say \u{201c}scratch that\u{201d} instead"
                    .to_string()
            }
        }
    }
}

/// The paste after `edit`.
pub fn apply(edit: &Edit, text: &str) -> Result<String, Miss> {
    let not_found = |phrase: &str| Miss::NotFound(phrase.to_string());
    let edited = match edit {
        Edit::DeleteAfter(anchor) => {
            let &(_, end) = matches(text, anchor)
                .last()
                .ok_or_else(|| not_found(anchor))?;
            // Keep sentence punctuation that closes the kept words.
            let end = match text[end..].chars().next() {
                Some(c @ ('.' | '!' | '?' | ')' | '"' | '`')) => end + c.len_utf8(),
                _ => end,
            };
            text[..end].trim_end().to_string()
        }
        Edit::DeleteFrom(anchor) => {
            let &(start, _) = matches(text, anchor)
                .last()
                .ok_or_else(|| not_found(anchor))?;
            text[..start].trim_end().to_string()
        }
        Edit::DeleteBefore(anchor) => {
            let &(start, _) = matches(text, anchor)
                .first()
                .ok_or_else(|| not_found(anchor))?;
            let kept = &text[start..];
            // The paste started a sentence, so the kept part does too.
            if text.chars().next().is_some_and(char::is_uppercase) {
                capitalize(kept)
            } else {
                kept.to_string()
            }
        }
        Edit::Remove(phrase) => {
            let found = matches(text, phrase);
            if found.is_empty() {
                return Err(not_found(phrase));
            }
            let mut out = String::new();
            let mut last = 0;
            for (start, end) in found {
                out.push_str(&text[last..start]);
                // Take a comma that only belonged to the removed words
                // ("basically, it works" -> "it works").
                let mut end = end;
                if text[end..].starts_with(',') {
                    end += 1;
                }
                last = end;
            }
            out.push_str(&text[last..]);
            tidy(&out, text)
        }
        Edit::Replace(from, to) => {
            let found = matches(text, from);
            if found.is_empty() {
                return Err(not_found(from));
            }
            let mut out = String::new();
            let mut last = 0;
            for (start, end) in found {
                out.push_str(&text[last..start]);
                let at_sentence_start = text[..start]
                    .trim_end()
                    .chars()
                    .last()
                    .is_none_or(|c| matches!(c, '.' | '!' | '?' | '\n'));
                let replaced_capital = text[start..].chars().next().is_some_and(char::is_uppercase);
                if at_sentence_start && replaced_capital {
                    out.push_str(&capitalize(to));
                } else {
                    out.push_str(to);
                }
                last = end;
            }
            out.push_str(&text[last..]);
            out
        }
        Edit::Wrap(Wrap::Backticks) => {
            if text.contains('\n') {
                format!("```\n{}\n```", text.trim_end())
            } else {
                format!("`{}`", text.trim().trim_end_matches('.'))
            }
        }
        Edit::Wrap(Wrap::CodeBlock) => format!("```\n{}\n```", text.trim_end()),
        Edit::Wrap(Wrap::Quotes) => format!("\"{}\"", text.trim()),
        Edit::Wrap(Wrap::Parentheses) => format!("({})", text.trim()),
        Edit::Recase(style) => {
            let plain = text.trim().trim_end_matches(['.', '!', '?']);
            crate::syntax::try_apply_casing_command(&format!("{style} {plain}"))
                .ok_or(Miss::Unchanged)?
        }
    };
    if edited.trim().is_empty() {
        return Err(Miss::Empty);
    }
    if edited == text {
        return Err(Miss::Unchanged);
    }
    Ok(edited)
}

fn capitalize(text: &str) -> String {
    let mut chars = text.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().chain(chars).collect(),
        None => String::new(),
    }
}

/// Collapses the gaps a removal leaves ("the  build", " ,"), and keeps the
/// first letter capitalized if the original's was.
fn tidy(text: &str, original: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for line in text.split('\n') {
        if !out.is_empty() {
            out.push('\n');
        }
        let collapsed = line
            .split(' ')
            .filter(|w| !w.is_empty())
            .collect::<Vec<_>>()
            .join(" ");
        let collapsed = collapsed
            .replace(" ,", ",")
            .replace(" .", ".")
            .replace(" !", "!")
            .replace(" ?", "?");
        out.push_str(collapsed.trim_start_matches([',', ' ']));
    }
    if original.chars().next().is_some_and(char::is_uppercase) {
        capitalize(&out)
    } else {
        out
    }
}

/// For a terminal: how many characters to backspace and what to paste
/// after, keeping the part both versions start with.
pub fn terminal_steps(old: &str, new: &str) -> (usize, String) {
    let common = old
        .chars()
        .zip(new.chars())
        .take_while(|(a, b)| a == b)
        .count();
    let erase = old.chars().count() - common;
    (erase, new.chars().skip(common).collect())
}

#[derive(Serialize)]
pub struct PasteEditsSettings {
    pub example_paste: &'static str,
    pub edits: Vec<PasteEditStatus>,
}

#[derive(Serialize)]
pub struct PasteEditStatus {
    #[serde(flatten)]
    pub entry: CatalogEntry,
    pub enabled: bool,
}

#[tauri::command]
pub fn get_paste_edits(app: tauri::AppHandle) -> PasteEditsSettings {
    let off = crate::config::load(&app).paste_edits_off;
    PasteEditsSettings {
        example_paste: EXAMPLE_PASTE,
        edits: CATALOG
            .iter()
            .map(|entry| PasteEditStatus {
                entry: entry.clone(),
                enabled: !off.iter().any(|id| id == entry.id),
            })
            .collect(),
    }
}

#[tauri::command]
pub fn set_paste_edit_enabled(
    app: tauri::AppHandle,
    id: String,
    enabled: bool,
) -> Result<(), String> {
    if !CATALOG.iter().any(|e| e.id == id) {
        return Err(format!("unknown paste edit: {id}"));
    }
    let mut cfg = crate::config::load(&app);
    cfg.paste_edits_off.retain(|off| off != &id);
    if !enabled {
        cfg.paste_edits_off.push(id);
    }
    crate::config::save(&app, &cfg)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn edit(said: &str) -> Edit {
        parse(said, &[]).unwrap_or_else(|| panic!("{said:?} didn't parse"))
    }

    fn fixed(said: &str, paste: &str) -> String {
        apply(&edit(said), paste).unwrap_or_else(|m| panic!("{said:?}: {m:?}"))
    }

    #[test]
    fn catalog_examples_do_what_they_say() {
        for entry in CATALOG.iter().filter(|e| e.id != "undo") {
            let parsed = edit(entry.say);
            assert_eq!(parsed.id(), entry.id, "{}", entry.say);
            assert_eq!(
                fixed(entry.say, EXAMPLE_PASTE),
                entry.result,
                "{}",
                entry.say
            );
        }
        let mut ids: Vec<_> = CATALOG.iter().map(|e| e.id).collect();
        let count = ids.len();
        ids.sort();
        ids.dedup();
        assert_eq!(ids.len(), count, "catalogue ids must be unique");
    }

    #[test]
    fn whisper_spellings_of_the_trigger_parse() {
        for said in [
            "Fix paste, delete all after the database.",
            "fix paste delete all after the database",
            "Fix the paste: delete everything after the database!",
            "Fixpaste, delete all after the database",
            "Fix the last paste, delete all after \"the database\".",
        ] {
            assert_eq!(
                edit(said),
                Edit::DeleteAfter("the database".into()),
                "{said}"
            );
        }
    }

    #[test]
    fn ordinary_dictation_is_not_an_edit() {
        for said in [
            "Fix paste handling in the clipboard module.",
            "Delete all after the database",
            "Fix paste",
            "Fix paste, and then deploy.",
            "Replace the token with a new one.",
            "Fix paste, wrap it in tinfoil",
            "Fix pasted text, delete all after the database",
        ] {
            assert_eq!(parse(said, &[]), None, "{said}");
        }
    }

    #[test]
    fn casing_phrasings_parse() {
        for said in [
            "fix paste, camel case",
            "fix paste, make it camel case",
            "fix paste, change it to camel case",
        ] {
            assert_eq!(edit(said), Edit::Recase("camel case".into()), "{said}");
        }
        assert_eq!(
            fixed("fix paste, make it camel case", "user profile id."),
            "userProfileId"
        );
    }

    #[test]
    fn delete_needs_a_whole_word() {
        assert_eq!(parse("fix paste, deleted it", &[]), None);
    }

    #[test]
    fn turned_off_edits_are_ordinary_dictation() {
        let said = "Fix paste, replace staging with production";
        assert_eq!(parse(said, &["replace".to_string()]), None);
        assert!(parse(said, &["remove".to_string()]).is_some());
    }

    #[test]
    fn anchors_ignore_case_and_punctuation_and_keep_closing_punctuation() {
        let paste = "It validates tokens before hitting the database. Then it logs.";
        assert_eq!(
            fixed("fix paste, delete all after Database", paste),
            "It validates tokens before hitting the database."
        );
        assert_eq!(
            fixed("fix paste, delete from then on", paste),
            "It validates tokens before hitting the database."
        );
    }

    #[test]
    fn after_uses_the_last_match_and_before_the_first() {
        let paste = "run the tests, fix the tests, ship it";
        assert_eq!(
            fixed("fix paste, delete all after the tests", paste),
            "run the tests, fix the tests"
        );
        assert_eq!(
            fixed("fix paste, delete all before the tests", paste),
            "the tests, fix the tests, ship it"
        );
    }

    #[test]
    fn before_keeps_a_sentence_capitalized() {
        assert_eq!(
            fixed(
                "fix paste, delete all before validates",
                "Okay so it validates tokens."
            ),
            "Validates tokens."
        );
    }

    #[test]
    fn remove_tidies_spaces_and_commas() {
        assert_eq!(
            fixed(
                "fix paste, delete basically",
                "Basically, it works and basically ships."
            ),
            "It works and ships."
        );
    }

    #[test]
    fn replace_matches_sentence_case() {
        assert_eq!(
            fixed(
                "fix paste, change staging to production",
                "Staging is down. Restart staging."
            ),
            "Production is down. Restart production."
        );
        assert_eq!(
            fixed("fix paste, swap yarn for bun", "Run yarn install"),
            "Run bun install"
        );
    }

    #[test]
    fn identifiers_match_by_their_spoken_words_too() {
        assert_eq!(
            fixed(
                "fix paste, delete all after error_handler",
                "Call error_handler now please"
            ),
            "Call error_handler"
        );
    }

    #[test]
    fn misses_say_why() {
        let paste = "Ship it.";
        assert_eq!(
            apply(&edit("fix paste, delete all after the database"), paste),
            Err(Miss::NotFound("the database".into()))
        );
        assert_eq!(
            apply(&edit("fix paste, delete from ship on"), paste),
            Err(Miss::Empty)
        );
        assert_eq!(
            apply(&edit("fix paste, delete all after it"), paste),
            Err(Miss::Unchanged)
        );
    }

    #[test]
    fn backticks_on_several_lines_become_a_block() {
        assert_eq!(fixed("fix paste, backticks", "a\nb"), "```\na\nb\n```");
    }

    #[test]
    fn terminal_steps_only_erase_what_changed() {
        assert_eq!(
            terminal_steps("run the tests now", "run the tests"),
            (4, String::new())
        );
        assert_eq!(
            terminal_steps("deploy staging", "deploy production"),
            (7, "production".into())
        );
        assert_eq!(terminal_steps("héllo wörld", "héllo"), (6, String::new()));
    }
}
