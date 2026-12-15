# Install Meno on Windows.
#
#   irm https://raw.githubusercontent.com/kingAJK30/meno/main/install.ps1 | iex
#
# It downloads the Windows build from the GitHub release, checks its SHA-256
# checksum, and puts meno.exe (the terminal app; `meno web` is the browser version) in %LOCALAPPDATA%\Programs\meno, which it adds to your PATH (for you
# only). It does not need administrator rights. Afterwards it offers, one question
# at a time, to install Ollama (the AI model server) and Tesseract (for scanned
# PDFs and photos) with winget if they are missing. Set `$env:MENO_YES = '1'` to
# say yes to all, or `$env:MENO_NO_DEPS = '1'` to skip the offers (or -Yes / -NoDeps).
#
# To choose a version or a folder, set these first (in the same window):
#   $env:MENO_VERSION = 'v0.9.0-rc.3'     # a particular release
#   $env:MENO_PRE = '1'                   # the newest release, even a pre-release
#   $env:MENO_INSTALL_DIR = 'C:\tools\meno'
#   irm https://raw.githubusercontent.com/kingAJK30/meno/main/install.ps1 | iex
# Or download| iex
# Or download the script and pass -Version, -Pre or -Dir to it.
#
# To remove Meno, delete that folder and take it out of your PATH.
#
# (No param() block on purpose: a script that is piped into iex cannot have one.)

$Version = $env:MENO_VERSION
$Dir = $env:MENO_INSTALL_DIR
$Pre = [bool]$env:MENO_PRE
$Yes = [bool]$env:MENO_YES
$NoDeps = [bool]$env:MENO_NO_DEPS
for ($i = 0; $i -lt $args.Count; $i++) {
    switch -Regex ($args[$i]) {
        '^-{1,2}Version$' { $i++; $Version = $args[$i] }
        '^-{1,2}Dir$'     { $i++; $Dir = $args[$i] }
        '^-{1,2}Pre$'     { $Pre = $true }
        '^-{1,2}Yes$'     { $Yes = $true }
        '^-{1,2}NoDeps$'  { $NoDeps = $true }
        default           { throw "Unknown option: $($args[$i]) (use -Version, -Pre, -Dir, -Yes or -NoDeps)" }
    }
}

$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue'   # the progress bar makes downloads many times slower

$Repo = 'kingAJK30/meno'
$DownloadBase = if ($env:MENO_DOWNLOAD_BASE) { $env:MENO_DOWNLOAD_BASE } else { "https://github.com/$Repo/releases/download" }
$ApiUrl = if ($env:MENO_API_URL) { $env:MENO_API_URL } else { "https://api.github.com/repos/$Repo/releases" }
$Target = 'x86_64-pc-windows-msvc'

function Fail($message) {
    Write-Host "Error: $message" -ForegroundColor Red
    throw $message
}

# Older Windows PowerShell does not use modern TLS unless asked to.
try { [Net.ServicePointManager]::SecurityProtocol = [Net.ServicePointManager]::SecurityProtocol -bor [Net.SecurityProtocolType]::Tls12 } catch { }

if (-not $Dir) {
    $base = if ($env:LOCALAPPDATA) { $env:LOCALAPPDATA } else { Join-Path $HOME 'AppData\Local' }
    $Dir = Join-Path $base 'Programs\meno'
}

# --- which release? ---------------------------------------------------------

if (-not $Version) {
    try {
        if ($Pre) {
            $found = @(Invoke-RestMethod -Uri "${ApiUrl}?per_page=1" -Headers @{ 'User-Agent' = 'meno-installer' })[0]
            # A JSON list can arrive as one array object rather than as its items.
            if ($found -is [array]) { $found = $found[0] }
        } else {
            $found = Invoke-RestMethod -Uri "$ApiUrl/latest" -Headers @{ 'User-Agent' = 'meno-installer' }
        }
        $Version = $found.tag_name
    } catch {
        if (-not $Pre) {
            Fail "I couldn't find a stable release yet. If Meno is still in its release-candidate stage, run the script with -Pre (or -Version v0.9.0-rc.3)."
        }
        Fail "I couldn't find a release to install. Is github.com/$Repo reachable from here?"
    }
}
if (-not $Version) { Fail "I couldn't work out which release to install." }
if ($Version -notmatch '^v') { $Version = "v$Version" }

# --- download and check -----------------------------------------------------

