# Builds Tonic on Windows.
#
#   .\build.ps1             everything
#   .\build.ps1 -Setup      dist\TonicSetup.exe, the one file to give out: Tonic.exe
#                           with both clients and Fizz behind it (build those first)
#   .\build.ps1 -Android    the launcher, dist\Tonic.exe, and the Android client,
#                           dist\android\
#   .\build.ps1 -Mac        the Mac client: dist\mac\
#   .\build.ps1 -Fizz       the Fizz shader add-on, into %LOCALAPPDATA%\Tonic\fizz
#
# Needs Git, Rust (the msvc and gnu targets), Visual Studio 2022 with C++ and
# Clang, and for the Mac client MinGW-w64 GCC 13+ and CMake.
# Everything made on the way goes in build\, what you run in dist\.
param([switch]$Android, [switch]$Mac, [switch]$Fizz, [switch]$Setup)
$ErrorActionPreference = 'Stop'
$root = $PSScriptRoot
$dist = Join-Path $root 'dist'
$build = Join-Path $root 'build'
if (-not ($Android -or $Mac -or $Fizz -or $Setup)) { $Android = $true; $Mac = $true; $Fizz = $true; $Setup = $true }

function Run {
    $ErrorActionPreference = 'Continue'  # cargo and git write progress to stderr
    & $args[0] $args[1..($args.Count - 1)]
    if ($LASTEXITCODE) { throw "$($args[0]) failed ($LASTEXITCODE)" }
}

