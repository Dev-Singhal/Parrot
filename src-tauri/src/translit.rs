//! Devanagari → everyday Roman Hinglish ("क्या तुमने खाना खाया?" → "Kya tumne khaana khaaya?").
//!
//! Whisper recognises spoken Hindi far better when it's allowed to write Hindi, so in
//! Hinglish mode it transcribes in Devanagari and this module spells it the way people
//! type Hinglish in chats: long vowels doubled in the middle of words (khaana, baazaar,
//! dheere), the silent "a" dropped (samajhna, not samajhana), common words spelled the
//! familiar way (main, hain, nahin, woh), and English words used in Hindi written in
//! English (मीटिंग → meeting).

/// Common words whose usual Hinglish spelling differs from the letter-by-letter one,
/// and English words that Whisper writes in Devanagari.
const WORDS: &[(&str, &str)] = &[
    ("मैं", "main"), ("में", "mein"), ("हैं", "hain"), ("है", "hai"), ("नहीं", "nahin"),
    ("नही", "nahi"), ("यह", "yeh"), ("ये", "ye"), ("वह", "woh"), ("वो", "woh"),
    ("हाँ", "haan"), ("हां", "haan"), ("क्यों", "kyun"), ("क्यूँ", "kyun"), ("कहाँ", "kahan"),
    ("यहाँ", "yahan"), ("वहाँ", "wahan"), ("जहाँ", "jahan"), ("हूँ", "hoon"), ("हूं", "hoon"),
    ("हो", "ho"), ("कि", "ki"), ("की", "ki"), ("भी", "bhi"), ("ही", "hi"), ("जी", "ji"),
    ("तो", "to"), ("तू", "tu"), ("मुझे", "mujhe"), ("तुम्हें", "tumhe"), ("उन्हें", "unhe"),
    ("इसलिए", "isliye"), ("लिए", "liye"), ("किए", "kiye"), ("दिए", "diye"), ("गए", "gaye"),
    ("ठीक", "theek"), ("बहुत", "bahut"), ("अच्छा", "accha"), ("अच्छी", "acchi"), ("अच्छे", "acche"),
    ("और", "aur"), ("एक", "ek"), ("अब", "ab"), ("सब", "sab"), ("कब", "kab"), ("जब", "jab"),
    ("अभी", "abhi"), ("कभी", "kabhi"), ("सभी", "sabhi"), ("पर", "par"), ("कल", "kal"),
    // English words spoken inside Hindi sentences.
    ("मीटिंग", "meeting"), ("ऑफिस", "office"), ("ऑफ़िस", "office"), ("रिपोर्ट", "report"),
    ("प्रोजेक्ट", "project"), ("ईमेल", "email"), ("मेल", "mail"), ("मैसेज", "message"),
    ("कॉल", "call"), ("फोन", "phone"), ("फ़ोन", "phone"), ("टाइम", "time"), ("टीम", "team"),
    ("क्लाइंट", "client"), ("डेडलाइन", "deadline"), ("अपडेट", "update"), ("डिज़ाइन", "design"),
    ("डिजाइन", "design"), ("ओके", "okay"), ("सॉरी", "sorry"), ("थैंक्स", "thanks"),
    ("थैंक", "thank"), ("यू", "you"), ("प्लीज़", "please"), ("प्लीज", "please"), ("लैपटॉप", "laptop"),
    ("कंप्यूटर", "computer"), ("इंटरनेट", "internet"), ("वीडियो", "video"), ("ऐप", "app"),
    ("वेबसाइट", "website"), ("लिंक", "link"), ("फाइल", "file"), ("फ़ाइल", "file"),
    ("स्लाइड", "slide"), ("प्रेजेंटेशन", "presentation"), ("बजट", "budget"), ("सेल्स", "sales"),
    ("मार्केटिंग", "marketing"), ("प्रोडक्ट", "product"), ("फीडबैक", "feedback"),
    ("फ़ीडबैक", "feedback"), ("मैनेजर", "manager"), ("बॉस", "boss"), ("सर", "sir"),
    ("मैम", "ma'am"), ("वर्क", "work"), ("होम", "home"), ("मूवी", "movie"), ("पार्टी", "party"),
    ("ट्रेन", "train"), ("बस", "bas"), ("कार", "car"), ("बाइक", "bike"), ("डॉक्टर", "doctor"),
    ("हॉस्पिटल", "hospital"), ("कॉलेज", "college"), ("स्कूल", "school"), ("क्लास", "class"),
    ("एग्जाम", "exam"), ("टेस्ट", "test"), ("जॉब", "job"), ("इंटरव्यू", "interview"),
    ("सैलरी", "salary"), ("पेमेंट", "payment"), ("ऑनलाइन", "online"), ("ऑर्डर", "order"),
    ("डिलीवरी", "delivery"), ("चार्ज", "charge"), ("बैटरी", "battery"), ("नंबर", "number"),
    ("मिनट", "minute"), ("मिनट्स", "minutes"), ("सेकंड", "second"), ("वीक", "week"),
    ("वीकेंड", "weekend"), ("प्लान", "plan"), ("आइडिया", "idea"), ("प्रॉब्लम", "problem"),
    ("इश्यू", "issue"), ("चेक", "check"), ("शेयर", "share"), ("सेंड", "send"), ("रेडी", "ready"),
    ("फ्री", "free"), ("बिज़ी", "busy"), ("बिजी", "busy"), ("लेट", "late"), ("जल्दी", "jaldi"),
];

