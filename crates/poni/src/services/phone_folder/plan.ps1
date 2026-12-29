# Trust only the physical adapter carrying the exact advertised address.
# The Windows adapter passes the result of Get-NetAdapter -Physical.
function Test-FolderLan([uint32]$index, [string]$ip, $adapters, $profiles, $addresses) {
    $hardware = @($adapters | Where-Object {
        $_.ifIndex -eq $index -and $_.Status -eq 'Up' -and $_.HardwareInterface -and !$_.Virtual -and $_.InterfaceType -in 6,71
    })
    $network = @($profiles | Where-Object InterfaceIndex -eq $index)
    $local = @($addresses | Where-Object {
        $_.InterfaceIndex -eq $index -and $_.IPAddress -eq $ip -and $_.AddressState -eq 'Preferred'
    })
    return ($hardware.Count -eq 1 -and $network.Count -eq 1 -and $network[0].NetworkCategory -eq 'Private' -and $local.Count -eq 1)
}

# The adapters the folder's firewall rule is tied to: the PC's own Wi-Fi and
# wired ones, so never a hotspot's or a VPN's, which are virtual. The caller
# passes the result of Get-NetAdapter -Physical.
function Get-FolderAliases($adapters) {
    foreach ($a in $adapters) {
        if ($a.HardwareInterface -and !$a.Virtual -and $a.InterfaceType -in 6,71) {
            [Management.Automation.WildcardPattern]::Escape($a.Name)
        }
    }
}

# Whether a firewall rule's protocol and ports include SMB's (445, 139).
function Test-FolderPort($protocol, $localPorts) {
    if ($protocol -notin 'TCP','6','Any','256') { return $false }
    foreach ($v in $localPorts) {
        if ($v -in '445','139','Any') { return $true }
        if ($v -match '^(\d+)-(\d+)$') {
            foreach ($number in 139,445) {
                if ([int]$Matches[1] -le $number -and [int]$Matches[2] -ge $number) { return $true }
            }
        }
    }
    return $false
}

# Whether the rule's own conditions keep it from the SMB server, which is the
# kernel: it isn't in any app's container, and it registers no dynamic
# transport. $dynamic is the port filter's number (0: any traffic).
function Test-FolderLimited([uint32]$dynamic, [string]$family, [string]$package, [string]$program) {
    if ($dynamic -ne 0) { return $true }
    if ($program -ne 'Any') { return $false }
    return ($family -cmatch '^[A-Za-z0-9.-]+_[a-z0-9]{13}$' -or $package -cmatch '^S-1-15-2-[0-9-]+$')
}

# Whether an SMB rule that applies lets in more than this subnet on a
# Private network.
function Test-FolderWide([string]$service, [string]$profile, $remote) {
    if ($service -notin 'Any','LanmanServer') { return $false }
    $from = @($remote)
    return ($profile -ne 'Private' -or !$from.Count -or
        @($from | Where-Object { $_ -notin 'LocalSubnet','LocalSubnet4','LocalSubnet6' }).Count -gt 0)
}

# Pure transaction driver. The Windows adapter and the in-memory tests
# supply the operations. Dot-source the steps in one local scope so the
# account SID and journal handle stay private to a single invocation.
function Invoke-FolderPlan([hashtable]$actions) {
    try {
        foreach ($name in 'Journal','Account','Rights','Hide','Access','Share','Firewall','Activate') {
            $action = $actions[$name]
            $null = . $action
        }
        return 0
    } catch {
        try {
            $null = & $actions.Undo
            return 15
        } catch {
            return 1
        }
    }
}
