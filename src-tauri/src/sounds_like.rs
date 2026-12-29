//! Puts the user's vocabulary back into a transcript. Cohere Nano can't be
//! told the words in advance, so "Tan Stack" and "Superbase" arrive as heard
//! and are matched here to "TanStack" and "Supabase".
//!
//! It prefers a missed fix over a wrong one: an ordinary English word is
//! never rewritten ("Versal" stays, whatever the vocabulary says). Those need
//! an explicit replacement (`corrections.rs`).
//!
//! The fuzzy matching idea is from Handy (github.com/cjpais/Handy, MIT), with
//! stricter rules.

use std::collections::HashSet;
use std::sync::OnceLock;

/// The system word lists. Without them only spacing inside names that are
/// plainly not words would be safe, so nothing is matched.
const WORD_LISTS: [&str; 2] = ["/usr/share/dict/web2", "/usr/share/dict/propernames"];
/// Shorter words are too easy to mistake for one another.
const MIN_SOUNDS_LIKE: usize = 6;
/// A term is matched across at most this many spoken words.
const MAX_WORDS: usize = 3;
/// Punctuation that may sit around a word without being part of it.
const EDGES: &[char] = &[
    ',', '.', ';', ':', '!', '?', '"', '\'', '(', ')', '[', ']', '“', '”', '‘', '’',
];

fn dictionary() -> &'static HashSet<&'static str> {
    static WORDS: OnceLock<HashSet<&str>> = OnceLock::new();
    WORDS.get_or_init(|| {
        let all: String = WORD_LISTS
            .iter()
            .filter_map(|path| std::fs::read_to_string(path).ok())
            .collect();
        // Kept for the life of the app: one buffer, not a string per word.
        Box::leak(all.to_lowercase().into_boxed_str())
            .lines()
            .collect()
    })
}

/// Reads the word lists ahead of time, so the first dictation doesn't wait
/// for them.
pub fn warm() {
    dictionary();
}

/// Whether `word` (lowercase) is English. The lists have no plurals or verb
/// forms, so common endings are tried too.
fn is_english(word: &str) -> bool {
    let words = dictionary();
    if words.contains(word) {
        return true;
    }
    ["s", "es", "d", "ed", "ing", "er", "ly", "'s"]
        .iter()
        .filter_map(|ending| word.strip_suffix(ending))
        .any(|stem| {
            stem.len() > 2 && (words.contains(stem) || words.contains(format!("{stem}e").as_str()))
        })
        || word
            .strip_suffix("ies")
            .is_some_and(|stem| words.contains(format!("{stem}y").as_str()))
}

/// Roughly how a word sounds: its consonants, after spellings that sound
/// alike are made alike.
fn sound(word: &str) -> String {
    let word = word.replace("ph", "f").replace("ck", "k");
    let letters: Vec<char> = word.chars().collect();
    let vowel = |c: char| "aeiouy".contains(c);
    let mut out = String::new();
    for (i, &c) in letters.iter().enumerate() {
        let next = letters.get(i + 1).copied();
        let c = match c {
            'c' if next.is_some_and(|n| "eiy".contains(n)) => 's',
            'c' | 'q' => 'k',
            'z' => 's',
            // "er" before a consonant is barely heard.
            'r' if i > 0 && vowel(letters[i - 1]) && !next.is_some_and(vowel) => continue,
            c if i > 0 && vowel(c) => continue,
            c => c,
        };
        if !out.ends_with(c) {
            out.push(c);
        }
    }
    out
}

fn distance(a: &str, b: &str) -> usize {
    let b: Vec<char> = b.chars().collect();
    let mut row: Vec<usize> = (0..=b.len()).collect();
    for (i, ca) in a.chars().enumerate() {
        let mut diagonal = row[0];
        row[0] = i + 1;
        for (j, &cb) in b.iter().enumerate() {
            let substitute = diagonal + usize::from(ca != cb);
            diagonal = row[j + 1];
            row[j + 1] = substitute.min(row[j] + 1).min(diagonal + 1);
        }
    }
    row[b.len()]
}

