//! Evals: measure how accurate Parrot is, so changes can be checked.
//!
//! * Hinglish accuracy test (in the widget): you read a fixed set of sentences once;
//!   Parrot keeps the clips on this computer. "Run test" transcribes them all with the
//!   current model and settings and scores the result against what you read.
//! * AI cleanup test (in CI): `parrot --eval-cleanup <cases.jsonl> <llama-server> <model> <out.md>`
//!   runs fixed sentences through the cleanup model and scores them.
//!
//! Scores are word error rate (WER): the share of words that were wrong, missing or extra.
//! "Loose" WER forgives Hinglish spelling variants (kya/kia, nahi/nahin, ee/i, w/v).

use crate::{audio, emit, format, plog, spell, translit, words, AppState, OutputLanguage, Phase, UiEvent};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::Instant;
use tauri::{AppHandle, Emitter, Manager, State};

// ---------- The Hinglish sentence set ----------

/// Sentences to read for the Hinglish test. Everyday chat, work, numbers, times,
/// names and English words mixed in, including words Parrot has misheard before.
/// Changing these invalidates recordings, so add new ones at the end with new ids.
pub const HINGLISH_SET: &[(&str, &str)] = &[
    ("h01", "kal subah meeting hai, time pe aa jana"),
    ("h02", "mujhe aaj thoda late ho jayega, tum start kar do"),
    ("h03", "yeh deck client ko bhejne se pehle ek baar check kar lena"),
    ("h04", "bhai tune lunch kiya kya"),
    ("h05", "main ghar pahunch ke call karta hoon"),
    ("h06", "kya tum kal shaam ko free ho"),
    ("h07", "presentation mein do slides aur add karni hain"),
    ("h08", "mummy ne bola hai jaldi ghar aana"),
    ("h09", "yaar mera laptop phir se hang ho gaya"),
    ("h10", "kal ki meeting ka update bhej do"),
    ("h11", "humein yeh kaam Friday tak khatam karna hai"),
    ("h12", "tumne woh video dekha jo maine bheja tha"),
    ("h13", "office mein aaj bahut kaam hai"),
    ("h14", "chalo phir weekend pe milte hain"),
    ("h15", "is design mein font thoda chhota kar do"),
    ("h16", "mujhe nahi pata woh kab aayega"),
    ("h17", "paanch baje tak report ready ho jayegi"),
    ("h18", "teen sau rupaye ka recharge karwa do"),
    ("h19", "Rahul ko bolo ki file share kar de"),
    ("h20", "kya hum is project ka scope thoda kam kar sakte hain"),
    ("h21", "mere phone ki battery khatam ho rahi hai"),
    ("h22", "aaj traffic bahut zyada hai, thoda time lagega"),
    ("h23", "woh flow abhi bhi confusing lag raha hai"),
    ("h24", "naye machines ka order kab tak aayega"),
    ("h25", "Priya ne bola ki woh kal Bangalore ja rahi hai"),
    ("h26", "chai peete hain phir kaam shuru karte hain"),
    ("h27", "mujhe is bug ka screenshot bhejo"),
    ("h28", "app ka onboarding flow simple hona chahiye"),
    ("h29", "kal raat ko barish bahut tez thi"),
    ("h30", "tum mujhe Figma ka link bhej sakte ho kya"),
    ("h31", "isko thoda aur polish karna padega"),
    ("h32", "main abhi traffic mein hoon, das minute mein pahunchta hoon"),
    ("h33", "please sabko calendar invite bhej dena"),
    ("h34", "kitne log aa rahe hain party mein"),
    ("h35", "mera interview Monday ko gyarah baje hai"),
    ("h36", "yeh wala option zyada accha lag raha hai"),
    ("h37", "kal se gym jaana shuru karunga"),
    ("h38", "humne pichle mahine do hazaar users cross kar liye"),
    ("h39", "kya tumhe meri awaaz saaf aa rahi hai"),
    ("h40", "theek hai, kal baat karte hain"),
];

// ---------- Scoring ----------

