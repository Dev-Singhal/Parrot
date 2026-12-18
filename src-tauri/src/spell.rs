//! Hinglish spelling pass: textbook romanisation → the way people type in chats.
//!
//! The Hinglish speech model gets the words right but spells them formally
//! ("vah kal aaega", "ke lie", "tej hava"). This rewrites them as most people type
//! Hinglish ("woh kal aayega", "ke liye", "tez hawa"), keeping capitalisation and
//! punctuation. English words are left alone.

/// Formal spelling → chat spelling. Lowercase keys.
const WORDS: &[(&str, &str)] = &[
    // Pronouns & small words
    ("vah", "woh"), ("vo", "woh"), ("wo", "woh"), ("ve", "woh"), ("yah", "yeh"),
    ("ham", "hum"), ("hamen", "humein"), ("hamein", "humein"), ("tumhen", "tumhe"),
    ("unhen", "unhe"), ("inhen", "inhe"), ("kyon", "kyun"), ("kyo", "kyun"),
    ("kyonki", "kyunki"), ("naheen", "nahin"), ("bhee", "bhi"), ("hee", "hi"),
    ("jee", "ji"), ("abhee", "abhi"), ("sabhee", "sabhi"), ("kabhee", "kabhi"),
    ("kahaan", "kahan"), ("yahaan", "yahan"), ("vahaan", "wahan"), ("wahaan", "wahan"),
    ("jahaan", "jahan"), ("thik", "theek"), ("achchha", "accha"), ("achha", "accha"),
    ("achchhi", "acchi"), ("achchhe", "acche"),
    ("unako", "unko"), ("usako", "usko"), ("isako", "isko"), ("kisako", "kisko"),
    ("sabako", "sabko"), ("inako", "inko"), ("jisako", "jisko"), ("mujhako", "mujhko"),
    ("tumako", "tumko"), ("hamako", "humko"),
    // -iye / -ye endings
    ("lie", "liye"), ("kie", "kiye"), ("die", "diye"), ("gae", "gaye"), ("gai", "gayi"),
    ("gaee", "gayi"), ("chaahie", "chahiye"), ("chahie", "chahiye"), ("chaahiye", "chahiye"),
    ("krpaya", "kripya"), ("kripaya", "kripya"), ("krupaya", "kripya"), ("krpya", "kripya"),
    // Future tense with a glide
    ("aaega", "aayega"), ("aaegi", "aayegi"), ("aaenge", "aayenge"), ("aaen", "aayen"),
    ("jaega", "jayega"), ("jaaega", "jayega"), ("jaegi", "jayegi"), ("jaaegi", "jayegi"),
    ("jaenge", "jayenge"), ("jaaenge", "jayenge"), ("aae", "aaye"), ("jaae", "jaaye"),
    ("khaae", "khaaye"), ("paega", "payega"), ("paaega", "payega"), ("paaenge", "payenge"),
    // v → w, j → z, everyday words
    ("hava", "hawa"), ("tej", "tez"), ("vaala", "wala"), ("vaali", "wali"), ("vaale", "wale"),
    ("vaapas", "wapas"), ("vakt", "waqt"), ("vakat", "waqt"), ("jaroor", "zaroor"),
    ("jaruri", "zaroori"), ("jaroori", "zaroori"), ("jindagi", "zindagi"),
    ("jyaada", "zyada"), ("jyada", "zyada"), ("jyaadaa", "zyada"), ("ijjat", "izzat"),
    ("bajaar", "bazaar"), ("baajaar", "bazaar"), ("aajaad", "azaad"), ("tajurba", "tajurba"),
    ("chaay", "chai"), ("chaai", "chai"), ("paanee", "paani"), ("pite", "peete"),
    ("pitee", "peeti"), ("shaayad", "shayad"), ("dhire", "dheere"), ("dheere", "dheere"),
    ("jaldee", "jaldi"), ("kuchh", "kuch"), ("sirph", "sirf"), ("kitana", "kitna"),
    ("itana", "itna"), ("utana", "utna"), ("jitana", "jitna"), ("apana", "apna"),
    ("apani", "apni"), ("apane", "apne"), ("sapana", "sapna"), ("kahana", "kehna"),
    ("rahana", "rehna"), ("pahale", "pehle"), ("pahala", "pehla"), ("pahli", "pehli"),
    ("pahalee", "pehli"), ("bahan", "behen"), ("mahangaa", "mehnga"), ("mahanga", "mehnga"),
    // Verbs: textbook "-ana" infinitives → spoken "-na"
    ("pahunchana", "pahunchna"), ("samajhana", "samajhna"), ("karana", "karna"),
    ("padhana", "padhna"), ("likhana", "likhna"), ("dekhana", "dekhna"), ("bolana", "bolna"),
    ("sunana", "sunna"), ("chalana", "chalna"), ("milana", "milna"), ("rakhana", "rakhna"),
    ("bhejana", "bhejna"), ("sochana", "sochna"), ("baithana", "baithna"),
    ("chaahta", "chahta"), ("chaahti", "chahti"), ("chaahte", "chahte"),
    // Present tense: textbook "-ate/-ata/-ati" → spoken "-te/-ta/-ti"
    ("rakhate", "rakhte"), ("rakhata", "rakhta"), ("dekhate", "dekhte"), ("dekhata", "dekhta"),
    ("bolate", "bolte"), ("bolata", "bolta"), ("chalate", "chalte"), ("chalata", "chalta"),
    ("sunate", "sunte"), ("likhate", "likhte"), ("padhate", "padhte"), ("sochate", "sochte"),
    ("samajhate", "samajhte"), ("milate", "milte"), ("rahate", "rehte"), ("rahata", "rehta"),
    ("rahati", "rehti"), ("kahate", "kehte"), ("kahata", "kehta"), ("baithate", "baithte"),
    ("bhejate", "bhejte"), ("lagate", "lagte"), ("lagata", "lagta"), ("lagati", "lagti"),
    // Misc. everyday words
    ("aai", "aayi"), ("aaee", "aayi"), ("mainne", "maine"), ("rupe", "rupaye"), ("rupaye", "rupaye"),
    ("rupee", "rupaye"), ("pienge", "peeyenge"), ("piyenge", "peeyenge"), ("pioge", "piyoge"),
    ("rshikesh", "Rishikesh"), ("rishikesh", "Rishikesh"), ("kyonki", "kyunki"),
    ("lekin", "lekin"), ("isalie", "isliye"), ("isaliye", "isliye"), ("kisalie", "kisliye"),
];

