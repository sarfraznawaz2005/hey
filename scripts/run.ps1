# Dev run (PLAN 3.2). Separate data: %APPDATA%\Hey-dev, %LOCALAPPDATA%\Hey-dev, API port: api_port in the dev settings. When the normal Hey has it, the engine takes the next free one.
. "$PSScriptRoot\common.ps1"
Need-Tool cargo 'Install Rust from https://rustup.rs'
Need-Tool npm 'Install Node.js from https://nodejs.org'

$env:HEY_DEV = '1'
$env:HEY_MODELS_DIR = Dev-Models
$env:HEY_LLAMA_DIR = Engine-Source 'llama'
$env:HEY_SD_DIR = Engine-Source 'sd'
# Dev image models sit next to the dev chat models folder.
$env:HEY_IMAGE_MODELS_DIR = Join-Path (Split-Path -Parent $env:HEY_MODELS_DIR) 'image-models'
$env:HEY_WHISPER_DIR = Engine-Source 'whisper'
$env:HEY_OCR_DIR = Ocr-Source
$env:HEY_VOICE_MODELS_DIR = Join-Path (Split-Path -Parent $env:HEY_MODELS_DIR) 'voice-models'
$env:HEY_FORMULA_DIR = Join-Path (Split-Path -Parent $env:HEY_MODELS_DIR) 'formula-models'
$env:HEY_SEARCH_DIR = Join-Path (Split-Path -Parent $env:HEY_MODELS_DIR) 'search-model'
if (-not (Test-Path (Join-Path $env:HEY_LLAMA_DIR 'llama-server.exe'))) {
    Write-Host "llama-server.exe not found in $env:HEY_LLAMA_DIR. Set HEY_LLAMA_SRC to a llama.cpp folder." -ForegroundColor Red
    exit 1
}

Push-Location $Root
try {
    $hey = Join-Path $Root 'target\debug\hey.exe'
    cargo build -p hey
    if ($LASTEXITCODE -ne 0 -and (Test-Path $hey)) {
        # A running dev engine locks hey.exe. Stop it and build again.
        Write-Host 'Build failed; stopping the dev engine (it locks hey.exe) and trying again.' -ForegroundColor Yellow
        & $hey stop | Out-Null
        cargo build -p hey
    }
    if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
    if ($args.Count -eq 0) {
        # The desktop app with hot reload. It starts the dev engine (target\debug\hey.exe) itself.
        Npm-Install
        Write-Host "Dev desktop: models $env:HEY_MODELS_DIR, API address in Settings > API, chats in %APPDATA%\Hey-dev"
        Push-Location (Join-Path $Root 'app')
        try { npx tauri dev } finally { Pop-Location }
    } elseif ($args.Count -eq 1 -and $args[0] -eq 'engine') {
        Write-Host "Dev engine: models $env:HEY_MODELS_DIR, llama $env:HEY_LLAMA_DIR"
        Write-Host "Ask from another window:  run.bat how does rain form"
        & $hey serve
    } else {
        & $hey @args
    }
    exit $LASTEXITCODE
} finally {
    Pop-Location
}
