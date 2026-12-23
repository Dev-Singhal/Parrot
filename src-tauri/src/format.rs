//! Small, predictable text fixes applied after recognition (and after AI cleanup).

/// All fixes, in order.
pub fn apply(text: &str) -> String {
    fix_times(&join_clock_times(&group_numbers(&dollars(text))))
}

/// "2500 dollars" → "$2500" (grouping then makes it "$2,500").
pub fn dollars(text: &str) -> String {
    let words: Vec<&str> = text.split(' ').collect();
    let mut out: Vec<String> = Vec::with_capacity(words.len());
    let mut i = 0;
    while i < words.len() {
        let w = words[i];
        let is_amount = !w.is_empty() && w.chars().all(|c| c.is_ascii_digit() || c == ',' || c == '.') && w.chars().next().is_some_and(|c| c.is_ascii_digit());
        if is_amount && i + 1 < words.len() {
            let (core, tail) = split_trailing_punct(words[i + 1]);
            if matches!(core.to_lowercase().as_str(), "dollar" | "dollars") {
                out.push(format!("${}{tail}", w.replace(',', "")));
                i += 2;
                continue;
            }
        }
        out.push(w.to_string());
        i += 1;
    }
    out.join(" ")
}

/// "at 10 30" / "10 30 tomorrow morning" / "9 15 pm" → "10:30", "9:15 pm".
/// Only where it's clearly a clock time, so "order 3 30" stays as it is.
pub fn join_clock_times(text: &str) -> String {
    const BEFORE: &[&str] = &["at", "by", "around", "till", "until", "from", "before", "after"];
    const AFTER: &[&str] = &["am", "pm", "a.m.", "p.m.", "a.m", "p.m", "morning", "evening", "night", "tonight", "tomorrow", "today", "o'clock"];
    let words: Vec<&str> = text.split(' ').collect();
    let mut out: Vec<String> = Vec::with_capacity(words.len());
    let mut i = 0;
    while i < words.len() {
        let hour_ok = |w: &str| matches!(w.parse::<u32>(), Ok(1..=12)) && w.len() <= 2;
        if i + 1 < words.len() && hour_ok(words[i]) {
            let (min, tail) = split_trailing_punct(words[i + 1]);
            let min_ok = min.len() == 2 && matches!(min.parse::<u32>(), Ok(0..=59));
            let before = i > 0 && BEFORE.contains(&words[i - 1].to_lowercase().as_str());
            let after = tail.is_empty() && i + 2 < words.len() && AFTER.contains(&split_trailing_punct(words[i + 2]).0.to_lowercase().as_str());
            if min_ok && (before || after) {
                out.push(format!("{}:{min}{tail}", words[i]));
                i += 2;
                continue;
            }
        }
        out.push(words[i].to_string());
        i += 1;
    }
    out.join(" ")
}

