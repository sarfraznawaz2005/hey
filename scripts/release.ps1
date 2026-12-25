# The whole release (PLAN 43): checks, version, build, zip, notes, then after a "y": commit, push, GitHub release.
# Before the "y" nothing leaves this PC, and every stop puts the old version number back.
param([string]$Version)
. "$PSScriptRoot\common.ps1"
. "$PSScriptRoot\notes.ps1"
Set-Location $Root
$toml = Join-Path $Root 'Cargo.toml'
$lock = Join-Path $Root 'Cargo.lock'
$text = [IO.File]::ReadAllText($toml)
$lockText = [IO.File]::ReadAllText($lock)
$changed = $false

function Stop-Release($why) {
    if ($changed) {
        [IO.File]::WriteAllText($toml, $text)
        [IO.File]::WriteAllText($lock, $lockText)
    }
    Write-Host "`n$why" -ForegroundColor Red
    Write-Host 'Nothing was published.' -ForegroundColor Red
    exit 1
}
# Runs a program quietly and gives its output. Its messages on stderr are no PowerShell errors.
function Quiet([scriptblock]$run) {
    $ErrorActionPreference = 'Continue'
    & $run 2>$null
}

Write-Host '== Checks' -ForegroundColor Cyan
Need-Tool git 'Install Git from https://git-scm.com'
Need-Tool gh 'Install GitHub CLI from https://cli.github.com, then run: gh auth login'
# The only place with the version. The first "version =" line is the one of the workspace.
$now = [regex]::Match($text, '(?m)^version = "([^"]*)"').Groups[1].Value
Write-Host "Current version: $now"
if (-not $Version) { $Version = (Read-Host 'New version').Trim() }
if ($Version -notmatch '^\d+\.\d+\.\d+$') { Stop-Release 'Give the version as three numbers, for example 0.2.0.' }
# The same number is fine as long as it is not on GitHub: the release before did not get to the end.
if ([version]$Version -lt [version]$now) { Stop-Release "$Version is lower than the current version $now. Users would not get it." }
Quiet { gh auth status } | Out-Null
if ($LASTEXITCODE -ne 0) { Stop-Release 'GitHub does not know you. Run this once, then try again:  gh auth login' }
Quiet { git fetch --tags --quiet }
if ($LASTEXITCODE -ne 0) { Stop-Release 'Cannot reach GitHub. Check the internet connection, then try again.' }
$behind = Quiet { git rev-list --count 'HEAD..@{u}' }
if ($LASTEXITCODE -ne 0) { Stop-Release 'This branch is not on GitHub. Switch to main, then try again.' }
if ([int]$behind) { Stop-Release "GitHub has $behind commit(s) that this PC does not have. Run  git pull  first." }
$online = @(Quiet { gh release list --limit 100 --json tagName --jq '.[].tagName' })
if ($LASTEXITCODE -ne 0) { Stop-Release 'GitHub did not give the list of releases. Try again later.' }
if ($online -contains "v$Version") { Stop-Release "Version $Version is already on GitHub. Take a higher number." }
$open = @(git status --porcelain)
if ($open) {
    Write-Host "These changes are not committed. They go into the release, but the notes do not name them:`n  $($open -join "`n  ")" -ForegroundColor Yellow
    if ((Read-Host 'Go on? (y/N)') -ne 'y') { Stop-Release 'Commit your work, then run release.bat again.' }
}

$changed = $true
[IO.File]::WriteAllText($toml, ([regex]'(?m)^version = "[^"]*"').Replace($text, "version = `"$Version`"", 1))
powershell -NoProfile -ExecutionPolicy Bypass -File "$PSScriptRoot\build.ps1"
if ($LASTEXITCODE -ne 0) { Stop-Release 'The tests or the build failed. The reason is above.' }
$dist = Join-Path $Root 'dist'
$says = & "$dist\Hey\cli\hey.exe" --version
if ($says -ne "hey $Version") { Stop-Release "The build says '$says', not $Version." }

Write-Host '== Zip and notes' -ForegroundColor Cyan
# A fixed list: never models, workspace, or engines that Hey downloaded on this PC.
$zip = "$dist\Hey-$Version-windows-x64.zip"
foreach ($d in '', 'cli\', 'engine\llama\', 'engine\sd\', 'engine\whisper\') {
    foreach ($f in $VcFiles) { if (-not (Test-Path "$dist\Hey\$d$f")) { Stop-Release "$d$f is missing: Hey would not start on every PC." } }
}
if (-not (Test-Path "$dist\Hey\engine\llama\ggml-cpu-haswell.original")) { Stop-Release 'The original llama.cpp file is missing. Delete the folder engine\llama and run this again.' }
$tar = "$env:SystemRoot\System32\tar.exe"
if (Test-Path $zip) { Remove-Item -Force $zip }
& $tar -a -cf $zip -C $dist Hey/Hey.exe Hey/README.txt Hey/LICENSES Hey/cli Hey/engine/llama Hey/engine/sd Hey/engine/whisper Hey/engine/ocr @($VcFiles | ForEach-Object { "Hey/$_" })
if ($LASTEXITCODE -ne 0) { Stop-Release 'The zip failed.' }
$bad = & $tar -tf $zip | Where-Object { $_ -match '\.(gguf|safetensors|db|json)$|/(models|workspace|update)/' }
if ($bad) { Remove-Item -Force $zip; Stop-Release "These files must not be in the zip: $bad" }
$notes = "$dist\notes-$Version.md"
$say = New-Notes $notes

Write-Host "`nHey $Version is ready, but not published yet." -ForegroundColor Green
Write-Host "  Try it:  $dist\Hey\Hey.exe"
Write-Host ("  Zip:     $zip ({0:N0} MB)" -f ((Get-Item $zip).Length / 1MB))
Write-Host "  Notes:   $notes (change and save them now if you want)`n`n$say`n"
if ((Read-Host "Publish Hey $Version for all users now? (y/N)") -ne 'y') { Stop-Release "Stopped by you. Run release.bat again with $Version when you are ready." }

Write-Host '== Publish' -ForegroundColor Cyan
git add -A
if ($LASTEXITCODE -ne 0) { Stop-Release 'git add failed. The reason is above.' }
Quiet { git diff --cached --quiet }
if ($LASTEXITCODE -ne 0) {
    git commit --quiet -m "Hey $Version"
    if ($LASTEXITCODE -ne 0) { Stop-Release 'git commit failed. The reason is above.' }
}
$changed = $false # the new number is in a commit now
$again = "The commit is safe on this PC. Solve the problem, then run release.bat again with $Version."
git push --quiet
if ($LASTEXITCODE -ne 0) { Stop-Release "git push failed. The reason is above. $again" }
# --target: the tag goes on exactly this commit. gh shows the release only after the whole zip is there.
gh release create "v$Version" $zip --target (git rev-parse HEAD) --title "Hey $Version" --notes-file $notes
if ($LASTEXITCODE -ne 0) { Stop-Release "GitHub did not take the release. The reason is above. $again" }
# Hey updates only with this file name and GitHub's SHA-256.
$sha = 'sha256:' + (Get-FileHash $zip -Algorithm SHA256).Hash.ToLower()
for ($i = 0; $i -lt 5; $i++) {
    $there = Quiet { gh release view "v$Version" --json assets --jq '.assets[].digest' }
    if ($there) { break }
    Start-Sleep -Seconds 2 # GitHub may need a moment
}
if ($there -ne $sha) {
    Write-Host "`nThe release is online, but its zip on GitHub is not the same as on this PC. Delete that release on GitHub and run release.bat again with $Version." -ForegroundColor Red
    exit 1
}
Write-Host "`nPublished: Hey $Version. Users get the message within about a day." -ForegroundColor Green
