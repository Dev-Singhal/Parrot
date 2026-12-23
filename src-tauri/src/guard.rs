//! Rules that keep AI cleanup honest, found by the cleanup eval (evals/cleanup.jsonl).
//!
//! * `strip_fillers`: removes "um", "uh", "hmm"… before and after the AI, so they never
//!   reach the page even when the model keeps them.
//! * `meaning_kept`: rejects a cleanup that invents numbers or drops AM/PM. The model
//!   once turned "twenty five thousand dollars" into "$250,000" and "four thirty" into
//!   "3:40"; a wrong amount is far worse than a leftover "um", so Parrot falls back to
//!   what you said.

use std::collections::HashSet;

const FILLERS: &[&str] = &["um", "umm", "ummm", "uh", "uhh", "uhm", "hmm", "hmmm", "hm", "er", "erm", "mm"];

fn bare(w: &str) -> String {
    w.chars().filter(|c| c.is_alphanumeric() || *c == '\'').flat_map(|c| c.to_lowercase()).collect()
}

/// Removes filler sounds anywhere, and "you know" at the very start.
pub fn strip_fillers(text: &str) -> String {
    let started_upper = text.trim_start().chars().next().is_some_and(char::is_uppercase);
    let words: Vec<&str> = text.split_whitespace().collect();
    let mut out: Vec<String> = Vec::with_capacity(words.len());
    let mut i = 0;
    // "You know, …" / "you know …" opening a sentence.
    if words.len() > 3 && bare(words[0]) == "you" && bare(words[1]) == "know" {
        i = 2;
    }
    while i < words.len() {
        let w = words[i];
        if FILLERS.contains(&bare(w).as_str()) {
            // Keep sentence-ending punctuation the filler carried ("…done, um.").
            let end: String = w.chars().rev().take_while(|c| matches!(c, '.' | '?' | '!')).collect();
            if !end.is_empty() {
                if let Some(prev) = out.last_mut() {
                    let trimmed = prev.trim_end_matches(',').to_string();
                    *prev = trimmed + &end.chars().rev().collect::<String>();
                }
            }
            i += 1;
            continue;
        }
        out.push(w.to_string());
        i += 1;
    }
    let mut s = out.join(" ");
    // "Okay, , let's" → "Okay, let's"; a leading comma left behind.
    while s.contains(", ,") {
        s = s.replace(", ,", ",");
    }
    let s = s.trim_start_matches([',', ' ']).to_string();
    if started_upper {
        let mut c = s.chars();
        if let Some(f) = c.next() {
            return f.to_uppercase().collect::<String>() + c.as_str();
        }
    }
    s
}

fn unit(w: &str) -> Option<u64> {
    Some(match w {
        "zero" | "oh" => 0, "one" | "a" | "an" => 1, "two" => 2, "three" => 3, "four" => 4, "five" => 5,
        "six" => 6, "seven" => 7, "eight" => 8, "nine" => 9, "ten" => 10, "eleven" => 11,
        "twelve" => 12, "thirteen" => 13, "fourteen" => 14, "fifteen" => 15, "sixteen" => 16,
        "seventeen" => 17, "eighteen" => 18, "nineteen" => 19, "twenty" => 20, "thirty" => 30,
        "forty" => 40, "fifty" => 50, "sixty" => 60, "seventy" => 70, "eighty" => 80, "ninety" => 90,
        "first" => 1, "second" => 2, "third" => 3, "fourth" => 4, "fifth" => 5, "sixth" => 6,
        "seventh" => 7, "eighth" => 8, "ninth" => 9, "tenth" => 10, "half" => 30, "quarter" => 15,
        "dozen" => 12,
        _ => return None,
    })
}

fn scale(w: &str) -> Option<u64> {
    Some(match w {
        "hundred" => 100,
        "thousand" => 1_000,
        "lakh" | "lakhs" | "lac" => 100_000,
        "million" => 1_000_000,
        "crore" | "crores" => 10_000_000,
        "billion" => 1_000_000_000,
        _ => return None,
    })
}

fn is_number_word(w: &str) -> bool {
    unit(w).is_some() || scale(w).is_some() || w == "and"
}

/// Value of a run of number words: "twenty five thousand" → 25000.
fn value(words: &[&str]) -> Option<u64> {
    let (mut total, mut current) = (0u64, 0u64);
    let mut any = false;
    for w in words {
        if *w == "and" {
            continue;
        }
        if let Some(u) = unit(w) {
            current = current.checked_add(u)?;
            any = true;
        } else if let Some(s) = scale(w) {
            let c = if current == 0 { 1 } else { current };
            if s == 100 {
                current = c.checked_mul(100)?;
            } else {
                total = total.checked_add(c.checked_mul(s)?)?;
                current = 0;
            }
            any = true;
        } else {
            return None;
        }
    }
    any.then_some(total + current)
}

