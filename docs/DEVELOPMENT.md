# Developing Hey

How to run, build and test Hey from source. For the app itself, see the [README](../README.md) and the [user guide](GUIDE.md).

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

## Faster reading, and faster writing in long chats

`engine-patch` has Hey's own code for the CPU part of llama.cpp: reading a text is 1.2 to 2 times faster on processors with AVX2 but without AVX-VNNI or AVX-512 (most Intel Core chips of the 4th to 10th generation, AMD Zen 1 to 3), when no graphics card does the work, with the same quality. In chats longer than about 512 tokens, writing is faster too (after 2,400 tokens: Ling 19 % in `llama-bench`, LFM2.5 10 % with the 4 chat slots of Hey); in short chats it is the same. The scripts put `ggml-cpu-haswell.dll` into `engine\llama`. After a change there, or for another llama.cpp version: `engine-patch/build.sh <folder with the llama.cpp source>` (Git Bash, clang from LLVM and the Microsoft C++ build tools). It builds the file, compares 1,584 results with the original code and checks the attention code in 384 cases.
