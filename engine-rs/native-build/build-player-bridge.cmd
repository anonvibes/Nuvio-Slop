@echo off
rem Builds player_bridge.dll (JNI + plain C interface) into this folder. No Gradle.
setlocal
set HERE=%~dp0
set SRC=%HERE%..\..\composeApp\src\desktopMain\native\windows\player_bridge.cpp
set JDK=C:\Users\pkc\.jdks\jdk-21.0.13+9
set WV2=C:\Users\pkc\.nuvio-build\toolchain\webview2-sdk\build\native
call "C:\Program Files (x86)\Microsoft Visual Studio\2022\BuildTools\VC\Auxiliary\Build\vcvars64.bat" >nul
if errorlevel 1 exit /b %errorlevel%
cl /nologo /EHsc /std:c++17 /LD /DUNICODE /D_UNICODE /DNOMINMAX /DWIN32_LEAN_AND_MEAN /permissive- "%SRC%" /I"%JDK%\include" /I"%JDK%\include\win32" /I"%WV2%\include" /Fo"%HERE%player_bridge.obj" /Fd"%HERE%player_bridge.pdb" /Fe"%HERE%player_bridge.dll" /link /NOLOGO /INCREMENTAL:NO /IMPLIB:"%HERE%player_bridge.lib" "%WV2%\x64\WebView2Loader.dll.lib" Ole32.lib User32.lib Gdi32.lib Dwmapi.lib Shell32.lib D3d11.lib
if errorlevel 1 exit /b %errorlevel%
rem player_bridge.dll imports WebView2Loader.dll: keep it beside the DLL.
copy /y "%WV2%\x64\WebView2Loader.dll" "%HERE%" >nul
exit /b %ERRORLEVEL%
