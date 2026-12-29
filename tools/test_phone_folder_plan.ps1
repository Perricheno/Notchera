# This only loads the platform-independent transaction driver. No Windows
# adapter, accounts, passwords, folders, registry or networking.
$ErrorActionPreference = 'Stop'
. "$PSScriptRoot\..\crates\poni\src\services\phone_folder\plan.ps1"

$names = 'Journal','Account','Rights','Hide','Access','Share','Firewall','Activate'
foreach ($failAt in @($names) + @('None','Undo')) {
    $state = [Collections.Generic.List[string]]::new()
    $actions = @{}
    foreach ($step in $names) {
        $actions[$step] = {
            $state.Add($step)
            if ($step -eq $failAt -or $failAt -eq 'Undo') { throw 'simulated failure' }
        }.GetNewClosure()
    }
    $actions.Undo = {
        if ($failAt -eq 'Undo') { throw 'keep journal for retry' }
        $state.Clear()
    }
    $rc = Invoke-FolderPlan $actions
    if ($failAt -eq 'None') {
        if ($rc -ne 0 -or ($state -join ',') -ne ($names -join ',')) { throw 'wrong activation order' }
    } elseif ($failAt -eq 'Undo') {
        if ($rc -ne 1 -or !$state.Count) { throw 'lost recovery state' }
    } elseif ($rc -ne 15 -or $state.Count) { throw "no rollback after $failAt" }
}
'10 fake transaction cases passed.'

$nic = [pscustomobject]@{ ifIndex=7; Status='Up'; HardwareInterface=$true; Virtual=$false; InterfaceType=71 }
$vpn = [pscustomobject]@{ ifIndex=3; Status='Up'; HardwareInterface=$false; Virtual=$true; InterfaceType=6 }
$address = [pscustomobject]@{ InterfaceIndex=7; IPAddress='192.168.1.20'; AddressState='Preferred' }
$tunnel = [pscustomobject]@{ InterfaceIndex=3; IPAddress='10.0.0.2'; AddressState='Preferred' }
$profiles = @(
    [pscustomobject]@{ InterfaceIndex=7; NetworkCategory='Private' }
    [pscustomobject]@{ InterfaceIndex=3; NetworkCategory='Public' }
)
$adapters = @($vpn,$nic)
$addresses = @($tunnel,$address)
if (!(Test-FolderLan 7 '192.168.1.20' $adapters $profiles $addresses)) { throw 'Private LAN with Public VPN' }
if (Test-FolderLan 7 '10.0.0.2' $adapters $profiles $addresses) { throw 'address from other adapter' }
$profiles[0].NetworkCategory = 'Public'
if (Test-FolderLan 7 '192.168.1.20' $adapters $profiles $addresses) { throw 'both Public' }
$profiles[1].NetworkCategory = 'Private'
if (Test-FolderLan 7 '192.168.1.20' $adapters $profiles $addresses) { throw 'Public LAN with Private VPN' }
if (Test-FolderLan 3 '10.0.0.2' $adapters $profiles $addresses) { throw 'VPN endpoint' }
if (Test-FolderLan 7 '192.168.1.20' @() @() @()) { throw 'no network' }
'6 fake network cases passed.'

