# This only loads the platform-independent transaction driver. No Windows
# adapter, accounts, passwords, folders, registry or networking.
$ErrorActionPreference = 'Stop'
. "$PSScriptRoot\..\crates\poni\src\services\iphone\plan.ps1"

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
