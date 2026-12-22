@echo off
setlocal
set "LILT_RESTORE_SCRIPT=%~dp0Restore-StarY360.ps1"
echo Lilt Star Y360 0.3.0.2 - Restore the original microphone
echo Exit Lilt and stop microphone capture and playback before continuing.
echo Windows will request approval only after the checks pass.
echo.
"%SystemRoot%\System32\WindowsPowerShell\v1.0\powershell.exe" -NoLogo -NoProfile -Command "$ErrorActionPreference='Stop'; $exe=Join-Path ([Environment]::GetFolderPath('ProgramFiles')) 'PowerShell\7\pwsh.exe'; if(![IO.File]::Exists($exe)){ $exe=Get-AppxPackage -Name 'OpenAI.CodexPrimaryRuntime*' | Sort-Object Version -Descending | ForEach-Object {Join-Path $_.InstallLocation 'dependencies\native\powershell\pwsh.exe'} | Where-Object {[IO.File]::Exists($_)} | Select-Object -First 1 }; if(!$exe){throw 'PowerShell 7 is required.'}; $s=Get-AuthenticodeSignature -LiteralPath $exe; if($s.Status -ne 'Valid' -or $s.SignerCertificate.Subject -notmatch 'O=Microsoft Corporation,'){throw 'PowerShell signature verification failed.'}; & $exe -NoLogo -NoProfile -File $env:LILT_RESTORE_SCRIPT -Restore; exit $LASTEXITCODE"
set "result=%errorlevel%"
echo.
if not "%result%"=="0" echo Restore was not confirmed. See the message above.
pause
exit /b %result%
