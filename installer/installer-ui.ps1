function New-SetupControl($dialog, $name, $type, $x, $y, $width, $height, $attributes, $property, $text, $next) {
    @($dialog, $name, $type, $x, $y, $width, $height, $attributes, $property, $text, $next, '') -join "`t"
}

function New-SetupEvent($dialog, $control, $event, $argument, $condition, $order) {
    @($dialog, $control, $event, $argument, $condition, $order) -join "`t"
}

$installTitle = "安装 $ProductName"
Write-MsiTable 'TextStyle' "TextStyle`tFaceName`tSize`tColor`tStyleBits" "s72`tl32`ti2`tI4`tI2" 'TextStyle' @(
    "SetupText`tMicrosoft YaHei UI`t9`t0`t0",
    "SetupTitle`tMicrosoft YaHei UI`t13`t0`t1"
)
Write-MsiTable 'Dialog' "Dialog`tHCentering`tVCentering`tWidth`tHeight`tAttributes`tTitle`tControl_First`tControl_Default`tControl_Cancel" `
    "s72`ti2`ti2`ti2`ti2`tI4`tL128`ts50`tS50`tS50" 'Dialog' @(
    "SetupDirectory`t50`t50`t366`t183`t3`t$installTitle`tFolder`tInstall`tCancel",
    "ChooseDirectory`t50`t50`t366`t238`t3`t选择安装目录`tDrives`tOK`tCancel",
    "SetupProgress`t50`t50`t366`t126`t1`t$installTitle`tCancel`t`tCancel",
    "ConfirmCancel`t50`t50`t242`t95`t3`t取消安装`tContinue`tContinue`tContinue",
    "SetupComplete`t50`t50`t366`t166`t3`t安装完成`tOpenApp`tFinish`tFinish"
)
Write-MsiTable 'Control' "Dialog_`tControl`tType`tX`tY`tWidth`tHeight`tAttributes`tProperty`tText`tControl_Next`tHelp" `
    "s72`ts50`ts20`ti2`ti2`ti2`ti2`tI4`tS50`tL0`tS50`tL50" "Dialog_`tControl" @(
    (New-SetupControl SetupDirectory Logo Icon 16 14 26 26 524291 '' 'SetupLogo' ''),
    (New-SetupControl SetupDirectory Heading Text 51 15 298 24 3 '' '{\SetupTitle}选择安装目录' ''),
    (New-SetupControl SetupDirectory Note Text 16 56 334 16 3 '' "$ProductName 将安装到以下目录。" ''),
    (New-SetupControl SetupDirectory Folder PathEdit 16 78 258 18 11 'SetupDirectoryProperty' '' 'Browse'),
    (New-SetupControl SetupDirectory Browse PushButton 282 78 68 18 3 '' '浏览…' 'Install'),
    (New-SetupControl SetupDirectory Install PushButton 220 149 62 20 3 '' '安装' 'Cancel'),
    (New-SetupControl SetupDirectory Cancel PushButton 288 149 62 20 3 '' '取消' 'Folder'),

    (New-SetupControl ChooseDirectory Label Text 16 14 334 15 3 '' '选择驱动器和文件夹，或直接填写完整路径。' ''),
    (New-SetupControl ChooseDirectory Drives DirectoryCombo 16 36 192 65 393227 '_BrowseProperty' '' 'Up'),
    (New-SetupControl ChooseDirectory Up PushButton 216 36 60 18 3 '' '上一级' 'NewFolder'),
    (New-SetupControl ChooseDirectory NewFolder PushButton 282 36 68 18 3 '' '新建文件夹' 'Folders'),
    (New-SetupControl ChooseDirectory Folders DirectoryList 16 62 334 106 15 '_BrowseProperty' '' 'Path'),
    (New-SetupControl ChooseDirectory Path PathEdit 16 178 334 18 11 '_BrowseProperty' '' 'OK'),
    (New-SetupControl ChooseDirectory OK PushButton 220 207 62 20 3 '' '确定' 'Cancel'),
    (New-SetupControl ChooseDirectory Cancel PushButton 288 207 62 20 3 '' '取消' 'Drives'),

    (New-SetupControl SetupProgress Heading Text 16 16 334 23 3 '' '{\SetupTitle}正在处理安装' ''),
    (New-SetupControl SetupProgress Status Text 16 46 334 15 3 '' '请稍候…' ''),
    (New-SetupControl SetupProgress Progress ProgressBar 16 63 334 12 3 '' '' ''),
    (New-SetupControl SetupProgress Cancel PushButton 288 91 62 20 3 '' '取消' 'Cancel'),

    (New-SetupControl ConfirmCancel Note Text 15 15 212 33 3 '' '确定要取消安装吗？' ''),
    (New-SetupControl ConfirmCancel Continue PushButton 88 61 65 20 3 '' '继续安装' 'Abort'),
    (New-SetupControl ConfirmCancel Abort PushButton 160 61 65 20 3 '' '取消安装' 'Continue'),

    (New-SetupControl SetupComplete Logo Icon 16 14 26 26 524291 '' 'SetupLogo' ''),
    (New-SetupControl SetupComplete Heading Text 51 15 298 24 3 '' '{\SetupTitle}安装完成' ''),
    (New-SetupControl SetupComplete Note Text 16 57 334 22 3 '' "$ProductName 已安装。" ''),
    (New-SetupControl SetupComplete OpenApp CheckBox 16 92 334 18 3 'OPENAPP' "打开 $ProductName" 'Finish'),
    (New-SetupControl SetupComplete Finish PushButton 288 132 62 20 3 '' '完成' 'OpenApp')
)
Write-MsiTable 'ControlEvent' "Dialog_`tControl_`tEvent`tArgument`tCondition`tOrdering" "s72`ts50`ts50`ts255`tS255`ti2" `
    "Dialog_`tControl_`tEvent`tArgument`tCondition" @(
    (New-SetupEvent SetupDirectory Browse '[_BrowseProperty]' INSTALLFOLDER '1' 1),
    (New-SetupEvent SetupDirectory Browse SpawnDialog ChooseDirectory '1' 2),
    (New-SetupEvent SetupDirectory Install SetTargetPath '[SetupDirectoryProperty]' '1' 1),
    (New-SetupEvent SetupDirectory Install EndDialog Return '1' 2),
    (New-SetupEvent SetupDirectory Cancel EndDialog Exit '1' 1),

    (New-SetupEvent ChooseDirectory Up DirectoryListUp '0' '1' 1),
    (New-SetupEvent ChooseDirectory NewFolder DirectoryListNew '0' '1' 1),
    (New-SetupEvent ChooseDirectory OK SetTargetPath '[_BrowseProperty]' '1' 1),
    (New-SetupEvent ChooseDirectory OK EndDialog Return '1' 2),
    (New-SetupEvent ChooseDirectory Cancel Reset '0' '1' 1),
    (New-SetupEvent ChooseDirectory Cancel EndDialog Return '1' 2),

    (New-SetupEvent SetupProgress Cancel SpawnDialog ConfirmCancel '1' 1),
    (New-SetupEvent ConfirmCancel Continue EndDialog Return '1' 1),
    (New-SetupEvent ConfirmCancel Abort EndDialog Exit '1' 1),

    (New-SetupEvent SetupComplete Finish DoAction LaunchCatAndFish 'OPENAPP = "1"' 1),
    (New-SetupEvent SetupComplete Finish EndDialog Return '1' 2)
)
Write-MsiTable 'EventMapping' "Dialog_`tControl_`tEvent`tAttribute" "s72`ts50`ts50`ts50" "Dialog_`tControl_`tEvent" @(
    "SetupProgress`tProgress`tSetProgress`tProgress",
    "SetupProgress`tStatus`tActionText`tText"
)
Write-MsiTable 'CheckBox' "Property`tValue" "s72`tS64" 'Property' @("OPENAPP`t1")
Write-MsiTable 'CustomAction' "Action`tType`tSource`tTarget`tExtendedType" "s72`ti2`tS72`tS255`tI4" 'Action' @(
    "LaunchCatAndFish`t210`tCatAndFishExe`t`t"
)