/// Adds thousands separators:
/// - money: "$2500" → "$2,500", "₹150000" → "₹1,50,000" (Indian grouping for rupees)
/// - plain numbers with 5+ digits: "25000" → "25,000" (4-digit numbers are left
///   alone so years like 2026 don't become "2,026")
pub fn group_numbers(text: &str) -> String {
    text.split(' ')
        .map(|w| {
            // Split into prefix (currency), digits, and the rest ("2500." / "2500.75,").
            let (prefix, rest) = split_currency(w);
            let digits_len = rest.chars().take_while(|c| c.is_ascii_digit()).count();
            if digits_len == 0 {
                return w.to_string();
            }
            let (digits, tail) = rest.split_at(digits_len);
            // Leave things like "2500x", "3500mAh", or already-grouped "2,500" alone.
            if tail.starts_with(|c: char| c.is_alphanumeric() || c == ',' && tail[1..].starts_with(|d: char| d.is_ascii_digit())) {
                return w.to_string();
            }
            let money = !prefix.is_empty();
            if (money && digits_len >= 4) || digits_len >= 5 {
                let indian = prefix == "₹" || prefix.eq_ignore_ascii_case("rs") || prefix.eq_ignore_ascii_case("rs.");
                format!("{prefix}{}{tail}", if indian { group_indian(digits) } else { group_western(digits) })
            } else {
                w.to_string()
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

fn split_currency(w: &str) -> (&str, &str) {
    for p in ["$", "€", "£", "₹", "Rs.", "Rs", "rs.", "rs"] {
        if let Some(rest) = w.strip_prefix(p) {
            if rest.starts_with(|c: char| c.is_ascii_digit()) {
                return (p, rest);
            }
        }
    }
    ("", w)
}

fn group_western(d: &str) -> String {
    let mut out = String::new();
    for (i, c) in d.chars().enumerate() {
        if i > 0 && (d.len() - i) % 3 == 0 {
            out.push(',');
        }
        out.push(c);
    }
    out
}

fn group_indian(d: &str) -> String {
    if d.len() <= 3 {
        return d.to_string();
    }
    let (head, last3) = d.split_at(d.len() - 3);
    let mut out = String::new();
    for (i, c) in head.chars().enumerate() {
        if i > 0 && (head.len() - i) % 2 == 0 {
            out.push(',');
        }
        out.push(c);
    }
    format!("{out},{last3}")
}

/// "7 am" / "7am" / "7:30 p.m." → "7 AM" / "7 AM" / "7:30 PM"
pub fn fix_times(text: &str) -> String {
    let words: Vec<&str> = text.split(' ').collect();
    let mut out: Vec<String> = Vec::with_capacity(words.len());
    for (i, w) in words.iter().enumerate() {
        let (core, tail) = split_trailing_punct(w);
        // "7am", "7:30pm"
        if let Some((num, ampm)) = split_attached(core) {
            out.push(format!("{num} {ampm}{tail}"));
            continue;
        }
        // "am" right after a time like "7" or "7:30"
        if let Some(ampm) = as_ampm(core) {
            let prev_is_time = i > 0 && out.last().map(|p| is_time(p)).unwrap_or(false);
            if prev_is_time {
                // "7.30 pm" → "7:30 PM"
                if let Some(prev) = out.last_mut() {
                    if prev.contains('.') && !prev.contains(':') {
                        *prev = prev.replacen('.', ":", 1);
                    }
                }
                // "p.m." swallowed its dot; if that dot also ended the sentence, keep one.
                let ends_sentence = i + 1 == words.len()
                    || words[i + 1].chars().next().map(|c| c.is_uppercase()).unwrap_or(false);
                let tail = if core.ends_with('.') && tail.is_empty() && ends_sentence { "." } else { tail };
                out.push(format!("{ampm}{tail}"));
                continue;
            }
        }
        out.push((*w).to_string());
    }
    out.join(" ")
}

fn split_trailing_punct(w: &str) -> (&str, &str) {
    let end = w
        .char_indices()
        .rev()
        .find(|(_, c)| c.is_alphanumeric())
        .map(|(i, c)| i + c.len_utf8())
        .unwrap_or(0);
    // Keep the dots of "a.m." / "p.m." inside the core.
    let mut core_end = end;
    if w[end..].starts_with('.') {
        let candidate = &w[..end + 1];
        if as_ampm(candidate).is_some() || split_attached(candidate).is_some() {
            core_end = end + 1;
        }
    }
    (&w[..core_end], &w[core_end..])
}

fn as_ampm(s: &str) -> Option<&'static str> {
    match s.to_lowercase().as_str() {
        "am" | "a.m." | "a.m" => Some("AM"),
        "pm" | "p.m." | "p.m" => Some("PM"),
        _ => None,
    }
}

fn is_time(s: &str) -> bool {
    let s = s.trim_end_matches(|c: char| !c.is_ascii_digit());
    if s.is_empty() || s.len() > 5 {
        return false;
    }
    let mut parts = s.split(|c| c == ':' || c == '.');
    let h = parts.next().unwrap_or("");
    let m = parts.next();
    let h_ok = !h.is_empty() && h.len() <= 2 && h.chars().all(|c| c.is_ascii_digit());
    let m_ok = m.map(|m| m.len() == 2 && m.chars().all(|c| c.is_ascii_digit())).unwrap_or(true);
    h_ok && m_ok && parts.next().is_none()
}

fn split_attached(s: &str) -> Option<(String, &'static str)> {
    let lower = s.to_lowercase();
    for suffix in ["a.m.", "p.m.", "a.m", "p.m", "am", "pm"] {
        if lower.ends_with(suffix) && lower.len() > suffix.len() {
            let num = &s[..s.len() - suffix.len()];
            if is_time(num) && num.chars().last().map(|c| c.is_ascii_digit()).unwrap_or(false) {
                return Some((num.replacen('.', ":", 1), as_ampm(suffix).unwrap()));
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::{apply, fix_times, group_numbers};

    // Formatting gaps found by the cleanup eval.
    #[test]
    fn eval_fixes() {
        assert_eq!(apply("I need 2500 dollars by Friday."), "I need $2,500 by Friday.");
        assert_eq!(apply("it's 25 dollars"), "it's $25");
        assert_eq!(apply("Let's do 10 30 tomorrow morning."), "Let's do 10:30 tomorrow morning.");
        assert_eq!(apply("meet at 4 30."), "meet at 4:30.");
        assert_eq!(apply("the flight is at 9 15 pm"), "the flight is at 9:15 PM");
        assert_eq!(apply("order 3 30 chargers"), "order 3 30 chargers");
        assert_eq!(apply("The call is at 7.30 p.m."), "The call is at 7:30 PM.");
    }

    #[test]
    fn numbers() {
        assert_eq!(group_numbers("I need $2500 by Friday."), "I need $2,500 by Friday.");
        assert_eq!(group_numbers("Pay ₹150000 today"), "Pay ₹1,50,000 today");
        assert_eq!(group_numbers("about 25000 users, in 2026."), "about 25,000 users, in 2026.");
        assert_eq!(group_numbers("$1250000.50"), "$1,250,000.50");
        assert_eq!(group_numbers("already $2,500"), "already $2,500");
        assert_eq!(group_numbers("a 5000mAh battery"), "a 5000mAh battery");
        assert_eq!(group_numbers("room 404"), "room 404");
    }
    #[test]
    fn times() {
        assert_eq!(fix_times("Meet at 7 am tomorrow."), "Meet at 7 AM tomorrow.");
        assert_eq!(fix_times("Call me at 7:30 p.m."), "Call me at 7:30 PM.");
        assert_eq!(fix_times("from 9am to 5pm, okay?"), "from 9 AM to 5 PM, okay?");
        assert_eq!(fix_times("I am fine"), "I am fine");
        assert_eq!(fix_times("It's 3 pm."), "It's 3 PM.");
        assert_eq!(fix_times("At 6 p.m. we leave"), "At 6 PM we leave");
        assert_eq!(fix_times("At 6 p.m. We leave"), "At 6 PM. We leave");
        assert_eq!(fix_times("Let's meet at 7.30 p.m. with Maria."), "Let's meet at 7:30 PM with Maria.");
        assert_eq!(fix_times("call at 10am on Monday."), "call at 10 AM on Monday.");
        assert_eq!(fix_times("version 2.5 is out"), "version 2.5 is out");
    }
}

