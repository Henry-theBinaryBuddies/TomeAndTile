# One-command play test for Windows: checks tools, builds what is stale, starts the
# server and the web app in their own windows, and opens the GM and player pages.
# Normally started by double-clicking play.bat at the repository root.
#
#   -NoBrowser    do everything except open the browser pages
#   -SkipChecks   skip the tool, wasm target and wasm-bindgen checks (steps 1-2)
#   -Seed <path>  start the server from this saved state (sets TT_SEED for the server window only)
#   -Demo         start from the demo campaign (seeds\demo-campaign.json) and copy its map and
#                 token pictures into the asset folder, so they show
#   -CheckOnly    run the checks and builds (steps 1-5), then stop without starting anything
#   -WebPort <n>  serve the web app on this port instead of 5173 (when another app uses 5173)
#
# Values from .env are never printed. Windows PowerShell 5.1 compatible.
param(
    [switch]$NoBrowser,
    [switch]$SkipChecks,
    [string]$Seed = '',
    [switch]$Demo,
    [switch]$CheckOnly,
    [int]$WebPort = 5173
)

$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
$web = Join-Path $root 'web'
$cargoBin = Join-Path $env:USERPROFILE '.cargo\bin'
$serverPort = 8788
$webPort = $WebPort
$gmUrl = "http://localhost:$webPort/?token=dev:mock-gm"
$playerUrl = "http://localhost:$webPort/?token=dev:mock-player"
$player2Url = "http://localhost:$webPort/?token=dev:mock-player-2"   # the demo seed's second player
$total = 7
$demoSeed = Join-Path $root 'contracts\fixtures\seeds\demo-campaign.json'
$demoAssets = Join-Path $root 'contracts\fixtures\seeds\demo-assets'
if ($Demo) {
    if ($Seed) { Write-Host 'play: use -Demo or -Seed, not both.' -ForegroundColor Red; exit 1 }
    if (-not (Test-Path -LiteralPath $demoSeed)) {
        Write-Host 'play: the demo campaign is not in this checkout yet (contracts\fixtures\seeds\demo-campaign.json, issue #159).' -ForegroundColor Red
        exit 1
    }
    $Seed = $demoSeed
}

function Say-Step($n, $text) { Write-Host ""; Write-Host "[$n/$total] $text" -ForegroundColor Cyan }
function Fail($text) { Write-Host ""; Write-Host "play: $text" -ForegroundColor Red; exit 1 }

function Test-Port($hostName, $port) {
    $family = [System.Net.Sockets.AddressFamily]::InterNetwork
    if ($hostName.Contains(':')) { $family = [System.Net.Sockets.AddressFamily]::InterNetworkV6 }
    $client = New-Object System.Net.Sockets.TcpClient($family)
    try {
        $iar = $client.BeginConnect($hostName, $port, $null, $null)
        if ($iar.AsyncWaitHandle.WaitOne(400) -and $client.Connected) {
            $client.EndConnect($iar)
            return $true
        }
        return $false
    } catch {
        return $false
    } finally {
        $client.Close()
    }
}

# Vite may bind IPv6 only, so try both loopback addresses.
function Test-Listening($port) {
    return ((Test-Port '127.0.0.1' $port) -or (Test-Port '::1' $port))
}

function Have($name) { return [bool](Get-Command $name -ErrorAction SilentlyContinue) }

function Quote-Single($text) { return "'" + ($text -replace "'", "''") + "'" }

function Start-Window($title, $body) {
    $script = "`$Host.UI.RawUI.WindowTitle = " + (Quote-Single $title) + "; " + $body
    $encoded = [Convert]::ToBase64String([Text.Encoding]::Unicode.GetBytes($script))
    return Start-Process -FilePath 'powershell.exe' -PassThru -ArgumentList @(
        '-NoExit', '-NoProfile', '-ExecutionPolicy', 'Bypass', '-EncodedCommand', $encoded)
}

Set-Location $root

# ---------------------------------------------------------------- 1. tools
Say-Step 1 'Checking tools...'

# A terminal opened before Rust was installed lacks the cargo folder on PATH.
if (-not (Have 'cargo') -and (Test-Path $cargoBin)) {
    $env:Path = "$cargoBin;$env:Path"
    Write-Host '  added the cargo folder to PATH for this run'
}