/// Lowercase words with punctuation removed. `loose` also folds spelling variants.
pub fn tokens(text: &str, loose: bool) -> Vec<String> {
    text.split_whitespace()
        .map(|w| w.chars().filter(|c| c.is_alphanumeric()).flat_map(|c| c.to_lowercase()).collect::<String>())
        .filter(|w| !w.is_empty())
        .map(|w| if loose { fold(&w) } else { w })
        .collect()
}

/// Folds common Hinglish spelling variants together: "nahin"/"nahi", "kia"/"kya",
/// "theek"/"thik", "zyada"/"jyada", "awaaz"/"avaj", "phir"/"fir".
pub fn fold(w: &str) -> String {
    let mut s = w.replace("ee", "i").replace("oo", "u").replace("ph", "f").replace('w', "v").replace('z', "j").replace('q', "k").replace("ia", "ya");
    // Collapse doubled letters: "accha" → "acha", "aaj" → "aj".
    let mut out = String::with_capacity(s.len());
    let mut prev = None;
    for c in s.chars() {
        if Some(c) != prev {
            out.push(c);
        }
        prev = Some(c);
    }
    s = out;
    // A nasal "n" at the end: "nahin" → "nahi", "hain" stays apart from "hai".
    if s.len() > 4 && s.ends_with("in") {
        s.pop();
    }
    // A silent final "h": "woh" → "wo", "yeh" → "ye".
    if s.len() > 2 && s.ends_with('h') && s[..s.len() - 1].ends_with(['a', 'e', 'i', 'o', 'u']) {
        s.pop();
    }
    s
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(tag = "op", rename_all = "lowercase")]
pub enum Op {
    Same { word: String },
    /// Said `want`, Parrot wrote `got`.
    Wrong { want: String, got: String },
    /// Said `want`, Parrot left it out.
    Missing { want: String },
    /// Parrot wrote `got`, which wasn't said.
    Extra { got: String },
}

fn char_distance(a: &str, b: &str) -> usize {
    let (a, b): (Vec<char>, Vec<char>) = (a.chars().collect(), b.chars().collect());
    let mut prev: Vec<usize> = (0..=b.len()).collect();
    for i in 1..=a.len() {
        let mut cur = vec![i; b.len() + 1];
        for j in 1..=b.len() {
            cur[j] = (prev[j] + 1).min(cur[j - 1] + 1).min(prev[j - 1] + usize::from(a[i - 1] != b[j - 1]));
        }
        prev = cur;
    }
    prev[b.len()]
}

/// Cost of writing `got` where `want` was said: 0 if equal, 1 to 1.49 otherwise, so
/// similar-looking words ("flow"/"flo") pair up before unrelated ones.
fn sub_cost(want: &str, got: &str) -> f64 {
    if want == got {
        return 0.0;
    }
    let longest = want.chars().count().max(got.chars().count()).max(1) as f64;
    let similarity = 1.0 - char_distance(want, got) as f64 / longest;
    1.0 + (1.0 - similarity) * 0.49
}

/// Aligns two word lists (fewest edits, similar words paired) and returns the operations.
pub fn align(want: &[String], got: &[String]) -> Vec<Op> {
    let (n, m) = (want.len(), got.len());
    let mut d = vec![vec![0f64; m + 1]; n + 1];
    for i in 0..=n {
        d[i][0] = i as f64;
    }
    for j in 0..=m {
        d[0][j] = j as f64;
    }
    for i in 1..=n {
        for j in 1..=m {
            let sub = d[i - 1][j - 1] + sub_cost(&want[i - 1], &got[j - 1]);
            d[i][j] = sub.min(d[i - 1][j] + 1.0).min(d[i][j - 1] + 1.0);
        }
    }
    let close = |a: f64, b: f64| (a - b).abs() < 1e-9;
    let mut ops = Vec::new();
    let (mut i, mut j) = (n, m);
    while i > 0 || j > 0 {
        if i > 0 && j > 0 && close(d[i][j], d[i - 1][j - 1] + sub_cost(&want[i - 1], &got[j - 1])) {
            ops.push(if want[i - 1] == got[j - 1] {
                Op::Same { word: want[i - 1].clone() }
            } else {
                Op::Wrong { want: want[i - 1].clone(), got: got[j - 1].clone() }
            });
            i -= 1;
            j -= 1;
        } else if i > 0 && close(d[i][j], d[i - 1][j] + 1.0) {
            ops.push(Op::Missing { want: want[i - 1].clone() });
            i -= 1;
        } else {
            ops.push(Op::Extra { got: got[j - 1].clone() });
            j -= 1;
        }
    }
    ops.reverse();
    ops
}

