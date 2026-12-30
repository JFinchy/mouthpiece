//! The prompter's script: parsing it for display, and working out how far
//! through it you've read from what speech recognition just heard. Pure,
//! so all of it is tested without audio.
//!
//! The recognizer hands over a short rolling window of recent speech, not
//! one growing transcript, so matching aligns those last few words against
//! the script around the current position. The idea of following a
//! speaker with fuzzy matching comes from Textream (see
//! `THIRD_PARTY_NOTICES.md`).

use serde::Serialize;

/// Scripts longer than this are refused (about 30,000 words).
pub const MAX_SCRIPT_BYTES: usize = 200 * 1024;

/// How many of the last heard words are aligned.
const HEARD_WORDS: usize = 12;
/// Script words before and after the position that are searched.
const LOOK_BACK: usize = 12;
const LOOK_AHEAD: usize = 30;
/// Most script words in a row an alignment can pass over between matches. A
/// longer bridge would let one stray word far ahead drag the position to it.
const MAX_SKIP: u32 = 4;
/// Words in a row that must match exactly, once in the whole rest of the
/// script, to jump further than `LOOK_AHEAD` (a skipped section).
const RECOVER_WORDS: usize = 4;
const RECOVER_CHARS: usize = 12;

/// Vertical space before a token.
#[derive(Serialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Break {
    None,
    Line,
    Paragraph,
}

/// One whitespace-separated piece of the script, as shown.
#[derive(Serialize, Clone, Debug, PartialEq, Eq)]
pub struct Token {
    pub text: String,
    /// Shown but never read aloud: `[pause]`, a heading, a lone dash.
    pub cue: bool,
    pub heading: bool,
    #[serde(rename = "break")]
    pub before: Break,
    pub page: usize,
}

struct Word {
    norm: String,
    token: usize,
}

#[derive(Default)]
pub struct Script {
    pub tokens: Vec<Token>,
    words: Vec<Word>,
}

impl Script {
    /// Reads plain text or Markdown. A line of just `---` starts a new
    /// page; `[square brackets]` and headings are cues.
    pub fn parse(text: &str) -> Result<Script, String> {
        if text.len() > MAX_SCRIPT_BYTES {
            return Err("That script is too long for the prompter (200 KB at most).".into());
        }
        let mut script = Script::default();
        let mut page = 0;
        let mut pending = Break::None;
        for line in text.lines() {
            let line = line.trim();
            if line.starts_with("```") {
                continue;
            }
            if line == "---" || line == "***" {
                if script.tokens.last().is_some_and(|t| t.page == page) {
                    page += 1;
                }
                pending = Break::None;
                continue;
            }
            if line.is_empty() {
                pending = Break::Paragraph;
                continue;
            }
            let heading = line.starts_with('#');
            let line = strip_markdown(line);
            let pieces: Vec<&str> = line.split_whitespace().collect();
            let mut in_cue = false;
            for (i, piece) in pieces.iter().enumerate() {
                // Only a bracket that closes on the same line opens a cue,
                // so a stray "[" doesn't swallow the rest of the script.
                if piece.starts_with('[') && pieces[i..].iter().any(|p| p.contains(']')) {
                    in_cue = true;
                }
                let norm = normalize(piece);
                let cue = in_cue || heading || norm.is_empty();
                if in_cue && piece.contains(']') {
                    in_cue = false;
                }
                let before = match (i, script.tokens.is_empty()) {
                    (_, true) => Break::None,
                    (0, _) if pending == Break::Paragraph || heading => Break::Paragraph,
                    (0, _) => Break::Line,
                    _ => Break::None,
                };
                let token = script.tokens.len();
                script.tokens.push(Token {
                    text: piece.to_string(),
                    cue,
                    heading,
                    before,
                    page,
                });
                if !cue {
                    script
                        .words
                        .extend(norm.into_iter().map(|norm| Word { norm, token }));
                }
            }
            pending = if heading {
                Break::Paragraph
            } else {
                Break::None
            };
        }
        if script.words.is_empty() {
            return Err("There's nothing to read in that script.".into());
        }
        Ok(script)
    }

    /// The first token at or after `position` that is read aloud.
    pub fn skip_cues(&self, position: usize) -> usize {
        let mut position = position.min(self.tokens.len());
        while self.tokens.get(position).is_some_and(|t| t.cue) {
            position += 1;
        }
        position
    }

    pub fn finished(&self, position: usize) -> bool {
        position >= self.tokens.len()
    }

