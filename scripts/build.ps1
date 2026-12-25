# Production build (PLAN 3.2): tests, release build, portable folder dist\Hey, smoke check.
. "$PSScriptRoot\common.ps1"
Need-Tool cargo 'Install Rust from https://rustup.rs'
Need-Tool npm 'Install Node.js from https://nodejs.org'
Push-Location $Root
try {
    Write-Host '== 1/4 Tests' -ForegroundColor Cyan
    Npm-Install
    Push-Location (Join-Path $Root 'app')
    try {
        npm test
        if ($LASTEXITCODE -ne 0) { Write-Host 'UI tests failed. Nothing was built.' -ForegroundColor Red; exit 1 }
        # The desktop crate embeds the built UI, so build it before the Rust tests compile that crate.
        npm run build
        if ($LASTEXITCODE -ne 0) { Write-Host 'UI build failed.' -ForegroundColor Red; exit 1 }
    } finally { Pop-Location }
    # The tests make many small folders in %TEMP%, and log lines: give them their own folders, never the real Hey ones.
    $oldTemp = $env:TEMP, $env:TMP
    $env:TEMP = $env:TMP = (New-Item -ItemType Directory -Force (Join-Path $env:TEMP "hey-build-test-$PID")).FullName
    $env:HEY_DATA_DIR = "$env:TEMP\data"; $env:HEY_RUNTIME_DIR = "$env:TEMP\run"
    cargo test --workspace
    $testsOk = $LASTEXITCODE -eq 0
    Remove-Item -Recurse -Force $env:TEMP -ErrorAction SilentlyContinue
    Remove-Item Env:HEY_DATA_DIR, Env:HEY_RUNTIME_DIR
    $env:TEMP, $env:TMP = $oldTemp
    if (-not $testsOk) { Write-Host 'Tests failed. Nothing was built.' -ForegroundColor Red; exit 1 }

    Write-Host '== 2/4 Release build' -ForegroundColor Cyan
    # An engine or window started from dist\Hey locks its files. Stop them first.
    $old = Join-Path $Root 'dist\Hey\cli\hey.exe'
    if (Test-Path $old) { & $old stop | Out-Null }
    Get-Process -Name 'Hey' -ErrorAction SilentlyContinue | Where-Object { $_.Path -like "$Root\dist\Hey\*" } | Stop-Process -Force
    cargo build --release -p hey
    if ($LASTEXITCODE -ne 0) { exit 1 }
    Push-Location (Join-Path $Root 'app')
    try { npx tauri build --no-bundle } finally { Pop-Location }
    if ($LASTEXITCODE -ne 0) { Write-Host 'Desktop build failed.' -ForegroundColor Red; exit 1 }

    Write-Host '== 3/4 Portable folder' -ForegroundColor Cyan
    $dist = Join-Path $Root 'dist\Hey'
    # Rebuild only the program files. The model folders are never deleted.
    foreach ($d in 'cli', 'engine\llama', 'engine\sd', 'engine\whisper', 'engine\ocr', 'LICENSES') {
        $p = Join-Path $dist $d
        if (Test-Path $p) { Remove-Item -Recurse -Force $p }
    }
    foreach ($d in 'cli', 'engine\llama', 'engine\sd', 'engine\whisper', 'engine\ocr', 'LICENSES\sd', 'LICENSES\onnxruntime', 'models', 'image-models', 'voice-models') {
        New-Item -ItemType Directory -Force -Path (Join-Path $dist $d) | Out-Null
    }
    Copy-Item (Join-Path $Root 'target\release\hey.exe') (Join-Path $dist 'cli\hey.exe')
    # Named hey-desktop in target\ so it never clashes with hey.exe (Windows names ignore case).
    Copy-Item (Join-Path $Root 'target\release\hey-desktop.exe') (Join-Path $dist 'Hey.exe')
    $src = Engine-Source 'llama'
    $files = Get-ChildItem $src -File | Where-Object {
        $_.Name -in @('llama-server.exe', 'llama-server-impl.dll', 'llama.dll', 'llama-common.dll', 'mtmd.dll', 'libomp.dll') -or
        $_.Name -like 'ggml*.dll' -or $_.Name -eq 'ggml-cpu-haswell.original' -or $_.Name -like 'LICENSE*'
    }
    if (-not ($files | Where-Object Name -eq 'llama-server.exe')) { Write-Host "llama-server.exe not found in $src" -ForegroundColor Red; exit 1 }
    $files | Copy-Item -Destination (Join-Path $dist 'engine\llama')
    Get-ChildItem $src -File -Filter 'LICENSE*' | Copy-Item -Destination (Join-Path $dist 'LICENSES')
    # Pictures: sd-server and its DLLs in their own folder (its ggml DLLs differ from llama's).
    $sd = Engine-Source 'sd'
    if (-not (Test-Path (Join-Path $sd 'sd-server.exe'))) { Write-Host "sd-server.exe not found in $sd" -ForegroundColor Red; exit 1 }
    Get-ChildItem $sd -File | Where-Object { $_.Name -eq 'sd-server.exe' -or $_.Extension -eq '.dll' } | Copy-Item -Destination (Join-Path $dist 'engine\sd')
    Get-ChildItem $sd -File -Filter '*.txt' | Copy-Item -Destination (Join-Path $dist 'LICENSES\sd')
    # Voice input: whisper-cli and its DLLs (only what whisper-cli needs; the zip has many demo tools).
    $wh = Engine-Source 'whisper'
    if (-not (Test-Path (Join-Path $wh 'whisper-cli.exe'))) { Write-Host "whisper-cli.exe not found in $wh" -ForegroundColor Red; exit 1 }
    Get-ChildItem $wh -File | Where-Object { $_.Name -in @('whisper-cli.exe', 'whisper.dll') -or $_.Name -like 'ggml*.dll' } | Copy-Item -Destination (Join-Path $dist 'engine\whisper')
    # Text from images (PLAN 33).
    $ocr = Ocr-Source
    'onnxruntime.dll', 'det.onnx', 'rec.onnx' | ForEach-Object { Copy-Item (Join-Path $ocr $_) (Join-Path $dist 'engine\ocr') }
    # Next to each program: Windows looks there first. Next to Hey.exe for onnxruntime.dll.
    $vc = @(Vc-Runtime)
    foreach ($d in '.', 'cli', 'engine\llama', 'engine\sd', 'engine\whisper') { $vc | Copy-Item -Destination (Join-Path $dist $d) }
    if ($vc.Count -ne $VcFiles.Count) { Write-Host 'The Visual C++ runtime files were not found. This build runs only on PCs that have them.' -ForegroundColor Yellow }
    'LICENSE', 'ThirdPartyNotices.txt' | ForEach-Object { Copy-Item (Join-Path $ocr $_) (Join-Path $dist 'LICENSES\onnxruntime') }
    # The release zips do not all hold their license.
    Copy-Item (Join-Path $Root 'scripts\licenses\*.txt') (Join-Path $dist 'LICENSES')
    Copy-Item (Join-Path $Root 'LICENSE') (Join-Path $dist 'LICENSES\Hey.txt')
    node (Join-Path $Root 'scripts\licenses.mjs') (Join-Path $dist 'LICENSES\libraries.txt')
    if ($LASTEXITCODE -ne 0) { Write-Host 'The license texts of the libraries are not complete.' -ForegroundColor Red; exit 1 }
    Copy-Item (Join-Path $Root 'scripts\README.txt') (Join-Path $dist 'README.txt')

    Write-Host '== 4/4 Smoke check' -ForegroundColor Cyan
    $hey = Join-Path $dist 'cli\hey.exe'
    $ver = & $hey --version
    if ($LASTEXITCODE -ne 0) { Write-Host 'hey --version failed' -ForegroundColor Red; exit 1 }
    $tmp = Join-Path $env:TEMP ("hey-smoke-" + [guid]::NewGuid().ToString('N'))
    New-Item -ItemType Directory -Force -Path "$tmp\data" | Out-Null
    '{"api_port": 4797}' | Set-Content "$tmp\data\settings.json"
    $env:HEY_DATA_DIR = "$tmp\data"; $env:HEY_RUNTIME_DIR = "$tmp\run"
    $p = Start-Process -FilePath $hey -ArgumentList 'serve' -WindowStyle Hidden -PassThru
    $ok = $false
    for ($i = 0; $i -lt 60 -and -not $ok; $i++) {
        Start-Sleep -Milliseconds 500
        try { $ok = (Invoke-RestMethod http://127.0.0.1:4797/health -TimeoutSec 2).status -eq 'ok' } catch {}
    }
    try { Invoke-RestMethod -Method Post http://127.0.0.1:4797/hey/shutdown -TimeoutSec 5 | Out-Null } catch {}
    $p.WaitForExit(20000) | Out-Null
    if (-not $p.HasExited) { $p.Kill() }
    Remove-Item Env:HEY_DATA_DIR, Env:HEY_RUNTIME_DIR
    Remove-Item -Recurse -Force $tmp -ErrorAction SilentlyContinue
    if (-not $ok) { Write-Host 'Smoke check failed: hey serve did not answer /health.' -ForegroundColor Red; exit 1 }

    # Desktop: it opens its chat file and starts the engine by itself.
    New-Item -ItemType Directory -Force -Path "$tmp\data" | Out-Null
    '{"api_port": 4797}' | Set-Content "$tmp\data\settings.json"
    $env:HEY_DATA_DIR = "$tmp\data"; $env:HEY_RUNTIME_DIR = "$tmp\run"
    '' | Set-Content "$tmp\data\tray-tip-shown" # no 'Hey is still running' message during the build
    # --tray: no window pops up during the build; the hidden windows must still start the engine.
    $d = Start-Process -FilePath (Join-Path $dist 'Hey.exe') -ArgumentList '--tray' -PassThru
    $ok = $false
    for ($i = 0; $i -lt 60 -and -not $ok; $i++) {
        Start-Sleep -Milliseconds 500
        try { $ok = (Test-Path "$tmp\data\hey.db") -and (Invoke-RestMethod http://127.0.0.1:4797/health -TimeoutSec 2).status -eq 'ok' } catch {}
    }
    $alive = -not $d.HasExited
    if (-not $d.HasExited) { $d.Kill(); $d.WaitForExit(5000) | Out-Null }
    try { Invoke-RestMethod -Method Post http://127.0.0.1:4797/hey/shutdown -TimeoutSec 5 | Out-Null } catch {}
    Start-Sleep -Seconds 2
    Remove-Item Env:HEY_DATA_DIR, Env:HEY_RUNTIME_DIR
    Remove-Item -Recurse -Force $tmp -ErrorAction SilentlyContinue
    if (-not ($ok -and $alive)) { Write-Host 'Smoke check failed: Hey.exe did not start, open hey.db, or start the engine.' -ForegroundColor Red; exit 1 }

    $size = (Get-ChildItem $dist -Recurse -File | Where-Object { $_.FullName -notlike "$dist\models\*" } | Measure-Object Length -Sum).Sum / 1MB
    Write-Host ("Done: $ver, smoke check OK. Folder: $dist ({0:N0} MB without models)" -f $size) -ForegroundColor Green
    Write-Host "Put .gguf models in $dist\models, then start $dist\Hey.exe (or run: $dist\cli\hey.exe how does rain form)"
} finally {
    Pop-Location
}
