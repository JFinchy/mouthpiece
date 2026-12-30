//! The prompter's checklist: points to cover, and whether what's been said
//! covers one. A local model decides when there is one; keywords otherwise.

use crate::prompter_script::{normalize, similar, MAX_SCRIPT_BYTES};

/// The model is asked about each open item in turn, so a list stays short.
const MAX_ITEMS: usize = 50;

/// Words that say nothing about which point is being made.
const FILLER: &[&str] = &[
    "a", "about", "an", "and", "are", "as", "at", "be", "but", "by", "do", "for", "from", "how",
    "i", "in", "into", "is", "it", "its", "of", "on", "or", "our", "that", "the", "their", "there",
    "this", "to", "up", "we", "what", "when", "where", "which", "who", "why", "will", "with",
    "you", "your",
];

/// How a model says there was no fact, when it doesn't say NONE. Spelled as
/// `words` leaves them.
const REFUSALS: &[&str] = &[
    "no fact",
    "no concrete",
    "no specific",
    "nothing concrete",
    "nothing was stated",
    "not stated",
    "did not state",
    "didnt state",
    "only named",
    "only mentioned",
];

/// A sentence with one of these is about something still to come, so keywords
/// in it don't count. Apostrophes are already gone ("we'll" is "well").
const PUT_OFF: &[&str] = &[
    "later",
    "come back",
    "get to",
    "going to cover",
    "going to talk",
    "gonna cover",
    "gonna talk",
    "will cover",
    "will talk",
    "well cover",
    "well talk",
    "in a minute",
    "in a moment",
    "in a bit",
    "about to",
    "questions about",
    "agenda",
    "next up",
    "next thing",
    "moving on to",
    "for the end",
    "at some point",
    "remind me",
];

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Item {
    pub text: String,
    /// Words or phrases that count as covering it, from `[..]` after it.
    pub hints: Vec<String>,
}

/// One item per line. List markers and checkboxes are dropped; headings,
/// rules and blank lines aren't items.
pub fn parse(text: &str) -> Result<Vec<Item>, String> {
    if text.len() > MAX_SCRIPT_BYTES {
        return Err("That list is too long.".into());
    }
    let items: Vec<Item> = text.lines().filter_map(item).collect();
    match items.len() {
        0 => Err("There's nothing to tick off in that list.".into()),
        n if n > MAX_ITEMS => Err(format!("A checklist holds up to {MAX_ITEMS} items.")),
        _ => Ok(items),
    }
}

fn item(line: &str) -> Option<Item> {
    let mut line = line.trim();
    if line.starts_with('#') || line.starts_with("---") {
        return None;
    }
    if let Some(rest) = ["- ", "* ", "+ "].iter().find_map(|m| line.strip_prefix(m)) {
        line = rest.trim_start();
    } else {
        let digits = line.len() - line.trim_start_matches(|c: char| c.is_ascii_digit()).len();
        if let Some(rest) = line[digits..]
            .strip_prefix(['.', ')'])
            .filter(|r| digits > 0 && r.starts_with(' '))
        {
            line = rest.trim_start();
        }
    }
    for box_ in ["[ ]", "[x]", "[X]"] {
        if let Some(rest) = line.strip_prefix(box_) {
            line = rest.trim_start();
        }
    }
    let (text, hints) = match line.strip_suffix(']').and_then(|l| l.rsplit_once('[')) {
        Some((text, hints)) => (text, hints),
        None => (line, ""),
    };
    let text = text.replace("**", "").replace('`', "").trim().to_string();
    if words(&text).is_empty() {
        return None;
    }
    let hints = hints
        .split(',')
        .map(|h| h.trim().to_string())
        .filter(|h| !words(h).is_empty())
        .collect();
    Some(Item { text, hints })
}

fn words(text: &str) -> Vec<String> {
    text.split_whitespace().flat_map(normalize).collect()
}

