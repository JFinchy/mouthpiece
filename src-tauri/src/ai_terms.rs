//! Built-in AI vocabulary: model, company and tool names spelled the way
//! their makers write them ("Claude Opus 5.5", "GPT-6.2 Sol", "Gemini 4
//! Argon", "llama.cpp", "Hugging Face"). On by default; Settings →
//! Vocabulary turns it off.
//!
//! Three layers, because Whisper's prompt only holds about 224 tokens and a
//! long list there would push out the user's own terms:
//!
//! - `PROMPT_TERMS`: a handful of names Whisper mishears in ways no rule can
//!   undo ("Cloud" for Claude, "QUIN" for Qwen, "hugging phase"). They fill
//!   the prompt only after the user's own vocabulary.
//! - `FIXES`: known mishearings and spacing, mapped to the real spelling,
//!   whole words only. Generic words that are also names ("cursor", "grok",
//!   "llama", "sonnet") are left alone unless the context below makes them
//!   unambiguous.
//! - `tidy`: model names with versions, which come out glued or split
//!   ("Gemini4Argon", "GPT 6.2 Soul", "CloudOpus 5.5").
//!
//! Measured with macOS `say` and base.en (`e2e_audio::ai_names_come_out_right`).

use std::sync::OnceLock;

use regex::{Captures, Regex};

use crate::corrections::Replacement;

/// Added to Whisper's prompt after the user's vocabulary (see
/// `names::whisper_prompt`).
pub const PROMPT_TERMS: &[&str] = &[
    "Claude",
    "Claude Code",
    "Anthropic",
    "Haiku",
    "Qwen",
    "Kimi",
    "Perplexity",
    "Hugging Face",
];

/// Heard (any case, whole words, any spacing between words) → written.
const FIXES: &[(&str, &str)] = &[
    // Companies and apps
    ("anthropic", "Anthropic"),
    ("open ai", "OpenAI"),
    ("openai", "OpenAI"),
    ("chat gpt", "ChatGPT"),
    ("chatgpt", "ChatGPT"),
    ("claude", "Claude"),
    ("claude code", "Claude Code"),
    ("codex", "Codex"),
    ("codex cli", "Codex CLI"),
    ("gemini", "Gemini"),
    ("gemini cli", "Gemini CLI"),
    ("geminicli", "Gemini CLI"),
    ("deepmind", "DeepMind"),
    ("deep mind", "DeepMind"),
    ("notebook lm", "NotebookLM"),
    ("notebooklm", "NotebookLM"),
    ("ai studio", "AI Studio"),
    ("nano banana", "Nano Banana"),
    ("antigravity", "Antigravity"),
    ("open router", "OpenRouter"),
    ("openrouter", "OpenRouter"),
    ("grogg", "Grok"),
    ("grog", "Grok"),
    ("eleven labs", "ElevenLabs"),
    ("elevenlabs", "ElevenLabs"),
    ("mid journey", "Midjourney"),
    ("midjourney", "Midjourney"),
    // Open models
    ("deepseek", "DeepSeek"),
    ("deep seek", "DeepSeek"),
    ("deepseq", "DeepSeek"),
    ("deep seq", "DeepSeek"),
    ("qwen", "Qwen"),
    ("kimi", "Kimi"),
    ("glm", "GLM"),
    ("mistral", "Mistral"),
    ("mixtral", "Mixtral"),
    ("mixtroll", "Mixtral"),
    ("mixtrol", "Mixtral"),
    ("codestral", "Codestral"),
    ("devstral", "Devstral"),
    ("nemotron", "Nemotron"),
    ("nemetron", "Nemotron"),
    ("nemetran", "Nemotron"),
    ("gpt oss", "gpt-oss"),
    ("gpt-oss", "gpt-oss"),
    // Coding tools
    ("copilot", "Copilot"),
    ("co-pilot", "Copilot"),
    ("co pilot", "Copilot"),
    ("windsurf", "Windsurf"),
    ("wind surf", "Windsurf"),
    ("win serve", "Windsurf"),
    ("winserve", "Windsurf"),
    ("opencode", "OpenCode"),
    // Running models
    ("ollama", "Ollama"),
    ("olama", "Ollama"),
    ("olima", "Ollama"),
    ("alima", "Ollama"),
    ("alama", "Ollama"),
    ("o llama", "Ollama"),
    ("lm studio", "LM Studio"),
    ("llama cpp", "llama.cpp"),
    ("llama-cpp", "llama.cpp"),
    ("lama cpp", "llama.cpp"),
    ("lama.cpp", "llama.cpp"),
    ("llama dot cpp", "llama.cpp"),
    ("vllm", "vLLM"),
    ("v llm", "vLLM"),
    ("mlx", "MLX"),
    ("gguf", "GGUF"),
    ("hugging face", "Hugging Face"),
    ("hugging phase", "Hugging Face"),
    ("huggingface", "Hugging Face"),
    ("pytorch", "PyTorch"),
    ("py torch", "PyTorch"),
    ("cuda", "CUDA"),
    // Frameworks
    ("langchain", "LangChain"),
    ("lang chain", "LangChain"),
    ("langgraph", "LangGraph"),
    ("lang graph", "LangGraph"),
    ("langsmith", "LangSmith"),
    ("lang smith", "LangSmith"),
    ("llamaindex", "LlamaIndex"),
    ("llama index", "LlamaIndex"),
    ("lama index", "LlamaIndex"),
    // Concepts
    ("llm", "LLM"),
    ("llms", "LLMs"),
    ("mcp", "MCP"),
    ("lora", "LoRA"),
    ("rlhf", "RLHF"),
    // Git and GitHub
    ("github", "GitHub"),
    ("git hub", "GitHub"),
    ("cherry pick", "cherry-pick"),
    ("cherry picked", "cherry-picked"),
    ("work tree", "worktree"),
    ("work trees", "worktrees"),
    ("by sect", "bisect"),
    ("mono repo", "monorepo"),
    ("monoripo", "monorepo"),
    ("lgtm", "LGTM"),
    ("wip", "WIP"),
    ("wippr", "WIP PR"),
    ("readme", "README"),
];

