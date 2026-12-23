# Parrot evals

Evals measure how accurate Parrot is, so every change can be checked: better, or worse?

## AI cleanup (runs on every build)

`cleanup.jsonl` holds sentences as spoken (`input`) and what Parrot should write (`expected`).
Each Windows build runs them through the same steps as a real English dictation and
posts the score on the build's summary page in GitHub Actions.

Add a case by adding a line. Keep `id`s unique; `tags` group the results.

## Hinglish speech (in the app, your own voice)

In the Parrot widget, **Accuracy test** shows 40 Hinglish sentences. Read each one once;
the clips stay on your computer (`%LOCALAPPDATA%\com.devsinghal.parrot\evals\hinglish`).
**Run test** transcribes them with the current model and settings and scores the result:

- **Word error rate (WER)**: the share of words that were wrong, missing or extra.
- **Strict** counts any spelling difference. **Loose** forgives Hinglish spelling variants
  (woh/wo, nahi/nahin, kya/kia, theek/thik, zyada/jyada) and is the headline accuracy.

Each run saves `report-<time>.json` and a readable `report-<time>.md` with the most
common mistakes, which point at what to fix (word list, spelling rules, model choice).
