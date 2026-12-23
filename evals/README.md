# Parrot evals

Evals measure how accurate Parrot is, so every change can be checked: better, or worse?

## AI cleanup (runs on every build)

`cleanup.jsonl` holds sentences as spoken (`input`) and what Parrot should write (`expected`).
Each Windows build runs them through the same steps as a real English dictation and
posts the score on the build's summary page in GitHub Actions.

Add a case by adding a line. Keep `id`s unique; `tags` group the results; `accept`
lists other answers that are just as good (e.g. "6" for "six").

### What the first run found (v0.9.1)

68% of sentences right (45% with cleanup off), and the model sometimes **changed meaning**:
"twenty five thousand dollars" → "$250,000", "four thirty" → "3:40", "six am" → "6:00".
Fixes: a meaning guard (`src-tauri/src/guard.rs`) that rejects any cleanup with a number
or AM/PM that wasn't said, filler removal before and after the model, and formatting rules
for "2500 dollars" → "$2,500" and "at 10 30" → "10:30".

## Hinglish speech (in the app, your own voice)

In the Parrot widget, **Accuracy test** shows 40 Hinglish sentences on 40 everyday
topics (food, travel, cricket, payments, festivals, repairs…), 280 different words. Read each one once;
the clips stay on your computer (`%LOCALAPPDATA%\com.devsinghal.parrot\evals\hinglish`).
**Run test** transcribes them with the current model and settings and scores the result:

- **Word error rate (WER)**: the share of words that were wrong, missing or extra.
- **Strict** counts any spelling difference. **Loose** forgives Hinglish spelling variants
  (woh/wo, nahi/nahin, kya/kia, theek/thik, zyada/jyada) and treats number words and
  digits as the same ("do hazaar teen sau" = "2,300"). It's the headline accuracy.

Each run saves `report-<time>.json` and a readable `report-<time>.md` with the most
common mistakes, which point at what to fix (word list, spelling rules, model choice).
