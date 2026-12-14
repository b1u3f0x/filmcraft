<#
.SYNOPSIS
  Start the locally built FilmCraft so Claude can work in the open app alongside you.

.DESCRIPTION
  Agents reach the open window through FilmCraft's own agent link: turn it on once in
  Settings > AI Integrations > "Let AI agents use this window" and select OK. The MCP server
  registered in .mcp.json (plain `filmcraft-cli mcp`) then finds the window by itself; there is
  no port or token to set up (docs/agents.md, "Agents in the open window").

  FilmCraft must NOT be started with --control or FILMCRAFT_CONTROL_PORT: a window started that
  way serves only that channel and `filmcraft-cli mcp` cannot find it.

  Any arguments are passed to FilmCraft (a project file, media files, --empty, ...).
#>
$ErrorActionPreference = 'Stop'

$repo = Split-Path -Parent $PSScriptRoot
$exe = Join-Path $repo 'target\release\filmcraft.exe'
if (-not (Test-Path $exe)) {
    throw "FilmCraft isn't built yet. Run: cargo build --release -p filmcraft -p filmcraft-cli (in $repo)"
}

Remove-Item Env:FILMCRAFT_CONTROL_PORT -ErrorAction SilentlyContinue
if ($args.Count -gt 0) { Start-Process $exe -ArgumentList $args } else { Start-Process $exe }