    /// `position` moved forward by `count` spoken tokens (fixed-speed and
    /// voice-activated scrolling).
    pub fn advance_by(&self, position: usize, count: usize) -> usize {
        (0..count).fold(self.skip_cues(position), |at, _| {
            self.skip_cues(at.saturating_add(1))
        })
    }

    fn starts_sentence(&self, token: usize) -> bool {
        if token == 0 {
            return true;
        }
        let previous = &self.tokens[token - 1];
        self.tokens[token].before != Break::None
            || previous.cue
            || previous
                .text
                .trim_end_matches(['"', '\'', ')', '”', '’'])
                .ends_with(['.', '!', '?'])
    }

    pub fn next_sentence(&self, position: usize) -> usize {
        (position + 1..self.tokens.len())
            .find(|&i| !self.tokens[i].cue && self.starts_sentence(i))
            .unwrap_or(self.tokens.len())
    }

    /// The start of this sentence, or of the one before if already there.
    pub fn previous_sentence(&self, position: usize) -> usize {
        (0..position.min(self.tokens.len()))
            .rev()
            .find(|&i| !self.tokens[i].cue && self.starts_sentence(i))
            .unwrap_or_else(|| self.skip_cues(0))
    }

    fn page_start(&self, page: usize) -> Option<usize> {
        self.tokens.iter().position(|t| t.page == page)
    }

    /// The page holding `position`.
    pub fn page_of(&self, position: usize) -> usize {
        self.tokens
            .get(position)
            .or(self.tokens.last())
            .map_or(0, |t| t.page)
    }

    pub fn page_count(&self) -> usize {
        self.tokens.last().map_or(0, |t| t.page + 1)
    }

    /// The start of the page after `position`'s; on the last page, stays
    /// put, so a presentation remote can't lose your place.
    pub fn next_page(&self, position: usize) -> usize {
        let next = self.page_of(position) + 1;
        if next < self.page_count() {
            self.page_position(next)
        } else {
            position
        }
    }

    /// The first spoken token of `page`, clamped to the pages there are.
    pub fn page_position(&self, page: usize) -> usize {
        let page = page.min(self.page_count().saturating_sub(1));
        self.skip_cues(self.page_start(page).unwrap_or(0))
    }

    /// Where you've got to, given what was just heard while at `position`
    /// (the next unread token). `None` when there's no good reason to move.
    /// Never moves backwards: re-reading a line leaves the highlight put.
    pub fn follow(&self, position: usize, heard: &str) -> Option<usize> {
        let heard = normalize(heard);
        let heard = &heard[heard.len().saturating_sub(HEARD_WORDS)..];
        if heard.is_empty() {
            return None;
        }
        // The next unread word.
        let at = self.words.partition_point(|w| w.token < position);
        let end = self.align(at, heard).or_else(|| self.recover(at, heard))?;
        Some(self.skip_cues(self.words[end - 1].token + 1))
    }

    /// Local alignment of `heard` against the words around `at`. Returns
    /// how many script words have been read, if that's further than `at`.
    fn align(&self, at: usize, heard: &[String]) -> Option<usize> {
        #[derive(Clone, Copy, Default)]
        struct Cell {
            score: i32,
            matches: u32,
            /// Matches on words not read yet.
            new: u32,
            /// Script words passed over since the last match.
            skipped: u32,
        }
        let low = at.saturating_sub(LOOK_BACK);
        let high = (at + LOOK_AHEAD).min(self.words.len());
        let window = &self.words[low..high];
        let (rows, columns) = (heard.len(), window.len());
        let mut previous = vec![Cell::default(); columns + 1];
        let mut best: Option<(Cell, usize)> = None;
        for i in 1..=rows {
            let mut current = vec![Cell::default(); columns + 1];
            for j in 1..=columns {
                let similar = similar(&heard[i - 1], &window[j - 1].norm);
                let mut diagonal = previous[j - 1];
                if similar {
                    diagonal.score += 2;
                    diagonal.matches += 1;
                    diagonal.new += u32::from(low + j > at);
                    diagonal.skipped = 0;
                } else {
                    diagonal.score -= 1;
                    diagonal.skipped += 1;
                }
                // A heard word that isn't in the script.
                let mut extra = previous[j];
                extra.score -= 1;
                // A script word that wasn't heard.
                let mut missed = current[j - 1];
                missed.score -= 1;
                missed.skipped += 1;
                let mut cell = Cell::default();
                for other in [diagonal, extra, missed] {
                    if other.skipped <= MAX_SKIP
                        && (other.score, other.new) > (cell.score, cell.new)
                    {
                        cell = other;
                    }
                }
                if cell.score <= 0 {
                    continue;
                }
                current[j] = cell;
                // An answer has to rest on the latest speech: a match on
                // one of the last two words heard.
                if similar && i + 1 >= rows {
                    let end = low + j;
                    let better = best.is_none_or(|(b, e)| {
                        cell.score > b.score
                            || (cell.score == b.score && end.abs_diff(at) < e.abs_diff(at))
                    });
                    if better {
                        best = Some((cell, end));
                    }
                }
            }
            previous = current;
        }
        let (cell, end) = best?;
        let step = end.checked_sub(at).filter(|&s| s > 0)?;
        let convincing = match cell.new {
            0 => false,
            // One new word: the next one, a long one just past it, or the
            // tail of a phrase that has been matching all along.
            1 => {
                step == 1
                    || (step == 2 && self.words[end - 1].norm.len() >= 5)
                    || (step <= 2 && cell.matches >= 3)
            }
            2 => step <= 6 && cell.score >= 3,
            // A long way needs the words to have come mostly in a row.
            _ => step <= 6 || cell.score >= 5,
        };
        convincing.then_some(end)
    }

