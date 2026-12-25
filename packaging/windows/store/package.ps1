# Run on x64 Windows with the Windows SDK installed.
[CmdletBinding(DefaultParameterSetName='PartnerCenter')]
param(
    [Parameter(Mandatory, ParameterSetName='Preview')][switch]$Preview,
    [Parameter(Mandatory, ParameterSetName='PartnerCenter')][ValidateNotNullOrEmpty()][string]$IdentityName,
    [Parameter(Mandatory, ParameterSetName='PartnerCenter')][ValidateNotNullOrEmpty()][string]$Publisher,
    [Parameter(Mandatory, ParameterSetName='PartnerCenter')][ValidateNotNullOrEmpty()][string]$PublisherDisplayName,
    [string]$Binary = 'target/release/filepika.exe',
    [string]$OutputDir = 'target/store'
)
$ErrorActionPreference = 'Stop'
$exe = Get-Item -LiteralPath $Binary
$info = $exe.VersionInfo
if ($info.ProductName -cne 'FilePika' -or $info.OriginalFilename -ine 'filepika.exe') {
    throw 'Build the FilePika release executable before packaging.'
}
$version = [version]$info.ProductVersion
# Store requires a nonzero major and reserves the last component.
$storeVersion = "$($version.Major + 1).$($version.Minor).$($version.Build).0"
[xml]$xml = Get-Content -Raw -LiteralPath "$PSScriptRoot/AppxManifest.xml"
$pkg = $xml.Package
$pkg.Identity.Version = $storeVersion
if ($PSCmdlet.ParameterSetName -eq 'PartnerCenter') {
    if ($IdentityName -notmatch '^[a-zA-Z0-9.-]{3,50}$' -or $IdentityName -eq $pkg.Identity.Name -or
        $Publisher -notmatch '^CN=.+' -or $Publisher -eq $pkg.Identity.Publisher -or
        [string]::IsNullOrWhiteSpace($PublisherDisplayName)) { throw 'Use the product identity from Partner Center.' }
    $pkg.Identity.Name = $IdentityName
    $pkg.Identity.Publisher = $Publisher
    $pkg.Properties.PublisherDisplayName = $PublisherDisplayName
    $label = 'Store'
} else {
    $label = 'Preview'
}
$kit = Get-ChildItem "${env:ProgramFiles(x86)}\Windows Kits\10\bin\*\x64\makeappx.exe" |
    Sort-Object { [version]$_.Directory.Parent.Name } -Descending | Select-Object -First 1
if (!$kit) { throw 'Install the Windows SDK with MakeAppx.' }
$out = (New-Item -ItemType Directory -Force -Path $OutputDir).FullName
$stage = Join-Path $out ([guid]::NewGuid().ToString('N'))
$assets = (New-Item -ItemType Directory -Path "$stage/Assets" -Force).FullName
$root = (Resolve-Path "$PSScriptRoot/../../..").Path
$base = "FilePika-$label-$storeVersion-x64"
$file = "$out/$base.msix"
try {
    Copy-Item -LiteralPath $exe.FullName -Destination "$stage/filepika.exe"
    Copy-Item -LiteralPath "$root/LICENSE","$root/PRIVACY.md" -Destination $stage
    $xml.Save("$stage/AppxManifest.xml")
    Add-Type -AssemblyName System.Drawing
    $icon = [Drawing.Image]::FromFile("$root/crates/filepika/assets/filepika.png")
    try {
        $sizes = @{StoreLogo=50; Small=44; Tile=71; Medium=150; Large=310; Wide=150}
        foreach ($name in $sizes.Keys) {
            $h = $sizes[$name]
            $w = if ($name -eq 'Wide') {310} else {$h}
            $bitmap = [Drawing.Bitmap]::new($w,$h)
            $g = [Drawing.Graphics]::FromImage($bitmap)
            try {
                $g.InterpolationMode = 'HighQualityBicubic'
                $g.DrawImage($icon,[Drawing.Rectangle]::new(($w-$h)/2,0,$h,$h))
                $bitmap.Save("$assets/$name.png",[Drawing.Imaging.ImageFormat]::Png)
            } finally {
                $g.Dispose()
                $bitmap.Dispose()
            }
        }
    } finally { $icon.Dispose() }
    & $kit.FullName pack /o /d $stage /p $file
    if ($LASTEXITCODE) { throw 'MakeAppx validation failed.' }
    Get-Item -LiteralPath $file
    if ($label -eq 'Store') {
        Compress-Archive -LiteralPath $file -DestinationPath "$out/$base.zip" -Force
        Move-Item -LiteralPath "$out/$base.zip" -Destination "$out/$base.msixupload" -Force
        Get-Item -LiteralPath "$out/$base.msixupload"
    }
} finally {
    $resolved = (Resolve-Path -LiteralPath $stage).Path
    if ((Split-Path $resolved -Parent) -eq $out -and (Split-Path $resolved -Leaf) -match '^[a-f0-9]{32}$') {
        Remove-Item -LiteralPath $resolved -Recurse -Force
    }
}