if (-not $SkipChecks) {
    $wingetFor = [ordered]@{
        'cargo'   = 'winget install --id Rustlang.Rustup -e'
        'rustup'  = 'winget install --id Rustlang.Rustup -e'
        'node'    = 'winget install --id OpenJS.NodeJS.LTS -e'
        'npm.cmd' = 'winget install --id OpenJS.NodeJS.LTS -e'
    }
    $missing = $false
    foreach ($tool in $wingetFor.Keys) {
        if (Have $tool) {
            Write-Host "  found $tool"
        } else {
            Write-Host "  MISSING $tool. Install it with:" -ForegroundColor Yellow
            Write-Host "    $($wingetFor[$tool])"
            $missing = $true
        }
    }
    if ($missing) {
        Fail 'Install the missing tools above, then close this window, open a new one and run play.bat again.'
    }
}

# Never use plain `bash`: on Windows it can be WSL's launcher, which cannot see cargo.
$gitBash = $null
$candidates = @()
if (Have 'git') {
    try {
        $exec = (& git --exec-path | Select-Object -First 1)
        if ($exec) {
            $candidates += [IO.Path]::GetFullPath((Join-Path $exec '..\..\bin\bash.exe'))
        }
    } catch { }
}
$candidates += 'C:\Program Files\Git\bin\bash.exe'
$candidates += (Join-Path $env:LOCALAPPDATA 'Programs\Git\bin\bash.exe')
foreach ($c in $candidates) {
    if ($c -and (Test-Path -LiteralPath $c)) { $gitBash = $c; break }
}
if (-not $gitBash) {
    Write-Host '  Git Bash was not found. It comes with Git for Windows:' -ForegroundColor Yellow
    Write-Host '    winget install --id Git.Git -e'
    Fail 'Install Git for Windows, open a new window and run play.bat again.'
}
Write-Host "  using Git Bash at $gitBash"

# ------------------------------------------------- 2. wasm target and bindgen
Say-Step 2 'Checking the WASM target and wasm-bindgen...'
if ($SkipChecks) {
    Write-Host '  skipped (-SkipChecks)'
} else {
    & rustup target add wasm32-unknown-unknown
    if ($LASTEXITCODE -ne 0) { Fail 'rustup could not add the wasm32-unknown-unknown target.' }

    # Read the version in PowerShell: the line after `name = "wasm-bindgen"` (CRLF-safe).
    $lock = @(Get-Content -LiteralPath (Join-Path $root 'Cargo.lock'))
    $want = $null
    for ($i = 0; $i -lt $lock.Count - 1; $i++) {
        if ($lock[$i].Trim() -eq 'name = "wasm-bindgen"') {
            if ($lock[$i + 1] -match '^\s*version\s*=\s*"([0-9.]+)"') { $want = $Matches[1] }
            break
        }
    }
    if (-not $want) { Fail 'Could not find wasm-bindgen in Cargo.lock.' }

    $have = $null
    if (Have 'wasm-bindgen') {
        $out = (& wasm-bindgen --version | Select-Object -First 1)
        if ($out -match '^wasm-bindgen\s+([0-9.]+)') { $have = $Matches[1] }
    }
    if ($have -eq $want) {
        Write-Host "  wasm-bindgen $have matches Cargo.lock"
    } else {
        $haveText = $have
        if (-not $haveText) { $haveText = 'missing' }
        Write-Host "  wasm-bindgen is $haveText but Cargo.lock wants $want."
        Write-Host '  Installing it now. This compiles from source and takes a few minutes...'
        & cargo install wasm-bindgen-cli --version $want --locked
        if ($LASTEXITCODE -ne 0) { Fail 'cargo install wasm-bindgen-cli failed.' }
    }
}

# ------------------------------------------------------------------- 3. .env
Say-Step 3 'Checking .env...'
$envFile = Join-Path $root '.env'
$envExample = Join-Path $root '.env.example'
$utf8 = New-Object System.Text.UTF8Encoding($false)

