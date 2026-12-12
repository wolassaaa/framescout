# Read-only: says whether this computer is ready to run FrameScout from source, and what is
# missing. It changes nothing and downloads nothing.
#
#   powershell -ExecutionPolicy Bypass -File scripts\setup-check.ps1
#
# Each line starts with OK, WARN or FAIL. The exit code is the number of FAIL lines.
$repo = Split-Path -Parent $PSScriptRoot
$script:failed = 0

function Say([string]$state, [string]$what, [string]$fix) {
    if ($state -eq 'FAIL') { $script:failed++ }
    $line = '{0,-5} {1}' -f $state, $what
    if ($fix) { $line = "$line`n      -> $fix" }
    Write-Output $line
}

function Version-Of([string]$command, [string[]]$arguments) {
    try { (& $command @arguments 2>$null | Select-Object -First 1) } catch { $null }
}

# Windows
$build = [Environment]::OSVersion.Version.Build
if ($build -ge 22000) { Say 'OK' "Windows build $build (Windows 11)" }
elseif ($build -ge 18362) { Say 'WARN' "Windows build $build (Windows 10)" 'Works, but only Windows 11 was tried. WebView2 must be installed (checked below).' }
else { Say 'FAIL' "Windows build $build" 'The subject detector runs on DirectML, which needs Windows 10 1903 or later.' }

# WebView2 runtime (Windows 11 has it)
$webview = $null
foreach ($key in 'HKLM:\SOFTWARE\WOW6432Node\Microsoft\EdgeUpdate\Clients\{F3017226-FE2A-4295-8BDF-00C3A9A7E4C5}',
                 'HKLM:\SOFTWARE\Microsoft\EdgeUpdate\Clients\{F3017226-FE2A-4295-8BDF-00C3A9A7E4C5}',
                 'HKCU:\SOFTWARE\Microsoft\EdgeUpdate\Clients\{F3017226-FE2A-4295-8BDF-00C3A9A7E4C5}') {
    $value = (Get-ItemProperty -Path $key -Name pv -ErrorAction SilentlyContinue).pv
    if ($value) { $webview = $value; break }
}
if ($webview) { Say 'OK' "WebView2 runtime $webview" }
else { Say 'WARN' 'WebView2 runtime not found in the registry' 'If the window stays blank, install the Evergreen WebView2 Runtime from Microsoft.' }

# Node.js 20 or later
$node = Version-Of 'node' @('-v')
if ($node -match '^v(\d+)') {
    if ([int]$Matches[1] -ge 20) { Say 'OK' "Node.js $node" }
    else { Say 'FAIL' "Node.js $node" 'Install Node.js 20 or later (24 is what the project is built with).' }
} else { Say 'FAIL' 'Node.js not found' 'Install Node.js 20 or later, then open a new terminal.' }

# Rust with the MSVC toolchain
$host_line = try { (& rustc -Vv 2>$null | Select-String '^host:').ToString() } catch { $null }
if ($host_line -match 'msvc') { Say 'OK' ("Rust, " + (Version-Of 'rustc' @('-V')) + ", $host_line") }
elseif ($host_line) { Say 'FAIL' "Rust is installed but not the MSVC toolchain ($host_line)" 'rustup default stable-x86_64-pc-windows-msvc' }
else { Say 'FAIL' 'Rust not found' 'Install rustup from https://rustup.rs (choose the default MSVC toolchain), then open a new terminal.' }

# The C++ build tools Rust links with
$vswhere = Join-Path ${env:ProgramFiles(x86)} 'Microsoft Visual Studio\Installer\vswhere.exe'
if (Test-Path $vswhere) {
    $tools = & $vswhere -products * -requires Microsoft.VisualStudio.Component.VC.Tools.x86.x64 -property installationPath 2>$null | Select-Object -First 1
    if ($tools) { Say 'OK' "C++ build tools in $tools" }
    else { Say 'FAIL' 'Visual Studio is installed without the C++ build tools' 'In the Visual Studio Installer add "Desktop development with C++".' }
} else { Say 'FAIL' 'Visual Studio Build Tools not found' 'Install "Build Tools for Visual Studio" with "Desktop development with C++" (rustup offers to do it).' }