fn has_run(words: &[String], run: &[String]) -> bool {
    !run.is_empty()
        && words
            .windows(run.len())
            .any(|w| w.iter().zip(run).all(|(a, b)| similar(a, b)))
}

/// The sentences that tell something: questions and things put off are
/// dropped before anything judges them.
fn told(heard: &str) -> Vec<&str> {
    heard
        .split_inclusive(['.', '!', '?'])
        .map(str::trim)
        .filter(|sentence| {
            let said = format!(" {} ", words(sentence).join(" "));
            !sentence.ends_with('?')
                && said.len() > 2
                && !PUT_OFF.iter().any(|p| said.contains(&format!(" {p} ")))
        })
        .collect()
}

/// The keyword answer: a hint was said, or (nearly) all the item's words.
fn mentioned(item: &Item, told: &[&str]) -> bool {
    let said: Vec<Vec<String>> = told.iter().map(|s| words(s)).collect();
    let hinted = item
        .hints
        .iter()
        .any(|hint| said.iter().any(|s| has_run(s, &words(hint))));
    if hinted {
        return true;
    }
    let all = words(&item.text);
    let mut telling: Vec<&String> = all
        .iter()
        .filter(|w| !FILLER.contains(&w.as_str()))
        .collect();
    if telling.is_empty() {
        telling = all.iter().collect();
    }
    let found = telling
        .iter()
        .filter(|w| said.iter().flatten().any(|s| similar(w, s)))
        .count();
    // One word of three or more may go unsaid.
    found >= telling.len() - usize::from(telling.len() > 2)
}

/// One question for all the open items: asked one at a time, a model says
/// yes to too much or too little.
fn question(items: &[&Item], told: &[&str]) -> String {
    let list: Vec<String> = items
        .iter()
        .enumerate()
        .map(|(n, item)| {
            let hints = if item.hints.is_empty() {
                String::new()
            } else {
                format!(" (it may come up as: {})", item.hints.join(", "))
            };
            format!("{}. {}{hints}", n + 1, item.text)
        })
        .collect();
    format!(
        "A speaker has these points on their agenda:\n{}\n\n\
         They just said:\n\"\"\"{}\"\"\"\n\n\
         Which points did they just tell the listener something about? They need not use the \
         same words. A point that was only named, announced, put off or asked about does not \
         count. Often the answer is none.\n\
         Answer with only the numbers, or 0 for none.",
        list.join("\n"),
        told.join(" ")
    )
}

/// The numbers the answer opens with, as positions among `count` items.
/// An answer that starts any other way ticks nothing. With under ten items,
/// "12" is how a model sometimes writes "1, 2".
fn answered(answer: &str, count: usize) -> Vec<usize> {
    answer
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty() && *w != "and")
        .map_while(|w| w.parse::<usize>().ok())
        .flat_map(|n| match n {
            n if n > count && count < 10 => n
                .to_string()
                .bytes()
                .map(|d| usize::from(d - b'0'))
                .collect(),
            n => vec![n],
        })
        .filter(|n| (1..=count).contains(n))
        .map(|n| n - 1)
        .collect()
}

/// The second look at an item the model picked: it's quick to call a passing
/// mention covered, but has nothing to write when asked what was said.
fn confirmation(item: &Item, told: &[&str]) -> String {
    format!(
        "Someone said:\n\"\"\"{}\"\"\"\n\n\
         What concrete fact did they state about \"{}\"? Write that fact in a few words. If they \
         stated no fact about it, and only named it or said it will be discussed, write NONE.",
        told.join(" "),
        item.text
    )
}

fn states_a_fact(answer: &str) -> bool {
    let said = words(answer);
    let all = format!(" {} ", said.join(" "));
    // A refusal in other words than the one asked for must not tick.
    !(said.is_empty()
        || said.iter().any(|w| w == "none")
        || ["no", "nothing", "n a"].contains(&all.trim())
        || REFUSALS.iter().any(|r| all.contains(r)))
}