if (-not (Test-Path -LiteralPath $envFile)) {
    if (-not (Test-Path -LiteralPath $envExample)) { Fail '.env.example is missing; cannot create .env.' }
    $assetDir = Join-Path $root '.local\assets'
    New-Item -ItemType Directory -Force -Path $assetDir | Out-Null
    $lines = @()
    foreach ($line in [IO.File]::ReadAllLines($envExample)) {
        if ($line -match '^\s*TT_DEV_AUTH\s*=') { $lines += 'TT_DEV_AUTH=1' }
        elseif ($line -match '^\s*TT_ASSET_DIR\s*=') { $lines += "TT_ASSET_DIR=$assetDir" }
        else { $lines += $line }
    }
    [IO.File]::WriteAllLines($envFile, $lines, $utf8)
    Write-Host '  created .env from .env.example with dev sign-in on and uploads stored in .local\assets'
    $hasAssets = $true
} else {
    $devAuth = $null
    $assetValue = $null
    foreach ($line in [IO.File]::ReadAllLines($envFile)) {
        if ($line -match '^\s*TT_DEV_AUTH\s*=\s*(.*?)\s*$') { $devAuth = $Matches[1] }
        elseif ($line -match '^\s*TT_ASSET_DIR\s*=\s*(.*?)\s*$') { $assetValue = $Matches[1] }
    }
    if (-not $devAuth) {
        Write-Host '  .env exists but TT_DEV_AUTH has no value, so the dev sign-in links will not work.' -ForegroundColor Yellow
        Write-Host '  Open .env, change the line to  TT_DEV_AUTH=1  and save it, then run play.bat again.'
        Write-Host '  (play.bat does not edit an existing .env.)'
        exit 1
    }
    Write-Host '  .env found, dev sign-in is on'
    $hasAssets = [bool]$assetValue
    if (-not $hasAssets) {
        Write-Host '  note: TT_ASSET_DIR is empty, so map and token uploads are off.'
        Write-Host '  To turn them on, set TT_ASSET_DIR in .env to a folder that exists, e.g. a new folder inside .local.'
    }
}
Write-Host '  note: video and voice need the three TT_LIVEKIT_* values in .env, copied over privately (never into chat).'

# The demo campaign names its pictures by id only; the server finds them in the asset folder.
if ($Demo) {
    if (-not $hasAssets) {
        Write-Host '  note: TT_ASSET_DIR is empty, so the demo map and token pictures will not show.' -ForegroundColor Yellow
    } elseif (Test-Path -LiteralPath $demoAssets) {
        if (-not $assetValue) { $assetValue = $assetDir }
        $target = $assetValue
        if (-not [IO.Path]::IsPathRooted($target)) { $target = Join-Path $root $target }
        New-Item -ItemType Directory -Force -Path $target | Out-Null
        $pictures = @(Get-ChildItem -LiteralPath $demoAssets -Filter '*.png' -File)
        foreach ($picture in $pictures) { Copy-Item -LiteralPath $picture.FullName -Destination $target -Force }
        Write-Host "  demo campaign: copied $($pictures.Count) pictures into the asset folder"
    }
}

# --------------------------------------------------------------- 4. renderer
Say-Step 4 'Checking the renderer build...'
$wasm = Join-Path $root 'web\src\lib\renderer\pkg\tt_renderer_bg.wasm'
$stale = $false
if (-not (Test-Path -LiteralPath $wasm)) {
    $stale = $true
    Write-Host '  no built renderer found'
} else {
    $newest = [DateTime]::MinValue
    $sources = @()
    $sources += Get-ChildItem -LiteralPath (Join-Path $root 'crates\renderer\src') -Recurse -File
    $sources += Get-Item -LiteralPath (Join-Path $root 'crates\renderer\Cargo.toml')
    $sources += Get-Item -LiteralPath (Join-Path $root 'Cargo.lock')
    foreach ($f in $sources) { if ($f.LastWriteTime -gt $newest) { $newest = $f.LastWriteTime } }
    if ($newest -gt (Get-Item -LiteralPath $wasm).LastWriteTime) {
        $stale = $true
        Write-Host '  renderer sources are newer than the built renderer'
    }
}
if ($stale) {
    Write-Host '  building the renderer (the first build takes a few minutes)...'
    & $gitBash 'tools/build-renderer.sh'
    if ($LASTEXITCODE -ne 0) { Fail 'The renderer build failed. See the messages above.' }
} else {
    Write-Host '  renderer is up to date'
}

