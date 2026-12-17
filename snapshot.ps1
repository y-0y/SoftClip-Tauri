param([string]$View="history",[string]$Size="860x660",[string]$Theme="light")
$ErrorActionPreference="Stop"
Set-Location $PSScriptRoot
$env:TMP=$env:TEMP="$PWD/isolated/tmp";$env:LOCALAPPDATA="$PWD/isolated/local";$env:APPDATA="$PWD/isolated/roaming";$exe=(Resolve-Path src-tauri/target/release/softclip-rust.exe).Path;
New-Item -Force -ItemType Directory -Path $env:TMP,$env:APPDATA,$env:LOCALAPPDATA,"screens" | Out-Null
$path="screens/$View-$Size-$Theme.png"
$p=Start-Process -FilePath $exe -ArgumentList "--preview --view $View --size $Size --theme $Theme --snapshot $path" -WindowStyle Hidden -PassThru
if(!$p.WaitForExit(15000)){$null=$p.CloseMainWindow();throw "Preview timeout"}
if($p.ExitCode -ne 0){throw "Preview exit $($p.ExitCode)"}
Get-Item $path | Select-Object Name,Length
