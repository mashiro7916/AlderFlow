param(
    [Parameter(Mandatory=$true)][string]$OutDir,
    [string]$AppPath,
    [string]$IconPath,
    [switch]$SignForSetup
)
$ErrorActionPreference = 'Stop'
$stage = Join-Path $OutDir 'target\alderflow-menu-x64'
$payload = Join-Path $stage 'package'
$assets = Join-Path $payload 'Assets'
$null = [IO.Directory]::CreateDirectory($assets)
$packer = (Get-Command makeappx.exe -ErrorAction SilentlyContinue | Select-Object -First 1).Source
if (!$packer) {
    $kits = Join-Path ([Environment]::GetFolderPath('ProgramFilesX86')) 'Windows Kits\10\bin'
    $packer = Get-ChildItem -Path (Join-Path $kits '*\x64\makeappx.exe') -File -ErrorAction SilentlyContinue |
        Where-Object { $_.Directory.Parent.Name -match '^\d+\.\d+\.\d+\.\d+$' } |
        Sort-Object { [version]$_.Directory.Parent.Name } -Descending |
        Select-Object -First 1 -ExpandProperty FullName
}
if (!$packer) { throw '找不到 Windows SDK 的 x64 makeappx.exe。' }
if (!$IconPath) {
    if (!$AppPath) { $AppPath = Join-Path $OutDir 'AlderFlow.exe' }
    $app = (Get-Item -LiteralPath $AppPath).FullName
}
[xml]$manifest = Get-Content -LiteralPath (Join-Path $PSScriptRoot 'AppxManifest.xml') -Raw -Encoding UTF8
$msix = Join-Path $OutDir ('AlderFlow.ContextMenu-'+$manifest.Package.Identity.Version+'-x64.msix')

$module = Join-Path $PSScriptRoot 'command.rs'
$flags = @('--edition=2021','--target','x86_64-pc-windows-msvc','-C','opt-level=s','-C','panic=abort','-C','target-feature=+crt-static','-C','debuginfo=0')
& rustc @flags --crate-type cdylib $module -o (Join-Path $stage 'AlderFlowCommand.dll')
if($LASTEXITCODE -ne 0){throw "無法編譯右鍵命令 DLL ($LASTEXITCODE)"}
& rustc @flags (Join-Path $PSScriptRoot 'launcher.rs') -o (Join-Path $stage 'AlderFlowMenu.exe')
if($LASTEXITCODE -ne 0){throw "無法編譯右鍵套件啟動程式 ($LASTEXITCODE)"}
Copy-Item -LiteralPath (Join-Path $stage 'AlderFlowCommand.dll'), (Join-Path $stage 'AlderFlowMenu.exe'), (Join-Path $PSScriptRoot 'AppxManifest.xml') -Destination $payload -Force
Add-Type -AssemblyName System.Drawing
$icon = if ($IconPath) { [Drawing.Icon]::new($IconPath) } else { [Drawing.Icon]::ExtractAssociatedIcon($app) }
try {
    foreach ($size in @{Small=44;Medium=150;StoreLogo=50}.GetEnumerator()) {
        $bitmap = [Drawing.Bitmap]::new([int]$size.Value,[int]$size.Value)
        $graphics = [Drawing.Graphics]::FromImage($bitmap)
        try {
            $graphics.Clear([Drawing.Color]::Transparent)
            $graphics.InterpolationMode = [Drawing.Drawing2D.InterpolationMode]::HighQualityBicubic
            $graphics.DrawIcon($icon, [Drawing.Rectangle]::new(0,0,$size.Value,$size.Value))
            $bitmap.Save((Join-Path $assets ($size.Key+'.png')),[Drawing.Imaging.ImageFormat]::Png)
        } finally { $graphics.Dispose(); $bitmap.Dispose() }
    }
} finally { $icon.Dispose() }
& $packer pack /o /d $payload /p $msix
if($LASTEXITCODE -ne 0){throw "無法封裝 Windows 右鍵選單 ($LASTEXITCODE)"}

if ($SignForSetup) {
    # One leaf for this menu package only. No certificate store is changed by
    # the build, and the only key material sent to setup is the public DER.
    $signer = Join-Path (Split-Path -Parent $packer) 'signtool.exe'
    if (!(Test-Path -LiteralPath $signer)) { throw '找不到 Windows SDK 的 signtool.exe。' }
    $key = [Security.Cryptography.RSA]::Create(3072)
    $cert = $null
    $pfx = Join-Path $stage ([guid]::NewGuid().ToString('N')+'.pfx')
    try {
        $req = [Security.Cryptography.X509Certificates.CertificateRequest]::new(
            [string]$manifest.Package.Identity.Publisher, $key,
            [Security.Cryptography.HashAlgorithmName]::SHA256,
            [Security.Cryptography.RSASignaturePadding]::Pkcs1)
        $eku = [Security.Cryptography.OidCollection]::new()
        $null = $eku.Add([Security.Cryptography.Oid]::new('1.3.6.1.5.5.7.3.3'))
        $req.CertificateExtensions.Add([Security.Cryptography.X509Certificates.X509EnhancedKeyUsageExtension]::new($eku, $true))
        $req.CertificateExtensions.Add([Security.Cryptography.X509Certificates.X509KeyUsageExtension]::new([Security.Cryptography.X509Certificates.X509KeyUsageFlags]::DigitalSignature, $true))
        $req.CertificateExtensions.Add([Security.Cryptography.X509Certificates.X509BasicConstraintsExtension]::new($false,$false,0,$true))
        $now = [DateTimeOffset]::UtcNow
        $cert = $req.CreateSelfSigned($now.AddMinutes(-10), $now.AddYears(3))
        $password = [guid]::NewGuid().ToString('N')+[guid]::NewGuid().ToString('N')
        [IO.File]::WriteAllBytes($pfx,$cert.Export([Security.Cryptography.X509Certificates.X509ContentType]::Pfx,$password))
        & $signer sign /q /fd SHA256 /f $pfx /p $password $msix
        if ($LASTEXITCODE -ne 0) { throw '無法簽署 AlderFlow 右鍵選單套件。' }
        [IO.File]::WriteAllBytes((Join-Path $OutDir 'menu.cer'),$cert.RawData)
    } finally {
        [IO.File]::Delete($pfx)
        if ($cert) { $cert.Dispose() }
        $key.Dispose()
    }
}
