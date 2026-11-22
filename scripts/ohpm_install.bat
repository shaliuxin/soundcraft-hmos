@echo off
setlocal
set "DEVECO=C:\Program Files\Huawei\DevEco Studio"
set "PROJECT=C:\Users\mingh\WorkBuddy\2026-11-20-15-27-01\soundcraft-hmos"
set "PATH=%DEVECO%\tools\node;%PATH%"
cd /d "%PROJECT%"
call "%DEVECO%\tools\ohpm\bin\ohpm.bat" %*
endlocal
