@echo off
pushd "%~dp0.."
cargo build --release
set BUILD_EXIT=%ERRORLEVEL%
popd
exit /b %BUILD_EXIT%
