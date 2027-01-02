# Builds the depth shader add-on and puts it where Tonic looks for it,
# %LOCALAPPDATA%\Tonic\fizz. Run from a Visual Studio developer prompt
# (clang-cl, CMake and Ninja on the path), or as build.ps1 -Fizz at the top. -NoInstall only builds. -Package
# <folder> puts there what a release carries, for installed copies to update to.
param([switch]$NoInstall, [string]$Package)
$ErrorActionPreference = 'Stop'

$here = $PSScriptRoot
$vkintox = (Resolve-Path (Join-Path $here '..\..')).Path
$build = Join-Path (Split-Path $vkintox) 'build\fizz'

function Run { & $args[0] $args[1..($args.Count - 1)]; if ($LASTEXITCODE) { throw "$($args[0]) failed ($LASTEXITCODE)" } }

Run cmake -S $here -B $build -G Ninja -DCMAKE_BUILD_TYPE=Release -DCMAKE_C_COMPILER=clang-cl -DCMAKE_CXX_COMPILER=clang-cl -DCMAKE_INTERPROCEDURAL_OPTIMIZATION=ON
Run cmake --build $build
if ($NoInstall) { return }

$target = if ($Package) { $Package } else { Join-Path $env:LOCALAPPDATA 'Tonic\fizz' }
# Bring an add-on installed where it used to go, with what was saved in it.
$before = Join-Path $env:LOCALAPPDATA 'Tonic\shaders'
if (-not $Package -and (Test-Path $before) -and -not (Test-Path $target)) {
    Move-Item $before $target
    # Its settings name files by their full path, however the slashes are written.
    foreach ($file in Get-ChildItem (Join-Path $target 'config') -Recurse -File -ErrorAction SilentlyContinue) {
        $text = [IO.File]::ReadAllText($file.FullName)
        $new = $text.Replace($before, $target).Replace($before.Replace('\', '/'), $target.Replace('\', '/'))
        if ($new -cne $text) { [IO.File]::WriteAllText($file.FullName, $new) }
    }
}
$layer = Join-Path $target 'layer'
New-Item -ItemType Directory -Force $layer | Out-Null
Copy-Item (Join-Path $build 'vkintox.dll'), (Join-Path $build 'VKIntox.json') $layer -Force

# VKIntox only looks in folders called Shaders and Textures.
$effects = Join-Path $vkintox 'assets\builtInShaders'
$into = Join-Path $target 'config\VKIntox\reshade\builtin'
if (-not (Get-ChildItem $effects -Recurse -Directory -Filter Shaders)) { $into = Join-Path $into 'Shaders' }
New-Item -ItemType Directory -Force $into | Out-Null
Copy-Item (Join-Path $effects '*') $into -Recurse -Force -Exclude '.git'
# Every built-in effect includes it, and nothing else here brings one (CC0).
Copy-Item (Join-Path $vkintox 'src\tests\fixtures\ReShade.fxh') $into -Force

$config = Join-Path $target 'config\VKIntox'
$fonts = Join-Path $config 'font'
New-Item -ItemType Directory -Force $fonts | Out-Null
$font = Join-Path $vkintox 'assets\font'
Copy-Item (Join-Path $font 'Inter-*.ttf'), (Join-Path $font 'lucide.ttf'), (Join-Path $font 'LICENSE*') $fonts -Force

if ($Package) {
    if (-not (Get-ChildItem $into -Recurse -Filter *.fx)) { throw "no built-in effects: get assets\builtInShaders" }
    # The licences go with what is given out.
    foreach ($from in '.', 'src\vendor\imgui', 'src\vendor\reshade') {
        $to = Join-Path $layer (Join-Path 'licenses' (Split-Path $from -Leaf))
        New-Item -ItemType Directory -Force $to | Out-Null
        Copy-Item (Join-Path $vkintox (Join-Path $from 'LICENSE*')) $to -Force
    }
    return
}
# When it was built: Tonic only replaces it with a newer one.
[IO.File]::WriteAllText((Join-Path $target 'build.txt'), "$([DateTimeOffset]::UtcNow.ToUnixTimeSeconds())")

# The look goes in once. After that the theme and the settings are the user's.
$stamp = Join-Path $config 'look-1'
if (-not (Test-Path $stamp)) {
    $theme = Join-Path $config 'theme.colors'
    if (Test-Path $theme) { Copy-Item $theme "$theme.old" -Force }
    Copy-Item (Join-Path $here 'theme.colors') $theme -Force
    $conf = Join-Path $config 'VKIntox.conf'
    if (Test-Path $conf) {
        $text = [IO.File]::ReadAllText($conf)
        $text = $text -replace '(?m)^(\s*navPosition\s*=\s*)\w+', '${1}top' -replace '(?m)^(\s*navStyle\s*=\s*)\w+', '${1}pills'
        [IO.File]::WriteAllText($conf, $text)
    }
    New-Item -ItemType File $stamp | Out-Null
}
Write-Host "Installed to $target. Turn on Depth shaders in Tonic's Graphics settings."
