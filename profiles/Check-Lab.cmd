@echo off
setlocal
pushd "%~dp0" || exit /b 1
echo Current LeopardWM status
".\lwm.exe" status
echo Active hotkeys for this profile
".\lwm.exe" query hotkeys | "%SystemRoot%\System32\findstr.exe" /i "swap_vertical_workspaces focus_left focus_right maximize_column Win+Left Win+Right Win+Up Win+Down"
echo Run Test-Lab.exe or Start-Lab.cmd first if the manager is offline.
pause
popd