pub fn errors(ops: &[Op]) -> usize {
    ops.iter().filter(|o| !matches!(o, Op::Same { .. })).count()
}

/// Character error rate on the folded text, spaces removed.
pub fn cer(want: &str, got: &str) -> (usize, usize) {
    let a: Vec<char> = tokens(want, true).concat().chars().collect();
    let b: Vec<char> = tokens(got, true).concat().chars().collect();
    let mut prev: Vec<usize> = (0..=b.len()).collect();
    for i in 1..=a.len() {
        let mut cur = vec![i; b.len() + 1];
        for j in 1..=b.len() {
            cur[j] = (prev[j] + 1).min(cur[j - 1] + 1).min(prev[j - 1] + usize::from(a[i - 1] != b[j - 1]));
        }
        prev = cur;
    }
    (prev[b.len()], a.len())
}

// ---------- Reports ----------

#[derive(Serialize, Deserialize, Clone)]
pub struct ClipResult {
    pub id: String,
    pub said: String,
    pub heard: String,
    pub words: usize,
    pub errors_strict: usize,
    pub errors_loose: usize,
    /// Word-level comparison using loose matching.
    pub ops: Vec<Op>,
    pub ms: u128,
}

#[derive(Serialize, Deserialize, Clone)]
pub struct Confusion {
    pub want: String,
    pub got: String,
    pub count: usize,
}

#[derive(Serialize, Deserialize, Clone)]
pub struct Report {
    pub version: String,
    pub model: String,
    pub device: String,
    /// Unix time in seconds.
    pub when: u64,
    pub clips: usize,
    pub words: usize,
    /// Share of words wrong, 0–1.
    pub wer_strict: f64,
    pub wer_loose: f64,
    pub cer_loose: f64,
    pub avg_ms: u128,
    /// The most common mistakes, worst first.
    pub top_mistakes: Vec<Confusion>,
    pub results: Vec<ClipResult>,
}

pub fn summarize(results: Vec<ClipResult>, version: &str, model: &str, device: &str) -> Report {
    let words: usize = results.iter().map(|r| r.words).sum::<usize>().max(1);
    let strict: usize = results.iter().map(|r| r.errors_strict).sum();
    let loose: usize = results.iter().map(|r| r.errors_loose).sum();
    let (mut ce, mut cn) = (0, 0);
    for r in &results {
        let (e, n) = cer(&r.said, &r.heard);
        ce += e;
        cn += n;
    }
    let mut counts: HashMap<(String, String), usize> = HashMap::new();
    for r in &results {
        for op in &r.ops {
            let key = match op {
                Op::Wrong { want, got } => (want.clone(), got.clone()),
                Op::Missing { want } => (want.clone(), "(left out)".into()),
                Op::Extra { got } => ("(nothing)".into(), got.clone()),
                Op::Same { .. } => continue,
            };
            *counts.entry(key).or_default() += 1;
        }
    }
    let mut top: Vec<Confusion> = counts.into_iter().map(|((want, got), count)| Confusion { want, got, count }).collect();
    top.sort_by(|a, b| b.count.cmp(&a.count).then(a.want.cmp(&b.want)));
    top.truncate(15);
    let avg_ms = if results.is_empty() { 0 } else { results.iter().map(|r| r.ms).sum::<u128>() / results.len() as u128 };
    Report {
        version: version.into(),
        model: model.into(),
        device: device.into(),
        when: std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0),
        clips: results.len(),
        words,
        wer_strict: strict as f64 / words as f64,
        wer_loose: loose as f64 / words as f64,
        cer_loose: ce as f64 / cn.max(1) as f64,
        avg_ms,
        top_mistakes: top,
        results,
    }
}

