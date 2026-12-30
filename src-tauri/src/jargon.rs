//! Jargon: a deck of terms and phrases to learn, with flip-card quizzes and
//! "explain it aloud" grading by the local LLM. Settings → Jargon.
//!
//! The deck lives in `jargon.json` in the app's data folder and starts with
//! a built-in list (`resources/jargon_starter.json`). Cards come back on a
//! Leitner schedule: each "Got it" moves a card up a box (1, 3, 7, 14, 30,
//! 60 days); "Again" sends it back to the first.
//!
//! Deck terms also help Whisper, but only through a small slot in its
//! prompt (`prompt_terms`): the prompt holds about 224 tokens, and the
//! user's own vocabulary always goes in whole, so a hundred deck terms
//! there would crowd out everything else. Terms with unusual spellings
//! (CRDT, PagedAttention, PgBouncer) get the slot; plain-English phrases
//! ("north star") are already transcribed fine.

use std::path::{Path, PathBuf};
use std::sync::Mutex;

use regex::Regex;
use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Manager};

const STARTER: &str = include_str!("../resources/jargon_starter.json");
const DAY: i64 = 24 * 60 * 60;
/// Days until a card in each box is due again.
const BOX_DAYS: [i64; 6] = [1, 3, 7, 14, 30, 60];
/// Most deck terms Whisper's prompt gets.
const PROMPT_SLOT: usize = 12;
const MAX_TERM_CHARS: usize = 120;
const MAX_DEFINITION_CHARS: usize = 2000;

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Card {
    pub id: String,
    pub term: String,
    /// Other names: an expansion ("Software as a Service") or a variant
    /// ("Tech Debt").
    #[serde(default)]
    pub aka: Vec<String>,
    #[serde(default)]
    pub definition: String,
    #[serde(default)]
    pub tags: Vec<String>,
    /// Leitner box: 0 = new or missed, up to `BOX_DAYS.len()`.
    #[serde(default)]
    pub level: u8,
    /// Unix seconds when it's next due; 0 = due now.
    #[serde(default)]
    pub due: i64,
    #[serde(default)]
    pub reviews: u32,
    #[serde(default)]
    pub lapses: u32,
    /// Unix seconds; 0 for the starter cards.
    #[serde(default)]
    pub added: i64,
}

#[derive(Serialize, Deserialize, Default)]
struct Deck {
    cards: Vec<Card>,
    #[serde(default)]
    next_id: u64,
}

#[derive(Deserialize)]
struct StarterCard {
    term: String,
    #[serde(default)]
    aka: Vec<String>,
    definition: String,
    #[serde(default)]
    tags: Vec<String>,
}

fn now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

fn starter_deck() -> Deck {
    let starter: Vec<StarterCard> = serde_json::from_str(STARTER).expect("valid starter deck");
    let mut deck = Deck::default();
    for c in starter {
        let id = deck.new_id();
        deck.cards.push(Card {
            id,
            term: c.term,
            aka: c.aka,
            definition: c.definition,
            tags: c.tags,
            level: 0,
            due: 0,
            reviews: 0,
            lapses: 0,
            added: 0,
        });
    }
    deck
}

impl Deck {
    fn new_id(&mut self) -> String {
        self.next_id += 1;
        format!("c{}", self.next_id)
    }

    fn find(&self, term: &str) -> Option<&Card> {
        let key = normalize(term);
        self.cards
            .iter()
            .find(|c| normalize(&c.term) == key || c.aka.iter().any(|a| normalize(a) == key))
    }

