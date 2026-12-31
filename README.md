<div align="center">

<img src="app/src-tauri/icons/128x128.png" width="96" alt="Hey logo">

# Hey

**Your own AI assistant, running on your own Windows PC.**

Chat, read files, search the web, make pictures and automate tasks.<br>
No account. No subscription. No graphics card needed.

[![Latest release](https://img.shields.io/github/v/release/sarfraznawaz2005/hey?color=4f46e5)](https://github.com/sarfraznawaz2005/hey/releases/latest)
[![Windows 10 and 11](https://img.shields.io/badge/Windows-10%20%7C%2011-4f46e5)](#get-started)
[![MIT license](https://img.shields.io/badge/license-MIT-4f46e5)](LICENSE)

### [Download Hey for Windows](https://github.com/sarfraznawaz2005/hey/releases/latest)

About 108 MB. No installer: unzip and run.

<img src="docs/images/image.png" width="760" alt="Hey making a picture of a red fox in snow on a local PC">

</div>

## Why Hey?

- **Private by design.** The AI model runs on your PC, and your chats and files are stored there. Only the features that need the internet use it, such as web search, and you can switch web search off with one click.
- **Made for ordinary PCs.** Hey focuses on MoE ("mixture of experts") models, which use only a small part of themselves for each word. That makes capable models usable on a laptop processor. Have a graphics card? Hey can use that too.
- **Ready in minutes.** On first start, Hey looks at your PC and offers a model that fits it. No command line, no Python, no setup guide.
- **More than a chat box.** One free app covers chat, documents, pictures, voice, web search, a terminal assistant and an API for your other apps.

## What you can do

| | |
|---|---|
| **Chat with your files** | Drop in PDFs, Word documents, code, spreadsheets as CSV, or pictures. Hey can read scanned pages too. |
| **Get help in any app** | Select text anywhere, press **Ctrl+Alt+H**, then fix, improve, explain, summarize or translate it. |
| **Search the web** | Get answers based on current pages, and press "Look deeper" for a fuller one. |
| **Make pictures** | Describe what you want. It takes about 20 seconds on a laptop processor, with no online service. |
| **Get things done** | Let the model work with files and run PowerShell. It asks before it runs a command or deletes something. |
| **Speak your prompt** | Turn English speech into text on your PC. The audio is never saved. |
| **Work in the terminal** | `hey how does rain form`, or pipe a file: `type notes.txt \| hey summarize this` |
| **Connect other apps** | An OpenAI-compatible API runs on your PC, so many existing apps can use your local model. |

<div align="center">
<img src="docs/images/chat.png" width="760" alt="Hey explaining Python code, with the speed shown below the answer">
</div>

## Get started

1. [Download the latest zip](https://github.com/sarfraznawaz2005/hey/releases/latest) and unzip it into a folder of your own, for example `C:\Users\<you>\Hey`.
2. Start `Hey.exe`.
3. Pick the model Hey offers, wait for the download, and ask your first question.

> **Windows shows "Windows protected your PC"?** Hey has no paid code signature yet. If you downloaded it from this project's Releases page, click **More info**, then **Run anyway**.

**You need:** 64-bit Windows 10 or 11, and disk space for a model (from about 1.3 GB). Small models need about 3 GB of free RAM; the biggest suggested ones need about 28 GB in total.

## Choose your model

Hey suggests models from Liquid AI, IBM, Qwen, NVIDIA, OpenAI and others, and can search Hugging Face for more. Before you download, it tells you whether a model will run on your PC. Models you already have in LM Studio or Ollama show up too, so you don't download them twice.

<div align="center">
<img src="docs/images/models.png" width="760" alt="A model card in Hey: it runs well on this PC, with its RAM use and speed">
</div>

## Faster on the PC you already own

Hey is built on [llama.cpp](https://github.com/ggml-org/llama.cpp) and adds its own processor code for reading your prompts and files:

| Model | Reading with Hey | Original llama.cpp | Gain |
|---|---:|---:|---:|
| Nemotron 30B | 29.2 tokens/s | 12.9 tokens/s | **2.3x** |
| Granite Tiny 7B | 67.7 tokens/s | 48.8 tokens/s | **1.4x** |
| Ling Tiny 8B | 63.8 tokens/s | 50.9 tokens/s | **1.3x** |

It also remembers what it has read. In one test, a long text took 230 seconds the first time and 2 seconds after the model was loaded again.

<sub>Median speeds on an Intel Core i5-8250U laptop without a graphics card, both on llama.cpp b13526. The speed of writing answers is the same. The extra speed applies to processors with AVX2 but without AVX-VNNI or AVX-512: most Intel Core chips of the 4th to 10th generation and AMD Zen 1 to 3. Other PCs use the original llama.cpp code. To measure your own PC, use Settings > Engine > Compare engines.</sub>

## Use it from your own apps

Point any app that accepts an OpenAI-compatible server to `http://127.0.0.1:4747/v1`:

```python
from openai import OpenAI

client = OpenAI(base_url="http://127.0.0.1:4747/v1", api_key="local")
reply = client.chat.completions.create(
    model="YOUR-MODEL",  # a name from the command: hey models
    messages=[{"role": "user", "content": "Name three rivers."}],
)
print(reply.choices[0].message.content)
```

## Questions

**Is it free?** Yes. Hey is open source under the MIT license. Each model has its own license.

**Does it work offline?** Yes, once you have a model. Web search and downloads need the internet.

**What does Hey send over the internet?** Web searches and the pages they open, model downloads, a daily check for updates, and a small connection check while web search or tools are on. Web search is on by default; the globe button turns it off.

**Is it as smart as the big online assistants?** No. Models that fit on a PC know less and make more mistakes, so check important facts. In return, you get privacy, no usage limits and no monthly bill.

**Mac or Linux?** Not at the moment. Hey is built for Windows.

## Learn more

- [User guide](docs/GUIDE.md): every feature, the terminal, the API and using Hey from an Android phone
- [Development](docs/DEVELOPMENT.md): run, build and test Hey from source
- [Releases](https://github.com/sarfraznawaz2005/hey/releases): what's new in each version

## Contribute

Found a bug or have an idea? [Open an issue](https://github.com/sarfraznawaz2005/hey/issues). If Hey is useful to you, **a star helps other people find it**.

## Credits

Hey stands on [llama.cpp](https://github.com/ggml-org/llama.cpp), [stable-diffusion.cpp](https://github.com/leejet/stable-diffusion.cpp), [whisper.cpp](https://github.com/ggml-org/whisper.cpp) and [Tauri](https://tauri.app). Released under the [MIT License](LICENSE).
