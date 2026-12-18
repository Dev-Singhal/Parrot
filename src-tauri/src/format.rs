//! Small, predictable text fixes applied after recognition (and after AI cleanup).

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
    let mut parts = s.split(':');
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
                return Some((num.to_string(), as_ampm(suffix).unwrap()));
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::fix_times;
    #[test]
    fn times() {
        assert_eq!(fix_times("Meet at 7 am tomorrow."), "Meet at 7 AM tomorrow.");
        assert_eq!(fix_times("Call me at 7:30 p.m."), "Call me at 7:30 PM.");
        assert_eq!(fix_times("from 9am to 5pm, okay?"), "from 9 AM to 5 PM, okay?");
        assert_eq!(fix_times("I am fine"), "I am fine");
        assert_eq!(fix_times("It's 3 pm."), "It's 3 PM.");
        assert_eq!(fix_times("At 6 p.m. we leave"), "At 6 PM we leave");
        assert_eq!(fix_times("At 6 p.m. We leave"), "At 6 PM. We leave");
    }
}
