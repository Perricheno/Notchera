# Read-only: what the elevated setup and the unelevated check share. Nothing
# in this file changes the PC.
$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue'
$env:PSModulePath = $PSHOME + '\Modules'
$env:Path = [Environment]::SystemDirectory
# Windows PowerShell may prepend a per-user module directory at startup.
# Set the system-only path before the first cmdlet, and explicitly import
# the cmdlets that do privileged work from their inbox manifests.
$PSModuleAutoLoadingPreference = 'None'

# An inbox module's manifest, only ever below $PSHOME\Modules. Some keep it
# in a version folder (Microsoft.PowerShell.LocalAccounts\1.0.0.0).
function Import-Inbox([string]$module) {
    $base = "$PSHOME\Modules\$module"
    $manifest = "$base\$module.psd1"
    if (![IO.File]::Exists($manifest)) {
        $best = $null
        foreach ($dir in [IO.Directory]::GetDirectories($base)) {
            $version = [version]'0.0'
            if ([version]::TryParse([IO.Path]::GetFileName($dir), [ref]$version) -and
                [IO.File]::Exists("$dir\$module.psd1") -and (!$best -or $version -gt $best)) {
                $best = $version
                $manifest = "$dir\$module.psd1"
            }
        }
    }
    Import-Module -Name $manifest -Global -ErrorAction Stop
}
$inbox = 'Microsoft.PowerShell.Management','Microsoft.PowerShell.Utility','CimCmdlets','Microsoft.PowerShell.LocalAccounts','NetSecurity','SmbShare'
$inboxLan = 'NetAdapter','NetConnection','NetTCPIP'

# Keep these keys separate from any existing Notchera installation.
$machine = [Microsoft.Win32.Registry]::LocalMachine
$key = 'SOFTWARE\Notchera.PhoneFolder'
$winlogon = 'SOFTWARE\Microsoft\Windows NT\CurrentVersion\Winlogon\SpecialAccounts'
$list = "$winlogon\UserList"
$tag = "Notchera PhoneFolder $id"
$user = 'Nch_' + $id.Substring(0,12)
$rule = "Notchera-PhoneFolder-$id"
$owner = [Security.Principal.WindowsIdentity]::GetCurrent().User.Value
$locks = [Collections.Generic.List[IDisposable]]::new()

function Check-Network {
    $adapters = @(Get-NetAdapter -Physical)
    $profiles = @(Get-NetConnectionProfile -InterfaceIndex $lanIndex -ErrorAction SilentlyContinue)
    $addresses = @(Get-NetIPAddress -InterfaceIndex $lanIndex -AddressFamily IPv4 -ErrorAction SilentlyContinue)
    if (!(Test-FolderLan $lanIndex $lanIP $adapters $profiles $addresses)) { throw 'network' }
}
function Check-Server([bool]$encrypt) {
    $config = Get-SmbServerConfiguration
    if ($config.EnableSMB1Protocol -ne $false -or !$config.EnableSMB2Protocol -or
        ($encrypt -and !$config.RejectUnencryptedAccess) -or (Get-Service LanmanServer).Status -ne 'Running' -or
        $machine.OpenSubKey('SYSTEM\CurrentControlSet\Control\Lsa').GetValue('forceguest',0) -ne 0) { throw 'server' }
}
function Check-Collision {
    $existing = $machine.OpenSubKey($list)
    if ($machine.OpenSubKey($key) -or ($existing -and $existing.GetValueNames() -contains $user) -or
        (Get-LocalUser | Where-Object Name -eq $user) -or (Get-SmbShare | Where-Object Name -eq Notchera) -or
        (Get-NetFirewallRule | Where-Object Name -eq $rule)) { throw 'collision' }
}
function Check-Isolation {
    if (@(Get-SmbShare | Where-Object { !$_.Special }).Count) { throw 'other share' }
    $profiles = @(Get-NetFirewallProfile -PolicyStore ActiveStore)
    if ($profiles.Count -ne 3) { throw 'profiles' }
    foreach ($p in $profiles) {
        if ($p.Enabled -ne 'True' -or $p.DefaultInboundAction -ne 'Block' -or
            @($p.DisabledInterfaceAliases | Where-Object { $_ -and $_ -ne 'NotConfigured' }).Count) { throw 'firewall' }
    }
    # A Private allow cannot narrow a pre-existing broader allow. Refuse
    # overlapping SMB rules instead of changing any existing policy.
    $rules = Get-NetFirewallRule -PolicyStore ActiveStore -Enabled True -Action Allow -Direction Inbound
    foreach ($r in $rules) {
        $port = $r | Get-NetFirewallPortFilter
        if (!(Test-FolderPort $port.Protocol $port.LocalPort)) { continue }
        $app = $r | Get-NetFirewallApplicationFilter
        # The number, not the name: some transports have no name to show.
        $dynamic = [uint32]$port.CimInstanceProperties['DynamicTransport'].Value
        if (Test-FolderLimited $dynamic $r.PackageFamilyName $app.Package $app.Program) { continue }
        if ($app.Program -notin 'Any','System') { continue }
        $service = ($r | Get-NetFirewallServiceFilter).Service
        $remote = @(($r | Get-NetFirewallAddressFilter).RemoteAddress)
        if (Test-FolderWide $service $r.Profile $remote) { throw 'overlap' }
    }
}

