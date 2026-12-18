//! Personal word library.
//!
//! Each entry is a word or name you use (e.g. "Rive", "Tokenly", "Singhal"), plus
//! optional spellings Parrot tends to mishear it as ("Rife", "Drive").
//! - Before recognition, the words are given to the speech model as a hint, so it is
//!   more likely to hear them.
//! - After recognition, any mishearing listed for a word, and any wrong capitalisation
//!   of the word itself, is replaced with your spelling.

use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct WordEntry {
    pub word: String,
    #[serde(default)]
    pub heard_as: Vec<String>,
}

/// Keeps the hint short: Whisper only reads about 220 tokens of prompt.
const MAX_HINT_CHARS: usize = 500;

/// "Rive, Tokenly, Singhal." — appended to the speech model's example sentence.
pub fn prompt_hint(words: &[WordEntry]) -> String {
    let mut out = String::new();
    for w in words {
        let word = w.word.trim();
        if word.is_empty() {
            continue;
        }
        if out.len() + word.len() + 2 > MAX_HINT_CHARS {
            break;
        }
        if !out.is_empty() {
            out.push_str(", ");
        }
        out.push_str(word);
    }
    if out.is_empty() {
        out
    } else {
        format!("{out}.")
    }
}

/// Replaces mishearings and wrong capitalisations with the library's spelling.
pub fn apply(text: &str, words: &[WordEntry]) -> String {
    if words.is_empty() || text.is_empty() {
        return text.to_string();
    }
    // (phrase to find, as lowercase word list) → replacement
    let mut rules: Vec<(Vec<String>, &str)> = Vec::new();
    for w in words {
        let word = w.word.trim();
        if word.is_empty() {
            continue;
        }
        let mut variants: Vec<&str> = vec![word];
        variants.extend(w.heard_as.iter().map(|s| s.trim()).filter(|s| !s.is_empty()));
        for v in variants {
            let key: Vec<String> = v.split_whitespace().map(norm).filter(|s| !s.is_empty()).collect();
            if !key.is_empty() {
                rules.push((key, word));
            }
        }
    }
    // Longest phrases first so "dev singhal" wins over "dev".
    rules.sort_by(|a, b| b.0.len().cmp(&a.0.len()));

    let tokens: Vec<&str> = text.split(' ').collect();
    let mut out: Vec<String> = Vec::with_capacity(tokens.len());
    let mut i = 0;
    'outer: while i < tokens.len() {
        for (key, replacement) in &rules {
            let n = key.len();
            if i + n > tokens.len() {
                continue;
            }
            if (0..n).all(|k| norm(tokens[i + k]) == key[k]) {
                // Keep punctuation from around the matched words: "(rife," → "(Rive,"
                let first = tokens[i];
                let last = tokens[i + n - 1];
                let lead: String = first.chars().take_while(|c| !c.is_alphanumeric()).collect();
                let trail: String = {
                    let t: Vec<char> = last.chars().rev().take_while(|c| !c.is_alphanumeric()).collect();
                    t.into_iter().rev().collect()
                };
                // Keep a possessive "'s" the speech model attached: "rife's" → "Rive's"
                let core_last = last.trim_end_matches(|c: char| !c.is_alphanumeric());
                let possessive = if core_last.to_lowercase().ends_with("'s") && !key[n - 1].ends_with("'s") { "'s" } else { "" };
                out.push(format!("{lead}{replacement}{possessive}{trail}"));
                i += n;
                continue 'outer;
            }
        }
        out.push(tokens[i].to_string());
        i += 1;
    }
    out.join(" ")
}

/// Lowercase, punctuation trimmed from both ends, possessive 's removed.
fn norm(s: &str) -> String {
    let t = s.trim_matches(|c: char| !c.is_alphanumeric()).to_lowercase();
    t.strip_suffix("'s").map(|x| x.to_string()).unwrap_or(t)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lib() -> Vec<WordEntry> {
        vec![
            WordEntry { word: "Rive".into(), heard_as: vec!["Rife".into(), "Drive".into()] },
            WordEntry { word: "Tokenly".into(), heard_as: vec!["token lee".into()] },
            WordEntry { word: "Singhal".into(), heard_as: vec!["single".into()] },
            WordEntry { word: "devsinghal2301@gmail.com".into(), heard_as: vec!["devsingle2301@gmail.com".into()] },
        ]
    }

    #[test]
    fn fixes() {
        let w = lib();
        let cases = [
            ("I am building a game in Rife.", "I am building a game in Rive."),
            ("Export the drive animation", "Export the Rive animation"),
            ("My plugin token lee is live", "My plugin Tokenly is live"),
            ("tokenly works", "Tokenly works"),
            ("Dev single here", "Dev Singhal here"),
            ("Mail devsingle2301@gmail.com today", "Mail devsinghal2301@gmail.com today"),
            ("Rife's motion editor", "Rive's motion editor"),
            ("A normal sentence.", "A normal sentence."),
        ];
        for (inp, want) in cases {
            assert_eq!(apply(inp, &w), want, "input: {inp}");
        }
    }

    #[test]
    fn hint() {
        assert_eq!(prompt_hint(&lib()), "Rive, Tokenly, Singhal, devsinghal2301@gmail.com.");
        assert_eq!(prompt_hint(&[]), "");
    }
}