pub fn score_clip(id: &str, said: &str, heard: &str, ms: u128) -> ClipResult {
    let (ws, hs) = (tokens(said, false), tokens(heard, false));
    let (wl, hl) = (tokens(said, true), tokens(heard, true));
    let ops = align(&wl, &hl);
    ClipResult {
        id: id.into(),
        said: said.into(),
        heard: heard.into(),
        words: ws.len(),
        errors_strict: errors(&align(&ws, &hs)),
        errors_loose: errors(&ops),
        ops,
        ms,
    }
}

/// A readable version of the report, for the log folder (and for Claude to read).
pub fn markdown(r: &Report) -> String {
    let pct = |x: f64| format!("{:.1}%", x * 100.0);
    let mut s = format!(
        "# Parrot Hinglish accuracy test\n\nParrot {} · {} on {} · {} clips, {} words · {} ms per clip\n\n\
         | Measure | Score |\n|---|---|\n| Accuracy (1 − loose WER) | **{}** |\n| Word error rate, strict | {} |\n| Word error rate, loose | {} |\n| Character error rate, loose | {} |\n\n",
        r.version, r.model, r.device, r.clips, r.words, r.avg_ms,
        pct(1.0 - r.wer_loose), pct(r.wer_strict), pct(r.wer_loose), pct(r.cer_loose)
    );
    s += "## Most common mistakes\n\n| Said | Parrot wrote | Times |\n|---|---|---|\n";
    for c in &r.top_mistakes {
        s += &format!("| {} | {} | {} |\n", c.want, c.got, c.count);
    }
    s += "\n## Every clip (worst first)\n\n| Clip | Errors | Said | Parrot wrote |\n|---|---|---|---|\n";
    let mut res: Vec<&ClipResult> = r.results.iter().collect();
    res.sort_by(|a, b| b.errors_loose.cmp(&a.errors_loose));
    for c in res {
        s += &format!("| {} | {}/{} | {} | {} |\n", c.id, c.errors_loose, c.words, c.said, c.heard);
    }
    s
}

// ---------- WAV files (16 kHz mono, 16-bit) ----------

pub fn write_wav(path: &Path, samples: &[f32]) -> std::io::Result<()> {
    let rate = audio::TARGET_RATE;
    let data_len = (samples.len() * 2) as u32;
    let mut b = Vec::with_capacity(44 + data_len as usize);
    b.extend_from_slice(b"RIFF");
    b.extend_from_slice(&(36 + data_len).to_le_bytes());
    b.extend_from_slice(b"WAVEfmt ");
    b.extend_from_slice(&16u32.to_le_bytes());
    b.extend_from_slice(&1u16.to_le_bytes()); // PCM
    b.extend_from_slice(&1u16.to_le_bytes()); // mono
    b.extend_from_slice(&rate.to_le_bytes());
    b.extend_from_slice(&(rate * 2).to_le_bytes());
    b.extend_from_slice(&2u16.to_le_bytes());
    b.extend_from_slice(&16u16.to_le_bytes());
    b.extend_from_slice(b"data");
    b.extend_from_slice(&data_len.to_le_bytes());
    for s in samples {
        b.extend_from_slice(&((s.clamp(-1.0, 1.0) * 32767.0) as i16).to_le_bytes());
    }
    std::fs::write(path, b)
}

pub fn read_wav(path: &Path) -> Result<Vec<f32>, String> {
    let b = std::fs::read(path).map_err(|e| e.to_string())?;
    if b.len() < 44 || &b[0..4] != b"RIFF" || &b[8..12] != b"WAVE" {
        return Err("not a WAV file".into());
    }
    // Find the "data" chunk.
    let mut i = 12;
    while i + 8 <= b.len() {
        let len = u32::from_le_bytes([b[i + 4], b[i + 5], b[i + 6], b[i + 7]]) as usize;
        if &b[i..i + 4] == b"data" {
            let end = (i + 8 + len).min(b.len());
            return Ok(b[i + 8..end].chunks_exact(2).map(|c| i16::from_le_bytes([c[0], c[1]]) as f32 / 32768.0).collect());
        }
        i += 8 + len + (len & 1);
    }
    Err("no audio in WAV file".into())
}

