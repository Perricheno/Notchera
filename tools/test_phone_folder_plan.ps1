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

# The firewall rule names the PC's own adapters, never a hotspot's (virtual).
$wired = [pscustomobject]@{ Name='Ethernet [2]'; HardwareInterface=$true; Virtual=$false; InterfaceType=6 }
$wifi = [pscustomobject]@{ Name='Wi-Fi'; HardwareInterface=$true; Virtual=$false; InterfaceType=71 }
$spot = [pscustomobject]@{ Name='Local Area Connection* 10'; HardwareInterface=$false; Virtual=$true; InterfaceType=71 }
$own = @(Get-FolderAliases @($wifi,$spot,$wired))
if (($own -join '|') -cne 'Wi-Fi|Ethernet `[2`]') { throw "aliases: $($own -join '|')" }
'Alias cases passed.'

$pfn = 'Microsoft.Win32WebViewHost_cw5n1h2txyewy'
foreach ($case in @(
        @('TCP', @('445'), $true), @('TCP', @('Any'), $true), @('Any', @('Any'), $true), @('TCP', @('100-500'), $true),
        @('TCP', @('80','139'), $true), @('UDP', @('445'), $false), @('TCP', @('2869'), $false), @('TCP', @('446-500'), $false))) {
    if ((Test-FolderPort $case[0] $case[1]) -ne $case[2]) { throw "port $($case[0]) $($case[1])" }
}
# Rules of an app's container, and of a transport something registers.
if (!(Test-FolderLimited 0 $pfn '' 'Any')) { throw 'a package rule' }
if (!(Test-FolderLimited 0 '' 'S-1-15-2-1' 'Any')) { throw 'a container SID' }
if (!(Test-FolderLimited 32 '' '' 'System')) { throw 'Wi-Fi Direct driver' }
if (!(Test-FolderLimited 64 '' '' 'System')) { throw 'UPnP over Teredo' }
foreach ($bad in @(@('', '', 'Any'), @('', '', 'System'), @($pfn, '', 'System'), @('*', '', 'Any'), @('', 'S-1-5-18', 'Any'), @('', 'Any', 'Any'))) {
    if (Test-FolderLimited 0 $bad[0] $bad[1] $bad[2]) { throw "not proof: $($bad -join ',')" }
}
# Really wide SMB rules are still refused.
if (!(Test-FolderWide 'Any' 'Any' @('Any'))) { throw 'everything' }
if (!(Test-FolderWide 'LanmanServer' 'Private' @('Any'))) { throw 'any remote' }
if (!(Test-FolderWide 'Any' 'Domain, Private' @('LocalSubnet'))) { throw 'more profiles' }
if (!(Test-FolderWide 'Any' 'Private' @())) { throw 'no remote' }
if (!(Test-FolderWide 'Any' 'Private' @('LocalSubnet','10.0.0.0/8'))) { throw 'a wider remote' }
if (Test-FolderWide 'Any' 'Private' @('LocalSubnet')) { throw 'this subnet' }
if (Test-FolderWide 'Spooler' 'Any' @('Any')) { throw 'another service' }
'Rule cases passed.'