/// English words that end in "ie" — never turn these into "-iye".
const ENGLISH_IE: &[&str] = &[
    "movie", "movies", "cookie", "selfie", "rookie", "hippie", "zombie", "calorie",
    "prairie", "smoothie", "brownie", "goodie", "freebie", "newbie", "techie", "foodie",
    "aussie", "bestie", "hoodie", "indie", "pixie", "sortie", "genie", "eerie", "barbie",
    "auntie", "birdie", "bootie", "budgie", "dearie", "veggie", "yuppie", "lassie",
];

/// Applies chat spellings word by word.
pub fn chat_spelling(text: &str) -> String {
    text.split(' ').map(fix_word).collect::<Vec<_>>().join(" ")
}

fn fix_word(w: &str) -> String {
    // Split off leading/trailing punctuation: "(vah," → "(", "vah", ","
    let start = w.find(|c: char| c.is_alphabetic()).unwrap_or(w.len());
    let end = w
        .char_indices()
        .rev()
        .find(|(_, c)| c.is_alphabetic())
        .map(|(i, c)| i + c.len_utf8())
        .unwrap_or(start);
    if start >= end {
        return w.to_string();
    }
    let (pre, core, post) = (&w[..start], &w[start..end], &w[end..]);
    if !core.chars().all(|c| c.is_ascii_alphabetic()) {
        return w.to_string();
    }
    let lower = core.to_ascii_lowercase();
    // Keep ALL-CAPS words (RAM, PNG) exactly as they are.
    if core.len() > 1 && core.chars().all(|c| c.is_ascii_uppercase()) {
        return w.to_string();
    }

    let fixed = if let Some((_, to)) = WORDS.iter().find(|(from, _)| *from == lower) {
        to.to_string()
    } else if lower.len() >= 5 && lower.ends_with("ie") && !ENGLISH_IE.contains(&lower.as_str()) {
        // bolie → boliye, dijie → dijiye, chahie → chahiye
        format!("{}iye", &lower[..lower.len() - 2])
    } else if lower.len() >= 6 && (lower.ends_with("oonga") || lower.ends_with("oongi") || lower.ends_with("oonge")) {
        // jaoonga → jaunga, khaoonga → khaunga, karoongi → karungi
        let stem = &lower[..lower.len() - 5];
        let stem = stem.strip_suffix('a').map(|s| format!("{s}a")).unwrap_or_else(|| stem.to_string());
        format!("{stem}{}", &lower[lower.len() - 5..].replacen("oong", "ung", 1))
    } else if lower.len() >= 8 && lower.ends_with("akar") {
        // pahunchakar → pahunch kar, dekhakar → dekh kar
        format!("{} kar", &lower[..lower.len() - 4])
    } else if lower.contains("aae") {
        // aaega → aayega, aaenge → aayenge
        lower.replacen("aae", "aaye", 1)
    } else {
        return w.to_string();
    };

    // Keep the original capitalisation of the first letter.
    let fixed = if core.chars().next().map(|c| c.is_uppercase()).unwrap_or(false) {
        let mut cs = fixed.chars();
        match cs.next() {
            Some(f) => f.to_uppercase().collect::<String>() + cs.as_str(),
            None => fixed,
        }
    } else {
        fixed
    };
    format!("{pre}{fixed}{post}")
}