// ---------- Widget commands ----------

fn eval_dir(app: &AppHandle) -> Result<PathBuf, String> {
    let d = app.path().app_local_data_dir().map_err(|e| e.to_string())?.join("evals").join("hinglish");
    std::fs::create_dir_all(&d).map_err(|e| e.to_string())?;
    Ok(d)
}

#[derive(Serialize)]
pub struct SentenceView {
    id: &'static str,
    text: &'static str,
    recorded: bool,
}

#[derive(Serialize, Clone)]
pub struct ReportSummary {
    accuracy: f64,
    wer_strict: f64,
    wer_loose: f64,
    clips: usize,
    when: u64,
    version: String,
    device: String,
    avg_ms: u128,
    top_mistakes: Vec<Confusion>,
}

fn summary(r: &Report) -> ReportSummary {
    ReportSummary {
        accuracy: 1.0 - r.wer_loose,
        wer_strict: r.wer_strict,
        wer_loose: r.wer_loose,
        clips: r.clips,
        when: r.when,
        version: r.version.clone(),
        device: r.device.clone(),
        avg_ms: r.avg_ms,
        top_mistakes: r.top_mistakes.iter().take(6).cloned().collect(),
    }
}

#[derive(Serialize)]
pub struct EvalInfo {
    sentences: Vec<SentenceView>,
    last: Option<ReportSummary>,
    /// The two most recent runs before `last`, for comparison.
    previous: Option<ReportSummary>,
}

fn reports(dir: &Path) -> Vec<Report> {
    let mut out: Vec<Report> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.file_name().to_string_lossy().starts_with("report-") && e.file_name().to_string_lossy().ends_with(".json"))
        .filter_map(|e| std::fs::read_to_string(e.path()).ok())
        .filter_map(|t| serde_json::from_str(&t).ok())
        .collect();
    out.sort_by_key(|r| r.when);
    out
}

#[tauri::command]
pub fn eval_info(app: AppHandle) -> Result<EvalInfo, String> {
    let dir = eval_dir(&app)?;
    let sentences = HINGLISH_SET
        .iter()
        .map(|(id, text)| SentenceView { id, text, recorded: dir.join(format!("{id}.wav")).exists() })
        .collect();
    let all = reports(&dir);
    let last = all.last().map(summary);
    let previous = all.len().checked_sub(2).and_then(|i| all.get(i)).map(summary);
    Ok(EvalInfo { sentences, last, previous })
}

/// Starts recording a test sentence. Dictation shortcuts are paused meanwhile.
#[tauri::command]
pub fn eval_record_start(state: State<'_, AppState>) -> Result<(), String> {
    let mut phase = state.phase.lock().unwrap();
    if *phase != Phase::Ready {
        return Err("Parrot is busy. Try again in a moment.".into());
    }
    // "Processing" makes the dictation shortcuts ignore presses while we record.
    *phase = Phase::Processing;
    state.recorder.start();
    Ok(())
}

/// Stops recording and saves the clip for sentence `id`. Returns its length in seconds.
#[tauri::command]
pub fn eval_record_stop(app: AppHandle, state: State<'_, AppState>, id: String) -> Result<f32, String> {
    let rec = state.recorder.stop();
    *state.phase.lock().unwrap() = Phase::Ready;
    if let Some(e) = rec.error {
        return Err(e);
    }
    if !HINGLISH_SET.iter().any(|(i, _)| *i == id) {
        return Err("Unknown sentence".into());
    }
    let secs = rec.samples.len() as f32 / audio::TARGET_RATE as f32;
    if secs < 0.8 {
        return Err("That was too short. Hold the button while you read the whole sentence.".into());
    }
    write_wav(&eval_dir(&app)?.join(format!("{id}.wav")), &rec.samples).map_err(|e| e.to_string())?;
    plog!("Eval: recorded {id} ({secs:.1}s)");
    Ok(secs)
}

