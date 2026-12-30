# Hey

Local AI app for Windows. It runs MoE models on your own PC: on the processor, or on a dedicated graphics card when the PC has one. License: [MIT](LICENSE).

## Ways to use Hey

| Where | How | Good for |
|---|---|---|
| Desktop | Start `Hey.exe` | Chats, files, pictures, models, settings |
| Quick window | Click the tray icon | A fast question while you work |
| Selected text | Select text in any app, press **Ctrl+Alt+H** | Answer, improve, explain, summarize, fix or translate it |
| Terminal | `hey how does rain form` | Scripts, files, tasks on this PC |
| API | `http://127.0.0.1:4747/v1` (OpenAI format) | Your other apps |
| Phone | A chat app that calls the API | The PC's model on Android |

**First start:** Hey looks at the PC and offers a model that fits it (Ling Tiny 8B, Liquid Vision 2B for pictures, and Nemotron 30B with about 28 GB RAM or more). More models: "Models" at the bottom left. "Test" there shows if a model works well on this PC.

### Desktop and quick window

- Type and press Enter. Shift+Enter makes a new line, Esc stops the answer.
- Attach files with the paperclip, or drop or paste them: text, code, csv, json, pdf, docx, pictures. If you send a file without a question, Hey asks the model to explain it. Scanned PDFs work too: the Hey window reads the pages like pictures (about 5 seconds per page, more with many formulas, at most 40 pages). A model that cannot see gets the text in the picture. For maths and physics pictures, first download the formula reader (Settings > Images > Read formulas in pictures, 200 MB): it reads powers, fractions and integrals. Click "Text read from the image" to check them before you send.
- Globe: web search (on by default). Hey answers after one search; the "Look deeper" button below that answer opens web pages for a fuller one. Wrench: the model can use files and PowerShell; it asks before it runs a command or deletes something.
- "Think": how long the model thinks first: Off, Low, Medium, High. Longer is better for hard questions, but slower. New chats start with Off; change that in Settings > Models > Thinking in new chats.
- Scissors button: short answers for this chat. The model is told to answer in a few sentences, so an answer ends sooner. It is off again in a new chat. Small models do not always obey.
- Role: in a new chat, pick saved instructions, for example "Translator". Make one with "Make a role…" or in Chat settings.
- **Preview** on an HTML or SVG code block shows the page at once. It runs in a closed box: no internet, no files.
- Speaker under an answer: a Windows voice on this PC reads it. Click again to stop.
- Star a chat to keep it at the top. The bin next to the search box deletes all chats without a star, after a question.
- Hey makes a backup of your chats once a day and keeps the last two. If the chat file is damaged, the newest backup comes back by itself.
- Text and files that you did not send yet stay with their chat until you quit Hey.
- Microphone: speak in English. `/image a red fox in snow`: make a picture. Both need their own model first (Settings > Voice; Models > Image models).
- Your location (Settings > General, or `hey config set location "Karachi, Pakistan"`): the model uses it for local news, weather and prices. It stays on this PC, but a web search can contain it.
- Temporary files (Settings > About): shows their size and deletes them. Chats, pictures and models stay.

### Selected text from any app

1. Select text in any app: browser, mail, PDF, editor.
2. Press **Ctrl+Alt+H**. The quick window opens with the text.
3. Click a choice in the menu, or press its number: 1 Answer, 2 Improve, 3 Explain, 4 Summarize, 5 Make Detailed, 6 List Key Points, 7 Autocomplete, 8 Fix Grammar & Spelling, 9 Translate to (choose the language next to it). Or type your own question about the text.

What you copied before stays in the clipboard. Change the key, or turn it off, in Settings > General > Selected text hotkey.

### Terminal

Turn on Settings > CLI > "Add hey to PATH", or use the full path `cli\hey.exe`.

```
hey how does rain form                 ask a question
hey                                    chat in the terminal (/help lists its commands)
hey -C and why?                        continue the last chat
hey -f report.pdf "sum this up"        ask about a file
type notes.txt | hey summarize this    ask about piped text
hey -x list the 5 biggest files here   the model may use tools on this PC
hey --effort low <question>            think first (low, medium, high)
hey models                             list the models
hey --help                             everything else
```

### API for other apps