#[cfg(test)]
mod tests {
    use super::chat_spelling;

    #[test]
    fn devs_test_run() {
        // Exactly what the Hinglish model typed in Dev's test → what we want.
        let cases = [
            ("Krpaya dhire bolie.", "Kripya dheere boliye."),
            ("Vah kal aaega.", "Woh kal aayega."),
            ("Tej hava chal rahi hai.", "Tez hawa chal rahi hai."),
            ("Mujhe kaam ke lie der ho rahi hai.", "Mujhe kaam ke liye der ho rahi hai."),
            ("Main aana chaahta hoon par mere paas samay nahin hai.", "Main aana chahta hoon par mere paas samay nahin hai."),
            ("Mera laptop slow chal raha hai, shaayad RAM upgrade karna padega.", "Mera laptop slow chal raha hai, shayad RAM upgrade karna padega."),
            ("Kal subah das baje office pahunchana hai.", "Kal subah das baje office pahunchna hai."),
            ("Yaar aaj bahut thand hai, chaay pite hain.", "Yaar aaj bahut thand hai, chai peete hain."),
            ("Kya tumne khaana khaaya?", "Kya tumne khaana khaaya?"),
            // English stays English
            ("Let's watch a movie, and the selfie was nice.", "Let's watch a movie, and the selfie was nice."),
            ("Design final ho gaya kya?", "Design final ho gaya kya?"),
            // Dev's second test run (v0.3.1 output)
            ("Main thoda late ho jaoonga.", "Main thoda late ho jaunga."),
            ("Mujhe yah baat samajh nahin aai.", "Mujhe yeh baat samajh nahin aayi."),
            ("Ghar pahunchakar phone karna.", "Ghar pahunch kar phone karna."),
            ("Bahut der ho gai hai, ab so jaate hain.", "Bahut der ho gayi hai, ab so jaate hain."),
            ("Meeting postpone ho gai hai next week rakhate hain.", "Meeting postpone ho gayi hai next week rakhte hain."),
            ("Mujhe paanch sau rupe chaahie.", "Mujhe paanch sau rupaye chahiye."),
            ("Ham shaam saat baje milenge.", "Hum shaam saat baje milenge."),
            ("Tumne vah design dekha jo mainne bheja tha.", "Tumne woh design dekha jo maine bheja tha."),
            ("Vah kal aaega aur ham saath mein chai pienge.", "Woh kal aayega aur hum saath mein chai peeyenge."),
            ("Yaar is weekend rshikesh chalte hain, rafting karenge aur camping bhi.", "Yaar is weekend Rishikesh chalte hain, rafting karenge aur camping bhi."),
            ("Yaar main do burger khaoonga, nahin nahin chaar burger khaoonga.", "Yaar main do burger khaunga, nahin nahin chaar burger khaunga."),
            ("Kal ka presentation ready hai?", "Kal ka presentation ready hai?"),
            ("The total is in the calendar.", "The total is in the calendar."),
        ];
        let mut bad = vec![];
        for (inp, want) in cases {
            let got = chat_spelling(inp);
            println!("{inp}\n  → {got}");
            if got != want {
                bad.push(format!("{inp}: got {got:?}, want {want:?}"));
            }
        }
        assert!(bad.is_empty(), "\n{}", bad.join("\n"));
    }
}
