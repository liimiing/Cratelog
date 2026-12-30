$ErrorActionPreference='Stop'
Set-Location $PSScriptRoot
if(Test-Path .tools/cargo/bin/cargo.exe){
    $env:CARGO_HOME="$PWD\.tools\cargo"
    $env:RUSTUP_HOME="$PWD\.tools\rustup"
    $env:Path="$env:CARGO_HOME\bin;$env:Path"
}
if($IsWindows -or $env:OS -eq 'Windows_NT'){
    $kits=(Get-ChildItem 'C:\Program Files (x86)\Windows Kits\10\Include' -Directory|Sort-Object Name|Select-Object -Last 1).FullName
    $vc=(Get-Item (Get-Command cl.exe).Source).Directory.Parent.Parent.Parent.FullName
    $env:INCLUDE="$vc\include;$kits\ucrt;$kits\um;$kits\shared;$kits\winrt;$env:INCLUDE"
}


cargo build --locked -j 6
if($LASTEXITCODE){throw "Cargo failed"}
Copy-Item target/debug/cratelog.exe Cratelog.exe