    /// Adds a card unless its term is already in the deck. Returns it.
    fn add(
        &mut self,
        term: &str,
        definition: &str,
        tags: Vec<String>,
        aka: Vec<String>,
    ) -> Result<Card, String> {
        let term = clean(term, MAX_TERM_CHARS);
        if term.is_empty() {
            return Err("A card needs a term.".to_string());
        }
        if let Some(existing) = self.find(&term) {
            return Err(format!("'{}' is already in your deck.", existing.term));
        }
        let card = Card {
            id: self.new_id(),
            term,
            aka: aka
                .iter()
                .map(|a| clean(a, MAX_TERM_CHARS))
                .filter(|a| !a.is_empty())
                .collect(),
            definition: clean(definition, MAX_DEFINITION_CHARS),
            tags: clean_tags(tags),
            level: 0,
            due: 0,
            reviews: 0,
            lapses: 0,
            added: now(),
        };
        self.cards.push(card.clone());
        Ok(card)
    }
}

fn normalize(s: &str) -> String {
    s.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase()
}

fn clean(s: &str, max: usize) -> String {
    let joined = s.split_whitespace().collect::<Vec<_>>().join(" ");
    joined.chars().take(max).collect()
}

fn clean_tags(tags: Vec<String>) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for t in tags {
        let t = clean(&t, 40);
        if !t.is_empty() && !out.iter().any(|o| o.eq_ignore_ascii_case(&t)) {
            out.push(t);
        }
    }
    out
}

/// The next state of a card after a review.
fn reviewed(mut card: Card, knew: bool, at: i64) -> Card {
    card.reviews += 1;
    if knew {
        let next = (card.level as usize + 1).min(BOX_DAYS.len());
        card.due = at + BOX_DAYS[next - 1] * DAY;
        card.level = next as u8;
    } else {
        if card.level > 0 {
            card.lapses += 1;
        }
        card.level = 0;
        card.due = at;
    }
    card
}

// --- Importing ---------------------------------------------------------

pub struct Parsed {
    pub term: String,
    pub aka: Vec<String>,
    pub definition: String,
    pub tags: Vec<String>,
}

/// Turns a pasted list into cards. Understands:
/// - one card per line: `Term — definition`, `Term - definition`,
///   `Term: definition`, `Term<tab>definition`, or a bare term or phrase
///   (no definition yet);
/// - `Term (TAG, TAG) — definition` entries, even run together without
///   line breaks, the way they come out of a copied web page.
pub fn parse_import(text: &str) -> Vec<Parsed> {
    let tagged = parse_tagged(text);
    if !tagged.is_empty() {
        return tagged;
    }
    text.lines().filter_map(parse_line).collect()
}

fn parse_tagged(text: &str) -> Vec<Parsed> {
    let marker = Regex::new(r"\s\(([A-Z][A-Z-]*(?:,\s*[A-Z][A-Z-]*)*)\)\s+[—–]\s+").unwrap();
    // Where one entry's definition ends and the next term begins: a full
    // stop (or closing bracket or quote) followed straight by a capital,
    // or by a run of spaces.
    let boundary = Regex::new(r"[.)'’](?:\s{2,}|\n+\s*|[A-Z])").unwrap();
    let marks: Vec<_> = marker.captures_iter(text).collect();
    if marks.is_empty() {
        return Vec::new();
    }
    let mut out = Vec::new();
    let mut start = 0;
    let mut pending: Option<(String, Vec<String>)> = None;
    for caps in &marks {
        let m = caps.get(0).unwrap();
        let seg = &text[start..m.start()];
        let (definition, term) = match &pending {
            None => ("", seg),
            Some(_) => match boundary.find_iter(seg).last() {
                // Keep the punctuation with the definition; the capital
                // that may follow belongs to the term.
                Some(b) => {
                    let cut = b.start() + seg[b.start()..].chars().next().unwrap().len_utf8();
                    (&seg[..cut], &seg[cut..])
                }
                None => (seg, ""),
            },
        };
        if let Some((t, tags)) = pending.take() {
            out.push(make_parsed(&t, definition, tags));
        }
        let tags = caps[1]
            .split(',')
            .map(|t| t.trim())
            .filter(|t| !t.eq_ignore_ascii_case("JARGON"))
            .map(tag_label)
            .collect();
        pending = Some((term.trim().to_string(), tags));
        start = m.end();
    }
    if let Some((t, tags)) = pending {
        out.push(make_parsed(&t, &text[start..], tags));
    }
    out.retain(|p| !p.term.is_empty());
    out
}

