# Evaluate MSI conditions without installing, removing, or changing the actual service.
param([Parameter(Mandatory=$true)][string]$Artifact)
$ErrorActionPreference='Stop'
$path=(Resolve-Path -LiteralPath $Artifact).Path
$wi=New-Object -ComObject WindowsInstaller.Installer
$wi.UILevel=2
$db=$wi.OpenDatabase($path,0)
$s=$wi.OpenPackage($path,0)
foreach($action in 'FindRelatedProducts','AppSearch','LaunchConditions','CostInitialize','FileCost','CostFinalize'){
    if($s.DoAction($action) -ne 1){throw "$action failed"}
}
if($s.Property('ProductVersion') -ne '5.0.1'){throw 'Product version mismatch'}
if($s.Property('INSTALLDIR') -ne "$env:LOCALAPPDATA\Programs\QingFeng\"){throw 'Unexpected install target'}
if($wi.ProductState('{AB86B107-731B-4D18-9B9D-7568CCE69705}') -eq 5 -and $s.Property('QFOLDER') -notlike '*{AB86B107-731B-4D18-9B9D-7568CCE69705}*'){throw '5.0.0 upgrade not detected'}
if((Get-Service -Name QingFengChangeLog -ErrorAction SilentlyContinue) -and !$s.Property('QfService')){throw 'Service not detected'}
$view=$db.OpenView('SELECT * FROM InstallExecuteSequence')
$view.Execute()
$rules=@{}
while($r=$view.Fetch()){$rules[$r.StringData(1)]=$r.StringData(2)}
$view.Close()
$view=$db.OpenView('SELECT * FROM InstallUISequence')
$view.Execute()
while($r=$view.Fetch()){
    if($r.StringData(1) -in 'Welcome','Update','Existing'){
        $show=$s.EvaluateCondition($r.StringData(2))
        if($show -eq 1){"Wizard: "+$r.StringData(1)}
        if($r.StringData(1) -eq 'Update' -and $show -ne [int][bool]$s.Property('QFOLDER')){throw 'Unexpected upgrade screen'}
    }
}
$view.Close()
if($s.DoAction('LocalLogin') -ne 1){throw 'Login path missing'}
$command='"'+$s.Property('INSTALLDIR')+'qingfeng.exe" --background'
if($s.Property('QfExpectedLogin') -ne $command){throw 'Wrong login entry path'}
function Test-RemovalRule($label,$installed,$remove,$upgrade,$login,$service,$keep,$blockLogin,$blockService){
    $s.Property('Installed')=$installed
    $s.Property('REMOVE')=$remove
    $s.Property('UPGRADINGPRODUCTCODE')=$upgrade
    $s.Property('QfLogin')=$login
    $s.Property('QfService')=$service
    $s.Property('QFKEEPSHARED')=$keep
    if($s.EvaluateCondition($rules['CloseLogin']) -ne $blockLogin -or $s.EvaluateCondition($rules['CloseService']) -ne $blockService){throw "Unexpected result for $label"}
    "PASS $label"
}
Test-RemovalRule 'first install' '' '' '' $command 'service' '' 0 0
Test-RemovalRule 'repair' '1' '' '' $command 'service' '' 0 0
Test-RemovalRule 'major upgrade' '1' 'ALL' 'next' $command 'service' '' 0 0
Test-RemovalRule 'clean uninstall' '1' 'ALL' '' '' '' '' 0 0
Test-RemovalRule 'other program' '1' 'ALL' '' 'different' '' '' 0 0
Test-RemovalRule 'login enabled' '1' 'all' '' $command '' '' 1 0
Test-RemovalRule 'service installed' '1' 'ALL' '' '' 'service' '' 0 1
Test-RemovalRule 'both enabled' '1' 'ALL' '' $command 'service' '' 1 1
Test-RemovalRule 'explicit shared service retention' '1' 'ALL' '' '' 'service' '1' 0 0
Test-RemovalRule 'keep service but clear login' '1' 'ALL' '' $command 'service' '1' 1 0
