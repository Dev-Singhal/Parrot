//! Rewrite by voice: select text, hold the rewrite shortcut, say what to do with it
//! ("make this more formal", "shorter", "translate to Hinglish"). With nothing selected,
//! Parrot writes what you ask for ("a polite reply saying I can't make it Friday").
//!
//! Runs Qwen2.5 1.5B Instruct in its own llama-server, on this computer, like the
//! cleanup model. It starts the first time you use the shortcut.

use crate::cleanup::Server;
use crate::plog;
use serde_json::json;
use std::path::Path;
use std::time::{Duration, Instant};

const PORT: u16 = 47822;
const TIMEOUT: Duration = Duration::from_secs(45);

pub struct Rewrite {
    srv: Server,
    pub device: String,
}

const EDIT_PROMPT: &str = "You are the editing assistant inside a dictation app. \
You get a piece of TEXT and a spoken INSTRUCTION. Apply the instruction to the text. \
Reply with only the finished text: no explanation, no preamble, no quotation marks, no notes. \
Keep the text's language unless the instruction asks for another. \
Hinglish means Hindi written in Roman letters mixed with English, the way people text in India.";

const WRITE_PROMPT: &str = "You are the writing assistant inside a dictation app. \
The user says what they want written. Write it. \
Reply with only the text they asked for: no explanation, no preamble, no quotation marks, no notes. \
Keep it as short as the request allows. \
Hinglish means Hindi written in Roman letters mixed with English, the way people text in India.";

impl Rewrite {
    pub fn start(server: &Path, model: &Path, prefer_gpu: Option<&str>) -> Result<Self, String> {
        let srv = Server::start(server, model, prefer_gpu, PORT, 4096, TIMEOUT, "Rewrite", true)?;
        let device = srv.device.clone();
        Ok(Self { srv, device })
    }

    /// Applies `instruction` to `selection`, or writes from scratch if there's none.
    pub fn run(&self, instruction: &str, selection: Option<&str>) -> Result<String, String> {
        let t0 = Instant::now();
        let (system, user, budget) = match selection {
            Some(text) => {
                let words = text.split_whitespace().count();
                (EDIT_PROMPT, format!("INSTRUCTION: {instruction}\n\nTEXT:\n{text}"), (words * 3 + 200).min(1800))
            }
            None => (WRITE_PROMPT, instruction.to_string(), 700),
        };
        let mut messages = vec![json!({ "role": "system", "content": system })];
        // Worked examples steer a small model better than instructions alone.
        let wants_hinglish = {
            let i = instruction.to_lowercase();
            i.contains("hinglish") || i.contains("hindi")
        };
        for (u, a) in examples(selection.is_some(), wants_hinglish) {
            messages.push(json!({ "role": "user", "content": u }));
            messages.push(json!({ "role": "assistant", "content": a }));
        }
        messages.push(json!({ "role": "user", "content": user }));
        let body = json!({
            "messages": messages,
            "temperature": 0.3,
            "top_p": 0.9,
            "max_tokens": budget,
            "cache_prompt": true,
        });
        let resp = self.srv.post("/v1/chat/completions", &body).map_err(|e| format!("Rewrite failed: {e}"))?;
        let out = resp["choices"][0]["message"]["content"].as_str().unwrap_or("").to_string();
        plog!("Rewrite: {} ms", t0.elapsed().as_millis());
        let mut out = tidy(&out);
        // Drop a chatty opener the model added ("Sure, …") unless the text had one.
        for opener in ["Sure, ", "Sure! ", "Sure. ", "Okay, ", "Certainly! ", "Certainly, "] {
            let had = selection.is_some_and(|t| t.trim_start().starts_with(opener.trim_end()));
            if !had && out.starts_with(opener) {
                let rest = out[opener.len()..].trim_start();
                let mut c = rest.chars();
                out = c.next().map(|f| f.to_uppercase().collect::<String>() + c.as_str()).unwrap_or_default();
            }
        }
        if out.is_empty() {
            return Err("The rewrite came back empty. Try saying it another way.".into());
        }
        Ok(out)
    }

    pub fn stop(&mut self) {
        self.srv.stop();
    }
}

/// Example exchanges shown to the model before the real request.
fn examples(editing: bool, hinglish: bool) -> Vec<(&'static str, &'static str)> {
    let mut ex = Vec::new();
    if editing {
        ex.push((
            "INSTRUCTION: Make it friendlier.\n\nTEXT:\nSend the invoice today.",
            "Hey! Could you send the invoice over today? Thanks so much!",
        ));
        ex.push((
            "INSTRUCTION: Shorter.\n\nTEXT:\nI just wanted to quickly check in and see whether you might have had a chance to look at the proposal I sent last week.",
            "Did you get a chance to look at last week's proposal?",
        ));
        if hinglish {
            ex.push((
                "INSTRUCTION: Translate to Hinglish.\n\nTEXT:\nCan you call me when you reach home? I want to discuss the plan for tomorrow.",
                "Ghar pahunch ke mujhe call kar sakte ho? Kal ke plan ke baare mein baat karni hai.",
            ));
        }
    } else {
        ex.push((
            "A short message telling the team the meeting moved to 4 PM.",
            "Hi team, quick update: today's meeting has moved to 4 PM. See you then!",
        ));
        if hinglish {
            ex.push((
                "In Hinglish, tell Rahul I'll be 10 minutes late.",
                "Rahul, main 10 minute late ho jaunga, thoda wait kar lena.",
            ));
        }
    }
    ex
}

/// Removes the wrapping small models sometimes add: quotes, "Here's the text:" lines.
pub fn tidy(out: &str) -> String {
    let mut t = out.trim().to_string();
    if let Some((first, rest)) = t.split_once('\n') {
        let f = first.trim().to_lowercase();
        if f.ends_with(':') && (f.starts_with("here") || f.starts_with("sure") || f.starts_with("rewritten") || f.starts_with("revised")) {
            t = rest.trim().to_string();
        }
    }
    for (open, close) in [('"', '"'), ('“', '”'), ('\'', '\'')] {
        if t.chars().count() > 2 && t.starts_with(open) && t.ends_with(close) {
            let inner = &t[open.len_utf8()..t.len() - close.len_utf8()];
            // Only when the quotes wrap the whole reply, not quotes inside it.
            if !inner.contains(open) && !inner.contains(close) {
                t = inner.trim().to_string();
            }
        }
    }
    t
}

#[cfg(test)]
mod tests {
    use super::tidy;

    #[test]
    fn strips_wrapping() {
        assert_eq!(tidy("Here's the rewritten text:\nHello team."), "Hello team.");
        assert_eq!(tidy("\"Hello team.\""), "Hello team.");
        assert_eq!(tidy("“Hello team.”"), "Hello team.");
        assert_eq!(tidy("He said \"hi\" and left."), "He said \"hi\" and left.");
        assert_eq!(tidy("Line one\nLine two"), "Line one\nLine two");
    }
}
