# Shared by run.ps1 and build.ps1.
$ErrorActionPreference = 'Stop'
$Root = Split-Path -Parent $PSScriptRoot

function Need-Tool($name, $hint) {
    if (-not (Get-Command $name -ErrorAction SilentlyContinue)) {
        Write-Host "Missing tool: $name. $hint" -ForegroundColor Red
        exit 1
    }
}

# The pinned engines (Windows x64, tested on this PC; llama and sd = Vulkan builds: the CPU files plus ggml-vulkan.dll). SHA-256 = the digest on the GitHub release.
# The llama and sd tags are also in crates\hey-core\src\builds.rs (a test compares them).
$Engines = @{
    llama   = @{ Exe = 'llama-server.exe'; Env = 'HEY_LLAMA_SRC'; MB = 30
        Repo = 'ggml-org/llama.cpp'; Tag = 'b13526'; File = 'llama-b13526-bin-win-vulkan-x64.zip'
        Sha = 'c33bd0cfc352f926aed876feee6648c48e95ca96c06e4bf4a2d8024ff1ceeb61' }
    sd      = @{ Exe = 'sd-server.exe'; Local = 'D:\LLMTest\sd-bin-vulkan'; Env = 'HEY_SD_SRC'; MB = 33
        Repo = 'leejet/stable-diffusion.cpp'; Tag = 'master-1282-96eeca1'; File = 'sd-master-96eeca1-bin-win-vulkan-x64.zip'
        Sha = 'd485f1439d70c6f2d7a768e2e69206281e591fc448da7da2cca22a8b23ac1550' }
    whisper = @{ Exe = 'whisper-cli.exe'; Local = 'D:\LLMTest\whisper-bin'; Env = 'HEY_WHISPER_SRC'; MB = 9
        Repo = 'ggml-org/whisper.cpp'; Tag = 'b5907'; File = 'whisper-bin-x64.zip'
        Sha = 'ecca07b277d943e9b9f4712856a144b857271a6b333104e511e1988e80db582b' }
}

# Downloads a file and checks it.
function Get-Checked($url, $file, $sha) {
    $ProgressPreference = 'SilentlyContinue' # the progress bar makes Windows PowerShell very slow
    Invoke-WebRequest $url -OutFile $file -UseBasicParsing
    if ((Get-FileHash $file -Algorithm SHA256).Hash -ne $sha) {
        Remove-Item -Force $file
        throw "The download $url is damaged (wrong SHA-256). Run the script again."
    }
}

# Text from images (PLAN 33): onnxruntime.dll (Microsoft, MIT) and the 2 PP-OCRv6 small models (PaddlePaddle, Apache 2.0),
# in engine\ocr. The release zip has 480 MB of debug files, so only 3 files are taken out.
function Ocr-Source {
    $mine = Join-Path $Root 'engine\ocr'
    if (Test-Path (Join-Path $mine 'rec.onnx')) { return $mine }
    $tmp = "$mine.tmp"
    if (Test-Path $tmp) { Remove-Item -Recurse -Force $tmp }
    New-Item -ItemType Directory -Force "$tmp\out" | Out-Null
    Write-Host 'Downloading the OCR files (128 MB)' -ForegroundColor Cyan
    Get-Checked 'https://github.com/microsoft/onnxruntime/releases/download/v1.32.0/onnxruntime-win-x64-1.32.0.zip' "$tmp\ort.zip" 'aaa1d04fcf86bd31e84b90bc0cbde80e632bd0720dcc5d8ba05c4fe45c09d127'
    $hf = 'https://huggingface.co/PaddlePaddle/PP-OCRv6_small'
    Get-Checked "$($hf)_det_onnx/resolve/28fe5895c24fd108c19eb3e8479f4ab385fbfc62/inference.onnx" "$tmp\out\det.onnx" 'd73e0058b7a8086bbd57f3d10b8bcd4ff95363f67e06e2762b5e814fe9c9410e'
    Get-Checked "$($hf)_rec_onnx/resolve/b8f84f0b80c529de40b4fbb3544b84fa7233a513/inference.onnx" "$tmp\out\rec.onnx" '5435fd747c9e0efe15a96d0b378d5bd157e9492ed8fd80edf08f30d02fa24634'
    Add-Type -AssemblyName System.IO.Compression.FileSystem
    $zip = [IO.Compression.ZipFile]::OpenRead("$tmp\ort.zip")
    try {
        foreach ($f in 'lib/onnxruntime.dll', 'LICENSE', 'ThirdPartyNotices.txt') {
            $entry = $zip.Entries | Where-Object FullName -eq "onnxruntime-win-x64-1.32.0/$f"
            [IO.Compression.ZipFileExtensions]::ExtractToFile($entry, "$tmp\out\$(Split-Path -Leaf $f)")
        }
    } finally { $zip.Dispose() }
    if (Test-Path $mine) { Remove-Item -Recurse -Force $mine }
    Move-Item "$tmp\out" $mine
    Remove-Item -Recurse -Force $tmp
    return $mine
}

