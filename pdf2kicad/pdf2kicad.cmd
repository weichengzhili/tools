@echo off
rem pdf2kicad launcher - forwards all arguments to the Python entry point
setlocal
python "%~dp0pdf2kicad.py" %*
endlocal