/// `term` as it would open a sentence, if it is written all in lowercase.
fn capitalized(term: &str) -> String {
    let mut chars = term.chars();
    match chars.next() {
        Some(first) if !term.chars().any(char::is_uppercase) => {
            first.to_uppercase().chain(chars).collect()
        }
        _ => String::new(),
    }
}

fn key(text: &str) -> String {
    text.chars()
        .filter(|c| c.is_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect()
}

struct Term<'a> {
    written: &'a str,
    key: String,
    sound: String,
}

/// A word of the transcript, split from the punctuation around it.
struct Word<'a> {
    lead: &'a str,
    core: &'a str,
    trail: &'a str,
}

impl<'a> Word<'a> {
    fn new(token: &'a str) -> Self {
        let after_lead = token.trim_start_matches(EDGES);
        let core = after_lead.trim_end_matches(EDGES);
        Self {
            lead: &token[..token.len() - after_lead.len()],
            core,
            trail: &after_lead[core.len()..],
        }
    }

    /// Flags, paths, file names and identifiers are left exactly as they are.
    fn is_plain(&self) -> bool {
        !self.core.is_empty() && self.core.chars().all(char::is_alphanumeric)
    }
}

fn matching<'t>(window: &[Word], terms: &'t [Term], keep_case: bool) -> Option<&'t str> {
    let joined: String = window.iter().map(|w| key(w.core)).collect();
    // Punctuation between words means they weren't one name.
    let split_by_punctuation = window
        .windows(2)
        .any(|pair| !pair[0].trail.is_empty() || !pair[1].lead.is_empty());
    // "Camel case …" and the like are commands (`syntax.rs`), not names.
    let casing_command =
        window.len() > 1 && window[window.len() - 1].core.eq_ignore_ascii_case("case");
    if split_by_punctuation || casing_command || !window.iter().all(Word::is_plain) {
        return None;
    }
    let all_capitalized = || {
        window
            .iter()
            .all(|w| w.core.starts_with(char::is_uppercase))
    };

    // The same letters, spaced or capitalized differently.
    if let Some(term) = terms.iter().find(|t| t.key == joined) {
        let safe = if window.len() == 1 {
            // Only the term itself can be a word here; "macos" is no plural.
            !dictionary().contains(joined.as_str())
        } else {
            // "Tan Stack" reads as a name; "use state" is a sentence.
            all_capitalized() || !window.iter().all(|w| is_english(&w.core.to_lowercase()))
        };
        // A lowercase name keeps the capital it got for starting a sentence.
        let sentence_start = window.len() == 1 && window[0].core == capitalized(term.written);
        // In a terminal `cd api` must not become `cd API`.
        let only_case =
            keep_case && window.len() == 1 && window[0].core.eq_ignore_ascii_case(term.written);
        return (safe && !sentence_start && !only_case).then_some(term.written);
    }

    // Nearly the same letters, sounding the same.
    let long_enough = joined.len() >= MIN_SOUNDS_LIKE;
    let looks_like_a_name = window.len() == 1 || (window.len() == 2 && all_capitalized());
    if !long_enough || !looks_like_a_name {
        return None;
    }
    let heard = sound(&joined);
    if heard.len() < 3 {
        return None;
    }
    let mut close = terms.iter().filter(|t| {
        t.key.len() >= MIN_SOUNDS_LIKE
            && t.sound == heard
            && joined.strip_suffix('s') != Some(t.key.as_str())
            && distance(&joined, &t.key) <= 2
    });
    let term = close.next()?;
    // Two terms that sound like this: no telling which was meant.
    let ambiguous = close.next().is_some();
    (!ambiguous && !window.iter().any(|w| is_english(&key(w.core)))).then_some(term.written)
}

