# Builds the Mac client on Windows into dist\mac at the top of the repository
# (build.ps1 -Mac there runs this).
# Needs Git, Rust (x86_64-pc-windows-gnu target), MinGW-w64 GCC 13+ and CMake.
$ErrorActionPreference = 'Stop'
$repo = Split-Path $PSScriptRoot
$tonic = Split-Path $repo
$app = Join-Path $tonic 'dist\mac'

$winlibs = "$env:LOCALAPPDATA\Microsoft\WinGet\Packages\BrechtSanders.WinLibs.POSIX.UCRT_Microsoft.Winget.Source_8wekyb3d8bbwe\mingw64\bin"
if (Test-Path $winlibs) { $env:PATH = "$winlibs;$env:PATH" }
if (-not (Get-Command cmake -ErrorAction SilentlyContinue)) {
    $vs = Get-Item "$env:ProgramFiles\Microsoft Visual Studio\*\*\Common7\IDE\CommonExtensions\Microsoft\CMake\CMake\bin" | Select-Object -First 1
    if ($vs) { $env:PATH = "$($vs.FullName);$env:PATH" }
}
if (-not $env:TONIC_JSON_INCLUDE) { $env:TONIC_JSON_INCLUDE = Join-Path $repo 'third_party\nlohmann' }
# sdl3-sys cuts its link path at the first space, so such a checkout builds elsewhere.
$target = Join-Path $tonic 'build\mac'
if ($target.Contains(' ')) { $target = "$env:USERPROFILE\tonicmac-target" }
$env:CARGO_TARGET_DIR = $target

# Link-time optimisation for the C libraries built from source (SDL, curl, zlib,
# AWS-LC). Fat objects, as rustc and ar cannot index slim ones. C only: the
# client's own C++ chooses for itself in tonic-load's build.rs.
$env:CFLAGS_x86_64_pc_windows_gnu = '-flto=auto -ffat-lto-objects'

git -C $repo submodule update --init --depth 1 third_party/Vulkan-Headers
if ($LASTEXITCODE -ne 0) { throw 'could not get the Vulkan headers' }

$ErrorActionPreference = 'Continue'  # cargo writes progress to stderr
cargo build --manifest-path "$repo\rust\Cargo.toml" --release --target x86_64-pc-windows-gnu -p tonic-load
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
$ErrorActionPreference = 'Stop'

New-Item -ItemType Directory -Force $app | Out-Null
strip --strip-debug -o "$app\TonicMac.exe" "$target\x86_64-pc-windows-gnu\release\tonic-load.exe"
if ($LASTEXITCODE -ne 0) { throw 'could not write TonicMac.exe (is it still running?)' }
Copy-Item (Get-ChildItem "$target\x86_64-pc-windows-gnu\release\build" -Recurse -Filter WebView2Loader.dll |
    Where-Object FullName -like '*\x64\*' | Select-Object -First 1).FullName $app

# LLVM, which the Metal shader translator loads; the same package as ci/fetch-llvm.sh.
$llvm = "$target\llvm-18.1.3.zip"
$sum = '50bbd597185ac5f428b30c413d0bc44e98990dcdb8f78ca664dba0a054507ce1'
if (-not (Test-Path $llvm) -or (Get-FileHash $llvm).Hash -ne $sum) {
    Invoke-WebRequest -UseBasicParsing -OutFile $llvm https://api.nuget.org/v3-flatcontainer/libllvm.runtime.win-x64/18.1.3/libllvm.runtime.win-x64.18.1.3.nupkg
    if ((Get-FileHash $llvm).Hash -ne $sum) { throw 'the LLVM package did not download whole' }
}
Add-Type -AssemblyName System.IO.Compression.FileSystem
$zip = [IO.Compression.ZipFile]::OpenRead($llvm)
try {
    $dll = $zip.GetEntry('runtimes/win-x64/native/libLLVM.dll')
    [IO.Compression.ZipFileExtensions]::ExtractToFile($dll, "$app\libLLVM.dll", $true)
} finally { $zip.Dispose() }
Copy-Item (Join-Path $repo 'third_party\licenses\LLVM.txt') "$app\LICENSE-LLVM.txt" -Force

# LLVM is built against the Visual C++ runtime, which not every PC has: it goes
# beside the program, so there is nothing else to install.
$vswhere = "${env:ProgramFiles(x86)}\Microsoft Visual Studio\Installer\vswhere.exe"
$vs = if (Test-Path $vswhere) { & $vswhere -latest -products * -property installationPath }
$crt = if ($vs) { Get-Item "$vs\VC\Redist\MSVC\*\x64\Microsoft.VC*.CRT" | Sort-Object FullName | Select-Object -Last 1 }
if ($crt) {
    foreach ($dll in 'vcruntime140.dll', 'vcruntime140_1.dll', 'msvcp140.dll') { Copy-Item (Join-Path $crt.FullName $dll) $app -Force }
} else {
    Write-Warning 'No Visual C++ runtime to copy: the Mac client will need it installed for Metal.'
}

# The Mac libc++ Roblox needs, from Nightcap Mac's latest release, checked
# against its signed list as ci/fetch-libcxx.sh does.
$lib = "$app\sysroot\usr\lib"
if (-not (Test-Path "$lib\libc++.1.dylib")) {
    $git = Split-Path (Split-Path (Get-Command git).Source)
    $openssl = "$git\usr\bin\openssl.exe", "$git\mingw64\bin\openssl.exe" | Where-Object { Test-Path $_ } | Select-Object -First 1
    if (-not $openssl) { throw 'openssl from Git for Windows was not found' }
    $work = Join-Path $target 'libcxx'
    Remove-Item $work -Recurse -Force -ErrorAction SilentlyContinue
    New-Item -ItemType Directory -Force "$work\root", $lib | Out-Null
    $base = 'https://github.com/CoderDayton/nightcap-mac/releases/latest/download'
    foreach ($name in 'SHA256SUMS', 'SHA256SUMS.sig') { Invoke-WebRequest -UseBasicParsing -OutFile "$work\$name" "$base/$name" }
    & $openssl pkeyutl -verify -pubin -inkey "$repo\packaging\release\nightcap-mac-release.pub" -rawin -in "$work\SHA256SUMS" -sigfile "$work\SHA256SUMS.sig"
    if ($LASTEXITCODE -ne 0) { throw 'the list of files is not signed by Nightcap Mac' }
    $sum, $name = -split (Get-Content "$work\SHA256SUMS" | Where-Object { $_ -like '*.deb' } | Select-Object -First 1)
    $name = $name.TrimStart('*')
    Invoke-WebRequest -UseBasicParsing -OutFile "$work\$name" "$base/$name"
    if ((Get-FileHash "$work\$name").Hash -ne $sum) { throw "$name did not download whole" }
    Push-Location $work
    try {
        # A .deb is an ar archive (MinGW's ar) around a tar of its files.
        ar x $name
        $data = (Get-ChildItem data.tar.* | Select-Object -First 1).Name
        # Links it cannot make are not needed: the real file is copied below.
        & "$env:SystemRoot\System32\tar.exe" -xf $data -C root
    } finally { Pop-Location }
    $found = Get-ChildItem "$work\root" -Recurse -Filter 'libc++*.dylib' | Where-Object Length -gt 100000 | Select-Object -First 1
    if (-not $found) { throw "no libc++ in $name" }
    Copy-Item $found.FullName "$lib\libc++.1.dylib"
    Remove-Item $work -Recurse -Force
}
"built $app\TonicMac.exe"