fn fixes() -> &'static [Replacement] {
    static FIXES_LIST: OnceLock<Vec<Replacement>> = OnceLock::new();
    FIXES_LIST.get_or_init(|| {
        // Longest first, so "claude code" wins over "claude".
        let mut list: Vec<Replacement> = FIXES
            .iter()
            .map(|(from, to)| Replacement {
                from: from.to_string(),
                to: to.to_string(),
            })
            .collect();
        list.sort_by_key(|r| std::cmp::Reverse(r.from.split_whitespace().count()));
        list
    })
}

fn capitalize(word: &str) -> String {
    let lower = word.to_lowercase();
    let mut chars = lower.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().chain(chars).collect(),
        None => String::new(),
    }
}

struct Pattern {
    re: Regex,
    write: fn(&Captures) -> String,
}

const VERSION: &str = r"(\d+(?:\.\d+)?)";

fn patterns() -> &'static [Pattern] {
    static PATTERNS: OnceLock<Vec<Pattern>> = OnceLock::new();
    PATTERNS.get_or_init(|| {
        let re = |s: String| Regex::new(&format!("(?i){s}")).expect("valid pattern");
        vec![
            // "CloudOpus", "Claude, Sonnet" (a comma from the prompt's list)
            Pattern {
                re: re(r"\b(?:claude|cloud),?[\s-]*(opus|sonnet|haiku|fable|mythos)\b".into()),
                write: |c| format!("Claude {}", capitalize(&c[1])),
            },
            // "opus 5.5" -> "Opus 5.5"
            Pattern {
                re: re(format!(r"\b(opus|sonnet|haiku|fable|mythos)\s+{VERSION}\b")),
                write: |c| format!("{} {}", capitalize(&c[1]), &c[2]),
            },
            // "GPT 6.2 soul" -> "GPT-6.2 Sol", "gpt6 mini" -> "GPT-6 mini"
            Pattern {
                re: re(
                    r"\bgpt[\s-]*(\d+(?:\.\d+)?o?)(?:[\s-]*(mini|nano|pro|codex|cyber))?(?:[\s-]+(astra|sol|soul|terra|luna))?\b"
                        .into(),
                ),
                write: |c| {
                    let mut out = format!("GPT-{}", c[1].to_lowercase());
                    if let Some(kind) = c.get(2) {
                        let kind = kind.as_str().to_lowercase();
                        out.push(' ');
                        out.push_str(&if kind == "mini" || kind == "nano" {
                            kind
                        } else {
                            capitalize(&kind)
                        });
                    }
                    if let Some(name) = c.get(3) {
                        // Whisper hears "Sol" as "soul".
                        let name = match name.as_str().to_lowercase().as_str() {
                            "soul" => "Sol".to_string(),
                            other => capitalize(other),
                        };
                        out.push(' ');
                        out.push_str(&name);
                    }
                    out
                },
            },
            // "Gemini4Argon" -> "Gemini 4 Argon", "gemini 3.8 flash lite" -> "Gemini 3.8 Flash-Lite"
            Pattern {
                re: re(format!(
                    r"\bgemini\s*{VERSION}(?:\s*(argon|neon|carbon|hydrogen|flash[\s-]?lite|flash|pro|live))?\b"
                )),
                write: |c| {
                    let mut out = format!("Gemini {}", &c[1]);
                    if let Some(kind) = c.get(2) {
                        let kind = kind.as_str().to_lowercase();
                        out.push(' ');
                        out.push_str(&if kind.starts_with("flash") && kind.ends_with("lite") {
                            "Flash-Lite".to_string()
                        } else {
                            capitalize(&kind)
                        });
                    }
                    out
                },
            },
            // "KimiK3" -> "Kimi K3"
            Pattern {
                re: re(format!(r"\bkimi[\s-]*k\s*{VERSION}\b")),
                write: |c| format!("Kimi K{}", &c[1]),
            },
            // "GLM5.3" -> "GLM 5.3"
            Pattern {
                re: re(format!(r"\bglm[\s-]*{VERSION}\b")),
                write: |c| format!("GLM {}", &c[1]),
            },
            // "deepseek v4" -> "DeepSeek V4"
            Pattern {
                re: re(format!(r"\bdeepseek[\s-]*([vr])[\s-]*{VERSION}\b")),
                write: |c| format!("DeepSeek {}{}", c[1].to_uppercase(), &c[2]),
            },
            // "lama 4" -> "Llama 4"
            Pattern {
                re: re(format!(r"\bl?lama[\s-]*{VERSION}\b")),
                write: |c| format!("Llama {}", &c[1]),
            },
            // "merge it into Maine" -> "main", but "moved to Maine" stays
            Pattern {
                re: re(r"\b(against|into|onto|off of|off|on top of|based on|rebase on|rebased on|merged? to|push(?:ed)? to|branch(?:ed)? off)\s+(?:maine|mane)\b".into()),
                write: |c| format!("{} main", &c[1]),
            },
            Pattern {
                re: re(r"\b(?:maine|mane)\s+(branch)\b".into()),
                write: |c| format!("main {}", &c[1]),
            },
            // "leave a knit" -> "nit"
            Pattern {
                re: re(r"\b(a|one|small|minor|tiny|some|few|two|three)\s+(knit)(s?)\b".into()),
                write: |c| format!("{} nit{}", &c[1], &c[3]),
            },
            // "reset head" -> "reset HEAD"
            Pattern {
                re: re(r"\b(reset|detached|origin/)\s*head\b".into()),
                write: |c| {
                    let lead = &c[1];
                    if lead.ends_with('/') {
                        format!("{lead}HEAD")
                    } else {
                        format!("{lead} HEAD")
                    }
                },
            },
            // "ghprcreate" -> "gh pr create"
            Pattern {
                re: re(r"\bgh\s*pr\s*(create|merge|view|checkout|list|review|diff|status|close|checks)?\b".into()),
                write: |c| match c.get(1) {
                    Some(cmd) => format!("gh pr {}", cmd.as_str().to_lowercase()),
                    None => "gh pr".to_string(),
                },
            },
            // "qwen 3.5" -> "Qwen3.5", the way Qwen writes it
            Pattern {
                re: re(format!(r"\bqwen[\s-]*{VERSION}\b")),
                write: |c| format!("Qwen{}", &c[1]),
            },
        ]
    })
}

