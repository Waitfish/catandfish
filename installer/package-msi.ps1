param(
    [Parameter(Mandatory)][string]$AppExe,
    [Parameter(Mandatory)][string]$NoticeFile,
    [Parameter(Mandatory)][string]$AppIcon,
    [Parameter(Mandatory)][string]$AppLicense,
    [Parameter(Mandatory)][string]$ProductName,
    [Parameter(Mandatory)][string]$Version,
    [Parameter(Mandatory)][string]$OutputMsi
)

$ErrorActionPreference = 'Stop'
if ($Version -notmatch '^\d+\.\d+\.\d+$') { throw 'MSI requires a three-part version number.' }
$app = Get-Item -LiteralPath $AppExe
$notice = Get-Item -LiteralPath $NoticeFile
$icon = (Get-Item -LiteralPath $AppIcon).FullName
$license = Get-Item -LiteralPath $AppLicense
$fileVersion = '{0}.{1}.{2}.{3}' -f $app.VersionInfo.FileMajorPart, $app.VersionInfo.FileMinorPart, $app.VersionInfo.FileBuildPart, $app.VersionInfo.FilePrivatePart
$productCode = ([guid]::NewGuid()).ToString('B').ToUpperInvariant()
$packageCode = ([guid]::NewGuid()).ToString('B').ToUpperInvariant()
$upgradeCode = '{5AB687B4-7FC5-4237-B4D3-74A5A12AA71D}'
$outputDir = Split-Path -Parent $OutputMsi
$work = Join-Path $outputDir ('msi-' + [guid]::NewGuid().ToString('N'))
New-Item -ItemType Directory -Path $work | Out-Null
$pendingMsi = Join-Path $work 'package.msi'
$encoding = [Text.Encoding]::GetEncoding(936)

function Write-MsiTable([string]$name, [string]$columns, [string]$types, [string]$keys, [string[]]$records) {
    $path = Join-Path $work ($name + '.idt')
    [IO.File]::WriteAllLines($path, @($columns, $types, "$name`t$keys") + $records, $encoding)
    try { $db.Import($work, "$name.idt") } catch { throw "Importing MSI table $name failed. $($_.Exception.Message)" }
}

function Write-Sequence([string]$name, [string[]]$actions) {
    Write-MsiTable $name "Action`tCondition`tSequence" "s72`tS255`tI2" 'Action' $actions
}

Copy-Item -LiteralPath $app.FullName -Destination (Join-Path $work 'CatAndFishExe')
Copy-Item -LiteralPath $notice.FullName -Destination (Join-Path $work 'ThirdPartyNoticeFile')
Copy-Item -LiteralPath $license.FullName -Destination (Join-Path $work 'ProductLicenseFile')
@'
.OPTION EXPLICIT
.Set Cabinet=ON
.Set Compress=ON
.Set CompressionType=LZX
.Set CompressionMemory=21
.Set MaxDiskSize=0
.Set CabinetNameTemplate=payload.cab
.Set DiskDirectoryTemplate=.
.Set InfFileName=layout.inf
.Set RptFileName=layout.rpt
CatAndFishExe
ThirdPartyNoticeFile
ProductLicenseFile
'@ | Set-Content -LiteralPath (Join-Path $work 'payload.ddf') -Encoding Ascii
Push-Location -LiteralPath $work
try {
    $cabLog = & (Join-Path $env:SystemRoot 'System32/makecab.exe') /V0 /F payload.ddf
    if ($LASTEXITCODE -ne 0) { throw ($cabLog -join "`n") }
} finally {
    Pop-Location
}

$installer = New-Object -ComObject WindowsInstaller.Installer
$db = $installer.OpenDatabase($pendingMsi, 3)
[IO.File]::WriteAllText((Join-Path $work '_ForceCodepage.idt'), "`r`n`r`n936`t_ForceCodepage`r`n", [Text.Encoding]::ASCII)
$db.Import($work, '_ForceCodepage.idt')

