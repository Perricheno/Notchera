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
