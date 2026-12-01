@echo off
setlocal
set "RESEARCHATLAS_APP_CONFIG_DIR=%~dp0portable-data\config"
set "WEBVIEW2_USER_DATA_FOLDER=%~dp0portable-data\webview"
if not exist "%RESEARCHATLAS_APP_CONFIG_DIR%\" mkdir "%RESEARCHATLAS_APP_CONFIG_DIR%"
if not exist "%RESEARCHATLAS_APP_CONFIG_DIR%\" (
    echo Cannot create portable-data. Extract ResearchAtlas to a writable folder.
    pause
    exit /b 1
)
start "" /D "%~dp0." "%~dp0research-atlas.exe"
