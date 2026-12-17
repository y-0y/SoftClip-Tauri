param([switch]$Release)
$ErrorActionPreference = 'Stop'
[Console]::OutputEncoding = [Text.UTF8Encoding]::new()
Set-Location "$PSScriptRoot/.."
$build = if ($Release) { 'release' } else { 'preview' }
$exe = if ($Release) { 'src-tauri/target/release/softclip-rust.exe' } else { 'preview/SoftClip-Preview.exe' }
$root = "$PWD/isolated/selection-$build"
$env:TEMP = $env:TMP = "$root/tmp"
$env:LOCALAPPDATA = "$root/local"
$env:APPDATA = "$root/roaming"
$env:WEBVIEW2_USER_DATA_FOLDER = "$root/webview-$([guid]::NewGuid())"
$env:WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS = '--remote-debugging-port=0'
New-Item -Type Directory -Force $env:TEMP,$env:LOCALAPPDATA,$env:APPDATA,"$root/shots" | Out-Null
$child = Start-Process -FilePath $exe -ArgumentList '--preview --size 860x660 --theme light' -WindowStyle Hidden -PassThru
try {
    for ($i=0; $i -lt 60; $i++) {
        Start-Sleep -Milliseconds 200
        $port = Get-ChildItem $env:WEBVIEW2_USER_DATA_FOLDER -Recurse -Filter DevToolsActivePort -ErrorAction SilentlyContinue | Select-Object -First 1
        if ($port) {
            $number = Get-Content $port.FullName -First 1
            $page = Invoke-RestMethod "http://127.0.0.1:$number/json/list" | ForEach-Object { $_ } | Where-Object url -eq 'http://tauri.localhost/'
            if ($page) { break }
        }
    }
    if (!$page) { throw "Preview startup failed" }
    node tests/selection.mjs $page.webSocketDebuggerUrl "$root/shots" | Tee-Object "$root/result.log"
    if ($LASTEXITCODE) { throw "$build selection regression failed" }
} finally {
    $child.Refresh()
    if (!$child.HasExited) {
        $null = $child.CloseMainWindow()
        if (!$child.WaitForExit(6000)) { throw "Preview did not exit" }
    }
}
