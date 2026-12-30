$ErrorActionPreference='Stop'
Set-Location $PSScriptRoot
if(!(Test-Path target/debug/cratelog.exe)){throw 'Run build.ps1 first'}
$dest=Join-Path $PSScriptRoot 'portable'
New-Item -ItemType Directory -Force $dest, "$dest/assets/icons","$dest/runtime" |Out-Null
Copy-Item -LiteralPath target/debug/cratelog.exe -Destination "$dest/Cratelog.exe"
Copy-Item -Path assets/icons/*.png -Destination "$dest/assets/icons"
Copy-Item -LiteralPath assets/cratelog.png,assets/cratelog.ico,assets/cratelog.svg -Destination "$dest/assets"
Copy-Item -LiteralPath runtime/mpv.exe,runtime/ffmpeg.exe,runtime/MPV_SOURCE.md -Destination "$dest/runtime"
if((Get-ChildItem "$dest/assets/icons" -Filter '*.png').Count -ne (Get-ChildItem assets/icons -Filter '*.png').Count){throw 'Missing icons'}
foreach($p in Get-ChildItem assets/icons -Filter '*.png'){if((Get-FileHash $p.FullName).Hash -ne (Get-FileHash "$dest/assets/icons/$($p.Name)").Hash){throw $p.Name}}
Get-ChildItem $dest -Recurse -File | Group-Object Extension|Select-Object Name,Count
