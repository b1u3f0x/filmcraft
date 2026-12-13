@echo off
rem MCP server (stdio) that drives the open FilmCraft window started by tools\Start-FilmCraft.ps1.
rem Reads the shared control token from %APPDATA%\FilmCraft\control-token; registered in .mcp.json.
setlocal
if not exist "%APPDATA%\FilmCraft\control-token" (
  echo filmcraft-mcp-bridge: no control token yet. Start FilmCraft once with tools\Start-FilmCraft.ps1. 1>&2
  exit /b 1
)
set /p FILMCRAFT_CONTROL_TOKEN=<"%APPDATA%\FilmCraft\control-token"
"%~dp0..\target\release\filmcraft-cli.exe" mcp --bridge 127.0.0.1:9886
