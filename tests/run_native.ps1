$ErrorActionPreference = 'Stop'
Set-Location (Split-Path -Parent $PSScriptRoot)
. ./build.ps1
cargo fmt --check
if ($LASTEXITCODE) { throw "cargo fmt failed" }
cargo test --locked
if ($LASTEXITCODE) { throw "cargo test failed" }
& ./portable.ps1
$expected = (Get-FileHash ./Cratelog.exe).Hash
foreach ($file in @('target/debug/cratelog.exe', 'portable/Cratelog.exe')) {
    if ((Get-FileHash $file).Hash -ne $expected) { throw "Binary mismatch $file" }
}
if (Get-ChildItem portable -Recurse -File -Include *.py,*.pyc,python*.dll,python*.exe) { throw "Unexpected Python runtime" }
Write-Output "Matched executables $expected"