#[derive(Debug)]
enum Unit {
    /// A consonant (or cluster member). `vowel: None` = inherent "a"; `halant` = no vowel.
    Cons { roman: &'static str, nukta: bool, vowel: Option<char>, halant: bool, nasal: Option<char>, deleted: bool },
    /// A standalone vowel letter (अ आ इ …).
    Vowel { ch: char, nasal: Option<char> },
}

fn consonant(c: char) -> Option<&'static str> {
    Some(match c {
        'क' => "k", 'ख' => "kh", 'ग' => "g", 'घ' => "gh", 'ङ' => "n",
        'च' => "ch", 'छ' => "chh", 'ज' => "j", 'झ' => "jh", 'ञ' => "n",
        'ट' => "t", 'ठ' => "th", 'ड' => "d", 'ढ' => "dh", 'ण' => "n",
        'त' => "t", 'थ' => "th", 'द' => "d", 'ध' => "dh", 'न' => "n",
        'प' => "p", 'फ' => "ph", 'ब' => "b", 'भ' => "bh", 'म' => "m",
        'य' => "y", 'र' => "r", 'ल' => "l", 'व' => "v", 'श' => "sh",
        'ष' => "sh", 'स' => "s", 'ह' => "h", 'ळ' => "l",
        _ => return None,
    })
}

fn with_nukta(base: &'static str) -> &'static str {
    match base {
        "k" => "q",
        "j" => "z",
        "ph" => "f",
        "g" => "gh",
        // ड़ / ढ़ are typed as d / dh in Hinglish (kapda, padhna); ख़ stays kh.
        other => other,
    }
}

fn is_matra(c: char) -> bool {
    matches!(c, 'ा' | 'ि' | 'ी' | 'ु' | 'ू' | 'ृ' | 'े' | 'ै' | 'ो' | 'ौ' | 'ॉ' | 'ॅ')
}

fn is_devanagari(c: char) -> bool {
    ('\u{0900}'..='\u{097F}').contains(&c)
}

/// Single-character nukta letters (क़ ख़ ग़ ज़ ड़ ढ़ फ़ य़) → letter + nukta sign, so both
/// ways Whisper might write them are handled the same.
fn decompose(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        let base = match c {
            '\u{0958}' => Some('\u{0915}'), '\u{0959}' => Some('\u{0916}'), '\u{095A}' => Some('\u{0917}'),
            '\u{095B}' => Some('\u{091C}'), '\u{095C}' => Some('\u{0921}'), '\u{095D}' => Some('\u{0922}'),
            '\u{095E}' => Some('\u{092B}'), '\u{095F}' => Some('\u{092F}'),
            _ => None,
        };
        match base {
            Some(b) => { out.push(b); out.push('\u{093C}'); }
            None => out.push(c),
        }
    }
    out
}

/// Converts any Devanagari words in `text` to Roman Hinglish; other text is kept.
pub fn to_hinglish(text: &str) -> String {
    let text = decompose(text);
    let text = text.as_str();
    let mut out = String::with_capacity(text.len() + 16);
    let mut word = String::new();
    for c in text.chars() {
        if is_devanagari(c) && c != '।' && c != '॥' {
            word.push(c);
        } else {
            if !word.is_empty() {
                out.push_str(&word_to_roman(&word));
                word.clear();
            }
            match c {
                '।' | '॥' => out.push('.'),
                _ => out.push(c),
            }
        }
    }
    if !word.is_empty() {
        out.push_str(&word_to_roman(&word));
    }
    // Devanagari digits → 0-9 were handled per word; tidy spacing before punctuation.
    let out = out.replace(" .", ".").replace(" ?", "?").replace(" ,", ",");
    capitalize_sentences(&out)
}

