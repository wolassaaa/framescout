# Downloads the three model files FrameScout needs (about 1.2 GB) from where their makers
# publish them, into the repository's models folder, and checks each against the sha256 in
# models\manifest.json. A file already there and correct is left alone; a download that was
# cut short is carried on.
#
#   powershell -ExecutionPolicy Bypass -File scripts\get-models.ps1
#   powershell -ExecutionPolicy Bypass -File scripts\get-models.ps1 -Mirror https://hf-mirror.com
#
# -Mirror replaces https://huggingface.co in the addresses, for where that site cannot be
# reached. The sha256 check is the same whichever site the file came from.
# -To puts the files in another folder (the app also looks in %LOCALAPPDATA%\com.framescout.app\models).
param(
    [string]$Mirror = '',
    [string]$To = (Join-Path (Split-Path -Parent $PSScriptRoot) 'models')
)
$repo = Split-Path -Parent $PSScriptRoot
$manifest = Get-Content (Join-Path $repo 'models\manifest.json') -Raw | ConvertFrom-Json
$wanted = 'owlv2/model.onnx', 'clip-b16/vision_model.onnx', 'clip-b16/text_model.onnx'
$failed = 0
foreach ($model in $manifest.models) {
    if ($wanted -notcontains $model.file) { continue }
    $target = Join-Path $To ($model.file -replace '/', '\')
    if ((Test-Path $target) -and ((Get-FileHash -Algorithm SHA256 -Path $target).Hash.ToLower() -eq $model.sha256)) {
        Write-Output "OK    already there: $target"
        continue
    }
    $url = $model.sourceUrl
    if ($Mirror) { $url = $url -replace '^https://huggingface\.co', $Mirror.TrimEnd('/') }
    New-Item -ItemType Directory -Force -Path (Split-Path -Parent $target) | Out-Null
    $part = "$target.part"
    Write-Output "...   $url"
    # curl.exe comes with Windows 10 and 11; -C - carries on a download that was cut short.
    & curl.exe --location --fail --retry 3 --continue-at - --output $part $url
    if ($LASTEXITCODE -ne 0) {
        Write-Output "FAIL  could not download $($model.file) (curl exit $LASTEXITCODE). Run again to carry on, or try -Mirror."
        $failed++
        continue
    }
    $hash = (Get-FileHash -Algorithm SHA256 -Path $part).Hash.ToLower()
    if ($hash -ne $model.sha256) {
        Write-Output "FAIL  $($model.file): sha256 is $hash, expected $($model.sha256). Left as $part; delete it and run again."
        $failed++
        continue
    }
    Move-Item -Force -Path $part -Destination $target
    Write-Output "OK    $target"
}
exit $failed