# Keep every ancestor pinned against rename while editing the ACL. Reject
# reparse points even if their resolved target would still be in the profile.
function Lock-Folder([string]$path) {
    # USERPROFILE in this process points at the protected scratch directory.
    $profileKey = $machine.OpenSubKey("SOFTWARE\Microsoft\Windows NT\CurrentVersion\ProfileList\$owner")
    $homeDir = $profileKey.GetValue('ProfileImagePath')
    if ($homeDir -notmatch '^[A-Za-z]:\\' -or !$path.StartsWith($homeDir + '\',[StringComparison]::OrdinalIgnoreCase)) { throw 'profile' }
    $tail = $path.Substring($homeDir.Length + 1)
    if ($tail -match '^Documents\\(WindowsPowerShell|PowerShell)(\\|$)') { throw 'profile scripts' }
    if ($tail -ne 'Notchera' -and $tail -notmatch '^(Documents|Downloads|Desktop|Music|Videos|Pictures)\\.+$') { throw 'root' }
    if ($path.Length -gt 220 -or [IO.Path]::GetFullPath($path) -ne $path) { throw 'canonical' }
    $drive = [IO.DriveInfo]::new($path.Substring(0,3))
    if ($drive.DriveType -ne 'Fixed' -or $drive.DriveFormat -ne 'NTFS') { throw 'volume' }
    $part = $drive.Name
    foreach ($name in $path.Substring(3).Split('\')) {
        if (!$name -or $name -match '(^\.|[. ]$|[/:*?"<>|~\[\]\x00-\x1f]|^(CON|AUX|PRN|NUL|COM.|LPT.)(\.|$))') { throw 'name' }
        $part = [IO.Path]::Combine($part,$name)
        $locks.Add([PhonePolicy]::Pin($part))
        $attrs = [IO.File]::GetAttributes($part)
        if (($attrs -band 1024) -or !($attrs -band 16)) { throw 'link' }
    }
}
function Check-Children([string]$path) {
    foreach ($entry in [IO.Directory]::EnumerateFileSystemEntries($path)) {
        $a = [IO.File]::GetAttributes($entry)
        if ($a -band 1024) { throw 'link' }
        if ($a -band 16) { Check-Children $entry }
        elseif ([PhonePolicy]::Linked($entry)) { throw 'hard link' }
    }
}
function Add-FolderTypes {
    Add-Type -TypeDefinition @'
using System;
using System.Runtime.InteropServices;
using Microsoft.Win32.SafeHandles;
// The native launcher's DLL search policy is process-local.
[assembly: DefaultDllImportSearchPaths(DllImportSearchPath.System32)]
public static class PhonePolicy {
    [DllImport("kernel32.dll", CharSet=CharSet.Unicode)]
    static extern SafeFileHandle CreateFile(string path, uint access, uint share, IntPtr sa, uint open, uint flags, IntPtr template);
    [DllImport("kernel32.dll")]
    static extern bool GetFileInformationByHandle(SafeFileHandle h, [Out] uint[] data);
    public static SafeFileHandle Pin(string path) {
        var h = CreateFile(path,128,3,IntPtr.Zero,3,0x02200000,IntPtr.Zero);
        if (h.IsInvalid) throw new InvalidOperationException();
        return h;
    }
    public static bool Linked(string path) {
        using (var h=Pin(path)) {
            var info=new uint[13];
            if (!GetFileInformationByHandle(h,info)) throw new InvalidOperationException();
            return info[10]!=1;
        }
    }
}
'@
}
