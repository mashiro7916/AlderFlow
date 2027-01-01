param(
    [Parameter(Mandatory=$true)][string]$BaseDir,
    [string]$ProjectRoot = (Split-Path -Parent $PSScriptRoot),
    [switch]$InstallerOnly
)
$ErrorActionPreference='Stop'
$stage=Join-Path $BaseDir 'target\distribution-015'
$out=Join-Path $BaseDir '發佈版'
$dist=Join-Path $ProjectRoot 'distribution'
$release=Join-Path $BaseDir 'target\release'
$app=Join-Path $release 'alderflow.exe'
$null=[IO.Directory]::CreateDirectory($out)
$null=[IO.Directory]::CreateDirectory($stage)
$manifest = Join-Path $ProjectRoot 'Cargo.toml'
$metadata = cargo metadata --no-deps --format-version 1 --manifest-path $manifest
if ($LASTEXITCODE -ne 0) { throw '無法讀取 Cargo.toml。' }
$package = ($metadata | ConvertFrom-Json).packages | Where-Object name -eq 'alderflow'
$version = $package.version
$coreVersion = $version -creplace '-dev\.(0|[1-9][0-9]*)\z', ''
if ($coreVersion -cnotmatch '\A(0|[1-9][0-9]{0,4})\.(0|[1-9][0-9]{0,4})\.(0|[1-9][0-9]{0,4})\z' -or
    ($coreVersion.Split('.') | Where-Object { [int]$_ -gt 65534 })) {
    throw 'AlderFlow 版本必須為 X.Y.Z 或 X.Y.Z-dev.N，X、Y、Z 不得超過 65534。'
}
$versionSource = Join-Path $stage 'Version.cs'
[IO.File]::WriteAllText($versionSource, @"
using System.Reflection;
[assembly: AssemblyVersion("$coreVersion.0")]
[assembly: AssemblyFileVersion("$coreVersion.0")]
[assembly: AssemblyInformationalVersion("$version")]
"@)
$icon=(Get-ChildItem -Path (Join-Path $release 'build\alderflow\*\out\alderflow.ico'),(Join-Path $release 'build\alderflow-*\out\alderflow.ico') -File -ErrorAction SilentlyContinue | Sort-Object LastWriteTime -Descending | Select-Object -First 1).FullName
if (!$icon) { throw '請先編譯 AlderFlow 主程式以產生圖示。' }
$kit=Join-Path ([Environment]::GetFolderPath('ProgramFilesX86')) 'Windows Kits\10\bin'
$rc=(Get-ChildItem -Path (Join-Path $kit '*\x64\rc.exe') -File | Sort-Object FullName -Descending | Select-Object -First 1).FullName
if (!$rc) {throw '缺少 Windows SDK 的 rc.exe。'}
$entry=Join-Path $stage 'AlderFlow.exe'
$uninstaller=Join-Path $stage 'Uninstall.exe'
$csc=Join-Path $env:windir 'Microsoft.NET\Framework64\v4.0.30319\csc.exe'
$compile=@('/nologo','/platform:x64','/target:winexe','/codepage:65001','/optimize+','/debug-',"/win32icon:$icon",'/r:System.Drawing.dll','/r:System.Windows.Forms.dll','/r:Microsoft.CSharp.dll')
$program=Join-Path $dist 'Setup.cs'
$source=Join-Path $stage 'launcher.rc'
$res=Join-Path $stage 'launcher.res'
[IO.File]::WriteAllText($source,('1 ICON "'+$icon.Replace('\','/')+'"'+[Environment]::NewLine),[Text.Encoding]::Unicode)
& $rc /nologo /fo $res $source
if ($LASTEXITCODE -ne 0){throw '無法建立啟動圖示。'}
rustc --edition=2021 --target x86_64-pc-windows-msvc -C opt-level=s -C panic=abort -C target-feature=+crt-static -C debuginfo=0 -C strip=debuginfo -C "link-arg=$res" (Join-Path $dist 'launcher.rs') -o $entry
if ($LASTEXITCODE -ne 0){throw '無法編譯啟動器。'}
$menuRoot=Join-Path $ProjectRoot 'context-menu'
[xml]$menuManifest=Get-Content -LiteralPath (Join-Path $menuRoot 'AppxManifest.xml') -Raw -Encoding UTF8
$menuVersion=$menuManifest.Package.Identity.Version
$signedMenu=Join-Path (Join-Path $release 'build\alderflow-shell') $menuVersion
$msix=Join-Path $signedMenu ('AlderFlow.ContextMenu-'+$menuVersion+'-x64.msix')
if (!(Test-Path -LiteralPath $msix -PathType Leaf)) { throw '請先編譯包含右鍵選單的 AlderFlow 主程式。' }
Copy-Item -LiteralPath (Join-Path $signedMenu 'menu.cer') -Destination (Join-Path $stage 'menu.cer') -Force
$menuCode=Join-Path $dist 'Menu.cs'
$menuCert="/resource:$stage\menu.cer,menu.cer"
& $csc @compile '/r:System.Web.Extensions.dll' '/define:UNINSTALL' "/out:$uninstaller" $menuCert $program $versionSource $menuCode (Join-Path $dist 'Uninstall.cs')
if ($LASTEXITCODE -ne 0){throw '無法編譯移除程式。'}
function Write-AlderResource([string]$File,[string]$Name){
    $sourceStream=[IO.File]::OpenRead($File)
    try {
        $fileStream=[IO.File]::Create((Join-Path $stage $Name))
        try {
            $compressed=[IO.Compression.GZipStream]::new($fileStream,[IO.Compression.CompressionLevel]::Optimal)
            try {$sourceStream.CopyTo($compressed)} finally {$compressed.Dispose()}
        } finally {$fileStream.Dispose()}
    } finally {$sourceStream.Dispose()}
}
Write-AlderResource $msix 'menu.gz'
Write-AlderResource $app 'core.gz'
Write-AlderResource $entry 'entry.gz'
Write-AlderResource $uninstaller 'remove.gz'
$setup=Join-Path $out 'AlderFlow-Setup-x64.exe'
& $csc @compile '/r:System.Web.Extensions.dll' "/out:$setup" "/resource:$stage\core.gz,core.gz" "/resource:$stage\entry.gz,entry.gz" "/resource:$stage\remove.gz,remove.gz" "/resource:$stage\menu.gz,menu.gz" $menuCert $program $versionSource $menuCode (Join-Path $dist 'LanguageDialog.cs') (Join-Path $dist 'Wizard.cs')
if ($LASTEXITCODE -ne 0){throw '無法編譯安裝程式。'}
if ($InstallerOnly) { Write-Output $setup; return }
$standalone=Join-Path $out 'AlderFlow-Uninstall-x64.exe'
Copy-Item -LiteralPath $uninstaller -Destination $standalone -Force
Write-Output $setup
Write-Output $standalone
Add-Type -AssemblyName System.IO.Compression.FileSystem
$portable=Join-Path $out 'AlderFlow-Portable-x64.zip'
$stream=[IO.File]::Create($portable)
try {
    $zip=[IO.Compression.ZipArchive]::new($stream,[IO.Compression.ZipArchiveMode]::Create)
    try {
        $null=[IO.Compression.ZipFileExtensions]::CreateEntryFromFile($zip,$entry,'AlderFlow/AlderFlow.exe')
        $null=[IO.Compression.ZipFileExtensions]::CreateEntryFromFile($zip,$app,'AlderFlow/app/AlderFlow.exe')
        $marker=$zip.CreateEntry('AlderFlow/app/portable.flag')
        $writer=[IO.StreamWriter]::new($marker.Open())
        try { $writer.WriteLine('AlderFlow Portable') } finally { $writer.Dispose() }
    } finally { $zip.Dispose() }
} finally { $stream.Dispose() }
Write-Output $portable