# Visual Studio's compiler and Clang, as its developer prompt has them.
function Use-VisualStudio {
    $vswhere = "${env:ProgramFiles(x86)}\Microsoft Visual Studio\Installer\vswhere.exe"
    $vs = if (Test-Path $vswhere) { & $vswhere -latest -products * -property installationPath }
    if (-not $vs) { throw 'Visual Studio with C++ was not found' }
    cmd /c "`"$vs\VC\Auxiliary\Build\vcvars64.bat`" >nul && set" | ForEach-Object {
        if ($_ -match '^([^=]+)=(.*)$') { Set-Item "env:$($Matches[1])" $Matches[2] }
    }
    # Visual Studio's own Clang first: a newer MSVC library refuses an older one.
    $env:PATH = "$vs\VC\Tools\Llvm\x64\bin;$env:PATH;$env:ProgramFiles\LLVM\bin"
}

# The Boost headers dynarmic wants, fetched once unless you name your own.
function Get-Boost {
    if ($env:CORDIAL_BOOST_INCLUDE) { return }
    $downloads = Join-Path $build 'downloads'
    $boost = Join-Path $downloads 'boost-1.86.0'
    if (-not (Test-Path (Join-Path $boost 'boost\version.hpp'))) {
        New-Item -ItemType Directory -Force $downloads | Out-Null
        $archive = Join-Path $downloads 'boost.7z'
        Write-Host 'Fetching the Boost headers.'
        Invoke-WebRequest -UseBasicParsing -OutFile $archive https://github.com/boostorg/boost/releases/download/boost-1.86.0/boost-1.86.0-b2-nodocs.7z
        if ((Get-FileHash $archive).Hash -ne '0cc3832b89700596059eaba64635f4ca9ecdfdb5bc9e13e0533eb9efefe7f0b8') {
            throw 'the Boost download is not the expected file'
        }
        if (Get-Command 7z -ErrorAction SilentlyContinue) { Run 7z x -bd -y "-o$downloads" $archive 'boost-1.86.0/boost/*' }
        else { Run "$env:SystemRoot\System32\tar.exe" -xf $archive -C $downloads boost-1.86.0/boost }
        Remove-Item $archive
    }
    $env:CORDIAL_BOOST_INCLUDE = $boost
}

# The Mac client first, in a PowerShell of its own: it builds with MinGW, so
# Visual Studio's tools must not be on its path.
if ($Mac) {
    Run powershell -NoProfile -ExecutionPolicy Bypass -File (Join-Path $root 'mac\ci\build-windows.ps1')
}
if ($Android -or $Fizz -or $Setup) { Use-VisualStudio }

if ($Android) {
    Run git -C $root submodule update --init --recursive --depth 1 android/third_party/dynarmic android/third_party/libjnivm
    Get-Boost
    $env:CARGO_TARGET_DIR = Join-Path $build 'android'
    # No Visual C++ redistributable to install: the exe stands alone.
    $env:RUSTFLAGS = '-C target-feature=+crt-static'
    Push-Location (Join-Path $root 'android')
    try { Run cargo build --release -p cordial-win-load --features dynarmic }
    finally { Pop-Location; Remove-Item env:RUSTFLAGS, env:CARGO_TARGET_DIR }
    New-Item -ItemType Directory -Force $dist | Out-Null
    New-Item -ItemType Directory -Force (Join-Path $dist 'android') | Out-Null
    try {
        Copy-Item (Join-Path $build 'android\release\tonic.exe') (Join-Path $dist 'Tonic.exe') -Force
        Copy-Item (Join-Path $build 'android\release\cordialwin-load.exe') (Join-Path $dist 'android\TonicAndroid.exe') -Force
    }
    catch { throw 'could not write to dist (is Tonic or Roblox still running?)' }
    Copy-Item (Join-Path $root 'LICENSE') (Join-Path $dist 'LICENSE.txt') -Force
}

if ($Fizz) {
    Run git -C $root submodule update --init --depth 1 fizz/src/vendor/imgui fizz/src/vendor/reshade fizz/assets/builtInShaders
    & (Join-Path $root 'fizz\src\windows\build.ps1')
}

# TonicSetup.exe: the program, a zip of the rest, the zip's length and a mark
# (android\crates\cordial-win-load\src\installer.rs reads it from the end).
if ($Setup) {
    foreach ($needed in 'Tonic.exe', 'android\TonicAndroid.exe', 'mac\TonicMac.exe') {
        if (-not (Test-Path (Join-Path $dist $needed))) { throw "dist\$needed is not built yet" }
    }
    $staging = Join-Path $build 'setup'
    $zip = Join-Path $build 'setup.zip'
    foreach ($old in $staging, $zip) { if (Test-Path $old) { Remove-Item -Recurse -Force $old } }
    New-Item -ItemType Directory -Force $staging | Out-Null
    foreach ($client in 'android', 'mac') { Copy-Item (Join-Path $dist $client) (Join-Path $staging $client) -Recurse }
    Copy-Item (Join-Path $root 'LICENSE') (Join-Path $staging 'LICENSE.txt')
    # Microsoft's installer for WebView2, for a PC without it (installer.rs).
    $webview = Join-Path $staging 'MicrosoftEdgeWebview2Setup.exe'
    Invoke-WebRequest -UseBasicParsing -OutFile $webview 'https://go.microsoft.com/fwlink/p/?LinkId=2124703'
    $signed = Get-AuthenticodeSignature $webview
    if ($signed.Status -ne 'Valid' -or $signed.SignerCertificate.Subject -notmatch 'O=Microsoft Corporation') {
        throw 'the WebView2 installer is not signed by Microsoft'
    }
    & (Join-Path $root 'fizz\src\windows\build.ps1') -Package (Join-Path $staging 'fizz')
    # A first install gets Tonic's look too; the installer keeps one already there.
    Copy-Item (Join-Path $root 'fizz\src\windows\theme.colors') (Join-Path $staging 'fizz\config\VKIntox')
    Add-Type -AssemblyName System.IO.Compression.FileSystem
    [IO.Compression.ZipFile]::CreateFromDirectory($staging, $zip)
    $payload = [IO.File]::ReadAllBytes($zip)
    $out = [IO.File]::Create((Join-Path $dist 'TonicSetup.exe'))
    try {
        foreach ($part in [IO.File]::ReadAllBytes((Join-Path $dist 'Tonic.exe')), $payload,
                [BitConverter]::GetBytes([long]$payload.Length), [Text.Encoding]::ASCII.GetBytes('TONICPAY')) {
            $out.Write($part, 0, $part.Length)
        }
    }
    finally { $out.Close() }
}

Write-Host ''
if ($Setup) { Write-Host "Setup:      $dist\TonicSetup.exe" }
if ($Android) { Write-Host "Tonic:      $dist\Tonic.exe"; Write-Host "Android:    $dist\android\TonicAndroid.exe (Tonic.exe starts it from there)" }
if ($Mac) { Write-Host "Mac client: $dist\mac\TonicMac.exe (Tonic.exe starts it from there)" }