fn tag_label(tag: &str) -> String {
    match tag.to_uppercase().as_str() {
        "AI" => "AI".to_string(),
        "CTO-SIGNAL" => "CTO signal".to_string(),
        other => {
            let lower = other.to_lowercase().replace('-', " ");
            let mut chars = lower.chars();
            chars
                .next()
                .map(|c| c.to_uppercase().chain(chars).collect())
                .unwrap_or_default()
        }
    }
}

fn make_parsed(term: &str, definition: &str, tags: Vec<String>) -> Parsed {
    // "(Appears twice.)" and "(Also listed later…)" notes from a merged list.
    let note = Regex::new(r"(?i)\s*\((?:also listed|appears)[^)]*\)\s*$").unwrap();
    let definition = note.replace(definition.trim(), "").trim().to_string();
    let (term, aka) = split_term(term);
    Parsed {
        term,
        aka,
        definition,
        tags,
    }
}

/// "Tech Debt / Technical debt" → ("Technical debt", ["Tech Debt"]);
/// "SaaS (Software as a Service)" → ("SaaS", ["Software as a Service"]).
fn split_term(raw: &str) -> (String, Vec<String>) {
    let mut term = clean(raw, MAX_TERM_CHARS);
    let mut aka = Vec::new();
    if let Some((a, b)) = term.split_once(" / ") {
        let (a, b) = (a.trim().to_string(), b.trim().to_string());
        let same = a.to_lowercase().replace(' ', "") == b.to_lowercase().replace(' ', "");
        let (main, other) = if !same && b.len() > a.len() {
            (b, a)
        } else {
            (a, b)
        };
        term = main;
        aka.push(other);
    }
    let trailing = Regex::new(r"^(.*?)\s\(([^()]+)\)$").unwrap();
    if let Some(c) = trailing.captures(&term.clone()) {
        term = c[1].to_string();
        aka.push(c[2].to_string());
    }
    (term, aka)
}

fn parse_line(line: &str) -> Option<Parsed> {
    let line = line.trim().trim_start_matches(['-', '*', '•']).trim();
    if line.is_empty() {
        return None;
    }
    let seps = [" — ", " – ", " - ", "\t", ": "];
    for sep in seps {
        if let Some((t, d)) = line.split_once(sep) {
            if !t.trim().is_empty() && t.chars().count() <= MAX_TERM_CHARS {
                return Some(make_parsed(t, d, Vec::new()));
            }
        }
    }
    Some(make_parsed(line, "", Vec::new()))
}

// --- Whisper's prompt ---------------------------------------------------

/// A word Whisper is unlikely to spell right on its own: an acronym, a
/// capital inside the word, or a digit (CRDT, PagedAttention, HTTP/3).
fn unusual(word: &str) -> bool {
    let word = word.trim_matches(|c: char| !c.is_alphanumeric());
    let letters: Vec<char> = word.chars().filter(|c| c.is_alphabetic()).collect();
    if letters.len() < 2 {
        return false;
    }
    let inner_capital = word.chars().skip(1).any(|c| c.is_uppercase());
    inner_capital || word.chars().any(|c| c.is_ascii_digit())
}

/// The deck's share of Whisper's prompt: terms with unusual spellings,
/// the newest cards first (the ones being learned now), at most
/// `PROMPT_SLOT`.
/// What a fresh install's starter deck adds to Whisper's prompt, for the
/// real-speech tests.
#[cfg(test)]
pub(crate) fn starter_prompt_terms() -> Vec<String> {
    prompt_terms_of(&starter_deck().cards)
}

