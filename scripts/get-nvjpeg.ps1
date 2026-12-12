# Optional, NVIDIA cards only. Fetches NVIDIA's own packages nvidia-cuda-runtime-cu12 and
# nvidia-nvjpeg-cu12 from PyPI with pip, and copies the two libraries FrameScout loads
# (cudart64_12.dll, nvjpeg64_12.dll) next to the built program, so thumbnails and previews
# are decoded on the card's JPEG engine. Needs Python with pip. Without these files the app
# works the same and decodes on the CPU.
#
#   powershell -ExecutionPolicy Bypass -File scripts\get-nvjpeg.ps1
#
# Run it after the first 'npm run app' (the folder target\debug must exist). The files are
# NVIDIA's, under NVIDIA's licence: each person fetches their own copy; do not pass them on.
param([string]$To = (Join-Path (Split-Path -Parent $PSScriptRoot) 'target\debug\nvjpeg'))
$work = Join-Path ([IO.Path]::GetTempPath()) ("framescout-nvjpeg-" + [Guid]::NewGuid().ToString('N'))
New-Item -ItemType Directory -Force -Path $work | Out-Null
& python -m pip download nvidia-cuda-runtime-cu12 nvidia-nvjpeg-cu12 --no-deps --only-binary=:all: --platform win_amd64 --dest $work
if ($LASTEXITCODE -ne 0) { Write-Output 'FAIL  pip could not fetch the packages (is Python installed, and PyPI reachable?)'; exit 1 }
New-Item -ItemType Directory -Force -Path $To | Out-Null
$missing = 0
foreach ($wheel in Get-ChildItem $work -Filter *.whl) {
    $zip = Join-Path $work ($wheel.BaseName + '.zip')
    Copy-Item $wheel.FullName $zip
    Expand-Archive -Path $zip -DestinationPath (Join-Path $work $wheel.BaseName) -Force
}
foreach ($name in 'cudart64_12.dll', 'nvjpeg64_12.dll') {
    $file = Get-ChildItem $work -Recurse -Filter $name | Select-Object -First 1
    if ($file) { Copy-Item $file.FullName (Join-Path $To $name) -Force; Write-Output "OK    $(Join-Path $To $name)" }
    else { Write-Output "FAIL  $name was not in the packages pip fetched"; $missing++ }
}
Remove-Item -Recurse -Force $work
exit $missing