    /// A jump past the search window: the last few words heard appear
    /// exactly, once in the whole script, further on. Once, because words
    /// already read are heard again, and must not be taken for a later copy.
    fn recover(&self, at: usize, heard: &[String]) -> Option<usize> {
        let tail = heard.get(heard.len().checked_sub(RECOVER_WORDS)?..)?;
        if tail.iter().map(String::len).sum::<usize>() < RECOVER_CHARS {
            return None;
        }
        let mut found = self
            .words
            .windows(RECOVER_WORDS)
            .enumerate()
            .filter(|(_, run)| run.iter().zip(tail).all(|(w, h)| &w.norm == h));
        let (start, _) = found.next()?;
        let end = start + RECOVER_WORDS;
        (found.next().is_none() && end > at).then_some(end)
    }
}

/// Removes the Markdown that shouldn't be shown in a prompter.
fn strip_markdown(line: &str) -> String {
    let mut line = line.trim_start_matches('#').trim_start();
    for marker in ["- ", "* ", "+ ", "> "] {
        line = line.strip_prefix(marker).unwrap_or(line);
    }
    let mut out = String::with_capacity(line.len());
    let mut rest = line;
    // `[text](url)` becomes `text`; other brackets are kept (they're cues).
    while let Some(open) = rest.find('[') {
        let link = rest[open..].find("](").and_then(|middle| {
            let middle = open + middle;
            let close = rest[middle..].find(')')? + middle;
            Some((middle, close))
        });
        match link {
            Some((middle, close)) if !rest[open + 1..middle].contains(']') => {
                out.push_str(rest[..open].trim_end_matches('!'));
                out.push_str(&rest[open + 1..middle]);
                rest = &rest[close + 1..];
            }
            _ => {
                out.push_str(&rest[..=open]);
                rest = &rest[open + 1..];
            }
        }
    }
    out.push_str(rest);
    out.replace("**", "").replace("__", "").replace('`', "")
}

/// The comparable words in a piece of text: lowercase, split at
/// punctuation and camelCase humps, so `paste_text`, "paste text" and
/// `pasteText` all match, with small number words as digits.
pub(crate) fn normalize(text: &str) -> Vec<String> {
    let mut words = Vec::new();
    let mut word = String::new();
    let mut lower_before = false;
    for c in text.chars() {
        if c == '\'' || c == '’' {
            continue;
        }
        let hump = c.is_uppercase() && lower_before;
        if (!c.is_alphanumeric() || hump) && !word.is_empty() {
            words.push(number(std::mem::take(&mut word)));
        }
        lower_before = c.is_lowercase();
        if c.is_alphanumeric() {
            word.extend(c.to_lowercase());
        }
    }
    if !word.is_empty() {
        words.push(number(word));
    }
    words
}

/// Recognizers write "three" and "3" interchangeably.
fn number(word: String) -> String {
    const SMALL: [&str; 21] = [
        "zero",
        "one",
        "two",
        "three",
        "four",
        "five",
        "six",
        "seven",
        "eight",
        "nine",
        "ten",
        "eleven",
        "twelve",
        "thirteen",
        "fourteen",
        "fifteen",
        "sixteen",
        "seventeen",
        "eighteen",
        "nineteen",
        "twenty",
    ];
    match SMALL.iter().position(|&n| n == word) {
        Some(value) => value.to_string(),
        None => word,
    }
}

