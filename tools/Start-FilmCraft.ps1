<#
.SYNOPSIS
  Start FilmCraft with its control server on, so Claude can work in the open app alongside you.

.DESCRIPTION
  The control server needs a secret token shared by the app and the MCP bridge
  (tools/filmcraft-mcp-bridge.cmd, registered in .mcp.json). The token lives in
  %APPDATA%\FilmCraft\control-token, readable only by your Windows account, and is created
  on first use. It never goes on a command line, into the repository or into a log.

  Any arguments are passed to FilmCraft (a project file, media files, --empty, ...).
#>
$ErrorActionPreference = 'Stop'
$Port = 9886   # not 9876: Blender's MCP add-ons default to that one

$repo = Split-Path -Parent $PSScriptRoot
$exe = Join-Path $repo 'target\release\filmcraft.exe'
if (-not (Test-Path $exe)) {
    throw "FilmCraft isn't built yet. Run: cargo build --release -p filmcraft -p filmcraft-cli (in $repo)"
}

$dir = Join-Path $env:APPDATA 'FilmCraft'
$tokenFile = Join-Path $dir 'control-token'
if (-not (Test-Path $tokenFile)) {
    New-Item -ItemType Directory -Force $dir | Out-Null
    $bytes = New-Object byte[] 32
    [Security.Cryptography.RandomNumberGenerator]::Create().GetBytes($bytes)
    $token = -join ($bytes | ForEach-Object { $_.ToString('x2') })
    [IO.File]::WriteAllText($tokenFile, $token)
    # Only the current user can read it.
    icacls $tokenFile /inheritance:r /grant:r "$($env:USERNAME):F" | Out-Null
}

$env:FILMCRAFT_CONTROL_TOKEN = (Get-Content $tokenFile -Raw).Trim()
# A person is using this window: take focus and remember the window position as usual.
$env:FILMCRAFT_INTERACTIVE_CONTROL = '1'
Start-Process $exe -ArgumentList (@('--control', "$Port") + $args)
