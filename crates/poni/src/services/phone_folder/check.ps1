# The unelevated, read-only check: the same imports and the same questions as
# the setup, each answered on its own line. Follows plan.ps1 and common.ps1.
# "refused" is a check saying no; "error" is a script that doesn't work here.
function Stage([string]$name, [scriptblock]$body) {
    try {
        $null = & $body
        "ok $name"
    } catch {
        $said = $_.Exception.Message
        $kind = if ($_.FullyQualifiedErrorId -ceq $said) { 'refused' } else { 'error' }
        "$kind $name $said"
    }
}
Stage 'modules' { foreach ($module in $inbox + $inboxLan) { Import-Inbox $module } }
Stage 'types' { Add-FolderTypes }
Stage 'network' { Check-Network }
Stage 'server' { Check-Server $true }
Stage 'collision' { Check-Collision }
Stage 'isolation' { Check-Isolation }
Stage 'folder' { Lock-Folder $env:NOTCHERA_FOLDER; Check-Children $env:NOTCHERA_FOLDER }
foreach ($handle in $locks) { $handle.Dispose() }