/// Every number the speaker could have meant: digits as written, plus the value of every
/// run of number words ("twenty five thousand" gives 20, 5, 25, 1000, 5000, 25000, …).
fn numbers_said(raw: &str) -> HashSet<u64> {
    let mut set: HashSet<u64> = HashSet::from([0]);
    let lowered: Vec<String> = raw.split_whitespace().map(bare).collect();
    for w in raw.split_whitespace() {
        for part in w.split(|c: char| !c.is_ascii_digit()).filter(|p| !p.is_empty()) {
            if let Ok(n) = part.parse() {
                set.insert(n);
            }
        }
    }
    // Digits written with grouping or decimals ("25,000", "7.30").
    for w in raw.split_whitespace() {
        let digits: String = w.chars().filter(|c| c.is_ascii_digit()).collect();
        if let Ok(n) = digits.parse() {
            set.insert(n);
        }
    }
    let words: Vec<&str> = lowered.iter().map(String::as_str).collect();
    for start in 0..words.len() {
        if !is_number_word(words[start]) || words[start] == "and" {
            continue;
        }
        for end in start + 1..=(start + 8).min(words.len()) {
            if !is_number_word(words[end - 1]) {
                break;
            }
            if let Some(v) = value(&words[start..end]) {
                set.insert(v);
            }
        }
    }
    set
}

/// Numbers written in `out` ("$25,000" → 25000, "4:30" → 4 and 30).
fn numbers_written(out: &str) -> Vec<u64> {
    let mut found = Vec::new();
    for w in out.split_whitespace() {
        // Remove thousands separators between digits, then split at ":" / "." / "-".
        let chars: Vec<char> = w.chars().collect();
        let mut cleaned = String::new();
        for (i, c) in chars.iter().enumerate() {
            let between_digits = i > 0 && i + 1 < chars.len() && chars[i - 1].is_ascii_digit() && chars[i + 1].is_ascii_digit();
            if *c == ',' && between_digits {
                continue;
            }
            cleaned.push(*c);
        }
        for part in cleaned.split(|c: char| !c.is_ascii_digit()).filter(|p| !p.is_empty()) {
            if let Ok(n) = part.parse() {
                found.push(n);
            }
        }
    }
    found
}

/// AM/PM said right after a number ("six am", "7.30 p.m.", "6am").
fn says_ampm(text: &str) -> bool {
    let words: Vec<String> = text.split_whitespace().map(|w| w.to_lowercase()).collect();
    words.iter().enumerate().any(|(i, w)| {
        let b: String = w.chars().filter(|c| c.is_alphanumeric()).collect();
        let attached = (b.ends_with("am") || b.ends_with("pm")) && b.len() > 2 && b[..b.len() - 2].chars().all(|c| c.is_ascii_digit());
        let separate = matches!(b.as_str(), "am" | "pm")
            && i > 0
            && {
                let prev = bare(&words[i - 1]);
                prev.chars().next().is_some_and(|c| c.is_ascii_digit()) || unit(&prev).is_some()
            };
        attached || separate
    })
}

/// Checks the cleaned text didn't change what was said in ways that matter.
pub fn meaning_kept(raw: &str, out: &str) -> Result<(), String> {
    let said = numbers_said(raw);
    for n in numbers_written(out) {
        if !said.contains(&n) {
            return Err(format!("cleanup wrote the number {n}, which wasn't said"));
        }
    }
    if says_ampm(raw) && !says_ampm(out) {
        return Err("cleanup dropped AM/PM".into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fillers() {
        assert_eq!(strip_fillers("Uh, can you send me the file?"), "Can you send me the file?");
        assert_eq!(strip_fillers("Hmm, okay, let's do that."), "Okay, let's do that.");
        assert_eq!(strip_fillers("You know the onboarding flow is um kind of confusing."), "The onboarding flow is kind of confusing.");
        assert_eq!(strip_fillers("um so I think we should uh ship it on Monday"), "so I think we should ship it on Monday");
        assert_eq!(strip_fillers("The design is done, um."), "The design is done.");
        assert_eq!(strip_fillers("Do you know the answer?"), "Do you know the answer?");
        assert_eq!(strip_fillers("I summed it up"), "I summed it up");
    }

    // Real mistakes from the first cleanup eval run.
    #[test]
    fn rejects_changed_numbers() {
        assert!(meaning_kept("the budget is twenty five thousand dollars", "The budget is $250,000.").is_err());
        assert!(meaning_kept("I'll call you at three no four thirty", "I'll call you at 3:40.").is_err());
        assert!(meaning_kept("wake me up at six am", "Wake me up at 6:00.").is_err());
    }

    #[test]
    fn accepts_faithful_cleanups() {
        for (raw, out) in [
            ("the budget is twenty five thousand dollars", "The budget is $25,000."),
            ("I'll call you at three no four thirty", "I'll call you at 4:30."),
            ("wake me up at six am", "Wake me up at 6 AM."),
            ("we have one hundred and twenty users", "We have 120 users."),
            ("let's meet at five no wait six", "Let's meet at 6."),
            ("the population is about 1500000", "The population is about 1,500,000."),
            ("the call is at 7.30 p.m.", "The call is at 7:30 PM."),
            ("I need 2500 dollars by Friday", "I need $2,500 by Friday."),
            ("book a table for four actually make it six people", "Book a table for six people."),
            ("I am going home", "I'm going home."),
            ("it costs two lakh rupees", "It costs 2,00,000 rupees."),
            ("order a dozen chargers", "Order 12 chargers."),
        ] {
            assert!(meaning_kept(raw, out).is_ok(), "{raw:?} → {out:?}: {:?}", meaning_kept(raw, out));
        }
    }
}