/// Runs the Hinglish test on every recorded clip, in the background.
/// Sends "parrot-eval" events: {done,total} while running, then {report} or {error}.
#[tauri::command]
pub fn eval_run(app: AppHandle, state: State<'_, AppState>) -> Result<(), String> {
    if *state.loaded_lang.lock().unwrap() != Some(OutputLanguage::Hinglish) {
        return Err("Switch Parrot to Hinglish first, then run the test.".into());
    }
    {
        let mut phase = state.phase.lock().unwrap();
        if *phase != Phase::Ready {
            return Err("Parrot is busy. Try again in a moment.".into());
        }
        *phase = Phase::Processing;
    }
    let dir = eval_dir(&app)?;
    let clips: Vec<(&str, &str)> = HINGLISH_SET.iter().filter(|(id, _)| dir.join(format!("{id}.wav")).exists()).copied().collect();
    if clips.is_empty() {
        *state.phase.lock().unwrap() = Phase::Ready;
        return Err("Record some sentences first.".into());
    }
    let app = app.clone();
    std::thread::spawn(move || {
        let state = app.state::<AppState>();
        let library = state.settings.lock().unwrap().words.clone();
        let hint = words::prompt_hint(&library);
        let total = clips.len();
        let mut results = Vec::new();
        let mut device = String::from("CPU");
        for (n, (id, said)) in clips.iter().enumerate() {
            let _ = app.emit_to("settings", "parrot-eval", serde_json::json!({ "done": n, "total": total }));
            let samples = match read_wav(&dir.join(format!("{id}.wav"))) {
                Ok(s) => audio::prepare(&s),
                Err(e) => {
                    plog!("Eval: couldn't read {id}: {e}");
                    continue;
                }
            };
            let t0 = Instant::now();
            let out = {
                let mut guard = state.engine.lock().unwrap();
                match guard.as_mut() {
                    Some(engine) => {
                        device = engine.gpu_label().unwrap_or_else(|| "CPU".into());
                        engine.transcribe(&samples, OutputLanguage::Hinglish, &hint)
                    }
                    None => Err("Speech model isn't loaded".into()),
                }
            };
            // Same steps as a real Hinglish dictation.
            let heard = match out {
                Ok((text, _)) if !text.is_empty() => {
                    let roman = spell::chat_spelling(&translit::to_hinglish(&text));
                    format::apply(&words::apply(&roman, &library))
                }
                Ok(_) => String::new(),
                Err(e) => {
                    plog!("Eval: {id} failed: {e}");
                    String::new()
                }
            };
            results.push(score_clip(id, said, &heard, t0.elapsed().as_millis()));
        }
        *state.phase.lock().unwrap() = Phase::Ready;
        let report = summarize(results, env!("CARGO_PKG_VERSION"), "ggml-apex-hinglish-q8_0", &device);
        let stamp = report.when;
        let saved = serde_json::to_string_pretty(&report)
            .map_err(|e| e.to_string())
            .and_then(|j| std::fs::write(dir.join(format!("report-{stamp}.json")), j).map_err(|e| e.to_string()))
            .and_then(|_| std::fs::write(dir.join(format!("report-{stamp}.md")), markdown(&report)).map_err(|e| e.to_string()));
        if let Err(e) = saved {
            plog!("Eval: couldn't save report: {e}");
        }
        plog!(
            "Eval: {} clips, accuracy {:.1}% (strict WER {:.1}%, loose WER {:.1}%)",
            report.clips,
            (1.0 - report.wer_loose) * 100.0,
            report.wer_strict * 100.0,
            report.wer_loose * 100.0
        );
        let _ = app.emit_to("settings", "parrot-eval", serde_json::json!({ "report": summary(&report) }));
        emit(&app, UiEvent::Info { message: format!("Hinglish accuracy: {:.0}%", (1.0 - report.wer_loose) * 100.0) });
    });
    Ok(())
}

