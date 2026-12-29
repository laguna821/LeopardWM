@echo off
setlocal
pushd "%~dp0" || exit /b 1
".\lwm.exe" stop
if errorlevel 1 (
  echo If LeopardWM is still running, press Win+Ctrl+Esc for emergency recovery.
  pause
  exit /b 1
)
popd