/// Whether a heard word is close enough to a script word.
pub(crate) fn similar(heard: &str, written: &str) -> bool {
    if heard == written {
        return true;
    }
    let (a, b) = (heard.chars().count(), written.chars().count());
    let shorter = a.min(b);
    // "deploy" for "deploying". Short prefixes ("the"/"there") don't count.
    if shorter >= 5 && (heard.starts_with(written) || written.starts_with(heard)) {
        return true;
    }
    match shorter {
        0..=3 => false,
        4..=6 => within_edits(heard, written, 1),
        _ => within_edits(heard, written, 2),
    }
}

fn within_edits(a: &str, b: &str, limit: usize) -> bool {
    let a: Vec<char> = a.chars().collect();
    let b: Vec<char> = b.chars().collect();
    if a.len().abs_diff(b.len()) > limit {
        return false;
    }
    let mut row: Vec<usize> = (0..=b.len()).collect();
    for (i, &x) in a.iter().enumerate() {
        let mut diagonal = row[0];
        row[0] = i + 1;
        for (j, &y) in b.iter().enumerate() {
            let above = row[j + 1];
            row[j + 1] = if x == y {
                diagonal
            } else {
                diagonal.min(above).min(row[j]) + 1
            };
            diagonal = above;
        }
    }
    row[b.len()] <= limit
}

#[cfg(test)]
mod tests {
    use super::*;

    const TALK: &str = "Today I want to show you how Mouthpiece follows a script. \
        It listens while you read and moves the highlight along. \
        Nothing you say leaves your Mac, because the model runs locally.";

    fn script(text: &str) -> Script {
        Script::parse(text).unwrap()
    }

    fn shown(script: &Script, position: usize) -> &str {
        script
            .tokens
            .get(position)
            .map_or("<end>", |t| t.text.as_str())
    }

    #[test]
    fn follows_word_by_word() {
        let s = script(TALK);
        let mut at = 0;
        for (heard, next) in [
            ("Today", "I"),
            ("Today I want to", "show"),
            ("want to show you how", "Mouthpiece"),
            ("you how mouthpiece follows a script.", "It"),
        ] {
            at = s.follow(at, heard).unwrap();
            assert_eq!(shown(&s, at), next, "after {heard:?}");
        }
    }

    #[test]
    fn tolerates_misheard_and_dropped_words() {
        let s = script(TALK);
        let at = s
            .follow(0, "today I want to show how mouth piece follow a script")
            .unwrap();
        assert_eq!(shown(&s, at), "It");
    }

    #[test]
    fn words_already_read_never_move_it() {
        let s = script(TALK);
        let at = s.follow(0, "Today I want to show you how").unwrap();
        assert_eq!(s.follow(at, "I want to show you how"), None);
        assert_eq!(s.follow(at, "today I want to"), None);
    }

    #[test]
    fn rehearing_a_phrase_never_jumps_to_a_later_copy() {
        let filler = "alpha bravo charlie delta echo foxtrot golf hotel. ".repeat(9);
        let s = script(&format!(
            "Today we will cover the database migration plan. {filler} \
             So that was the database migration plan. Thank you."
        ));
        let clip = "today we will cover the database migration plan";
        let at = s.follow(0, clip).unwrap();
        assert_eq!(s.follow(at, clip), None);
    }

    #[test]
    fn next_page_on_the_last_page_stays_put() {
        let one = script("One two three.");
        assert_eq!(one.next_page(2), 2);
        let two = script("One two.\n---\nThree four.");
        assert_eq!(two.next_page(0), two.page_position(1));
        assert_eq!(two.next_page(3), 3);
    }

    #[test]
    fn talking_about_something_else_does_not_move_it() {
        let s = script(TALK);
        for aside in [
            "hang on let me share my screen",
            "can everybody hear me okay",
            "um",
            "",
        ] {
            assert_eq!(s.follow(0, aside), None, "{aside:?}");
        }
    }

    #[test]
    fn a_single_common_word_cannot_jump_ahead() {
        let s = script(TALK);
        assert_eq!(s.follow(0, "the"), None);
        assert_eq!(s.follow(0, "locally"), None);
    }

    #[test]
    fn a_repeated_phrase_matches_the_nearest_copy() {
        let s = script("We ship on Friday. Then we rest. We ship on Monday after that.");
        let at = s.follow(0, "we ship on").unwrap();
        assert_eq!(shown(&s, at), "Friday.");
    }

