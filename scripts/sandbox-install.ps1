# Opens the newest FrameScout installer in Windows Sandbox: a clean, throwaway
# Windows that is discarded when its window closes. This is the M2 check
# "the installer installs and runs on a clean Windows".
#
#   npx tauri build                      # makes target\release\bundle\nsis\*.exe
#   pwsh scripts\sandbox-install.ps1     # opens the sandbox with the installer
#
# The installer folder is mapped read-only. Inside the sandbox, run the
# installer, start FrameScout, import a folder of JPEGs (copy one in), and
# close the window: nothing from the sandbox is kept.
# Windows Sandbox must be turned on once: Settings > System > Optional
# features > More Windows features > Windows Sandbox (Pro or Enterprise).

$ErrorActionPreference = "Stop"
$repo = Split-Path -Parent $PSScriptRoot
$bundle = Join-Path $repo "target\release\bundle\nsis"
$installer = Get-ChildItem $bundle -Filter "*-setup.exe" -ErrorAction SilentlyContinue |
  Sort-Object LastWriteTime -Descending | Select-Object -First 1
if (-not $installer) { throw "No installer in $bundle. Run: npx tauri build" }
if (-not (Test-Path "$env:WINDIR\System32\WindowsSandbox.exe")) {
  throw "Windows Sandbox is not turned on (Windows Features > Windows Sandbox)."
}

$inside = "C:\Users\WDAGUtilityAccount\Desktop\FrameScout installer"
$config = Join-Path $repo "target\framescout-sandbox.wsb"
@"
<Configuration>
  <MappedFolders>
    <MappedFolder>
      <HostFolder>$($installer.DirectoryName)</HostFolder>
      <SandboxFolder>$inside</SandboxFolder>
      <ReadOnly>true</ReadOnly>
    </MappedFolder>
  </MappedFolders>
  <LogonCommand>
    <Command>explorer.exe "$inside"</Command>
  </LogonCommand>
</Configuration>
"@ | Set-Content -Encoding utf8 $config

Write-Host "Installer: $($installer.Name) ($([math]::Round($installer.Length / 1MB, 1)) MB)"
Start-Process $config