# ------------------------------------------------------------------ 5. npm
Say-Step 5 'Checking web dependencies...'
$modules = Join-Path $web 'node_modules'
$marker = Join-Path $modules '.package-lock.json'
$lockFile = Join-Path $web 'package-lock.json'
$needInstall = $false
if (-not (Test-Path -LiteralPath $modules)) {
    $needInstall = $true
} elseif (-not (Test-Path -LiteralPath $marker)) {
    $needInstall = $true
} elseif ((Get-Item -LiteralPath $lockFile).LastWriteTime -gt (Get-Item -LiteralPath $marker).LastWriteTime) {
    $needInstall = $true
}
if ($needInstall) {
    Write-Host '  running npm ci...'
    Push-Location $web
    try { & npm.cmd ci } finally { Pop-Location }
    if ($LASTEXITCODE -ne 0) { Fail 'npm ci failed.' }
} else {
    Write-Host '  node_modules is up to date'
}

if ($CheckOnly) {
    Write-Host ''
    Write-Host 'Checks and builds finished (-CheckOnly), nothing was started.' -ForegroundColor Green
    exit 0
}

# ---------------------------------------------------------------- 6. start
Say-Step 6 'Starting the server and the web app...'
$started = @()
$pathPrefix = ''
if (Test-Path $cargoBin) { $pathPrefix = "`$env:Path = " + (Quote-Single "$cargoBin;") + " + `$env:Path; " }

if (Test-Listening $serverPort) {
    Write-Host "  something already listens on port $serverPort; assuming the server is running, not starting another"
} else {
    $body = $pathPrefix + "Set-Location -LiteralPath " + (Quote-Single $root) + "; "
    if ($Seed) {
        $seedPath = $Seed
        if (Test-Path -LiteralPath $Seed) { $seedPath = (Resolve-Path -LiteralPath $Seed).Path }
        $body += "`$env:TT_SEED = " + (Quote-Single $seedPath) + "; "
    }
    $body += "& " + (Quote-Single (Join-Path $root 'tools\run-server.ps1'))
    $started += (Start-Window 'Tome & Tile server' $body)
    Write-Host '  server window opened'
}

if (Test-Listening $webPort) {
    Write-Host "  something already listens on port $webPort; assuming the web app is running, not starting another"
    Write-Host "  (if that is a different app, close this and run: play.bat -WebPort 5180)" -ForegroundColor Yellow
} else {
    $body = "Set-Location -LiteralPath " + (Quote-Single $web) + "; " +
        "`$env:VITE_TT_SOCKET_URL = 'ws://localhost:$serverPort/ws'; " +
        "npm.cmd run dev -- --port $webPort --strictPort"
    $started += (Start-Window 'Tome & Tile web' $body)
    Write-Host '  web window opened'
}

# ----------------------------------------------------------------- 7. wait
Say-Step 7 'Waiting for both to come up (the first server build can take about 5 minutes)...'
$deadline = (Get-Date).AddMinutes(5)
$ready = $false
while ((Get-Date) -lt $deadline) {
    if ((Test-Listening $serverPort) -and (Test-Listening $webPort)) { $ready = $true; break }
    foreach ($p in $started) {
        if ($p.HasExited) { Write-Host ''; Fail 'One of the windows closed early. Run play.bat again and read its messages.' }
    }
    Write-Host -NoNewline '.'
    Start-Sleep -Seconds 2
}
Write-Host ''
if (-not $ready) {
    Fail "Timed out. Look at the 'Tome & Tile server' and 'Tome & Tile web' windows for errors."
}
Write-Host '  server and web app are both accepting connections' -ForegroundColor Green

if ($NoBrowser) {
    Write-Host '  -NoBrowser given, not opening pages'
} else {
    Start-Process $gmUrl
    Start-Sleep -Seconds 1
    Start-Process $playerUrl
    Write-Host '  opened the GM and player pages'
    Write-Host "  If the second page reuses the first one's identity (a browser that shares the login), open"
    Write-Host '  the player URL in a private window instead. Do not open the same identity twice.'
}

# ----------------------------------------------------------------- finish
Write-Host ''
Write-Host 'Ready to play test.' -ForegroundColor Green
Write-Host "  GM:     $gmUrl"
Write-Host "  Player: $playerUrl"
if ($Demo) {
    Write-Host "  Player 2: $player2Url (open it in a private window)"
}
Write-Host ''
Write-Host 'To stop: close the "Tome & Tile server" and "Tome & Tile web" windows.'
exit 0