Write-MsiTable 'Property' "Property`tValue" "s72`tl0" 'Property' @(
    "ProductCode`t$productCode", "UpgradeCode`t$upgradeCode", "ProductName`t$ProductName", "Manufacturer`t$ProductName",
    "ProductVersion`t$Version", "ProductLanguage`t2052", "ALLUSERS`t1", "ARPNOMODIFY`t1",
    "SecureCustomProperties`tINSTALLFOLDER;OLDPRODUCTS;NEWERVERSIONDETECTED", "ARPPRODUCTICON`tCatAndFish.ico",
    "DefaultUIFont`tSetupText", "SetupDirectoryProperty`tINSTALLFOLDER"
)
Write-MsiTable 'Directory' "Directory`tDirectory_Parent`tDefaultDir" "s72`tS72`tl255" 'Directory' @(
    "TARGETDIR`t`tSourceDir", "ProgramFiles64Folder`tTARGETDIR`t.", "INSTALLFOLDER`tProgramFiles64Folder`tCatAndFish",
    "LicenseFolder`tINSTALLFOLDER`tlicenses", "ProgramMenuFolder`tTARGETDIR`t."
)
Write-MsiTable 'Component' "Component`tComponentId`tDirectory_`tAttributes`tCondition`tKeyPath" "s72`tS38`ts72`ti2`tS255`tS72" 'Component' @(
    "Application`t{39541CBC-F465-4E00-B420-78B99EE3EDD8}`tINSTALLFOLDER`t256`t`tCatAndFishExe",
    "ThirdPartyNotices`t{7D554AFC-7B1C-4588-A13F-6C4B8CB35C3B}`tLicenseFolder`t256`t`tThirdPartyNoticeFile",
    "ProductLicense`t{FC1B4783-FBDB-4A30-A78D-9D6EC4AD9CD9}`tLicenseFolder`t256`t`tProductLicenseFile"
)
Write-MsiTable 'Feature' "Feature`tFeature_Parent`tTitle`tDescription`tDisplay`tLevel`tDirectory_`tAttributes" "s38`tS38`tL64`tL255`tI2`ti2`tS72`ti2" 'Feature' @(
    "MainApplication`t`t$ProductName`t`t1`t1`tINSTALLFOLDER`t0"
)
Write-MsiTable 'FeatureComponents' "Feature_`tComponent_" "s38`ts72" "Feature_`tComponent_" @(
    "MainApplication`tApplication", "MainApplication`tThirdPartyNotices", "MainApplication`tProductLicense"
)
Write-MsiTable 'File' "File`tComponent_`tFileName`tFileSize`tVersion`tLanguage`tAttributes`tSequence" "s72`ts72`tl255`ti4`tS72`tS20`tI2`ti4" 'File' @(
    "CatAndFishExe`tApplication`tcatand~1.exe|catandfish.exe`t$($app.Length)`t$fileVersion`t1033`t512`t1",
    "ThirdPartyNoticeFile`tThirdPartyNotices`tthirdp~1.txt|ThirdPartyNotices.txt`t$($notice.Length)`t`t`t512`t2",
    "ProductLicenseFile`tProductLicense`tLICENSE.txt`t$($license.Length)`t`t`t512`t3"
)
Write-MsiTable 'Media' "DiskId`tLastSequence`tDiskPrompt`tCabinet`tVolumeLabel`tSource" "i2`ti4`tL64`tS255`tS32`tS72" 'DiskId' @(
    "1`t3`t`t#payload.cab`t`t"
)
Write-MsiTable 'Shortcut' "Shortcut`tDirectory_`tName`tComponent_`tTarget`tArguments`tDescription`tHotkey`tIcon_`tIconIndex`tShowCmd`tWkDir`tDisplayResourceDLL`tDisplayResourceId`tDescriptionResourceDLL`tDescriptionResourceId" "s72`ts72`tl128`ts72`ts72`tS255`tL255`tI2`tS72`tI2`tI2`tS72`tS255`tI2`tS255`tI2" 'Shortcut' @(
    "StartMenuShortcut`tProgramMenuFolder`tCatFish|$ProductName`tApplication`t[#CatAndFishExe]`t`t$ProductName`t`t`t`t1`tINSTALLFOLDER`t`t`t`t"
)
Write-MsiTable 'Upgrade' "UpgradeCode`tVersionMin`tVersionMax`tLanguage`tAttributes`tRemove`tActionProperty" "s38`tS20`tS20`tS255`ti4`tS255`ts72" "UpgradeCode`tVersionMin`tVersionMax`tLanguage`tAttributes" @(
    "$upgradeCode`t`t$Version`t`t512`t`tOLDPRODUCTS",
    "$upgradeCode`t$Version`t`t`t2`t`tNEWERVERSIONDETECTED"
)
Write-MsiTable 'LaunchCondition' "Condition`tDescription" "s255`tl255" 'Condition' @(
    "NOT NEWERVERSIONDETECTED`tA newer version of $ProductName is already installed."
)