$Archive = "meno-$Version-$Target.zip"
$Tmp = Join-Path ([IO.Path]::GetTempPath()) ("meno-install-" + [Guid]::NewGuid().ToString('N'))
New-Item -ItemType Directory -Path $Tmp | Out-Null
try {
    Write-Host "Installing Meno $Version for Windows"
    $zip = Join-Path $Tmp $Archive
    $sums = Join-Path $Tmp 'SHA256SUMS'
    try { Invoke-WebRequest -Uri "$DownloadBase/$Version/$Archive" -OutFile $zip -UseBasicParsing }
    catch { Fail "couldn't download $DownloadBase/$Version/$Archive. Is there a release $Version with a Windows build?" }
    try { Invoke-WebRequest -Uri "$DownloadBase/$Version/SHA256SUMS" -OutFile $sums -UseBasicParsing }
    catch { Fail "couldn't download the checksums for $Version, so I can't check the download." }

    $expected = $null
    foreach ($line in Get-Content $sums) {
        $parts = $line.Trim() -split '\s+', 2
        if ($parts.Count -eq 2 -and ($parts[1].TrimStart('*') -eq $Archive)) { $expected = $parts[0]; break }
    }
    if (-not $expected) { Fail "$Archive is not listed in the release's checksums." }
    $actual = (Get-FileHash -Algorithm SHA256 -Path $zip).Hash
    if ($actual -ne $expected.ToUpper()) {
        Fail "the download does not match its checksum (expected $expected, got $actual). Nothing was installed."
    }

    # --- install --------------------------------------------------------------

    Expand-Archive -Path $zip -DestinationPath $Tmp -Force
    $src = Join-Path $Tmp "meno-$Version-$Target"
    if (-not (Test-Path (Join-Path $src "meno.exe"))) { Fail "the download did not contain meno.exe." }
    New-Item -ItemType Directory -Path $Dir -Force | Out-Null
    try { Copy-Item -Path (Join-Path $src "meno.exe") -Destination (Join-Path $Dir "meno.exe") -Force }
    catch { Fail "couldn't write meno.exe to $Dir. Is Meno running? Close it and try again." }
} finally {
    Remove-Item -Recurse -Force $Tmp -ErrorAction SilentlyContinue
}

# --- PATH ---------------------------------------------------------------------

$onPath = $false
$userPath = [Environment]::GetEnvironmentVariable('Path', 'User')
if ($userPath) {
    foreach ($entry in $userPath -split ';') {
        if ($entry.TrimEnd('\') -ieq $Dir.TrimEnd('\')) { $onPath = $true }
    }
}
if (-not $onPath -and -not $env:MENO_SKIP_PATH) {
    $newPath = if ($userPath) { "$userPath;$Dir" } else { $Dir }
    [Environment]::SetEnvironmentVariable('Path', $newPath, 'User')
    $env:Path = "$env:Path;$Dir"
    $changedPath = $true
}

Write-Host ''
$said = try { & (Join-Path $Dir 'meno.exe') --version } catch { 'meno' }
Write-Host "Installed: $said in $Dir"
if ($changedPath) { Write-Host "Added $Dir to your PATH. Open a new terminal window for it to take effect." }
# --- Ollama and Tesseract -----------------------------------------------------

function Ask-Yes($question) {
    if ($Yes) { return $true }
    try { $reply = Read-Host "$question [Y/n]" } catch { return $false }
    return -not ($reply -match '^\s*n')
}

function Have($name) {
    return [bool](Get-Command $name -ErrorAction SilentlyContinue)
}

function Install-With-Winget($id, $what) {
    if (-not (Have 'winget')) {
        Write-Host "winget is not available here, so install $what yourself (see the links below)."
        return $false
    }
    winget install --id $id -e --accept-package-agreements --accept-source-agreements
    if ($LASTEXITCODE -ne 0) { Write-Host "$what did not install."; return $false }
    return $true
}

if (-not $NoDeps) {
    if (-not (Have 'ollama')) {
        Write-Host ''
        Write-Host 'Ollama runs the AI model that writes your questions.'
        if (Ask-Yes 'Install Ollama now?') { [void](Install-With-Winget 'Ollama.Ollama' 'Ollama') }
    }
    if (-not (Have 'tesseract') -and -not (Test-Path 'C:\Program Files\Tesseract-OCR\tesseract.exe')) {
        Write-Host ''
        Write-Host 'Tesseract reads scanned PDFs and photos.'
        if (Ask-Yes 'Install Tesseract now?') { [void](Install-With-Winget 'UB-Mannheim.TesseractOCR' 'Tesseract') }
    }
    $ollamaExe = if (Have 'ollama') { 'ollama' } elseif (Test-Path "$env:LOCALAPPDATA\Programs\Ollama\ollama.exe") { "$env:LOCALAPPDATA\Programs\Ollama\ollama.exe" } else { $null }
    if ($ollamaExe -and -not ((& $ollamaExe list 2>$null) -match 'qwen3.5:4b')) {
        if (Ask-Yes 'Download the default AI model, qwen3.5:4b (about 3 GB)?') { & $ollamaExe pull qwen3.5:4b }
    }
    Write-Host 'Programs just installed may need a new terminal window before Meno can find them.'
}

Write-Host ''
Write-Host 'Next:'
Write-Host '  meno          open the app (press ? for the keys)'
Write-Host '  meno web      the same in your browser'
Write-Host ''
Write-Host 'To write questions from your notes Meno needs an AI model. The easiest is Ollama:'
Write-Host '  https://ollama.com   then:  ollama pull qwen3.5:4b'
Write-Host 'Without one you can still import a deck file and study it with flashcards.'
Write-Host 'To read scanned PDFs and photos it also needs Tesseract:'
Write-Host '  winget install UB-Mannheim.TesseractOCR'
Write-Host ''
Write-Host 'Meno works best in Windows Terminal (it is in the Microsoft Store).'