/// `text` with near-misses of `vocabulary` rewritten. With `keep_case`, a
/// word is never changed in its capitals alone.
pub fn apply(text: &str, vocabulary: &[String], keep_case: bool) -> String {
    let terms: Vec<Term> = vocabulary
        .iter()
        .map(|term| term.trim())
        // `.env` would be matched against "env" and written back as `..env`,
        // since the punctuation around a heard word is kept.
        .filter(|term| {
            term.starts_with(char::is_alphanumeric) && term.ends_with(char::is_alphanumeric)
        })
        .map(|term| {
            let key = key(term);
            Term {
                written: term,
                sound: sound(&key),
                key,
            }
        })
        // Very short terms collide with ordinary letters.
        .filter(|term| term.key.len() >= 3)
        .collect();
    if terms.is_empty() || dictionary().is_empty() {
        return text.to_string();
    }

    // A line at a time, so a name is never joined across a break.
    text.split('\n')
        .map(|line| apply_line(line, &terms, keep_case))
        .collect::<Vec<_>>()
        .join("\n")
}

fn apply_line(text: &str, terms: &[Term], keep_case: bool) -> String {
    // Split on single spaces, so spacing survives.
    let tokens: Vec<&str> = text.split(' ').collect();
    let words: Vec<Word> = tokens.iter().map(|t| Word::new(t)).collect();
    let mut out = Vec::with_capacity(tokens.len());
    let mut i = 0;
    while i < words.len() {
        let found = (1..=MAX_WORDS.min(words.len() - i))
            .rev()
            .find_map(|n| matching(&words[i..i + n], terms, keep_case).map(|term| (n, term)));
        match found {
            Some((n, term)) => {
                out.push(format!("{}{term}{}", words[i].lead, words[i + n - 1].trail));
                i += n;
            }
            None => {
                out.push(tokens[i].to_string());
                i += 1;
            }
        }
    }
    out.join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixed(text: &str) -> String {
        let vocabulary = [
            "TanStack",
            "Supabase",
            "kubectl",
            "useState",
            "TypeScript",
            "JSON",
            "macOS",
            "React",
            "Rust",
            "Vercel",
            "Tauri",
            "snake_case",
            "camelCase",
            "Docker",
            "Postgres",
        ]
        .map(String::from);
        apply(text, &vocabulary, false)
    }

    #[test]
    fn spacing_capitals_and_near_spellings_are_fixed() {
        assert_eq!(fixed("Use Tan Stack here."), "Use TanStack here.");
        assert_eq!(fixed("we moved to Superbase,"), "we moved to Supabase,");
        assert_eq!(fixed("run kube ctl get pods"), "run kubectl get pods");
        assert_eq!(fixed("the json on macos"), "the JSON on macOS");
        assert_eq!(fixed("run cubectl now"), "run kubectl now");
        assert_eq!(fixed("Kubectl is here"), "Kubectl is here");
        assert_eq!(fixed("(Type Script) only"), "(TypeScript) only");
    }

    #[test]
    fn ordinary_english_is_never_rewritten() {
        for sentence in [
            "I react to that with rust on the docker",
            "we use state to type script lines",
            "the camel case and snake case commands",
            "a versal letter in the word",
            "Camel Case user name and Snake Case error",
            "they reacted, and the dockers docked",
        ] {
            assert_eq!(fixed(sentence), sentence);
        }
    }

    #[test]
    fn paths_flags_and_identifiers_are_left_alone() {
        for sentence in [
            "open src/json.rs with --json",
            "call use_state and $json",
            "Tan, Stack",
        ] {
            assert_eq!(fixed(sentence), sentence);
        }
    }

    #[test]
    fn terms_that_start_or_end_with_punctuation_are_left_alone() {
        let vocabulary = [".env".to_string(), ".gitignore".to_string()];
        for sentence in [
            "cat .env",
            "open the .gitignore file",
            "add it to .env, then restart",
            "run env | grep PATH",
        ] {
            assert_eq!(apply(sentence, &vocabulary, false), sentence);
        }
    }

    #[test]
    fn line_breaks_survive_and_no_vocabulary_changes_nothing() {
        assert_eq!(fixed("json\nand json"), "JSON\nand JSON");
        assert_eq!(fixed("1. json\n2.  macos"), "1. JSON\n2.  macOS");
        assert_eq!(apply("json", &[], false), "json");
    }
}