fn prompt_terms_of(cards: &[Card]) -> Vec<String> {
    let mut sorted: Vec<&Card> = cards.iter().collect();
    sorted.sort_by_key(|c| std::cmp::Reverse(c.added));
    let mut out: Vec<String> = Vec::new();
    for card in sorted {
        for name in std::iter::once(&card.term).chain(card.aka.iter()) {
            if out.len() >= PROMPT_SLOT {
                return out;
            }
            // Short names only: a whole phrase costs too much of the prompt.
            if name.split_whitespace().count() <= 3
                && name.split_whitespace().any(unusual)
                && !out.iter().any(|o| o.eq_ignore_ascii_case(name))
            {
                out.push(name.clone());
            }
        }
    }
    out
}

// --- Storage ------------------------------------------------------------

static LOCK: Mutex<()> = Mutex::new(());

fn store_path(app: &AppHandle) -> Result<PathBuf, String> {
    let dir = app.path().app_data_dir().map_err(|e| e.to_string())?;
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    Ok(dir.join("jargon.json"))
}

/// A missing file is the starter deck. An unreadable one is an error, so a
/// bad read can never overwrite someone's deck with the starter.
fn load_from(path: &Path) -> Result<Deck, String> {
    match std::fs::read_to_string(path) {
        Ok(s) => {
            serde_json::from_str(&s).map_err(|e| format!("Couldn't read your Jargon deck: {e}"))
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(starter_deck()),
        Err(e) => Err(format!("Couldn't read your Jargon deck: {e}")),
    }
}

fn save_to(path: &Path, deck: &Deck) -> Result<(), String> {
    let tmp = path.with_extension("json.tmp");
    let json = serde_json::to_string(deck).map_err(|e| e.to_string())?;
    std::fs::write(&tmp, json).map_err(|e| e.to_string())?;
    std::fs::rename(&tmp, path).map_err(|e| e.to_string())
}

/// Read, change, save, and refresh Whisper's prompt, under one lock.
fn update<T>(
    app: &AppHandle,
    change: impl FnOnce(&mut Deck) -> Result<T, String>,
) -> Result<T, String> {
    let _guard = LOCK.lock().unwrap();
    let path = store_path(app)?;
    let mut deck = load_from(&path)?;
    let result = change(&mut deck)?;
    save_to(&path, &deck)?;
    refresh_whisper(app, &deck.cards);
    Ok(result)
}

fn refresh_whisper(app: &AppHandle, cards: &[Card]) {
    if let Some(state) = app.try_state::<crate::recording::RecordingState>() {
        state.whisper.set_jargon_terms(prompt_terms_of(cards));
    }
}

/// At startup: give Whisper the deck's terms.
pub fn init(app: &AppHandle) {
    let _guard = LOCK.lock().unwrap();
    if let Ok(deck) = store_path(app).and_then(|p| load_from(&p)) {
        refresh_whisper(app, &deck.cards);
    }
}

// --- Commands -----------------------------------------------------------

#[tauri::command]
pub fn get_jargon_deck(app: AppHandle) -> Result<Vec<Card>, String> {
    let _guard = LOCK.lock().unwrap();
    Ok(load_from(&store_path(&app)?)?.cards)
}

#[tauri::command]
pub fn add_jargon_card(
    app: AppHandle,
    term: String,
    definition: String,
    tags: Vec<String>,
) -> Result<Card, String> {
    update(&app, |deck| {
        let (term, aka) = split_term(&term);
        deck.add(&term, &definition, tags, aka)
    })
}

#[tauri::command]
pub fn update_jargon_card(
    app: AppHandle,
    id: String,
    term: String,
    definition: String,
    tags: Vec<String>,
) -> Result<Card, String> {
    update(&app, |deck| {
        let term = clean(&term, MAX_TERM_CHARS);
        if term.is_empty() {
            return Err("A card needs a term.".to_string());
        }
        if let Some(other) = deck.find(&term).filter(|c| c.id != id) {
            return Err(format!("'{}' is already in your deck.", other.term));
        }
        let card = deck
            .cards
            .iter_mut()
            .find(|c| c.id == id)
            .ok_or("That card is no longer in your deck.")?;
        card.term = term;
        card.definition = clean(&definition, MAX_DEFINITION_CHARS);
        card.tags = clean_tags(tags);
        Ok(card.clone())
    })
}

#[tauri::command]
pub fn delete_jargon_card(app: AppHandle, id: String) -> Result<(), String> {
    update(&app, |deck| {
        deck.cards.retain(|c| c.id != id);
        Ok(())
    })
}

#[derive(Serialize)]
pub struct ImportResult {
    pub added: usize,
    pub skipped: usize,
}

#[tauri::command]
pub fn import_jargon(app: AppHandle, text: String) -> Result<ImportResult, String> {
    let parsed = parse_import(&text);
    if parsed.is_empty() {
        return Err("Nothing to import. Put one term per line, like 'Blast radius — how much breaks when something fails'.".to_string());
    }
    update(&app, |deck| {
        let mut result = ImportResult {
            added: 0,
            skipped: 0,
        };
        for p in parsed {
            match deck.add(&p.term, &p.definition, p.tags, p.aka) {
                Ok(_) => result.added += 1,
                Err(_) => result.skipped += 1,
            }
        }
        Ok(result)
    })
}

#[tauri::command]
pub fn review_jargon_card(app: AppHandle, id: String, knew: bool) -> Result<Card, String> {
    update(&app, |deck| {
        let card = deck
            .cards
            .iter_mut()
            .find(|c| c.id == id)
            .ok_or("That card is no longer in your deck.")?;
        *card = reviewed(card.clone(), knew, now());
        Ok(card.clone())
    })
}

/// Records one dictation for "Explain it aloud" and returns its text.
// Off the main thread: it waits for the user to finish speaking.
#[tauri::command(async)]
pub fn listen_jargon_explanation(app: AppHandle, term: String) -> Result<String, String> {
    let prompt = format!("Explain: {}", clean(&term, 80));
    crate::cli_server::listen_with(&app, Some(prompt), Some(180), &|| false)
}

#[derive(Serialize, Deserialize, Debug, PartialEq)]
pub struct Grade {
    /// 2 = understands it, 1 = partly, 0 = not yet.
    pub score: u8,
    pub feedback: String,
}

fn grading_prompt(card: &Card, explanation: &str) -> String {
    let aka = if card.aka.is_empty() {
        String::new()
    } else {
        format!(" (also: {})", card.aka.join(", "))
    };
    let reference = if card.definition.is_empty() {
        "(none given; use what the term commonly means in software and business)".to_string()
    } else {
        card.definition.clone()
    };
    format!(
        "You are a friendly tutor quizzing someone on tech and business jargon.\n\
         Term: {term}{aka}\n\
         Reference definition: {reference}\n\
         Their explanation, spoken aloud and transcribed (ignore transcription slips and filler words):\n\
         \"\"\"{explanation}\"\"\"\n\n\
         Do they understand the term? Score 2 if they have the core idea (their own words are fine), \
         1 if partly right or vague, 0 if wrong or missing. Then give one or two short sentences: \
         what they got right and the key piece they missed, if any. Talk to them directly.\n\
         Reply with JSON only, no other text: {{\"score\": 0, \"feedback\": \"...\"}}",
        term = card.term,
    )
}

/// Reads the model's answer leniently: the JSON may come wrapped in prose
/// or code fences.
fn parse_grade(answer: &str) -> Result<Grade, String> {
    let start = answer.find('{');
    let end = answer.rfind('}');
    if let (Some(s), Some(e)) = (start, end) {
        if s < e {
            #[derive(Deserialize)]
            struct Raw {
                score: serde_json::Value,
                #[serde(default)]
                feedback: String,
            }
            if let Ok(raw) = serde_json::from_str::<Raw>(&answer[s..=e]) {
                let score = raw
                    .score
                    .as_f64()
                    .or_else(|| raw.score.as_str().and_then(|s| s.trim().parse().ok()))
                    .ok_or("The model's grade had no score.")?;
                return Ok(Grade {
                    score: score.round().clamp(0.0, 2.0) as u8,
                    feedback: raw.feedback.trim().to_string(),
                });
            }
        }
    }
    Err("The model didn't return a grade. Try again, or flip the card instead.".to_string())
}

#[tauri::command(async)]
pub fn grade_jargon_explanation(
    app: AppHandle,
    id: String,
    explanation: String,
) -> Result<Grade, String> {
    let explanation = clean(&explanation, 4000);
    if explanation.is_empty() {
        return Err("Say or type an explanation first.".to_string());
    }
    let card = get_jargon_deck(app.clone())?
        .into_iter()
        .find(|c| c.id == id)
        .ok_or("That card is no longer in your deck.")?;
    let model = crate::config::load(&app).llm_model;
    let answer = crate::llm::complete_text(&grading_prompt(&card, &explanation), &model, 60)
        .map_err(|e| format!("Grading needs a local model (Settings → Modes & LLM): {e}"))?;
    parse_grade(&answer)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn card(term: &str, added: i64) -> Card {
        Card {
            id: term.to_string(),
            term: term.to_string(),
            aka: Vec::new(),
            definition: String::new(),
            tags: Vec::new(),
            level: 0,
            due: 0,
            reviews: 0,
            lapses: 0,
            added,
        }
    }

    #[test]
    fn the_starter_deck_loads_with_unique_terms() {
        let deck = starter_deck();
        assert!(deck.cards.len() > 100);
        let mut seen = std::collections::HashSet::new();
        for c in &deck.cards {
            assert!(seen.insert(normalize(&c.term)), "{} twice", c.term);
            assert!(!c.definition.is_empty(), "{} has no definition", c.term);
        }
    }

    #[test]
    fn got_it_climbs_the_boxes_and_again_starts_over() {
        let t = 1_000_000;
        let c = reviewed(card("Kanban", 0), true, t);
        assert_eq!((c.level, c.due), (1, t + DAY));
        let c = reviewed(c, true, t);
        assert_eq!((c.level, c.due), (2, t + 3 * DAY));
        let mut c = c;
        for _ in 0..10 {
            c = reviewed(c, true, t);
        }
        assert_eq!((c.level, c.due), (6, t + 60 * DAY));
        let c = reviewed(c, false, t);
        assert_eq!((c.level, c.due, c.lapses, c.reviews), (0, t, 1, 13));
    }

    #[test]
    fn duplicates_are_refused_by_term_or_other_name() {
        let mut deck = Deck::default();
        deck.add("SaaS", "", vec![], vec!["Software as a Service".into()])
            .unwrap();
        assert!(deck.add("saas", "", vec![], vec![]).is_err());
        assert!(deck
            .add("Software  as a service", "", vec![], vec![])
            .is_err());
        assert!(deck.add("   ", "", vec![], vec![]).is_err());
    }

    #[test]
    fn imports_a_run_together_tagged_list() {
        let text = "Onboarding (JARGON) — Bringing someone in.IaaS (Infrastructure as a Service) (JARGON) — Cloud computers. (Appears twice.)Tech Debt / Technical debt (JARGON) — Rework later.   PagedAttention (JARGON, CTO-SIGNAL, AI) — KV cache in pages, popularized by vLLM.Two-Way vs. One-Way Door Decisions (JARGON, BUSINESS) — Reversible or not.";
        let got = parse_import(text);
        let terms: Vec<&str> = got.iter().map(|p| p.term.as_str()).collect();
        assert_eq!(
            terms,
            [
                "Onboarding",
                "IaaS",
                "Technical debt",
                "PagedAttention",
                "Two-Way vs. One-Way Door Decisions"
            ]
        );
        assert_eq!(got[1].aka, ["Infrastructure as a Service"]);
        assert_eq!(got[1].definition, "Cloud computers.");
        assert_eq!(got[2].aka, ["Tech Debt"]);
        assert_eq!(got[3].tags, ["CTO signal", "AI"]);
        assert_eq!(got[3].definition, "KV cache in pages, popularized by vLLM.");
        assert_eq!(got[4].definition, "Reversible or not.");
    }

    #[test]
    fn imports_one_card_per_line_or_bare_phrases() {
        let got = parse_import("Blast radius — how much breaks\nYak shaving: an unrelated chore\n- defined process\n\nKanban\tboard of cards");
        let pairs: Vec<(&str, &str)> = got
            .iter()
            .map(|p| (p.term.as_str(), p.definition.as_str()))
            .collect();
        assert_eq!(
            pairs,
            [
                ("Blast radius", "how much breaks"),
                ("Yak shaving", "an unrelated chore"),
                ("defined process", ""),
                ("Kanban", "board of cards"),
            ]
        );
    }

    #[test]
    fn the_starter_file_matches_what_the_importer_would_make() {
        // The starter was made from the same kind of list; re-importing one
        // of its entries should give the same card.
        let got = parse_import("Request Coalescing (Singleflight) (JARGON, CTO-SIGNAL, ENGINEERING, PATTERN) — Sharing one origin request.");
        assert_eq!(got[0].term, "Request Coalescing");
        assert_eq!(got[0].aka, ["Singleflight"]);
        assert_eq!(got[0].tags, ["CTO signal", "Engineering", "Pattern"]);
    }

    #[test]
    fn whisper_gets_unusual_spellings_newest_first_and_never_too_many() {
        let mut cards = vec![
            card("North star", 0),
            card("PagedAttention", 0),
            card("CRDT", 5),
            card("Move the needle", 9),
            card("Change Data Capture (CDC) WAL Tailing", 9),
        ];
        cards[1].aka = vec![];
        assert_eq!(prompt_terms_of(&cards), ["CRDT", "PagedAttention"]);
        let many: Vec<Card> = (0..40).map(|i| card(&format!("Term{i}X"), i)).collect();
        assert_eq!(prompt_terms_of(&many).len(), PROMPT_SLOT);
        let starter = prompt_terms_of(&starter_deck().cards);
        assert!(
            starter.len() <= PROMPT_SLOT && !starter.is_empty(),
            "{starter:?}"
        );
        assert!(starter.iter().all(|t| t.split_whitespace().count() <= 3));
    }

    #[test]
    fn grades_are_read_from_messy_model_output() {
        assert_eq!(
            parse_grade("Sure! ```json\n{\"score\": 2, \"feedback\": \"Spot on.\"}\n```").unwrap(),
            Grade {
                score: 2,
                feedback: "Spot on.".into()
            }
        );
        assert_eq!(
            parse_grade("{\"score\": \"1\", \"feedback\": \"Close\"}")
                .unwrap()
                .score,
            1
        );
        assert_eq!(
            parse_grade("{\"score\": 7, \"feedback\": \"\"}")
                .unwrap()
                .score,
            2
        );
        assert!(parse_grade("I think they got it").is_err());
    }

    #[test]
    fn the_grading_prompt_carries_the_term_and_reference() {
        let mut c = card("Blast radius", 0);
        c.definition = "How much breaks when something fails.".into();
        let p = grading_prompt(&c, "it's how far damage spreads");
        assert!(p.contains("Term: Blast radius"));
        assert!(p.contains("How much breaks"));
        assert!(p.contains("how far damage spreads"));
    }

    #[test]
    fn an_unreadable_deck_is_an_error_not_the_starter() {
        let dir = std::env::temp_dir().join(format!("dw-jargon-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("jargon.json");
        assert!(load_from(&path).unwrap().cards.len() > 100);
        std::fs::write(&path, "not json").unwrap();
        assert!(load_from(&path).is_err());
        let mut deck = Deck::default();
        deck.add("Kanban", "", vec![], vec![]).unwrap();
        save_to(&path, &deck).unwrap();
        assert_eq!(load_from(&path).unwrap().cards.len(), 1);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
