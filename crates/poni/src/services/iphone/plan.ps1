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