# The project's own packages
if (Test-Path (Join-Path $repo 'node_modules\@tauri-apps\cli')) { Say 'OK' 'npm packages are installed' }
else { Say 'FAIL' 'npm packages are not installed' 'Run: npm install' }

# The models: looked for where the app looks (its data folder, then the repository and the folders above it)
$roots = @((Join-Path $env:LOCALAPPDATA 'com.framescout.app\models'))
$folder = $repo
while ($folder) { $roots += (Join-Path $folder 'models'); $folder = Split-Path -Parent $folder }
$manifest = Get-Content (Join-Path $repo 'models\manifest.json') -Raw | ConvertFrom-Json
$needed = @{
    'owlv2/model.onnx'            = 'finds cars and people: without it there are no tags, no blur judgement, no collections'
    'clip-b16/vision_model.onnx'  = 'judges whether a car is sharp, and groups cars by look'
    'clip-b16/text_model.onnx'    = 'judges whether a car is sharp, and groups cars by look'
}
foreach ($model in $manifest.models) {
    if (-not $needed.ContainsKey($model.file)) { continue }
    $found = $roots | ForEach-Object { Join-Path $_ ($model.file -replace '/', '\') } | Where-Object { Test-Path $_ } | Select-Object -First 1
    if (-not $found) {
        Say 'FAIL' "model missing: models\$($model.file -replace '/', '\')  ($($needed[$model.file]))" 'Run: powershell -ExecutionPolicy Bypass -File scripts\get-models.ps1'
        continue
    }
    $hash = (Get-FileHash -Algorithm SHA256 -Path $found).Hash.ToLower()
    if ($hash -eq $model.sha256) { Say 'OK' "model $found" }
    else { Say 'FAIL' "model $found is not the file the app was tested with (sha256 $hash)" 'Delete it and run scripts\get-models.ps1 again: the download was probably cut short.' }
}

# The graphics card, and NVIDIA's JPEG libraries (optional)
$cards = @(Get-CimInstance Win32_VideoController -ErrorAction SilentlyContinue | ForEach-Object { $_.Name })
if ($cards.Count) { Say 'OK' ('graphics: ' + ($cards -join '; ')) } else { Say 'WARN' 'no graphics card reported' }
$nvidia = $cards | Where-Object { $_ -match 'NVIDIA' }
$folders = @()
if ($env:FRAMESCOUT_NVJPEG_DIR) { $folders += $env:FRAMESCOUT_NVJPEG_DIR }
$folders += (Join-Path $repo 'target\debug\nvjpeg'), (Join-Path $repo 'target\debug')
$jpeg = $folders | Where-Object { (Test-Path (Join-Path $_ 'cudart64_12.dll')) -and (Test-Path (Join-Path $_ 'nvjpeg64_12.dll')) } | Select-Object -First 1
if ($jpeg) { Say 'OK' "NVIDIA JPEG libraries in $jpeg" }
elseif ($nvidia) { Say 'WARN' 'NVIDIA JPEG libraries not found: thumbnails and previews are decoded on the CPU' 'Optional. After the first build run: powershell -ExecutionPolicy Bypass -File scripts\get-nvjpeg.ps1' }
else { Say 'OK' 'no NVIDIA card: thumbnails and previews are decoded on the CPU' }

# Memory the build can still ask Windows for, and disk space
$os = Get-CimInstance Win32_OperatingSystem
$commit = [math]::Round($os.FreeVirtualMemory / 1MB, 1)
if ($commit -ge 12) { Say 'OK' "$commit GB of memory left to commit" }
else { Say 'WARN' "only $commit GB of memory left to commit: the first build may stop with an out-of-memory error" 'Close other programs, and build with fewer jobs: $env:CARGO_BUILD_JOBS = ''2''; npm run app' }
$drive = Get-PSDrive -Name (Split-Path -Qualifier $repo).TrimEnd(':')
$free = [math]::Round($drive.Free / 1GB, 1)
if ($free -ge 30) { Say 'OK' "$free GB free on $($drive.Name):" }
else { Say 'WARN' "$free GB free on $($drive.Name):" 'A build takes about 20 GB and the models 1.2 GB.' }

Write-Output ''
if ($script:failed) { Write-Output "$script:failed thing(s) to fix before 'npm run app'." } else { Write-Output "Ready: run 'npm run app'." }
exit $script:failed