$costing = @("CostInitialize`t`t800", "FileCost`t`t900", "CostFinalize`t`t1000")
$checks = @("FindRelatedProducts`t`t25", "LaunchConditions`t`t100")
. (Join-Path $PSScriptRoot 'installer-ui.ps1')
Write-Sequence 'InstallUISequence' ($checks + $costing + @(
    "SetupDirectory`tNOT Installed AND UILevel = 5`t1100",
    "SetupProgress`tUILevel = 5`t1200",
    "ExecuteAction`t`t1300",
    "SetupComplete`tNOT Installed AND UILevel = 5`t-1"
))
Write-Sequence 'InstallExecuteSequence' ($checks + $costing + @(
    "InstallValidate`t`t1400", "InstallInitialize`t`t1500", "RemoveExistingProducts`tOLDPRODUCTS`t1501",
    "ProcessComponents`t`t1600", "UnpublishFeatures`t`t1800", "RemoveShortcuts`t`t3200", "RemoveFiles`t`t3500",
    "InstallFiles`t`t4000", "CreateShortcuts`t`t4500", "RegisterUser`t`t6000", "RegisterProduct`t`t6100",
    "PublishFeatures`t`t6300", "PublishProduct`t`t6400", "InstallFinalize`t`t6600"
))
Write-Sequence 'AdminUISequence' ($costing + @("ExecuteAction`t`t1300"))
Write-Sequence 'AdminExecuteSequence' ($costing + @(
    "InstallValidate`t`t1400", "InstallInitialize`t`t1500", "InstallAdminPackage`t`t3900",
    "InstallFiles`t`t4000", "InstallFinalize`t`t6600"
))

function Write-MsiStream([string]$table, [string]$name, [string]$path) {
    $stream = $installer.CreateRecord(2)
    $stream.StringData(1) = $name
    $stream.SetStream(2, $path)
    $sql = 'INSERT INTO `{0}` (`Name`, `Data`) VALUES (?, ?)' -f $table
    $view = $db.OpenView($sql)
    $view.Execute($stream)
    $view.Close()
    [Runtime.InteropServices.Marshal]::ReleaseComObject($view) | Out-Null
    [Runtime.InteropServices.Marshal]::ReleaseComObject($stream) | Out-Null
}

Write-MsiTable 'Binary' "Name`tData" "s72`tv0" 'Name' @()
Write-MsiTable 'Icon' "Name`tData" "s72`tv0" 'Name' @()
Write-MsiStream '_Streams' 'payload.cab' (Join-Path $work 'payload.cab')
Write-MsiStream 'Binary' 'SetupLogo' $icon
Write-MsiStream 'Icon' 'CatAndFish.ico' $icon

$summary = $db.SummaryInformation(20)
foreach ($property in @(
    @(1, 936), @(2, 'Installation Database'), @(3, $ProductName), @(4, $ProductName), @(7, 'x64;2052'),
    @(9, $packageCode), @(14, 500), @(15, 2)
)) {
    $summary.Property($property[0]) = $property[1]
}
$summary.Persist()
$db.Commit()
foreach ($comObject in @($summary, $db, $installer)) {
    [Runtime.InteropServices.Marshal]::ReleaseComObject($comObject) | Out-Null
}
Move-Item -LiteralPath $pendingMsi -Destination $OutputMsi -Force
Get-Item -LiteralPath $OutputMsi