/// A local model: takes a prompt, returns its answer.
pub type Ask<'a> = &'a dyn Fn(&str) -> Result<String, String>;

/// Calls `tick` for each of `open` that `heard` covers. The model decides if
/// given; if it fails, keywords decide and the error is returned.
pub fn judge(
    items: &[Item],
    open: &[usize],
    heard: &str,
    ask: Option<Ask>,
    tick: &mut dyn FnMut(usize),
) -> Result<(), String> {
    let open: Vec<usize> = open.iter().copied().filter(|&i| i < items.len()).collect();
    let told = told(heard);
    if open.is_empty() || told.is_empty() {
        return Ok(());
    }
    let failure = match ask.map(|ask| judge_with(items, &open, &told, ask, tick)) {
        Some(Ok(())) => return Ok(()),
        Some(Err(err)) => Err(err),
        None => Ok(()),
    };
    for &i in &open {
        if mentioned(&items[i], &told) {
            tick(i);
        }
    }
    failure
}

fn judge_with(
    items: &[Item],
    open: &[usize],
    told: &[&str],
    ask: Ask,
    tick: &mut dyn FnMut(usize),
) -> Result<(), String> {
    let left: Vec<&Item> = open.iter().map(|&i| &items[i]).collect();
    // Some servers leave a reasoning model's thinking in the answer.
    let ask = |prompt: &str| ask(prompt).map(|a| crate::local_llm::strip_think(&a));
    let answer = ask(&question(&left, told))?;
    for n in answered(&answer, open.len()) {
        if states_a_fact(&ask(&confirmation(left[n], told))?) {
            tick(open[n]);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn list() -> Vec<Item> {
        parse(
            "# Launch talk\n\
             - [ ] Pricing [cost, dollars a month]\n\
             - Why we built it\n\
             2. Live demo\n\n\
             ---\n\
             **Roadmap** for next quarter",
        )
        .unwrap()
    }

    fn ticked(heard: &str, ask: Option<Ask>) -> (Vec<usize>, Result<(), String>) {
        let mut ticked = Vec::new();
        let result = judge(&list(), &[0, 1, 2, 3], heard, ask, &mut |i| ticked.push(i));
        (ticked, result)
    }

    #[test]
    fn a_line_is_an_item_without_its_markup() {
        let texts: Vec<_> = list().into_iter().map(|i| i.text).collect();
        assert_eq!(
            texts,
            [
                "Pricing",
                "Why we built it",
                "Live demo",
                "Roadmap for next quarter"
            ]
        );
        assert_eq!(list()[0].hints, ["cost", "dollars a month"]);
        assert!(parse("# Only a heading\n\n---").is_err());
        assert!(parse(&"item\n".repeat(MAX_ITEMS + 1)).is_err());
    }

    #[test]
    fn keywords_tick_what_was_said_or_hinted() {
        assert_eq!(ticked("The pricing is simple.", None).0, [0]);
        assert_eq!(ticked("It's ten dollars a month.", None).0, [0]);
        assert_eq!(ticked("We built this last year.", None).0, [1]);
        assert_eq!(ticked("On the roadmap for the quarter.", None).0, [3]);
        assert!(ticked("How was your weekend?", None).0.is_empty());
    }

    #[test]
    fn keywords_dont_tick_what_is_put_off() {
        for heard in [
            "We'll come back to pricing later.",
            "Today we're going to cover pricing, why we built it, a demo and the roadmap.",
            "Before we start, any questions about pricing?",
            "I'll get to the live demo in a minute.",
        ] {
            assert!(ticked(heard, None).0.is_empty(), "{heard}");
        }
        assert_eq!(
            ticked("We'll come back to the demo. The cost is nothing.", None).0,
            [0]
        );
    }

    #[test]
    fn the_model_decides_over_the_keywords() {
        // Picks the demo and the roadmap, then has no fact about the roadmap.
        let ask = |prompt: &str| {
            Ok(if prompt.contains("agenda") {
                "3, 4.".into()
            } else if prompt.contains("\"Live demo\"") {
                "Pressing record makes text appear.".into()
            } else {
                "**NONE**".into()
            })
        };
        let (ticks, result) = ticked("Pricing. Watch me press record.", Some(&ask));
        assert_eq!((ticks, result), (vec![2], Ok(())));
    }

    #[test]
    fn a_refusal_in_any_wording_ticks_nothing() {
        for answer in [
            "NONE",
            "**None.**",
            "No.",
            "Nothing.",
            "N/A",
            "No concrete fact was stated.",
            "They only named it, so NONE.",
            "The speaker did not state one.",
        ] {
            assert!(!states_a_fact(answer), "{answer}");
        }
        for fact in [
            "No internet is needed.",
            "Nothing else worked offline.",
            "They didn't charge for the basic plan.",
            "$10 a month",
        ] {
            assert!(states_a_fact(fact), "{fact}");
        }
    }

    #[test]
    fn inline_thinking_is_not_the_answer() {
        let ask = |prompt: &str| {
            Ok(if prompt.contains("agenda") {
                "<think>\n\n</think>\n\n3".to_string()
            } else {
                "<think>\nNONE of this is certain.\n</think>\nRecording makes text appear.".into()
            })
        };
        assert_eq!(ticked("Watch me press record.", Some(&ask)).0, [2]);
    }

    #[test]
    fn only_a_clear_answer_ticks() {
        assert_eq!(answered("1, 3 and 4", 4), [0, 2, 3]);
        assert_eq!(answered("2. Why we built it", 4), [1]);
        assert_eq!(answered("12", 4), [0, 1]);
        assert_eq!(answered("12", 20), [11]);
        for none in ["0", "none", "The speaker covered 1", "9", ""] {
            assert!(answered(none, 4).is_empty(), "{none}");
        }
    }

    #[test]
    fn the_model_never_sees_questions_or_put_offs() {
        let seen = std::cell::RefCell::new(String::new());
        let ask = |prompt: &str| {
            seen.replace(prompt.to_string());
            Ok("0".into())
        };
        let heard = "Any questions? Did you see the demo? We'll come back to the roadmap. \
             Next up, pricing. It's free.";
        ticked(heard, Some(&ask)).1.unwrap();
        assert!(seen.borrow().contains("\"\"\"It's free.\"\"\""), "{seen:?}");
        // Nothing left to judge: not asked at all.
        seen.replace(String::new());
        ticked("Shall we start with pricing?", Some(&ask))
            .1
            .unwrap();
        assert_eq!(*seen.borrow(), "");
    }

    #[test]
    fn a_ticked_item_is_not_offered_again() {
        let ask = |prompt: &str| {
            assert!(!prompt.contains("Pricing"), "{prompt}");
            Ok(if prompt.contains("agenda") {
                "1".into()
            } else {
                "It was built.".to_string()
            })
        };
        let mut ticked = Vec::new();
        judge(&list(), &[1, 2], "We built it.", Some(&ask), &mut |i| {
            ticked.push(i)
        })
        .unwrap();
        assert_eq!(ticked, [1]);
    }

    #[test]
    fn keywords_take_over_when_the_model_fails() {
        let calls = std::cell::Cell::new(0);
        let ask = |_: &str| {
            calls.set(calls.get() + 1);
            Err("not running".to_string())
        };
        let (ticks, result) = ticked("The pricing is simple.", Some(&ask));
        assert_eq!(ticks, [0]);
        assert_eq!(result, Err("not running".into()));
        assert_eq!(calls.get(), 1);
    }

    /// `cargo test --lib local_model_judges -- --ignored --nocapture`, with
    /// Ollama running. DW_E2E_LLM picks the model.
    #[test]
    #[ignore]
    fn local_model_judges_sample_talk() {
        let model = std::env::var("DW_E2E_LLM").unwrap_or_else(|_| "qwen3.5:4b".into());
        let ask = |prompt: &str| crate::llm::judge_text(prompt, &model, 120);
        let talk = parse("Pricing\nWhy we built it\nLive demo\nRoadmap for next quarter").unwrap();
        let standup =
            parse("What shipped last week\nThe login bug\nHiring a designer\nHoliday schedule")
                .unwrap();
        let office =
            parse("Budget for next year\nOffice move\nCustomer feedback\nNew hire onboarding")
                .unwrap();
        let cases: &[(&[Item], &str, &[usize])] = &[
            (&talk, "So it's ten dollars a month, or a hundred if you pay for the year.", &[0]),
            (&talk, "We'll come back to pricing later, I promise.", &[]),
            (&talk, "Today we're going to cover pricing, why we built it, a demo, and the roadmap.", &[]),
            (&talk, "We started this because I was sick of typing the same things over and over again.", &[1]),
            (&talk, "Okay, let me share my screen. I press this key, I talk, and the text shows up right here.", &[2]),
            (&talk, "Between April and June we're adding Windows support and then team sharing.", &[3]),
            (&talk, "Can everyone hear me okay? Great. How was your weekend?", &[]),
            (&talk, "Before I get to the demo, a quick word on cost: the basic plan is free.", &[0]),
            (&talk, "Does anyone have questions about pricing before we start?", &[]),
            // Held out: not used while writing the question.
            (&standup, "We got the export feature out on Tuesday and the new onboarding on Friday.", &[0]),
            (&standup, "People couldn't sign in on Safari; it was a cookie setting and that's fixed now.", &[1]),
            (&standup, "I've got two interviews on Thursday for the design role, both look strong.", &[2]),
            (&standup, "The office is closed from the twenty fourth and we're back on the second.", &[3]),
            (&standup, "Remind me to bring up hiring before we finish.", &[]),
            (&standup, "Did anybody look at the login bug yet?", &[]),
            (&standup, "Sorry, my dog is barking, give me one second.", &[]),
            // Held out too: written before this way of asking was run.
            (&office, "We've got about forty thousand left and most of it goes to hardware next year.", &[0]),
            (&office, "The desks arrive Monday and everyone switches floors on Friday.", &[1]),
            (&office, "Three people told us the search is too slow and they nearly cancelled over it.", &[2]),
            (&office, "Sam starts on the second, gets a laptop that morning and shadows Priya all week.", &[3]),
            (&office, "We should probably talk about the budget at some point.", &[]),
            (&office, "The office move is the next thing on my list.", &[]),
            (&office, "I had a great sandwich at lunch, honestly the best in town.", &[]),
            (&office, "Let's save customer feedback for the end.", &[]),
            (&office, "Next up, onboarding.", &[]),
            (&office, "Thanks everyone for joining, let's get started.", &[]),
            (&office, "Customers keep saying export is confusing. And our new starter Sam got their accounts set up yesterday.", &[2, 3]),
        ];
        let (mut covered, mut missed, mut wrong) = (0, 0, 0);
        for (items, heard, want) in cases {
            let open: Vec<usize> = (0..items.len()).collect();
            let mut got = Vec::new();
            let started = std::time::Instant::now();
            judge(items, &open, heard, Some(&ask), &mut |i| got.push(i)).unwrap();
            covered += want.iter().filter(|i| got.contains(i)).count();
            missed += want.iter().filter(|i| !got.contains(i)).count();
            wrong += got.iter().filter(|i| !want.contains(i)).count();
            println!(
                "{:>5.1}s want {want:?} got {got:?}  {heard}",
                started.elapsed().as_secs_f32()
            );
        }
        println!("{model}: {covered} covered, {missed} missed, {wrong} wrong");
        // What a 4B model manages: a passing mention slips through now and then.
        assert!(wrong <= 1, "ticked things that weren't covered");
        assert!(covered >= 2 * missed, "missed too much");
    }
}