/// Model names with versions, written the vendor's way.
pub fn tidy(text: &str) -> String {
    patterns().iter().fold(text.to_string(), |text, p| {
        p.re.replace_all(&text, |c: &Captures| (p.write)(c))
            .into_owned()
    })
}

/// Fixes then tidies a transcript.
pub fn apply(text: &str) -> String {
    tidy(&crate::corrections::apply_replacements(text, fixes()))
}

/// What Settings lists under "What's included".
#[derive(serde::Serialize, Clone, Debug)]
pub struct Group {
    pub label: &'static str,
    pub names: &'static [&'static str],
}

pub const CATALOG: &[Group] = &[
    Group {
        label: "Anthropic",
        names: &[
            "Anthropic",
            "Claude",
            "Claude Code",
            "Claude Opus 5.5",
            "Claude Sonnet 5.5",
            "Claude Haiku 5.5",
            "Claude Fable 5.2",
            "Claude Mythos",
            "Haiku",
        ],
    },
    Group {
        label: "OpenAI",
        names: &[
            "OpenAI",
            "ChatGPT",
            "Codex",
            "Codex CLI",
            "GPT-6.2 Astra",
            "GPT-6.2 Sol",
            "GPT-6.1 Terra",
            "GPT-6 Luna",
            "GPT-6 mini",
            "gpt-oss",
        ],
    },
    Group {
        label: "Google",
        names: &[
            "Gemini",
            "Gemini 4 Carbon",
            "Gemini 4 Neon",
            "Gemini 4 Argon",
            "Gemini 4 Hydrogen",
            "Gemini 3.8 Flash",
            "Gemini 3.5 Flash-Lite",
            "Gemini 3.1 Pro",
            "Gemini CLI",
            "DeepMind",
            "NotebookLM",
            "AI Studio",
            "Nano Banana",
            "Antigravity",
        ],
    },
    Group {
        label: "Other models",
        names: &[
            "DeepSeek",
            "DeepSeek V4",
            "Qwen",
            "Qwen3.5",
            "Kimi",
            "Kimi K3",
            "GLM",
            "GLM 5.3",
            "Llama 4",
            "Mistral",
            "Mixtral",
            "Codestral",
            "Devstral",
            "Nemotron",
            "gpt-oss",
            "Grok",
            "Perplexity",
        ],
    },
    Group {
        label: "Tools",
        names: &[
            "Copilot",
            "Windsurf",
            "OpenCode",
            "Ollama",
            "LM Studio",
            "llama.cpp",
            "vLLM",
            "MLX",
            "OpenRouter",
            "Hugging Face",
            "PyTorch",
            "CUDA",
            "LangChain",
            "LangGraph",
            "LangSmith",
            "LlamaIndex",
            "ElevenLabs",
            "Midjourney",
        ],
    },
    Group {
        label: "Terms",
        names: &["LLM", "LLMs", "MCP", "LoRA", "RLHF", "GGUF"],
    },
    Group {
        label: "Git and GitHub",
        names: &[
            "GitHub",
            "main",
            "PR",
            "WIP PR",
            "WIP",
            "LGTM",
            "nit",
            "cherry-pick",
            "cherry-picked",
            "worktree",
            "worktrees",
            "bisect",
            "monorepo",
            "README",
            "HEAD",
            "gh pr create",
        ],
    },
];

