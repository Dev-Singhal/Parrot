//! Snippets: say a short phrase, paste a saved block of text.
//!
//! A trigger like "design cover letter for {company}" matches a whole dictation such as
//! "Design cover letter for Spyne." and pastes the saved text with every `{company}`
//! replaced by "Spyne". Only a dictation that is *just* the phrase triggers a snippet,
//! so the phrase inside a normal sentence never fires one by accident.

use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct Snippet {
    /// What you say, e.g. "design cover letter for {company}".
    pub trigger: String,
    /// What gets pasted, e.g. "Dear {company} team, …".
    pub text: String,
}

#[derive(Debug, PartialEq)]
enum Part {
    Word(String),
    Blank(String),
}

/// Words Whisper may add around a command, which shouldn't stop it matching.
const LEAD: &[&str] = &["um", "uh", "okay", "ok", "so", "paste", "insert", "type", "parrot"];

/// Lowercase letters and digits only, for comparing words.
fn norm(w: &str) -> String {
    w.chars().filter(|c| c.is_alphanumeric()).flat_map(|c| c.to_lowercase()).collect()
}

/// Splits a trigger into words and `{blanks}`.
fn parse(trigger: &str) -> Vec<Part> {
    let mut parts = Vec::new();
    for raw in trigger.split_whitespace() {
        let t = raw.trim_matches(|c: char| !c.is_alphanumeric() && c != '{' && c != '}');
        if let (Some(start), Some(end)) = (t.find('{'), t.rfind('}')) {
            if end > start + 1 {
                parts.push(Part::Blank(t[start + 1..end].trim().to_lowercase()));
                continue;
            }
        }
        let n = norm(t);
        if !n.is_empty() {
            parts.push(Part::Word(n));
        }
    }
    parts
}

/// Names of the blanks in a trigger, in order.
pub fn blanks(trigger: &str) -> Vec<String> {
    parse(trigger)
        .into_iter()
        .filter_map(|p| if let Part::Blank(b) = p { Some(b) } else { None })
        .collect()
}

/// Number of plain words in a trigger (blanks not counted).
pub fn word_count(trigger: &str) -> usize {
    parse(trigger).iter().filter(|p| matches!(p, Part::Word(_))).count()
}

fn edit_distance(a: &str, b: &str) -> usize {
    let a: Vec<char> = a.chars().collect();
    let b: Vec<char> = b.chars().collect();
    let mut prev: Vec<usize> = (0..=b.len()).collect();
    for i in 1..=a.len() {
        let mut cur = vec![i; b.len() + 1];
        for j in 1..=b.len() {
            let cost = if a[i - 1] == b[j - 1] { 0 } else { 1 };
            cur[j] = (prev[j] + 1).min(cur[j - 1] + 1).min(prev[j - 1] + cost);
        }
        prev = cur;
    }
    prev[b.len()]
}

/// Close enough to count as the same word: "letter"/"letters", "aplication"/"application".
fn same_word(heard: &str, want: &str) -> bool {
    if heard == want {
        return true;
    }
    let trim = |s: &str| s.strip_suffix('s').map(str::to_string).unwrap_or_else(|| s.to_string());
    if trim(heard) == trim(want) {
        return true;
    }
    let allowed = match want.chars().count() {
        0..=3 => 0,
        4..=7 => 1,
        _ => 2,
    };
    edit_distance(heard, want) <= allowed
}

/// Tries to match `words` (as spoken, original spelling) against `parts`.
/// Returns the text captured for each blank.
fn match_parts(parts: &[Part], words: &[(String, String)]) -> Option<Vec<(String, String)>> {
    fn go(parts: &[Part], words: &[(String, String)], out: &mut Vec<(String, String)>) -> bool {
        match parts.first() {
            None => words.is_empty(),
            Some(Part::Word(w)) => match words.first() {
                Some((_, n)) if same_word(n, w) => go(&parts[1..], &words[1..], out),
                _ => false,
            },
            Some(Part::Blank(name)) => {
                // A blank takes 1–8 words; at the end it takes everything left.
                let max = if parts.len() == 1 { words.len() } else { words.len().min(8) };
                for take in 1..=max {
                    let value = words[..take].iter().map(|(o, _)| o.as_str()).collect::<Vec<_>>().join(" ");
                    out.push((name.clone(), value));
                    if go(&parts[1..], &words[take..], out) {
                        return true;
                    }
                    out.pop();
                }
                false
            }
        }
    }
    let mut out = Vec::new();
    go(parts, words, &mut out).then_some(out)
}

