Hey - local MoE AI models on your PC
====================================

This folder is the whole app. There is no installer. You can copy the folder anywhere
(not into C:\Program Files, because Hey writes to the models folder).

First start:
  Unzip the whole zip first, then start Hey.exe.
  Windows can say "Windows protected your PC", because Hey has no paid signature.
  Click "More info", then "Run anyway".
  Hey's window needs "WebView2 Runtime" from Microsoft. Windows 11 has it, and most
  Windows 10 PCs too. If it is missing, Hey tells you and offers the setup file.

  Hey.exe            the desktop chat window (start this)
  cli\hey.exe        the command line tool and the engine
  *.dll              Microsoft Visual C++ runtime files that Hey needs
  engine\            llama.cpp for chats, and the programs for pictures, voice and text in images
  LICENSES\          the licenses of all parts
  models\            put your .gguf MoE models here
                     (Hey also finds the models of LM Studio, Ollama and the Hugging
                     Face folder; Settings > Models. It only reads those files.)

Ways to use Hey:
  Desktop         start Hey.exe
  Quick window    click the tray icon
  Selected text   select text in any app and press Ctrl+Alt+H
  Terminal        cli\hey.exe how does rain form
  Other apps      the API at http://127.0.0.1:4747/v1
  Phone           a chat app on Android that calls the API (see "Phone" below)

Ask a question in the terminal (no quotes needed):
  cli\hey.exe how does rain form
  cli\hey.exe models          list the models
  cli\hey.exe --help          all options and commands
  cli\hey.exe                 chat in the terminal (/help lists its commands)
  cli\hey.exe -C and why?     continue your last chat
  cli\hey.exe -x list the 5 biggest files in Downloads
                              -x lets the model use tools on this PC and the web. In the
                              current folder it reads and changes files freely (a changed
                              file goes to the Recycle Bin first). PowerShell commands,
                              deletes and paths outside the folder ask Run? [y/N/a] first.

Settings (gear in the app's sidebar): start at login, keep the API on (background
mode), add hey to PATH, API port and key, other PCs on the network, and more.

In the app you can attach images to any model. A model that cannot see gets the text in
the image (50 languages, not Urdu, Arabic or Hindi). It is read on this PC. Scanned PDFs work
the same way. For maths and physics pictures, get the formula reader first (Settings > Images,
200 MB). Long files: "Search by meaning" (Settings > Models, 115 MB) finds more.

Attach files with -f (text, code, csv, json, pdf, docx; images for vision models):
  cli\hey.exe -f report.pdf "sum this up"

Pictures (get SD-Turbo on the Models page, Image models; about 20-25 s each, about 6 s with a graphics card):
  cli\hey.exe image -o fox.png a red fox in snow
In the app, type /image <prompt>, or ask a model with tools for a picture.

Voice: the mic button in the app turns your English speech into
text. Get the voice model first in Settings > Voice. The audio never leaves memory.

Web search and reading web pages work without -x (the globe button in the app).
Without internet Hey turns web search off by itself, and on again when it is back.
In the app, Hey answers after one search. "Look deeper" below that answer opens web
pages and writes a fuller one. This can take some minutes.
Turn them off with: cli\hey.exe config set web_tools false

In the app, the wrench button next to the model picker turns the same tools on.
Their work folder is the workspace folder next to Hey.exe.

The first question starts the engine in the background. It unloads the model after
5 minutes with no use, and stops 1 minute later.

Selected text: select text in any app (browser, mail, PDF, editor) and press Ctrl+Alt+H.
The quick window opens with the text and a menu: answer, improve, explain, summarize, make
detailed, key points, autocomplete, fix grammar, translate. Click one or press its number,
or type your own question. What you copied before stays in the clipboard. Change the key, or turn it
off, in Settings > General.

Thinking: "Think" under the message box is Off, Low, Medium or High. Longer is better for
hard questions, but slower. New chats start with Off; change that in Settings > Models.
In the terminal: --think, or --effort low|medium|high.

