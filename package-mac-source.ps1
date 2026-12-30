Set-Location $PSScriptRoot
$ErrorActionPreference='Stop'
foreach($script in @('Build-Mac.command','Build-DMG.command','build.sh','Spectrum-Mac.command')){
    & 'C:\Program Files\Git\bin\bash.exe' -n $script
    if($LASTEXITCODE){throw $script}
}
[xml]$plist=Get-Content macOS/Info.plist -Raw
$files=@('Cargo.toml','Cargo.lock','build.rs','build.sh','Build-DMG.command','Build-Mac.command','Spectrum-Mac.command','macOS/Info.plist','macOS/README.md','assets/cratelog.png','assets/deck-panel.png','assets/forms.json','assets/labels.json','assets/research.json','src/spectrum.txt','src/deck.frag')
$files+=Get-ChildItem src -File -Filter '*.rs'|ForEach-Object {"src/$($_.Name)"}
$files+=Get-ChildItem assets/icons -File -Filter '*.png'|ForEach-Object {"assets/icons/$($_.Name)"}
$out=Join-Path $PWD 'Cratelog-Mac-source.zip'
$stream=[IO.File]::Open($out,[IO.FileMode]::Create)
$zip=[IO.Compression.ZipArchive]::new($stream,[IO.Compression.ZipArchiveMode]::Create)
try{foreach($f in $files){
$e=[IO.Compression.ZipFileExtensions]::CreateEntryFromFile($zip,(Join-Path $PWD $f),"Cratelog-Mac/$f")
if($f -eq 'Build-Mac.command'){$e.ExternalAttributes=0x81ed0000}
}}finally{$zip.Dispose()}
# ZipArchive on Windows writes a DOS creator ID. Use Unix permissions for Finder.
$bytes=[IO.File]::ReadAllBytes($out)
$eocd=$bytes.Length-22
if([BitConverter]::ToUInt32($bytes,$eocd) -ne 0x06054b50){throw 'Expected a ZIP without comment'}
$offset=[BitConverter]::ToUInt32($bytes,$eocd+16)
foreach($f in $files){
    if([BitConverter]::ToUInt32($bytes,$offset) -ne 0x02014b50){throw 'Invalid directory'}
    $n=[BitConverter]::ToUInt16($bytes,$offset+28)
    $entryName=[Text.Encoding]::UTF8.GetString($bytes,$offset+46,$n)
    $bytes[$offset+5]=3
    $bytes[$offset+40]=if($entryName.EndsWith('.command') -or $entryName.EndsWith('.sh')){0xed}else{0xa4}
    $bytes[$offset+41]=0x81
    $offset+=46+$n+[BitConverter]::ToUInt16($bytes,$offset+30)+[BitConverter]::ToUInt16($bytes,$offset+32)
}
[IO.File]::WriteAllBytes($out,$bytes)
$check=[IO.Compression.ZipFile]::OpenRead($out)
try{
foreach($f in $files){
$entry=$check.GetEntry("Cratelog-Mac/$f")
$reader=$entry.Open()
try{if((Get-FileHash -InputStream $reader).Hash -ne (Get-FileHash -LiteralPath $f).Hash){throw $f}}finally{$reader.Dispose()}
}
$check.Entries.Count
$check.Entries |Where-Object {$_.Name -match 'config|settings|\.py|\.exe|\.dll|\.command'}|Select-Object FullName,ExternalAttributes
}finally{$check.Dispose()}
Get-Item $out|Select-Object FullName,Length|Format-List