/// If the whole dictation is one of the snippet phrases, returns that snippet's text
/// with its blanks filled in.
pub fn find(dictation: &str, snippets: &[Snippet]) -> Option<(String, String)> {
    // (original word without punctuation at its edges, normalised word)
    let mut words: Vec<(String, String)> = dictation
        .split_whitespace()
        .map(|w| {
            let o = w.trim_matches(|c: char| !c.is_alphanumeric() && c != '&' && c != '+').to_string();
            let n = norm(&o);
            (o, n)
        })
        .filter(|(_, n)| !n.is_empty())
        .collect();
    while words.first().is_some_and(|(_, n)| LEAD.contains(&n.as_str())) && words.len() > 1 {
        words.remove(0);
    }
    if words.is_empty() {
        return None;
    }
    for s in snippets {
        let parts = parse(&s.trigger);
        if parts.iter().filter(|p| matches!(p, Part::Word(_))).count() < 2 {
            continue;
        }
        if let Some(values) = match_parts(&parts, &words) {
            let mut text = s.text.clone();
            for (name, value) in values {
                // Replace {name} in any capitalisation the user typed it in.
                let mut out = String::new();
                let mut rest = text.as_str();
                while let Some(i) = rest.find('{') {
                    out.push_str(&rest[..i]);
                    let after = &rest[i + 1..];
                    match after.find('}') {
                        Some(j) if after[..j].trim().to_lowercase() == name => {
                            out.push_str(&value);
                            rest = &after[j + 1..];
                        }
                        _ => {
                            out.push('{');
                            rest = after;
                        }
                    }
                }
                out.push_str(rest);
                text = out;
            }
            return Some((s.trigger.clone(), text));
        }
    }
    None
}

/// Words from every trigger, to help Whisper hear the phrases correctly.
pub fn prompt_words(snippets: &[Snippet]) -> String {
    let mut out: Vec<String> = Vec::new();
    for s in snippets {
        let words: Vec<String> = s
            .trigger
            .split_whitespace()
            .filter(|w| !w.contains('{'))
            .map(|w| w.to_string())
            .collect();
        if !words.is_empty() {
            out.push(words.join(" "));
        }
    }
    let mut hint = out.join(", ");
    hint.truncate(300);
    hint
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sn(t: &str, x: &str) -> Snippet {
        Snippet { trigger: t.into(), text: x.into() }
    }

    #[test]
    fn plain_phrase() {
        let s = [sn("design application cover letter", "Dear team,\nI'm Dev.")];
        assert_eq!(find("Design application cover letter.", &s).unwrap().1, "Dear team,\nI'm Dev.");
        assert_eq!(find("design application cover letters", &s).unwrap().1, "Dear team,\nI'm Dev.");
        assert_eq!(find("Um, design aplication cover letter", &s).unwrap().1, "Dear team,\nI'm Dev.");
    }

    #[test]
    fn not_inside_a_sentence() {
        let s = [sn("design application cover letter", "X")];
        assert!(find("I need to write a design application cover letter tonight", &s).is_none());
        assert!(find("design application", &s).is_none());
    }

    #[test]
    fn fills_blanks() {
        let s = [sn("design cover letter for {company}", "Dear {Company} team, I'd love to join {company}.")];
        let (_, t) = find("Design cover letter for Spyne.", &s).unwrap();
        assert_eq!(t, "Dear Spyne team, I'd love to join Spyne.");
        let (_, t) = find("design cover letter for Bloq Quantum", &s).unwrap();
        assert_eq!(t, "Dear Bloq Quantum team, I'd love to join Bloq Quantum.");
    }

    #[test]
    fn blank_in_the_middle() {
        let s = [sn("intro email to {name} about {topic}", "Hi {name}, quick note about {topic}.")];
        let (_, t) = find("Intro email to Priya about the Oolka redesign.", &s).unwrap();
        assert_eq!(t, "Hi Priya, quick note about the Oolka redesign.");
    }

    #[test]
    fn blanks_listed() {
        assert_eq!(blanks("a {x} b {Y}"), vec!["x".to_string(), "y".to_string()]);
        assert_eq!(word_count("cover letter for {company}"), 3);
    }
}