fn word_to_roman(word: &str) -> String {
    // Devanagari digits.
    if word.chars().all(|c| ('०'..='९').contains(&c)) {
        return word.chars().map(|c| char::from_digit(c as u32 - '०' as u32, 10).unwrap()).collect();
    }
    if let Some((_, r)) = WORDS.iter().find(|(d, _)| *d == word) {
        return r.to_string();
    }

    // 1) Parse into units.
    let chars: Vec<char> = word.chars().collect();
    let mut units: Vec<Unit> = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        if let Some(r) = consonant(c) {
            units.push(Unit::Cons { roman: r, nukta: false, vowel: None, halant: false, nasal: None, deleted: false });
        } else if c == '़' {
            if let Some(Unit::Cons { roman, nukta, .. }) = units.last_mut() {
                *roman = with_nukta(roman);
                *nukta = true;
            }
        } else if is_matra(c) {
            if let Some(Unit::Cons { vowel, .. }) = units.last_mut() {
                *vowel = Some(c);
            }
        } else if c == '्' {
            if let Some(Unit::Cons { halant, .. }) = units.last_mut() {
                *halant = true;
            }
        } else if matches!(c, 'ं' | 'ँ' | 'ः') {
            match units.last_mut() {
                Some(Unit::Cons { nasal, .. }) | Some(Unit::Vowel { nasal, .. }) => *nasal = Some(c),
                None => {}
            }
        } else if matches!(c, 'अ' | 'आ' | 'इ' | 'ई' | 'उ' | 'ऊ' | 'ऋ' | 'ए' | 'ऐ' | 'ओ' | 'औ' | 'ऑ' | 'ऍ') {
            units.push(Unit::Vowel { ch: c, nasal: None });
        }
        i += 1;
    }
    let _ = units.iter().any(|u| matches!(u, Unit::Cons { nukta: true, .. }));

    // 2) Silent "a" (schwa) deletion, right to left.
    let syllables = units
        .iter()
        .filter(|u| matches!(u, Unit::Vowel { .. } | Unit::Cons { halant: false, .. }))
        .count();
    let n = units.len();
    for k in (0..n).rev() {
        let (is_cand, has_nasal) = match &units[k] {
            Unit::Cons { vowel: None, halant: false, nasal, .. } => (true, nasal.is_some()),
            _ => (false, false),
        };
        if !is_cand || has_nasal {
            continue;
        }
        let is_last = k == n - 1;
        let delete = if is_last {
            syllables > 1
        } else {
            // V C [a] C V  → drop the "a" (kap-da-a → kapdaa, sam-jh-naa → samajhna is the
            // exception handled because the next consonant's own "a" decides first).
            let prev_has_vowel = k > 0
                && matches!(
                    &units[k - 1],
                    Unit::Vowel { .. } | Unit::Cons { halant: false, deleted: false, .. }
                );
            let next_has_vowel = match &units[k + 1] {
                Unit::Cons { halant: false, deleted: false, vowel, nasal, .. } => {
                    vowel.is_some() || nasal.is_some() || k + 1 < n - 1
                }
                _ => false,
            };
            prev_has_vowel && next_has_vowel
        };
        if delete {
            if let Unit::Cons { deleted, .. } = &mut units[k] {
                *deleted = true;
            }
        }
    }

    // 3) Spell it.
    let mut s = String::new();
    let mut prev_vowel_end = false;
    for (k, u) in units.iter().enumerate() {
        let last = k == n - 1;
        match u {
            Unit::Cons { roman, vowel, halant, nasal, deleted, .. } => {
                let next_vowel = units.get(k + 1).map(|u| match u {
                    Unit::Cons { vowel, halant, .. } => !*halant && (vowel.is_some() || true),
                    _ => true,
                });
                let r = if *roman == "v" {
                    // व: "v" before i/ee/e and in clusters, otherwise the familiar "w" (hawa).
                    match vowel {
                        Some('ि') | Some('ी') | Some('े') => "v",
                        _ if *halant => "v",
                        _ => "w",
                    }
                } else {
                    roman
                };
                s.push_str(r);
                let _ = next_vowel;
                if *halant {
                    prev_vowel_end = false;
                    continue;
                }
                let v = match vowel {
                    None if *deleted => "",
                    None => "a",
                    Some(m) => matra_roman(*m, last),
                };
                s.push_str(v);
                if let Some(nc) = nasal {
                    s.push_str(nasal_roman(*nc, units.get(k + 1)));
                }
                prev_vowel_end = !v.is_empty();
            }
            Unit::Vowel { ch, nasal } => {
                // A vowel after a vowel gets a glide: लिए → liye, आएगा → aayega.
                let v = match (prev_vowel_end, ch) {
                    (true, 'ए') => "ye",
                    (true, 'ई') => "yi",
                    (true, 'आ') => "ya",
                    _ => vowel_roman(*ch, last),
                };
                s.push_str(v);
                if let Some(nc) = nasal {
                    s.push_str(nasal_roman(*nc, units.get(k + 1)));
                }
                prev_vowel_end = true;
            }
        }
    }
    s
}

