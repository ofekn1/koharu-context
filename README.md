<h1 align="center">Koharu Context</h1>

<p align="center">A manga translator that translates a whole chapter at once, with the series as context.</p>

<p align="center">
<a href="../../releases/latest">Download</a> · <a href="#install">Install</a> · <a href="#limits">Limits</a> · <a href="#network-and-keys">Network and keys</a> · <a href="../../issues">Issues</a>
</p>

Koharu Context is a fork of [Koharu](https://github.com/koharu-rs/koharu), the ML manga translator, based on its release **0.83.5**. Koharu does the detection, OCR, cleanup and lettering. The fork changes how the translation is made, and adds what that needs around it. It isn't made or supported by Koharu's authors: please bring questions about the fork here, not to them.

## Why

A translator that works bubble by bubble sees one line at a time. It doesn't know who is speaking, what a character's name is in English, or that a joke started three bubbles ago, so names drift, the speaker's voice is lost and the tone goes flat.

The fork keeps that context:

1. **A series glossary,** *Characters & Terms*: each name and term with the English you chose for it, kept for every chapter of the series. A shared SFX glossary serves every series.
2. **Review** of the Japanese before anything is translated, so an OCR misreading is fixed once, at the source. Lines can be tagged with their type and who says them.
3. **Send** of the whole chapter in one call to one model, with the glossary, the tags and the series' notes, so every line is translated knowing the rest.
4. **Write** the result onto the page's text blocks, then letter and export as in Koharu.

## How it works

From a first launch to an exported chapter:

1. **Start a series.** The app opens on the series home. *New Series*, then *Add Chapter* with a folder of the chapter's page images.
2. **Find and read the text.** A new chapter has no text yet, so Review shows *0 of 0 reviewed*. Open the chapter and run *Process → Run Detection*, then *Run OCR*. Each model downloads the first time it's used.
3. **Review.** In the *Chapter* tab, step through the lines in *Review*. Fix what OCR misread, and add names to *Characters & Terms* as they come up. *Settings → Features* has three extras, off at first: each line's crop from the page above its Japanese, the who's who tags (who says a line, who it's said to and who it's about, which Send then includes), and Review's filter in *Properties*.
4. **Send.** Pick a model, check the estimate, and send the chapter. Each run is kept, with every call in full.
5. **Write** the run onto the text blocks. *Read its lines* shows the whole run first, each line beside its Japanese, with the English Koharu has now where it differs. If a few lines came out wrong, select them and open the *Ask* tab to talk them over with a model and pick a new version.
6. **Clean and letter.** *Process → Run Inpainting* removes the Japanese from the art. The English is lettered into each block in the series' font for its kind of line; adjust fonts and boxes on the canvas, and fix any text the overflow check flags.
7. **Export.** From *File → Export*, or the chapter's row on the series home, export the chapter as a CBZ (with ComicInfo.xml) or a folder of pages.

Every change goes in the chapter's history with who made it and why, and undo and redo survive a restart.

## What the fork adds

**The series**

- A **series home** as the start page: each series with its cover, its chapters and where each stands, export to CBZ or pages, and a backup of the whole series to one zip, with its restore.
- **Characters & Terms**, the series' glossary, with a search, a scan for names that aren't in it yet, and CSV import and export.
- **Series fonts:** in the series' *Fonts* tab, pick a font for each kind of line: dialogue, thoughts, narration, SFX, background and off-panel text. Every chapter letters in them. A chapter keeps its own copy, so changing the series' fonts never re-letters a finished chapter; in the chapter, *Apply* shows what would change first.
- A **shared SFX glossary** for every series. A block's Japanese and English can be picked from it.
- **The Gallery,** off until turned on in *Settings → Features*: search manga sites, start a series from one, and add its chapters as numbered chapters. See the [gallery guide](docs/gallery.md).

**The chapter**

- **The Chapter tab,** in place of Koharu's Agent tab, as three steps: *Review*, *Send* and *Write*.
- **Send** on Claude Sonnet 5.5 through OpenRouter by default, or another OpenRouter model, a model on your own Gemini, OpenAI, Claude, Grok, DeepSeek or MiniMax key, or a model on your PC in LM Studio, Ollama or Unsloth Studio. It shows an estimate and a cap before it sends, can be stopped mid-run, and keeps every run. A line that comes back with Japanese still in its English is asked for again.
- **Ask,** a chat about the lines you pick: ask what a line plays on or whether the tone is right, or ask for new versions, and use the one you like. With a model that reads images, it can also see the page itself.
- **Tags** on every text block: the line's type, whether to translate it, and, once *Who's who tags* is on in *Settings → Features*, who says it, who it's said to and who it's about.
- **Text tools** in the File menu: find and replace across the chapter, and a script's export and import.
- **Lettering checks:** an overflow check, and pages dragged into a new order safely.
- **Cleanup that finishes the job:** *Run Inpainting* cleans whatever text is left on a page you've partly cleaned by hand with *Remove*, instead of skipping the page.
- **Page Up and Page Down** turn the page in the editor. Change them in *Settings → Shortcuts*.
- **Unload frees the GPU:** *Unload* beside *Run* gives the memory back, so a model in LM Studio or another app can use it.
- **Read mode,** Koharu's reader: *Read* in the title bar shows the chapter's pages alone, as two-page spreads in a wide window, turning right to left. Hold `O` for the original page, and right-click a line to leave a note on it for when you're back in the editor. See the [reader guide](docs/reader.md).

**History**

- **Chapter history:** every change recorded with who made it and why. Undo and redo survive a restart, and the *History* panel takes an entry back.

**Reading the Japanese**

- **The Read tool** (Text, R): drag a box over a line Detection missed, and it becomes a text block in its place in the reading order, read by OCR and cleaned.
- **Two more OCR engines:** Hayai OCR v2.7 (the fork's default) and `manga-ocr-ar-experimental`, beside Koharu's own, Hayai OCR v2 among them. See [Models the fork adds](#models-the-fork-adds).

**For agents (optional)**

- **An MCP server,** off until turned on in Settings, *MCP server*. An agent on the same PC, such as Claude Code or a model in LM Studio, can read a series' glossary, add and change its entries, open and read a chapter, look at a page or a part of it enlarged, tag lines, check the OCR with a second engine, flag lines for you, read the chapter's history, and unload the models to free the GPU. Its changes are its own undo steps, each with its reason in the history.
- **Five skills** that say how to use it, in [`.claude/skills`](.claude/skills): `new-series` sets up a series' glossary, notes, style and fonts, `prep-chapter` gets a chapter ready for Send, and `check-ocr`, `check-translation` and `check-lettering` check one. The server gives them as prompts too, so they work in any app that shows MCP prompts.

**Privacy**

- Koharu's usage analytics and updater are off, and so are Chromium's own calls to Google. See [Network and keys](#network-and-keys).

## Limits

- **Windows only.** The release is a Windows installer. Koharu's code still builds for macOS and Linux, but the fork has only been used on Windows.
- **The installer is unsigned,** so Windows SmartScreen warns the first time. See [Install](#install).
- **Send needs a model:** your own API key (OpenRouter, Gemini, OpenAI, Claude, Grok, DeepSeek or MiniMax), or a model server on your PC (LM Studio, Ollama or Unsloth Studio). A hosted Send is a paid call to that provider, made only when you press Send.
- **No auto-updater.** A new version is a new installer, run over the old one. Watch the [releases](../../releases).
- **It stays on Koharu 0.83.5.** Koharu's later releases changed the project format; the fork takes their useful pieces one at a time, not whole.
- **Rough parts.** `manga-ocr-ar-experimental` is experimental. The MCP server and the example skills are for people who already use agents. Expect some screens to explain less than they should.
- **Models are large.** Detection, OCR and cleanup models, and the runtime packages for your GPU, download on first use, several GB in all.

## Install

### Requirements

- Windows 10 or 11, 64-bit.
- A GPU is strongly recommended. NVIDIA GPUs run on CUDA (Turing or newer, with a current driver); others on Vulkan. CPU works, much more slowly. Koharu's [hardware guide](https://koharu.rs/hardware) has the details.
- The editor canvas uses WebGPU, so keep the graphics driver current even on CPU.

### Installing

1. Download `koharu-context_<version>_x64-setup.exe` from the [latest release](../../releases/latest). The release notes give its SHA-256; to check it, run `Get-FileHash <file>` in PowerShell.
2. Run it. SmartScreen says *Windows protected your PC*: click *More info*, then *Run anyway*. The installer isn't signed, which is why it warns.
3. It installs for the current user, into `%LOCALAPPDATA%\koharu-context`. No administrator rights are needed.

It installs **beside** Koharu, if you have it: the two share no models, settings, keys or projects, so you can keep both. They can't run at the same time.

To update, close the app and run the new installer over the old one. On the same version it asks *Add/Reinstall components* or *Uninstall*: pick the first.

### A model for Send

Open **Settings → Providers** and either:

- put in an **API key**: OpenRouter for the default model, or a Gemini, OpenAI, Claude, Grok, DeepSeek or MiniMax key under its own name; or
- run **LM Studio's** server, **Ollama** or **Unsloth Studio** on your PC and check its address there. Ollama and Unsloth Studio go under *OpenAI-compatible*, which starts at Ollama's address, so Unsloth Studio needs its own put in.

Send's model picker lists what each one offers, and its *Set as default* makes the model it shows, at its effort, the one Send and Ask start on. Keys are kept in Windows Credential Manager, never in a file: see [Network and keys](#network-and-keys).

### Where it keeps your data

| What | Where |
|---|---|
| The app, its models and runtimes, browser data and logs | `%LOCALAPPDATA%\koharu-context` (models in its `store` folder) |
| Settings | `%USERPROFILE%\.koharu-context\config.toml` |
| API keys | Windows Credential Manager, entries named `*.koharu-context` |
| Projects and series | `Documents\Koharu Context`. Each series is a folder under its `Series` folder, with `series.json` (the glossary and the chapter list), the cover, the chapters, Send's runs, and backups of `series.json`. |
| The SFX glossary | `sfx.json` in the `_shared` folder beside the series |

### Uninstalling

Uninstall from *Settings → Apps → Installed apps*, `koharu-context`.

- The uninstaller asks whether to **delete the application data**. That deletes all of `%LOCALAPPDATA%\koharu-context`, the downloaded models included. Leave it unticked if you'll install again, so the models don't download again.
- Your projects and series in `Documents\Koharu Context` are never touched. Delete the folder yourself if you want them gone.
- Settings stay in `%USERPROFILE%\.koharu-context`, and keys in Credential Manager (*Windows Credentials*, the entries ending `.koharu-context`). Remove them by hand to leave nothing behind.

### Building from source

You need:

- [Rust](https://www.rust-lang.org/tools/install) 1.97.1
- [Bun](https://bun.sh/) 1.3.14
- [LLVM](https://llvm.org/) 22.1.8, for libclang (set `LIBCLANG_PATH`, such as `C:\Program Files\LLVM\bin`)
- Visual Studio 2022 Build Tools with C++
- Ninja on `PATH` (the Build Tools ship it in `Common7\IDE\CommonExtensions\Microsoft\CMake\Ninja`)
- Node.js 24 LTS

```powershell
bun install      # also installs the pinned Tauri CLI
bun dev          # a debug build in a window
```

The first build takes a while (about 15 minutes) and `target` grows to between 15 and 20 GB. CUDA, libtorch and llama.cpp aren't compiled: the app downloads them when it runs. A debug build uses the installed app's model store, so install the release first if you don't want models downloaded twice.

To build the installer:

```powershell
cargo tauri build --bundles nsis
```

It's written to `target\release\bundle\nsis\`. Releases on this repo are built by GitHub Actions ([`release.yml`](.github/workflows/release.yml)), which also scans the binaries for local paths and writes the checksum.

## Network and keys

### Where your keys go

- Keys are kept in **Windows Credential Manager**, one entry per provider. They're never written to `config.toml`, which holds addresses and choices only, and Settings never shows a key back, only *Configured*.
- Keys are sent only to their own provider, in a request header, never in a URL. They don't appear in logs, runs, series files or exports: this was checked after a real Send by searching every file the app wrote.
- The MCP server never returns a key.

### Every outbound call

Nothing connects at launch, apart from the Gallery's site when it's on (below). Each of these happens on first use:

| What | Where it goes | When |
|---|---|---|
| Models (detection, OCR, cleanup, local LLMs) | `huggingface.co`, at pinned revisions | The first time a stage or model needs one |
| Runtime packages (CUDA, torch, llama.cpp, diffusion) | `github.com/koharu-rs/*` release assets, `pypi.org` | The first time the runtime needs one |
| ROCm runtime | `stable.repo.amd.com` | Only on AMD GPUs |
| Send on OpenRouter | `openrouter.ai` | The public model list and prices when the picker opens; your key's spend while an OpenRouter model is picked; the Send itself |
| Send on another key | `generativelanguage.googleapis.com`, `api.openai.com`, `api.anthropic.com`, `api.x.ai`, `api.deepseek.com`, `api.minimax.io` | That provider's model list when the picker opens, only with its key set; the Send itself |
| Koharu's own translators | the above, plus DeepL, Google Cloud Translation and Caiyun | Only if you pick one as Koharu's translator, with its key |
| A model server on your PC | LM Studio, Ollama or Unsloth Studio, at the address in Settings (`localhost` by default) | The model list when the picker opens; loads, unloads and Sends |
| The Gallery | the manga sites in the [gallery guide](docs/gallery.md) | Only with the Gallery on: the Gallery page's searches, lists and covers; a linked series' home, which asks its site for new chapters when it opens, at launch too if it's the series showing; the chapters you add; and a sign-in you start |

On OpenRouter, Send asks only for providers that don't keep prompts for training. A Send on another provider's key follows that provider's own policy.

### What it doesn't do

- **No analytics.** Koharu's usage analytics are compiled in but switched off.
- **No update checks.** Koharu's updater is removed.
- **No crash reports.** Sentry is only built in when a build sets `SENTRY_DSN`, and releases don't.
- **No calls to Google from the browser engine,** except one. Chromium's component updates, Safe Browsing and background networking are off, and it resolves only `localhost`, apart from `*.gvt1.com`, where it gets spell-check dictionaries. With the Gallery on, it resolves every host, so a site's sign-in window can load the site's pages. The main window itself loads nothing from the internet.
- **Fonts** are your system's and the bundled ones; none are downloaded.

### The MCP server

Off until you turn it on in Settings, *MCP server*. It listens on `127.0.0.1` only (port 4100 by default), refuses any request without its token, and refuses requests from web pages. Its token is in Credential Manager too.

## Models the fork adds

Koharu downloads each model from Hugging Face the first time it's used. The fork adds two OCR models to Koharu's:

- [Hayai OCR v2.7](https://huggingface.co/JustANormalTinkerer/hayai-ocr-v2.7-supernova), Apache-2.0. The default OCR engine.
- [manga-ocr-ar-experimental](https://huggingface.co/muscgab/manga-ocr-ar-experimental), **CC BY-NC-SA 4.0: non-commercial use only.** The non-commercial term covers the model's weights, not the fork's code. Settings, *Pipeline* says so when you pick it.

Koharu's own models and their sources are listed in its [README](https://github.com/koharu-rs/koharu#machine-learning-models).

## License and credit

Koharu is Copyright 2025-2026 Mayo Takanashi and Koharu contributors, dual-licensed under the [MIT License](LICENSE-MIT) or the [Apache License, Version 2.0](LICENSE-APACHE), at your option. Its copyright notices are kept unchanged. The fork's own changes are licensed the same way.

[`NOTICE`](NOTICE) names the base release and summarizes what the fork changed, and `CHANGES-FROM-UPSTREAM.txt` lists every file this copy adds, changes or leaves out compared with Koharu 0.83.5.

If the fork is useful to you, Koharu is what made it possible: consider [sponsoring its author](https://github.com/sponsors/mayocream).
