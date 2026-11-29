$src  = $env:BCS_VST3_SRC
$dest = $env:BCS_VST3_DEST
New-Item -ItemType Directory -Force (Split-Path $dest) | Out-Null
Copy-Item -Force -ErrorAction Stop $src $dest
if ((Get-Item $src).Length -ne (Get-Item $dest).Length) {
    Write-Error 'VST3 install verification FAILED: size mismatch. Run as Administrator, close DAW, check AV exclusions.'
    exit 1
}
Write-Host ('Installed VST3 OK  mtime=' + (Get-Item $dest).LastWriteTime)