API for other apps (OpenAI format): http://127.0.0.1:4747/v1
If another app already uses port 4747, Hey takes a free one and tells you the new address.
Settings > API always shows the real one.
Any app with an "OpenAI compatible" or "custom provider" setting can use it. On this PC it
needs no key, if you did not make one. Example code: Settings > API.

Phone (Android): the phone shows the chat, the PC does the work. The PC must be on and awake.
  1. PC: Settings > API, turn on "Other PCs on the network", click "Restart engine".
     Hey makes an API key. If Windows Firewall asks, allow Hey.
  2. PC: type ipconfig in a terminal and find "IPv4 Address", for example 192.168.1.20
  3. Phone: install RikkaHub (recommended): https://github.com/rikkahub/rikkahub
     Add a provider of the type OpenAI. Address: http://192.168.1.20:4747/v1 (use your own
     number). Paste the API key and pick a model.
  Away from home: install Tailscale (https://tailscale.com) on both, with the same account,
  and use the PC's Tailscale address (it starts with 100.). It also encrypts the connection.
  Never open the port in your router. Keep the key secret: with it, someone can also delete
  models. Without Tailscale nothing is encrypted, so use that only on your own Wi-Fi.
  Web search, tools and saved chats work only in Hey's own windows, not in the phone app.

Shell limits (rules of cmd and PowerShell, not of hey):
  & | > < are special: put the question in quotes, or pipe it from a file.
  PowerShell: an apostrophe starts a string, so type  hey "what's up"
  cmd: %WORD% is replaced by a variable value.

Desktop: start Hey.exe. It starts the engine by itself. Enter sends, Shift+Enter
makes a new line. Ctrl+N new chat, Ctrl+K search, Ctrl+Shift+C copy the last answer,
Esc stops an answer.

Under an answer: the speaker reads it with a Windows voice. "Preview" on HTML code
shows the page in a closed box. In a new chat, pick a role (saved instructions).

Tray icon: click = quick chat window (click again to close), right click = menu
(model, API address, Quit). The close button hides Hey to the tray; use Quit to stop
it and free the RAM. Hey.exe --tray starts it hidden in the tray.
The quick window opens in the bottom-right corner. Drag its edge to resize it;
Hey remembers the size. New chats use the model you used last, in both windows.
Dot on the icon: red = no model loaded, yellow = a model loads, green = ready, blue = the AI writes

Models: click "Models" at the bottom left of the full window. There you can load,
rename, delete (to the Recycle Bin) and download models: suggested models, Hugging
Face search, or any URL. Downloads continue after a restart. From the command line:
  cli\hey.exe pull ibm-granite/granite-4.0-h-tiny-GGUF                 lists the files
  cli\hey.exe pull ibm-granite/granite-4.0-h-tiny-GGUF <file.gguf>     downloads one
  Ctrl+C pauses a pull; the same command continues it.
  cli\hey.exe config set auto_resume_downloads false   do not continue downloads by itself
  cli\hey.exe config set close_to_tray false        the close button quits Hey
  cli\hey.exe config set global_hotkey Alt+Space    a key that opens the quick window

Engines: Hey has its own engine, llama.cpp with faster reading. Settings > Engine > Check for
updates can add a newer original llama.cpp; Hey tests it with your smallest model first. The
Hey engine always stays in the list. "Compare engines" shows which one is faster on this PC.

Moving Hey: quit it, move the whole folder, start Hey.exe. If PATH or start at login
pointed at the old folder, Hey shows a "Fix it" button.

Deleting Hey: first Settings > About > Clean up (or: cli\hey.exe cleanup). It removes Hey
from PATH and login and asks before it deletes chats and settings. Then delete the folder.

Your settings:  %APPDATA%\Hey\settings.json
Your chats:     %APPDATA%\Hey\hey.db
Logs:           %LOCALAPPDATA%\Hey\logs
