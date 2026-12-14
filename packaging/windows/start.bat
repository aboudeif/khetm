@echo off
setlocal
cd /d "%~dp0"
if not exist data mkdir data
if not exist data\secret.txt (
  powershell -NoProfile -Command "$b=New-Object byte[] 32; [Security.Cryptography.RandomNumberGenerator]::Create().GetBytes($b); [Convert]::ToBase64String($b) | Set-Content -NoNewline data\secret.txt"
)
set /p OPEN_DRIVE_SECRET_KEY=<data\secret.txt
set OPEN_DRIVE_HOST=127.0.0.1
set OPEN_DRIVE_PORT=3000
set OPEN_DRIVE_PUBLIC_URL=http://127.0.0.1:3000
set OPEN_DRIVE_FRONTEND_DIST_DIR=%~dp0frontend
set OPEN_DRIVE_DATABASE_URL=sqlite://data/khetm.db
set OPEN_DRIVE_BLOB_ROOT=data\blobs
set OPEN_DRIVE_STAGING_DIR=data\staging
echo Starting Khetm at http://127.0.0.1:3000
echo Keep this window open while using Khetm. Press Ctrl+C to stop.
start /b cmd /c "ping -n 4 127.0.0.1 >nul & start http://127.0.0.1:3000"
khetm.exe
pause
