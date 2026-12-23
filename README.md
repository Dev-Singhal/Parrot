# Parrot

Dictation tool because typing can get painful, especially in bed.

**Hold a hotkey, speak, let go — your words appear wherever your cursor is.**
Parrot runs entirely on your own computer. Your voice never leaves your laptop.

## How to use

1. Install Parrot and open it (tick "Create desktop shortcut" at the end of the installer). The Parrot widget opens: shortcuts, language, your words, and pill position all live there. Closing it keeps Parrot running in the background; open Parrot again any time to bring it back.
2. The first time, Parrot downloads its speech model (~875 MB, one time only).
3. Click into any text box — ChatGPT, Claude, Slack, Word, WhatsApp, anywhere.
4. **Hold <kbd>Ctrl</kbd> + <kbd>`</kbd>**, speak, then release. The text is typed for you.

Tap <kbd>Ctrl</kbd> + <kbd>Shift</kbd> + <kbd>`</kbd> (or use the tray menu) to switch between **English** and **Hinglish**. The pill shows **EN** or **HI** while you talk.

## What makes it different

- **Private and offline.** Speech recognition runs locally with [whisper.cpp](https://github.com/ggml-org/whisper.cpp). No accounts, no cloud, free.
- **GPU first, CPU fallback.** Parrot uses your graphics card for speed. If the GPU is busy (say, After Effects is rendering) it quietly switches to the CPU for that dictation and shows a small `CPU` badge.
- **Hinglish-first.** Built for people who switch between Hindi and English mid-sentence.
- **Crafted motion.** A small pill that reacts to your voice, instead of a settings-heavy window.

## Status

| Version | What's in it |
|---|---|
| v0.1 | Hold-to-talk, local Whisper on GPU with CPU fallback, paste at cursor, English / Hinglish toggle, animated pill |
| v0.2 | **AI cleanup** for English: removes "um"s, applies spoken corrections ("five hours, actually no, three" → "3 hours"), formats numbers and times |
| v0.3 | **Dedicated Hinglish speech model** ([Oriserve Whisper-Hindi2Hinglish-Apex](https://huggingface.co/Oriserve/Whisper-Hindi2Hinglish-Apex)) that writes Roman Hinglish directly |
| v0.4 | Settings window: personal word library (with "often misheard as" fixes), custom hotkeys, pill position |
| v0.5 | **Parrot widget** opens from the Start menu / desktop shortcut, drag-and-drop pill placement, macaw app icon |
| v0.6 | **Mac** (Apple Silicon, beta), fixed download links, website |
| v0.7 | **First-run walkthrough**, code-signing setup (SignPath), MIT License |
| v0.8 | **Auto-updates**, **Snippets** (say a phrase, paste saved text, with {fill-ins}) |
| v0.9 | **Rewrite by voice**, **hands-free** dictation (tap to start/stop), **light mode**, personal **stats** |
| v0.9.2 (next) | **Evals**: Hinglish accuracy test in the widget, AI cleanup eval on every build ([evals/](evals/)) |

## Tech

Tauri 2 (Rust) · whisper.cpp via `whisper-rs` with Vulkan GPU acceleration · Whisper large-v3-turbo (speech) · [Spokenly Cleanup 1](https://huggingface.co/spokenly/cleanup-1) on llama.cpp (cleanup) · plain HTML/CSS/Canvas UI with a Lottie parrot.

Windows installers are built automatically by GitHub Actions on every push (see the **Actions** tab → latest run → *Parrot-Windows-installer*).

Designed by [Dev Singhal](https://github.com/Dev-Singhal).

## License

MIT. See [LICENSE](LICENSE). Code signing policy: https://parrot-dictation.vercel.app/code-signing-policy