    #[test]
    fn skipping_a_whole_section_is_found_again() {
        let filler = "alpha bravo charlie delta echo foxtrot golf hotel. ".repeat(8);
        let s = script(&format!(
            "Opening words here. {filler} Finally the database migration finished cleanly. Goodbye."
        ));
        let at = s
            .follow(0, "the database migration finished cleanly")
            .unwrap();
        assert_eq!(shown(&s, at), "Goodbye.");
    }

    #[test]
    fn short_words_can_still_find_a_skipped_to_line() {
        let filler = "alpha bravo charlie delta echo foxtrot golf hotel. ".repeat(8);
        let s = script(&format!(
            "Opening here. {filler} If you ask, it waits for you. Bye now."
        ));
        let at = s.follow(0, "it waits for you").unwrap();
        assert_eq!(shown(&s, at), "Bye");
        assert_eq!(s.follow(0, "if you do it"), None);
    }

    #[test]
    fn a_stray_word_cannot_drag_it_into_a_later_sentence() {
        // Heard by Whisper during the audio test: "you're in" for "you are
        // talking", and "you're" is one letter from a later "your".
        let s = script(
            "It sits just under the camera, so you keep looking at the people you are talking to. \
             As you read, it listens and moves the highlight along with your words.",
        );
        let at = s
            .follow(0, "it sits just under the camera so you keep looking")
            .unwrap();
        let next = s
            .follow(
                at,
                "It sits just under the camera, so you keep looking at the people you're in.",
            )
            .unwrap_or(at);
        let talking = s.tokens.iter().position(|t| t.text == "talking").unwrap();
        assert!(
            (at..=talking).contains(&next),
            "went to {:?}",
            shown(&s, next)
        );
    }

    #[test]
    fn cues_headings_and_punctuation_are_skipped() {
        let s = script("# Intro\n\nHello there [pause and smile] — welcome everyone.");
        let start = s.skip_cues(0);
        assert_eq!(shown(&s, start), "Hello");
        let at = s.follow(start, "hello there").unwrap();
        assert_eq!(shown(&s, at), "welcome");
        assert!(s.tokens[0].cue && s.tokens[0].heading && !s.tokens[1].cue);
    }

    #[test]
    fn an_unclosed_bracket_is_ordinary_text() {
        let s = script("Press [ to begin reading now");
        assert_eq!(s.tokens.iter().filter(|t| t.cue).count(), 1);
    }

    #[test]
    fn markdown_is_cleaned_for_display() {
        let s = script("- **Bold** and `code` with [a link](https://example.com) here");
        let shown: Vec<&str> = s.tokens.iter().map(|t| t.text.as_str()).collect();
        assert_eq!(shown.join(" "), "Bold and code with a link here");
    }

    #[test]
    fn code_names_match_how_they_are_said() {
        let s = script("Call paste_text then getUserName three times.");
        let at = s
            .follow(0, "call paste text then get user name 3 times")
            .unwrap();
        assert!(s.finished(at));
    }

    #[test]
    fn pages_split_on_rules() {
        let s = script("---\nFirst page.\n\n---\n---\nSecond page.");
        assert_eq!(s.page_count(), 2);
        assert_eq!(shown(&s, s.page_position(1)), "Second");
        assert_eq!(s.page_position(9), s.page_position(1));
        assert_eq!(s.page_of(s.page_position(1)), 1);
    }

    #[test]
    fn sentence_steps_go_both_ways() {
        let s = script("One two. Three four. Five six.");
        let third = s.next_sentence(s.next_sentence(0));
        assert_eq!(shown(&s, third), "Five");
        assert_eq!(shown(&s, s.previous_sentence(third)), "Three");
        assert_eq!(shown(&s, s.previous_sentence(third + 1)), "Five");
        assert_eq!(s.previous_sentence(0), 0);
        assert!(s.finished(s.next_sentence(third)));
    }

    #[test]
    fn timed_scrolling_skips_cues() {
        let s = script("One [wait] two three");
        assert_eq!(shown(&s, s.advance_by(0, 1)), "two");
        assert!(s.finished(s.advance_by(0, 99)));
    }

    #[test]
    fn empty_and_oversized_scripts_are_refused() {
        assert!(Script::parse("  \n\n").is_err());
        assert!(Script::parse("[only a cue]").is_err());
        assert!(Script::parse(&"word ".repeat(MAX_SCRIPT_BYTES)).is_err());
    }
}
