param(
    [string]$Binary = "target/release/filepika.exe",
    [string]$Version = (Select-String -Path "$PSScriptRoot/../../crates/filepika/Cargo.toml" -Pattern '^version = "([0-9.]+)"').Matches[0].Groups[1].Value,
    [string]$OutputDir = "target/release",
    [switch]$Media
)
$ErrorActionPreference = 'Stop'
if ($Version -notmatch '^\d+\.\d+\.\d+$') { throw "Invalid version" }
$exe = (Resolve-Path -LiteralPath $Binary).Path
function Assert-FilePikaMetadata([string]$Path, [string]$OriginalName) {
    $info = [System.Diagnostics.FileVersionInfo]::GetVersionInfo($Path)
    if ($info.ProductName -cne 'FilePika' -or $info.CompanyName -cne 'Iman Fallahzadeh' -or
        $info.ProductVersion -cne $Version -or $info.FileVersion -cne $Version -or
        $info.ProductVersionRaw.ToString() -ne "$Version.0" -or
        $info.FileVersionRaw.ToString() -ne "$Version.0" -or
        $info.OriginalFilename -cne $OriginalName -or !$info.InternalName -or
        !$info.FileDescription -or !$info.LegalCopyright) {
        throw "Unexpected FilePika product metadata in $Path (expected $Version)"
    }
}
Assert-FilePikaMetadata $exe 'filepika.exe'
$out = (New-Item -Force -ItemType Directory -Path $OutputDir).FullName
$setupName = if ($Media) { 'FilePika-Windows-x64-Media-Setup.exe' } else { 'FilePika-Windows-x64-Setup.exe' }
$setup = Join-Path $out $setupName
$archive = Join-Path $PSScriptRoot '../../target/nsis-3.13.zip'
$hash = 'BA63DFFC4410EE89193E1CB5A41989991BD77C61068DA17E3156D136B7B0B3D8'
if (!(Test-Path $archive)) {
    curl.exe --retry 3 -fLsS 'https://downloads.sourceforge.net/project/nsis/NSIS%203/3.13/nsis-3.13.zip' -o $archive
    if ($LASTEXITCODE) { throw 'NSIS download failed' }
}
if ((Get-FileHash $archive).Hash -ne $hash) { throw "Invalid NSIS archive at $archive" }
$tools = Join-Path $PSScriptRoot '../../target/installer-tools'
Expand-Archive -LiteralPath $archive -DestinationPath $tools -Force
& "$tools/nsis-3.13/makensis.exe" /V2 "/DVERSION=$Version" "/DBINARY=$exe" "/DOUTPUT=$setup" "/DSETUP_NAME=$setupName" "$PSScriptRoot/setup.nsi"
if ($LASTEXITCODE) { throw 'NSIS packaging failed' }
Assert-FilePikaMetadata $setup $setupName
Get-Item $setup
