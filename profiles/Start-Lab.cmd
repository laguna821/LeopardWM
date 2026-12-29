@echo off
setlocal
pushd "%~dp0" || exit /b 1
for %%F in (stacked-lab.toml leopardwm.exe lwm.exe leopardwm-watchdog.exe) do if not exist "%%F" (
  echo Missing %%F. Extract the entire ZIP to a writable folder.
  pause
  exit /b 1
)
".\lwm.exe" run --wait-ms 15000
if errorlevel 1 (
  echo Check whether another instance of LeopardWM is running.
  pause
  exit /b 1
)
popd
