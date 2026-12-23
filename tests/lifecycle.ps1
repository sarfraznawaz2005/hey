# Lifecycle test of the built app (PLAN 6.3): window leases keep the model, hidden windows let it
# unload, Quit leaves no process. Uses dist\Hey with test data, API port 4797 and a 20 s idle time.
# Needs a model: -Models <folder> -Model <id>. Run from the repo root after build.bat:
#   powershell -ExecutionPolicy Bypass -File tests\lifecycle.ps1 -Models D:\LLMTest\models -Model granite-4.0-h-tiny-Q4_K_M
# The quick window is covered by the dev QA (tests\desktop_qa.mjs), because only the tray opens it.
param([Parameter(Mandatory)][string]$Models, [Parameter(Mandatory)][string]$Model)
$ErrorActionPreference = 'Stop'
$dist = Join-Path $PSScriptRoot '..\dist\Hey' | Resolve-Path
$tmp = Join-Path $env:TEMP "hey-lifecycle-$PID"
$api = 'http://127.0.0.1:4797'
$idle = 20
Add-Type -Namespace W -Name U -MemberDefinition '[DllImport("user32.dll")] public static extern bool ShowWindow(System.IntPtr h, int c);'
$fails = 0
function Check($name, $ok, $detail) {
    $script:fails += [int](-not $ok)
    Write-Host ("{0} {1}  ({2})" -f $(if ($ok) { 'PASS' } else { 'FAIL' }), $name, $detail) -ForegroundColor $(if ($ok) { 'Green' } else { 'Red' })
}
function Leases { try { (Invoke-RestMethod "$api/hey/status" -TimeoutSec 3).leases } catch { '?' } }
function Loaded { try { @((Invoke-RestMethod "$api/hey/status" -TimeoutSec 3).loaded) } catch { @() } }
function Load {
    $b = @{ model = $Model; messages = @(@{ role = 'user'; content = 'hi' }); max_tokens = 1 } | ConvertTo-Json -Depth 4
    Invoke-RestMethod -Method Post "$api/v1/chat/completions" -ContentType 'application/json' -Body $b -TimeoutSec 300 | Out-Null
}
# Seconds until the model unloads, or -1 after $max seconds.
function UnloadAfter($max) {
    $t = Get-Date
    while (((Get-Date) - $t).TotalSeconds -lt $max) {
        if ((Loaded).Count -eq 0) { return [int]((Get-Date) - $t).TotalSeconds }
        Start-Sleep 1
    }
    -1
}
function HeyApp { Get-Process Hey -ErrorAction SilentlyContinue | Where-Object { $_.Path -like "$dist\Hey.exe" } }
function Engines { @(Get-Process llama-server, hey -ErrorAction SilentlyContinue | Where-Object { $_.Path -like "$dist*" -or $_.ProcessName -eq 'llama-server' }) }

if (Engines) { throw 'A Hey engine or llama-server already runs. Quit Hey first.' }
New-Item -ItemType Directory -Force "$tmp\data" | Out-Null
@{ api_port = 4797; models_dir = $Models; close_to_tray = $true } | ConvertTo-Json | Set-Content "$tmp\data\settings.json"
$env:HEY_DATA_DIR = "$tmp\data"; $env:HEY_RUNTIME_DIR = "$tmp\run"; $env:HEY_IDLE_SECS = "$idle"
try {
    # 1. Start in the tray: the hidden windows start the engine; no window, so no lease.
    $p = Start-Process "$dist\Hey.exe" -ArgumentList '--tray' -PassThru
    $up = $false
    for ($i = 0; $i -lt 60 -and -not $up; $i++) { Start-Sleep -Milliseconds 500; try { $up = (Invoke-RestMethod "$api/health" -TimeoutSec 2).status -eq 'ok' } catch {} }
    Check 'tray start starts the engine' $up "port 4797"
    Load
    $s = UnloadAfter ($idle + 15)
    Check 'no window open: the model unloads after the idle time' ($s -ge 0) "$s s, idle $idle s"

    # 2. A second Hey.exe shows the first window and exits.
    $p2 = Start-Process "$dist\Hey.exe" -PassThru
    $p2.WaitForExit(10000) | Out-Null
    Start-Sleep 2
    $p.Refresh()
    Check 'second start shows the first window and exits' ($p2.HasExited -and $p.MainWindowTitle -eq 'Hey' -and @(HeyApp).Count -eq 1) "title '$($p.MainWindowTitle)'"

    # 3. Visible full window: the model stays past the idle time.
    Load
    Start-Sleep ($idle * 2)
    Check 'visible full window keeps the model' ((Loaded) -contains $Model) "after $($idle * 2) s"

    # 4. Minimized: the lease ends at once, so the model unloads after the idle time.
    $p.Refresh()
    $min = [W.U]::ShowWindow($p.MainWindowHandle, 6) # SW_MINIMIZE; returns whether it was visible before
    $s = UnloadAfter ($idle + 15)
    Check 'minimized full window: the model unloads' ($s -ge 0 -and $s -le $idle + 10) "$s s, leases now $(Leases), window was visible: $min"

    # 5. Restored, then closed with the close button (hides to the tray): same rule.
    [W.U]::ShowWindow($p.MainWindowHandle, 9) | Out-Null # SW_RESTORE
    Start-Sleep 2
    Load
    $p.CloseMainWindow() | Out-Null
    Start-Sleep 2
    $p.Refresh()
    Check 'close button hides to the tray' (-not $p.HasExited -and $p.MainWindowTitle -eq '') "running: $(-not $p.HasExited), window title now '$($p.MainWindowTitle)'"
    $s = UnloadAfter ($idle + 15)
    Check 'hidden full window: the model unloads' ($s -ge 0 -and $s -le $idle + 10) "$s s, leases now $(Leases)"

    # 6. Quit (close button with close_to_tray off): no Hey, engine or llama-server process stays.
    Load
    @{ api_port = 4797; models_dir = $Models; close_to_tray = $false } | ConvertTo-Json | Set-Content "$tmp\data\settings.json"
    Start-Process "$dist\Hey.exe" | Out-Null # shows the window again
    Start-Sleep 3
    $p.Refresh()
    $p.CloseMainWindow() | Out-Null
    $p.WaitForExit(30000) | Out-Null
    Start-Sleep 1
    Check 'quit stops the app, the engine and llama-server' ($p.HasExited -and -not (Engines)) "left: $((Engines | ForEach-Object ProcessName) -join ', ')"
} finally {
    $app = HeyApp
    if ($app) { & "$dist\cli\hey.exe" stop | Out-Null; $app | Stop-Process -Force }
    Remove-Item Env:HEY_DATA_DIR, Env:HEY_RUNTIME_DIR, Env:HEY_IDLE_SECS -ErrorAction SilentlyContinue
    Remove-Item -Recurse -Force $tmp -ErrorAction SilentlyContinue
}
if ($fails) { Write-Host "$fails check(s) failed." -ForegroundColor Red; exit 1 }
Write-Host 'Lifecycle test passed.' -ForegroundColor Green