/// Opens the folder with the clips and reports.
#[tauri::command]
pub fn eval_open_folder(app: AppHandle) -> Result<(), String> {
    let dir = eval_dir(&app)?;
    #[cfg(windows)]
    let cmd = "explorer";
    #[cfg(target_os = "macos")]
    let cmd = "open";
    #[cfg(not(any(windows, target_os = "macos")))]
    let cmd = "xdg-open";
    std::process::Command::new(cmd).arg(dir).spawn().map(|_| ()).map_err(|e| e.to_string())
}

// ---------- AI cleanup test (CI) ----------

#[derive(Deserialize)]
struct CleanupCase {
    id: String,
    input: String,
    expected: String,
    /// Other answers that are just as good ("6" for "six", no leading "So").
    #[serde(default)]
    accept: Vec<String>,
    #[serde(default)]
    tags: Vec<String>,
}

/// `parrot --eval-cleanup <cases.jsonl> <llama-server> <model.gguf> <out.md>`
/// Runs each case through the same steps as a real English dictation, then scores it.
pub fn cli_cleanup(args: &[String]) -> i32 {
    let [cases, server, model, out] = match args {
        [a, b, c, d, ..] => [a, b, c, d],
        _ => {
            eprintln!("usage: parrot --eval-cleanup <cases.jsonl> <llama-server> <model.gguf> <out.md>");
            return 2;
        }
    };
    let text = match std::fs::read_to_string(cases) {
        Ok(t) => t,
        Err(e) => {
            let _ = std::fs::write(out, format!("Couldn't read cases: {e}\n"));
            return 1;
        }
    };
    let cases: Vec<CleanupCase> = text.lines().filter(|l| !l.trim().is_empty()).filter_map(|l| serde_json::from_str(l).ok()).collect();
    let cleaner = match crate::cleanup::Cleanup::start(Path::new(server), Path::new(model), None) {
        Ok(c) => c,
        Err(e) => {
            let _ = std::fs::write(out, format!("Cleanup model didn't start: {e}\n"));
            return 1;
        }
    };
    let norm = |s: &str| tokens(s, false).join(" ");
    let mut rows = String::new();
    let (mut exact, mut close, mut base_exact, mut words, mut errs, mut fails) = (0, 0, 0, 0, 0, 0);
    let mut by_tag: HashMap<String, (usize, usize)> = HashMap::new();
    let mut total_ms = 0u128;
    let mut rejected: Vec<String> = Vec::new();
    for c in &cases {
        let t0 = Instant::now();
        // Same steps as a real English dictation.
        let input = crate::guard::strip_fillers(&c.input);
        let cleaned = match cleaner.clean(&input) {
            Ok(t) => t,
            Err(e) => {
                fails += 1;
                rejected.push(format!("{}: {e}", c.id));
                input.clone()
            }
        };
        total_ms += t0.elapsed().as_millis();
        let got = format::apply(&words::apply(&cleaned, &[]));
        let baseline = format::apply(&c.input);
        let answers: Vec<&String> = std::iter::once(&c.expected).chain(c.accept.iter()).collect();
        let is_exact = answers.iter().any(|a| got.trim() == a.trim());
        let is_close = answers.iter().any(|a| norm(&got) == norm(a));
        let ops = align(&tokens(&c.expected, false), &tokens(&got, false));
        exact += usize::from(is_exact);
        close += usize::from(is_close);
        base_exact += usize::from(answers.iter().any(|a| norm(&baseline) == norm(a)));
        words += tokens(&c.expected, false).len();
        errs += errors(&ops);
        for t in &c.tags {
            let e = by_tag.entry(t.clone()).or_default();
            e.0 += usize::from(is_close);
            e.1 += 1;
        }
        let mark = if is_exact { "✅" } else if is_close { "🟡" } else { "❌" };
        rows += &format!("| {mark} | {} | {} | {} | {} |\n", c.id, c.input, c.expected, got);
    }
    let n = cases.len().max(1);
    let pct = |a: usize, b: usize| format!("{:.0}%", a as f64 * 100.0 / b.max(1) as f64);
    let mut md = format!(
        "## Parrot AI cleanup eval\n\n{} cases · {} ms per case on CPU\n\n\
         | Measure | Score |\n|---|---|\n| Exact match | **{}** |\n| Same words (ignoring case and punctuation) | **{}** |\n\
         | Word error rate vs expected | {} |\n| Same words with cleanup turned off | {} |\n| Cleanup rejected by safety checks | {} |\n\n",
        cases.len(), total_ms / n as u128,
        pct(exact, n), pct(close, n),
        format!("{:.1}%", errs as f64 * 100.0 / words.max(1) as f64),
        pct(base_exact, n), fails
    );
    let mut tags: Vec<_> = by_tag.into_iter().collect();
    tags.sort();
    md += "| Kind of sentence | Same words |\n|---|---|\n";
    for (t, (ok, all)) in tags {
        md += &format!("| {t} | {ok}/{all} |\n");
    }
    if !rejected.is_empty() {
        md += "\nCleanup rejected (Parrot used the words as said):\n\n";
        for r in &rejected {
            md += &format!("- {r}\n");
        }
    }
    md += "\n| | Case | Said | Expected | Parrot wrote |\n|---|---|---|---|---|\n";
    md += &rows;
    let _ = std::fs::write(out, md);
    plog!("Cleanup eval: {exact}/{} exact, {close} same words", cases.len());
    0
}

