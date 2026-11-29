$src  = $env:BCS_CLAP_SRC
$dest = $env:BCS_CLAP_DEST
if (-not (Test-Path $src)) {
    Write-Host 'CLAP bundle not found (may not have been built)'
    exit 0
}
New-Item -ItemType Directory -Force (Split-Path $dest) | Out-Null
Copy-Item -Force -ErrorAction Stop $src $dest
if ((Get-Item $src).Length -ne (Get-Item $dest).Length) {
    Write-Error 'CLAP install verification FAILED: size mismatch. Run as Administrator, close DAW, check AV exclusions.'
    exit 1
}
Write-Host ('Installed CLAP OK  mtime=' + (Get-Item $dest).LastWriteTime)