fn matra_roman(m: char, word_final: bool) -> &'static str {
    match m {
        // Long vowels are doubled inside words (khaana, dheere) but single at the end
        // (raha, kya, rahi), which is how most people type Hinglish.
        'ा' => if word_final { "a" } else { "aa" },
        'ी' => if word_final { "i" } else { "ee" },
        'ू' => if word_final { "u" } else { "oo" },
        'ि' => "i",
        'ु' => "u",
        'ृ' => "ri",
        'े' => "e",
        'ै' => "ai",
        'ो' => "o",
        'ौ' => "au",
        'ॉ' | 'ॅ' => "o",
        _ => "",
    }
}

fn vowel_roman(v: char, word_final: bool) -> &'static str {
    match v {
        'अ' => "a",
        'आ' => if word_final { "a" } else { "aa" },
        'इ' => "i",
        'ई' => if word_final { "i" } else { "ee" },
        'उ' => "u",
        'ऊ' => "oo",
        'ऋ' => "ri",
        'ए' => "e",
        'ऐ' => "ai",
        'ओ' => "o",
        'औ' => "au",
        'ऑ' | 'ऍ' => "o",
        _ => "",
    }
}

fn nasal_roman(c: char, next: Option<&Unit>) -> &'static str {
    if c == 'ः' {
        return "h";
    }
    // Before p/b/m the nasal is pronounced "m" (khamba), otherwise "n".
    match next {
        Some(Unit::Cons { roman, .. }) if matches!(*roman, "p" | "ph" | "b" | "bh" | "m") => "m",
        _ => "n",
    }
}

fn capitalize_sentences(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut cap = true;
    for c in s.chars() {
        if cap && c.is_alphabetic() {
            out.extend(c.to_uppercase());
            cap = false;
        } else {
            out.push(c);
        }
        if matches!(c, '.' | '?' | '!') {
            cap = true;
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::to_hinglish;

    #[test]
    fn devs_sentences() {
        let cases = [
            ("आप कैसे हैं?", "Aap kaise hain?"),
            ("कृपया धीरे बोलिए।", "Kripya dheere boliye."),
            ("बाद में बात करते हैं।", "Baad mein baat karte hain."),
            ("मैं बाज़ार जा रहा हूँ।", "Main baazaar ja raha hoon."),
            ("क्या तुमने खाना खाया?", "Kya tumne khaana khaaya?"),
            ("वह कल आएगा।", "Woh kal aayega."),
            ("तेज़ हवा चल रही है।", "Tez hawa chal rahi hai."),
            ("मुझे काम के लिए देर हो रही है।", "Mujhe kaam ke liye der ho rahi hai."),
            (
                "मैं आना चाहता हूँ, पर मेरे पास समय नहीं है।",
                "Main aana chaahta hoon, par mere paas samay nahin hai.",
            ),
            ("कल की मीटिंग का अपडेट भेज दो।", "Kal ki meeting ka update bhej do."),
            ("मुझे समझ नहीं आया।", "Mujhe samajh nahin aaya."),
            ("हमें कपड़ा चाहिए।", "Hamen kapda chaahiye."),
        ];
        let mut bad = vec![];
        for (dev, want) in cases {
            let got = to_hinglish(dev);
            println!("{dev}  →  {got}");
            if got != want {
                bad.push(format!("{dev}: got {got:?}, want {want:?}"));
            }
        }
        assert!(bad.is_empty(), "\n{}", bad.join("\n"));
    }
}