#[cfg(test)]
mod tests {
    use super::*;

    fn t(s: &str) -> Vec<String> {
        tokens(s, false)
    }

    #[test]
    fn folding_forgives_spelling() {
        for (a, b) in [("woh", "vo"), ("yeh", "ye"), ("nahin", "nahi"), ("kia", "kya"), ("theek", "thik"), ("zyada", "jyada"), ("phir", "fir"), ("accha", "acha")] {
            assert_eq!(fold(a), fold(b), "{a} vs {b}");
        }
        assert_ne!(fold("hai"), fold("hain"));
    }

    #[test]
    fn alignment_finds_mistakes() {
        let ops = align(&t("woh flow confusing hai"), &t("woh flo bahut confusing hai"));
        assert_eq!(errors(&ops), 2);
        assert!(ops.contains(&Op::Wrong { want: "flow".into(), got: "flo".into() }));
        assert!(ops.contains(&Op::Extra { got: "bahut".into() }));
        let ops = align(&t("kal ki meeting"), &t("kal meeting"));
        assert_eq!(ops, vec![Op::Same { word: "kal".into() }, Op::Missing { want: "ki".into() }, Op::Same { word: "meeting".into() }]);
    }

    #[test]
    fn scores_and_summary() {
        let a = score_clip("h01", "Kal ki meeting ka update bhej do.", "kal ki meeting ka update bhej do", 500);
        assert_eq!((a.errors_strict, a.errors_loose, a.words), (0, 0, 7));
        let b = score_clip("h16", "mujhe nahi pata woh kab aayega", "Mujhe nahin pata vo kab aayega.", 700);
        assert_eq!(b.errors_strict, 2);
        assert_eq!(b.errors_loose, 0);
        let r = summarize(vec![a, b], "0.9.1", "m", "GPU");
        assert!(r.wer_loose < r.wer_strict);
        assert!(markdown(&r).contains("Most common mistakes"));
    }

    #[test]
    fn wav_round_trip() {
        let p = std::env::temp_dir().join("parrot-eval-test.wav");
        let s: Vec<f32> = (0..1600).map(|i| (i as f32 / 50.0).sin() * 0.5).collect();
        write_wav(&p, &s).unwrap();
        let back = read_wav(&p).unwrap();
        assert_eq!(back.len(), s.len());
        assert!((back[100] - s[100]).abs() < 0.001);
        let _ = std::fs::remove_file(p);
    }

    #[test]
    fn sentence_ids_are_unique() {
        let mut ids: Vec<_> = HINGLISH_SET.iter().map(|(i, _)| *i).collect();
        ids.sort();
        ids.dedup();
        assert_eq!(ids.len(), HINGLISH_SET.len());
    }
}