# Hey's faster reading and writing code for processors with AVX2 (PLAN 49, 97): replaces one file of the pinned llama engine. It only fits that
# build, so ggml-base.dll must be the pinned one. A newer engine from the app has its own folder and stays original.
$LlamaBase = '76284c800ba90a423230704c6a324c0689b26796af1f9af12a0bcec0072ea9eb'
$LlamaHaswell = '0e967336890b2209424854b6b22d7d38e29c1617bfa34ce0f44fb7e42dcb0e60'
function Add-FastReading($dir) {
    $from = Join-Path $Root 'engine-patch\ggml-cpu-haswell.dll'
    $to = Join-Path $dir 'ggml-cpu-haswell.dll'
    if (-not (Test-Path $to) -or (Get-FileHash (Join-Path $dir 'ggml-base.dll')).Hash -ne $LlamaBase) { return }
    if ((Get-FileHash $to).Hash -eq (Get-FileHash $from).Hash) { return }
    try {
        # The original stays next to it: the user can choose it in Settings > Engine.
        if ((Get-FileHash $to).Hash -eq $LlamaHaswell) { Copy-Item $to (Join-Path $dir 'ggml-cpu-haswell.original') -Force }
        Copy-Item $from $to -Force
    }
    catch { Write-Host "Reading and writing stay slower: $to is in use. Close Hey and run this again." -ForegroundColor Yellow }
}

# The folder with an engine: the env variable, engine\<name> in the project, the local copy on this PC,
# else the pinned release is downloaded to engine\<name>.
function Engine-Source($name) {
    $e = $Engines[$name]
    $set = [Environment]::GetEnvironmentVariable($e.Env)
    if ($set) { return $set }
    $mine = Join-Path $Root "engine\$name"
    if ($name -eq 'llama') { Add-FastReading $mine }
    foreach ($d in $mine, $e.Local) { if ($d -and (Test-Path (Join-Path $d $e.Exe))) { return $d } }
    $url = "https://github.com/$($e.Repo)/releases/download/$($e.Tag)/$($e.File)"
    Write-Host "Downloading $name ($($e.MB) MB): $url" -ForegroundColor Cyan
    $tmp = "$mine.tmp"
    if (Test-Path $tmp) { Remove-Item -Recurse -Force $tmp }
    New-Item -ItemType Directory -Force $tmp | Out-Null
    $zip = Join-Path $tmp $e.File
    Get-Checked $url $zip $e.Sha
    Expand-Archive $zip "$tmp\out"
    # Some zips have one folder inside: take the folder that holds the program.
    $exe = Get-ChildItem "$tmp\out" -Recurse -Filter $e.Exe | Select-Object -First 1
    if (-not $exe) { throw "$($e.Exe) is not in $($e.File)." }
    if (Test-Path $mine) { Remove-Item -Recurse -Force $mine }
    Move-Item $exe.DirectoryName $mine
    Remove-Item -Recurse -Force $tmp
    if ($name -eq 'llama') { Add-FastReading $mine }
    return $mine
}

# The Visual C++ runtime (Microsoft lets apps ship it): not every PC has it. From the Redist folder of Visual Studio.
$VcFiles = 'vcruntime140.dll', 'vcruntime140_1.dll', 'msvcp140.dll', 'msvcp140_1.dll', 'msvcp140_codecvt_ids.dll', 'vcomp140.dll'
function Vc-Runtime {
    $where = Join-Path ${env:ProgramFiles(x86)} 'Microsoft Visual Studio\Installer\vswhere.exe'
    if (-not (Test-Path $where)) { return }
    $vs = & $where -products * -latest -property installationPath
    $all = Get-ChildItem "$vs\VC\Redist\MSVC\*\x64\*\*.dll" -ErrorAction SilentlyContinue | Sort-Object FullName -Descending
    foreach ($f in $VcFiles) { $all | Where-Object Name -eq $f | Select-Object -First 1 }
}

# Dev models folder: first line of dev-models.txt, else the models folder of the project.
function Dev-Models {
    $f = Join-Path $Root 'dev-models.txt'
    if (Test-Path $f) { return (Get-Content $f -TotalCount 1).Trim() }
    $m = Join-Path $Root 'models'
    New-Item -ItemType Directory -Force $m | Out-Null
    return $m
}

# npm install only when package-lock.json changed since the last install (PLAN 3.2).
function Npm-Install {
    $app = Join-Path $Root 'app'
    $lock = Join-Path $app 'package-lock.json'
    $mark = Join-Path $app 'node_modules\.hey-lock-hash'
    $hash = (Get-FileHash $lock).Hash
    if ((Test-Path $mark) -and (Get-Content $mark) -eq $hash) { return }
    Write-Host 'Installing the desktop UI packages (npm ci)...' -ForegroundColor Cyan
    Push-Location $app
    try { npm ci; if ($LASTEXITCODE -ne 0) { exit 1 } } finally { Pop-Location }
    Set-Content $mark $hash
}