- Address: `http://127.0.0.1:4747/v1`. Most apps with an "OpenAI compatible" or "custom provider" setting work.
- If another app already uses port 4747, Hey takes a free one and tells you the new address. Settings > API and `hey status` always show the real one.
- Model: a name from `hey models`. API key: none on this PC, if you did not make one. If an app wants one, type any word.
- Example code for curl, Python and JavaScript: Settings > API.
- Long texts: a model starts with 8,192 tokens (Settings > Models > "Default context"). When a request needs more, Hey raises it by itself until the model unloads, and says so in the header `x-hey-warning`.
- An app that sends long texts (a coding agent, for example) is slow at the first message on a PC without a graphics card: the model must read it all. Hey keeps read texts on disk (up to about 8 GB, 30 days), so the same text is ready in seconds the next time. To switch this off and delete them: Settings > Models > "Keep read texts on disk".

### Phone (Android)

The phone shows the chat and the PC does the work, so the PC must be on and awake (check the sleep time in Windows > Power).

On the PC:

1. Settings > API: turn on "Other PCs on the network". Hey makes an API key. Then click "Restart engine".
2. If Windows Firewall asks, allow Hey for the type of your network (private or public).
3. Find the address of the PC: type `ipconfig` and look for "IPv4 Address", for example `192.168.1.20`.

On the phone, on the same Wi-Fi:

1. Install [RikkaHub](https://github.com/rikkahub/rikkahub) (recommended). Another choice is [LMSA](https://github.com/techmitten/LMSA).
2. Add a provider of the type OpenAI. Address: `http://192.168.1.20:4747/v1` (use your own number). Paste the API key.
3. Pick a model.

Away from home: install [Tailscale](https://tailscale.com) on the PC and the phone with the same account, and use the PC's Tailscale address (`100.x.y.z`) in place of `192.168...`. It also encrypts the connection.

- Never open the port in your router.
- Keep the key secret: with it, someone can also delete models. Without Tailscale the text and the key are not encrypted, so use that only on your own Wi-Fi.
- Web search, tools and saved chats are parts of Hey's own windows. The phone app does not get them from Hey.
- Status: the network switch and the key check are tested. The phone apps are chosen from their descriptions and not tested with Hey yet.

## What is built

- `hey.exe` = CLI + shared engine (`hey serve`) + OpenAI-compatible API.
- `Hey.exe` = desktop chat window (Tauri 2 + React, in `app\`). Chats are stored in `%APPDATA%\Hey\hey.db`.
- Tray icon (click = quick window, right click = menu; "Open in full window" or the menu opens the full window), the quick window, window leases, Quit. A dot on the icon (tray and taskbar) shows the state: red = no model loaded, yellow = a model loads, green = ready, blue = the AI writes.
  - `Hey.exe --tray` starts hidden in the tray. A second `Hey.exe` shows the first one.
  - The quick window snaps into the bottom-right corner (taskbar bottom or right), can be resized, and remembers its size (`%APPDATA%\Hey\quick-window.json`).
  - Settings: `hey config set close_to_tray false` (the close button quits), `hey config set global_hotkey Alt+Space` (off by default). Select text in any app and press Ctrl+Alt+H: a menu shows what Hey can do with it (`selection_hotkey`, `none` = off).
  - Models page > **Test**: 8 short tasks show if a model works well on this PC (about 1 to 3 minutes).
- Models page ("Models" at the bottom left of the full window): installed models with facts, speed and last use; Load, Unload, Chat, rename, CLI/API default, Show in folder, Delete (Recycle Bin). Suggested models (`app\src\lib\catalog.ts`, sizes live from Hugging Face), Hugging Face search, any URL.
  - Models of other apps: Hey also lists the GGUF models that LM Studio, Ollama and the Hugging Face folder already have on this PC, with the app's name as a tag, so you do not download them again. Hey only reads these files and never deletes them. Settings > Models: the switch "Models of other apps", and "One more models folder" for a folder in another place. An Ollama model works only when its file holds the chat format.
  - Ready searches below the search field: "Popular now", "Uncensored", "Finetunes", and famous model families (Qwen, Gemma, LFM and more). One click fills the list. The details window gives each file a quality hint ("Good balance" for Q4) and marks one file "Best for this PC".
  - Tool steps: one answer stops after 20 tool steps, so a model cannot loop without end. Change it in Settings > General ("Tool steps in one answer", 5 to 100) or with `hey config set tool_steps 50`.
  - Tool time: each tool step shows how long it took. No tool runs longer than 5 minutes: Hey stops it and tells the model. Change it in Settings > General ("Longest time for one tool", 1 to 60 minutes) or with `hey config set tool_minutes 10`. For `run_shell` the model can set its own, shorter limit (`timeout_s`, default 60 s).
  - The engine owns all downloads: `<file>.part` + `<file>.part.json`, Range resume, size + SHA-256 check, then rename. Unfinished downloads continue when the engine starts (`auto_resume_downloads`).
  - CLI: `hey pull <owner/repo>` lists the GGUF files; `hey pull <owner/repo> <file>` or `hey pull <url>` downloads. Ctrl+C pauses.
- CLI tools, REPL and CLI chats.
  - `hey -x <task>`: the model can use 11 tools on this PC (PowerShell, read/write/edit files, list, find, search, make folder, move, delete to the Recycle Bin, system info). Code: `crates\hey\src\cli\tools.rs`.
  - Safety: the work folder is the current folder. Inside it, reading and changes run without a question; an overwritten or edited file goes to the Recycle Bin first. PowerShell commands and deletes show what they do and ask `Run? [y/N/a]`. A path outside the work folder always asks, even with `-y`. With no terminal (a pipe, a script) every question is answered no.
  - `hey` alone = chat in the terminal (`/help`, `/model`, `/think`, `/clear`, `/save`, `/exit`). `hey -C <question>` continues the last CLI chat, `--chat <id>` a given one. `hey chats list|show <id>|export <id> [--md]|delete <id>`.
  - CLI chats are saved in `hey.db` with `source = cli`. The desktop app does not list them; `hey chats list` does. A CLI chat that you did not use for 30 days is deleted by itself.
  - Settings: `hey config set cli_tools true` (tools on by default), `hey config set tool_trust.run_shell allow|ask|deny`.
- Tools in the desktop app and quick window, web tools.
  - The wrench button next to the model picker turns tools on or off, for all chats. The work folder is `workspace` next to `Hey.exe` (made on first use; the folder button opens it).
  - Questions come as a card in the chat (Run, No, Always). When the window is hidden or not in front, Windows shows a notification.
  - 13 tools: the 11 from the CLI (`delete_path` now takes many paths) plus `web_search` and `web_fetch`. `search_text` uses ripgrep (`rg.exe`) when it is on PATH.
  - Never changed: drive roots, Windows, Program Files, ProgramData, the home, Desktop, Documents and Downloads folders themselves. Commands like `format`, `shutdown` or a recursive delete of a drive are refused.
  - **Web search is on by default** (setting `web_tools`): `web_search` and `web_fetch` work without `-x` and with the wrench off. Off: `hey config set web_tools false`, `--no-tools` for one question, or the globe button in the app. If a model says that it cannot search while web search is on, Hey searches for your question and gives it the results (English answers only).
  - `web_search` uses Exa, then Tavily, when their keys are set (`hey config set exa_api_key <key>`, `tavily_api_key`), else DuckDuckGo. The keys are stored as plain text in `settings.json`. `web_fetch` opens only public addresses and runs without a question. When a site does not let programs in, Hey opens the next search result.
  - **No internet:** Hey checks the connection about every 30 s (a small request to `www.gstatic.com/generate_204`, then `www.msftconnecttest.com/connecttest.txt`; nothing about you is sent). After two failed checks the web tools are left out and the globe button is disabled with the reason. When the internet is back, they return by themselves. Your saved switch does not change. With web search and both tool switches off, Hey does not check.
- Compare engines (Settings > Engine): a speed test of the Hey engine against the newest llama.cpp on this PC, 5 minutes at most. Reading and writing in tokens per second. Code: `crates\hey\src\engine\compare.rs`.
- Engine updates with a test, a choice between the built-in Hey engine and a downloaded llama.cpp (Settings > Engine), `hey cleanup`, moved-folder fix, rotating logs, models are in RAM only once (Granite 7.8 -> 4.9 GB). Code: `crates\hey\src\engine\update.rs`, `crates\hey-core\src\builds.rs`, `crates\hey\src\logs.rs`.
- Voice input. The mic button in the chat box turns English speech into text with whisper.cpp, on this PC. Enter stops, Esc cancels; the text is never sent by itself and the audio is never saved. Get a voice model in Settings > Voice (base.en, 148 MB). Code: `crates\hey\src\voice.rs`, `app\src-tauri\src\voice.rs`.
- Pictures. stable-diffusion.cpp `sd-server` with SD-Turbo + TAESD, about 15 to 22 s per 512x512 picture on a laptop CPU. When "Use the graphics card for pictures" is on (Settings > Engine, or `hey config set gpu_images on|off|auto`), pictures run on the card: about 6 s on a 4 GB card. Chats have their own switch ("Use the graphics card for chats", `gpu`), because an old card can make pictures faster and chats slower. Both are on by themselves with a dedicated card of 4 GB or more. If a picture fails on the card, Hey makes it on the processor.
- A model too big for the graphics card. The app asks once per chat: "Run anyway" puts a part of the model on the card, "Run without GPU" runs it on the processor. The chat keeps the choice. The CLI and other apps are never asked: `hey --no-gpu` or the request field `"hey_gpu": "off"` (or `"on"`) chooses.
  - Desktop: ask a tool model ("make me a picture of a fox"), or type `/image <prompt>`. Live progress with Cancel; Save as, Copy, variations, new seed.
  - CLI: `hey image -o fox.png a red fox in snow`. API: `POST /v1/images/generations` (OpenAI shape).
  - Image models go in the `image-models` folder (Models page → Image models). Pictures are saved in `%APPDATA%\Hey\images` (Settings → Images). Code: `crates\hey\src\engine\images.rs`.
- Attachments, Settings pages, PATH, background mode, first run.
  - Attach files (paperclip, drop, paste; `hey -f`): text, code, csv, json, md, pdf, docx for any model (scanned PDFs and text in pictures: only in the Hey window); images for vision models (saved in `%APPDATA%\Hey\attachments`). Code: `crates\hey\src\attach.rs`.
  - Quick read: without a graphics card, the model gets only the parts of a long file that fit the question, so the answer starts in seconds. An info line says so; "Read everything" (CLI: `--full`) reads the whole file. Switch in Settings > Models.
  - Search by meaning: an extra download (115 MB, Settings > Models). Quick read then also finds parts that say it in other words or in another language. The first question about a long file takes 10 to 60 seconds more, once; files over 300,000 characters are searched by words only. Folder `search-model`. Code: `crates\hey\src\engine\meaning.rs`.
  - Settings (gear at the bottom left): General, Models, Downloads, Images, Voice, Tools, API (with background mode), CLI, Engine, About. Same checks as `hey config set`; the engine re-reads them, and "Restart engine" applies port, folder, LAN, threads, two-models changes.
  - Start at login and background mode use `HKCU\Software\Microsoft\Windows\CurrentVersion\Run` (`Hey` and `Hey Engine`); "Add hey to PATH" changes only the user PATH. Dev uses `HKCU\Software\Hey-dev`. Code: `crates\hey\src\setup.rs`.
  - The Hugging Face token lives in Windows Credential Manager. Per-model context and sampler values on the Models page ("Model settings").
- App updates: Hey looks on GitHub once a day for a new version, shows a Windows notification, and updates itself after a click (Settings > About). If the new version does not start, the old one comes back. `hey config set update_check false` turns the check off.
- Thinking levels: Low = 256 tokens (512 for models with 5 billion parameters or more), Medium = 1,024 (the default when thinking is on), High = no limit. API apps can send `reasoning_effort`.
- Speed (Ling Tiny on an i5-8250U): llama.cpp alone 15.4 tokens a second, CLI 14.2, desktop 13.1.

## What a user needs

Windows 10 or 11 (64-bit) and a model; Hey offers one at the first start. The zip holds the engines and the Visual C++ runtime files. The window uses WebView2: Windows 11 has it, and most Windows 10 PCs too. If it is missing, Hey says so and offers the setup file from Microsoft.

1. Unzip the whole zip into a folder of your own, for example `C:\Users\<you>\Hey` (not `C:\Program Files`, because Hey writes next to itself).
2. Start `Hey.exe`.
3. Windows can say "Windows protected your PC", because Hey has no paid signature. Take the zip only from this project's Releases page, then click **More info** and **Run anyway**.

## Run and build

| Command | What it does |
|---|---|
| `run.bat` | Dev desktop app with hot reload. It starts the dev engine itself. Chats in `%APPDATA%\Hey-dev`. |
| `run.bat engine` | Dev engine only, in this window (Ctrl+C stops it). It prints the API address. |
| `run.bat how does rain form` | Dev CLI. Same as `hey how does rain form`, with dev settings. |
| `build.bat` | Tests, release build, portable folder `dist\Hey\`, smoke check. Never deletes `dist\Hey\models\`. |
| `release.bat` | The whole release: asks for the new version, tests, builds, makes `dist\Hey-<version>-windows-x64.zip` (no models or user files), and Claude Code writes the notes from the commits since the last release. Then it commits, pushes and makes the GitHub release, without another question. Needs `gh auth login` once. |

Both call `scripts\run.ps1` / `scripts\build.ps1`. Needs Rust (MSVC) and Node.js. They run `npm ci` in `app\` only when `package-lock.json` changed.

## Dev overrides (environment variables)

| Variable | Default | Meaning |
|---|---|---|
| `HEY_DEV=1` | off | Data in `%APPDATA%\Hey-dev` and `%LOCALAPPDATA%\Hey-dev`, API port 4748 by default, own engine lock. `run.ps1` sets it. |
| `HEY_MODELS_DIR` | `<app>\models` | Models folder when `models_dir` is not set. `run.ps1` uses the folder in `dev-models.txt` (one line, not in git), else `models` in the project. |
| `HEY_LLAMA_DIR` | `<app>\engine\llama` | llama-server folder. |
| `HEY_LLAMA_SRC` | `engine\llama` | Where the scripts copy llama.cpp b13526 from. When it is missing, they download it and check its SHA-256. |
| `HEY_FORMULA_DIR`, `HEY_SEARCH_DIR` | `<app>\formula-models`, `<app>\search-model` | Folders of the formula reader and of search by meaning. |
| `HEY_DATA_DIR`, `HEY_RUNTIME_DIR` | see above | Used by tests for a private data set. |
| `HEY_IDLE_SECS` | — | Tests: idle unload after N seconds. |
| `HEY_FAKE_FREE_RAM_MB` | — | Tests: pretend free RAM. |
| `HEY_HF_BASE` | `https://huggingface.co` | Tests: a local Hugging Face stand-in. |

`<app>` = the folder above `cli\` (in dev: `target\debug`).

## Tests

- `cargo test --workspace` — unit tests + gateway tests with a fake llama-server (fast, no model).
- `cargo test -p hey --test real_granite -- --ignored --nocapture` — real engine + Granite on this PC (about 70 s).
- `python tests/smoke_openai.py http://127.0.0.1:4748/v1` — the official `openai` Python client against a running engine.
- `cd app && npm test` — UI unit tests and UI smoke tests (send, stop, regenerate, edit, export) with a fake engine.
- `node tests/desktop_qa.mjs <step>` — drives the real window. Start it with `set WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS=--remote-debugging-port=9333` then `run.bat`. Steps: `state`, `send <text>`, `wait`, `model <name>`, `shot <name>` (to `%TEMP%\claude-shots`), `tray [double|close:main|<menu id>]`, `windows`, `focus <window>`, and more in the file. `set HEY_QA_WIN=quick` drives the quick window.
- `powershell -ExecutionPolicy Bypass -File tests\lifecycle.ps1 -Models D:\LLMTest\models -Model granite-4.0-h-tiny-Q4_K_M` — the built app: tray start, second start, leases of the full window, Quit (about 3 min).

## Faster reading

`engine-patch` has Hey's own code for the CPU part of llama.cpp: reading a text is 1.2 to 2 times faster on processors with AVX2 and no graphics card, with the same quality. Models with `iq4_nl` tables, such as Nemotron, also write 7 to 10 % faster. The scripts put `ggml-cpu-haswell.dll` into `engine\llama`. After a change there, or for another llama.cpp version: `engine-patch/build.sh <folder with the llama.cpp source>` (Git Bash and gcc from mingw-w64). It builds the file and compares 1,584 results with the original code.

## CLI shell limits

These are rules of cmd and PowerShell, not of hey (also in `hey --help`):
- `& | > <` are special characters. Put the question in quotes (`hey "is 2 > 1"`), or pipe it from a file (`type question.txt | hey`).
- PowerShell: an apostrophe starts a string. `hey what's up` breaks; type `hey "what's up"`. `?` and `*` pass through as they are.
- cmd: `%WORD%` is replaced by the variable value.