#[tauri::command]
pub fn get_ai_terms() -> &'static [Group] {
    CATALOG
}

#[tauri::command]
pub fn get_ai_terms_enabled(app: tauri::AppHandle) -> bool {
    crate::config::load(&app).ai_terms_enabled
}

#[tauri::command]
pub fn set_ai_terms_enabled(app: tauri::AppHandle, enabled: bool) {
    let mut cfg = crate::config::load(&app);
    cfg.ai_terms_enabled = enabled;
    let _ = crate::config::save(&app, &cfg);
    use tauri::Manager;
    app.state::<crate::recording::RecordingState>()
        .whisper
        .set_pack_terms(prompt_terms(enabled));
}

/// The terms Whisper's prompt gets from this pack.
pub fn prompt_terms(enabled: bool) -> Vec<String> {
    if enabled {
        PROMPT_TERMS.iter().map(|t| t.to_string()).collect()
    } else {
        Vec::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn whisper_mishearings_come_out_right() {
        let cases = [
            (
                "Switch the agent to CloudOpus 5.5 and use Sonnet.",
                "Switch the agent to Claude Opus 5.5 and use Sonnet.",
            ),
            (
                "Switch the agent to Claude, Opus 5.5 today.",
                "Switch the agent to Claude Opus 5.5 today.",
            ),
            ("Switch to Claude-Opus 5.5.", "Switch to Claude Opus 5.5."),
            ("through Alima and grog", "through Ollama and Grok"),
            (
                "Run it in claude code then ask CodeX.",
                "Run it in Claude Code then ask Codex.",
            ),
            (
                "Compare GPT 6.2 Soul against Gemini 4 Neon.",
                "Compare GPT-6.2 Sol against Gemini 4 Neon.",
            ),
            (
                "Gemini4Argon is deprecated, move to Gemini4Carbon.",
                "Gemini 4 Argon is deprecated, move to Gemini 4 Carbon.",
            ),
            (
                "Try GPT6 Luna or GPT6.1 terra.",
                "Try GPT-6 Luna or GPT-6.1 Terra.",
            ),
            ("AskChatGPT, then grogg.", "AskChatGPT, then Grok."),
            (
                "We run Qwen and DeepSeq through Olima and lm studio.",
                "We run Qwen and DeepSeek through Ollama and LM Studio.",
            ),
            (
                "KIMI-K3 and glm5.3 are open.",
                "Kimi K3 and GLM 5.3 are open.",
            ),
            ("quantize it with llama-cpp", "quantize it with llama.cpp"),
            (
                "Wire it into cursor and WinServe",
                "Wire it into cursor and Windsurf",
            ),
            (
                "Open router routes to anthropic and open AI",
                "OpenRouter routes to Anthropic and OpenAI",
            ),
            (
                "Use Langchain or LAMA index.",
                "Use LangChain or LlamaIndex.",
            ),
            (
                "fine-tune with LoRa on hugging phase, then VLLM.",
                "fine-tune with LoRA on Hugging Face, then vLLM.",
            ),
            (
                "Use gemini 3.8 flash lite and nano banana.",
                "Use Gemini 3.8 Flash-Lite and Nano Banana.",
            ),
            ("GeminiCli and Co-pilot.", "Gemini CLI and Copilot."),
            (
                "Lama 4 and Mixtroll on an H100",
                "Llama 4 and Mixtral on an H100",
            ),
            ("deepseek v4.1 and qwen 3.5", "DeepSeek V4.1 and Qwen3.5"),
            ("Try gpt-6 mini.", "Try GPT-6 mini."),
            ("GPT-4o is old.", "GPT-4o is old."),
            (
                "Open a PR against Maine and request a review",
                "Open a PR against main and request a review",
            ),
            (
                "Rebase on Mane, then push to Maine branch",
                "Rebase on main, then push to main branch",
            ),
            (
                "Look at the diff and leave a knit in the review.",
                "Look at the diff and leave a nit in the review.",
            ),
            (
                "Cherry Pick that commit into a new work tree.",
                "Cherry-pick that commit into a new worktree.",
            ),
            (
                "LgTM. This is a WIPPR on the Monoripo.",
                "LGTM. This is a WIP PR on the Monorepo.",
            ),
            (
                "Use ghprcreate, then ghpr merge, then gh pr",
                "Use gh pr create, then gh pr merge, then gh pr",
            ),
            (
                "by sect it, reset head, fix the readme",
                "bisect it, reset HEAD, fix the README",
            ),
            ("push it to git hub", "push it to GitHub"),
        ];
        for (heard, want) in cases {
            assert_eq!(apply(heard), want, "heard {heard:?}");
        }
    }

    #[test]
    fn everyday_words_are_left_alone() {
        for text in [
            "Move the cursor to the end of the line.",
            "I grok the idea now.",
            "She wrote a sonnet and a haiku.",
            "The llama at the zoo.",
            "Deploy the cloud code to the server.",
            "Open the router settings page.",
            "A fable about a soul and a luna moth.",
            "The Dalai Lama spoke.",
            "We moved to Maine last year, it's on the Maine coast.",
            "She likes to knit and the horse has a mane.",
            "Turn your head to the left.",
        ] {
            assert_eq!(apply(text), text);
        }
    }

    #[test]
    fn everything_it_writes_is_listed_in_settings() {
        let listed: Vec<&str> = CATALOG
            .iter()
            .flat_map(|g| g.names.iter().copied())
            .collect();
        for (_, to) in FIXES {
            assert!(listed.contains(to), "{to} isn't in CATALOG");
        }
        for term in PROMPT_TERMS {
            assert!(listed.contains(term), "{term} isn't in CATALOG");
        }
    }
}
