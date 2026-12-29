# Embedded verb, random receipt ID and typed LAN endpoint. The app has already
# saved a per-user DPAPI receipt. No profile, script file or user module.
$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue'
$env:PSModulePath = $PSHOME + '\Modules'
$env:Path = [Environment]::SystemDirectory
# Windows PowerShell may prepend a per-user module directory at startup.
# Set the system-only path before the first cmdlet, and explicitly import
# the cmdlets that do privileged work from their inbox manifests.
$PSModuleAutoLoadingPreference = 'None'
foreach ($module in 'Microsoft.PowerShell.Management','Microsoft.PowerShell.Utility','CimCmdlets','Microsoft.PowerShell.LocalAccounts','NetSecurity','SmbShare') {
    Import-Module -Name "$PSHOME\Modules\$module\$module.psd1" -ErrorAction Stop
}
$exitCode = 16
$locks = [Collections.Generic.List[IDisposable]]::new()

# Keep these keys separate from any existing Notchera installation.
$machine = [Microsoft.Win32.Registry]::LocalMachine
$key = 'SOFTWARE\Notchera.PhoneFolder'
$winlogon = 'SOFTWARE\Microsoft\Windows NT\CurrentVersion\Winlogon\SpecialAccounts'
$list = "$winlogon\UserList"
$tag = "Notchera PhoneFolder $id"
$user = 'Nch_' + $id.Substring(0,12)
$rule = "Notchera-PhoneFolder-$id"
$owner = [Security.Principal.WindowsIdentity]::GetCurrent().User.Value

function Check-Network {
    $adapters = @(Get-NetAdapter -Physical)
    $profiles = @(Get-NetConnectionProfile -InterfaceIndex $lanIndex)
    $addresses = @(Get-NetIPAddress -InterfaceIndex $lanIndex -AddressFamily IPv4)
    if (!(Test-FolderLan $lanIndex $lanIP $adapters $profiles $addresses)) { throw 'network' }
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
        if ($port.Protocol -notin 'TCP','6','Any','256') { continue }
        $match = $false
        foreach ($v in $port.LocalPort) {
            if ($v -in '445','139','Any') { $match = $true }
            if ($v -match '^(\d+)-(\d+)$') {
                foreach ($portNumber in 139,445) {
                    if ([int]$Matches[1] -le $portNumber -and [int]$Matches[2] -ge $portNumber) { $match = $true }
                }
            }
        }
        if (!$match) { continue }
        $app = $r | Get-NetFirewallApplicationFilter
        if ($app.Program -notin 'Any','System') { continue }
        if (($r | Get-NetFirewallServiceFilter).Service -notin 'Any','LanmanServer') { continue }
        $remote = @(($r | Get-NetFirewallAddressFilter).RemoteAddress)
        if ($r.Profile -ne 'Private' -or !$remote.Count -or @($remote | Where-Object { $_ -notin 'LocalSubnet','LocalSubnet4','LocalSubnet6' }).Count) { throw 'overlap' }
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
function Empty-Key([string]$path) {
    $k = $machine.OpenSubKey($path)
    if ($k) {
        $empty = !$k.SubKeyCount -and !$k.ValueCount
        $k.Close()
        if ($empty) { $machine.DeleteSubKey($path,$false) }
    }
}

# Idempotent compensation. Never select a resource just by its display name.
# Leave the protected machine receipt until every undo has succeeded.
function Undo-Setup {
    $record = $machine.OpenSubKey($key,$true)
    if (!$record) { return }
    if ($record.GetValue('Owner') -ne $owner -or $record.GetValue('Id') -cne $id) { throw 'owner' }
    $record.DeleteValue('Ready',$false)
    $ok = $true
    $sid = $record.GetValue('Sid')
    $account = $null
    $checked = $false
    try {
        $account = Get-LocalUser | Where-Object { ($sid -and $_.SID.Value -eq $sid) -or (!$sid -and $_.Name -eq $user -and $_.Description -ceq $tag) }
        $checked = $true
        if ($account) {
            if ($sid -and $account.SID.Value -ne $sid) { throw 'account changed' }
            $sid = $account.SID.Value
            Disable-LocalUser -SID $account.SID
        }
    } catch { $ok = $false }
    try {
        Get-NetFirewallRule -PolicyStore PersistentStore | Where-Object { $_.Name -eq $rule -and $_.Description -ceq $tag } | Remove-NetFirewallRule
    } catch { $ok = $false }
    try {
        Get-SmbShare | Where-Object { $_.Name -eq 'Notchera' -and $_.Description -ceq $tag -and $_.Path -eq $record.GetValue('Path') } | Remove-SmbShare -Force
    } catch { $ok = $false }
    if ($sid) {
        $principal = [Security.Principal.SecurityIdentifier]::new($sid)
        if ($record.GetValue('Acl')) {
            try {
                $folder = $record.GetValue('Path')
                Lock-Folder $folder
                $acl = [IO.Directory]::GetAccessControl($folder)
                $acl.PurgeAccessRules($principal)
                [IO.Directory]::SetAccessControl($folder,$acl)
                $record.DeleteValue('Acl',$false)
            } catch { $ok = $false }
        }
        try {
            if ($record.GetValue('Hide')) {
                $k = $machine.OpenSubKey($list,$true)
                if ($k) {
                    if ($k.GetValue($user) -eq 0) { $k.DeleteValue($user,$false) }
                    $k.Close()
                }
                if ($record.GetValue('NewList')) { Empty-Key $list }
                if ($record.GetValue('NewParent')) { Empty-Key $winlogon }
            }
        } catch { $ok = $false }
        # Delete the disabled account before dropping the logon denies.
        try {
            if (!$checked) { throw 'user lookup failed' }
            if ($account) { Remove-LocalUser -SID $principal }
            [PhonePolicy]::Rights($principal,$false)
        } catch { $ok = $false }
    }
    $record.Close()
    if (!$ok) { throw 'cleanup incomplete' }
    $machine.DeleteSubKey($key,$false)
}

try {
    if ($op -cnotin 'Enable','Remove' -or $id -cnotmatch '^[A-Z2-7]{26}$') { throw 'protocol' }
    $mutex = [Threading.Mutex]::new($false,'Global\Notchera.PhoneFolder')
    $held = $mutex.WaitOne(0)
    if (!$held) { throw 'busy' }
    Add-Type -TypeDefinition @'
using System;
using System.Runtime.InteropServices;
using System.Security.Principal;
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
    [StructLayout(LayoutKind.Sequential)]
    struct Attr { public uint length; public IntPtr root,name; public uint flags; public IntPtr sd,qos; }
    [StructLayout(LayoutKind.Sequential,CharSet=CharSet.Unicode)]
    struct Text { public ushort length,max; [MarshalAs(UnmanagedType.LPWStr)] public string value; }
    [DllImport("advapi32.dll")] static extern uint LsaOpenPolicy(IntPtr system,ref Attr a,uint mask,out IntPtr policy);
    [DllImport("advapi32.dll")] static extern uint LsaAddAccountRights(IntPtr p,byte[] sid,Text[] rights,uint n);
    [DllImport("advapi32.dll")] static extern uint LsaRemoveAccountRights(IntPtr p,byte[] sid,byte all,Text[] rights,uint n);
    [DllImport("advapi32.dll")] static extern uint LsaClose(IntPtr p);
    public static void Rights(SecurityIdentifier sid,bool add) {
        var bytes=new byte[sid.BinaryLength];
        sid.GetBinaryForm(bytes,0);
        var attr=new Attr();
        IntPtr policy;
        if (LsaOpenPolicy(IntPtr.Zero,ref attr,0x810,out policy)!=0) throw new InvalidOperationException();
        try {
            string[] names={"SeDenyInteractiveLogonRight","SeDenyRemoteInteractiveLogonRight","SeDenyBatchLogonRight","SeDenyServiceLogonRight","SeNetworkLogonRight"};
            var rights=Array.ConvertAll(names,s=>new Text{length=(ushort)(2*s.Length),max=(ushort)(2*s.Length+2),value=s});
            uint rc=add ? LsaAddAccountRights(policy,bytes,rights,5) : LsaRemoveAccountRights(policy,bytes,0,rights,5);
            if (rc!=0 && (add || rc!=0xc0000034)) throw new InvalidOperationException();
        } finally { LsaClose(policy); }
    }
}
'@
    if ($op -eq 'Remove') { $exitCode = 1; Undo-Setup; exit 0 }
    foreach ($module in 'NetAdapter','NetConnection','NetTCPIP') {
        Import-Module -Name "$PSHOME\Modules\$module\$module.psd1" -ErrorAction Stop
    }
    $null = [Reflection.Assembly]::Load('System.Security, Version=4.0.0.0, Culture=neutral, PublicKeyToken=b03f5f7f11d50a3a')
    # The sole per-user input is data. No script, module or config is read
    # from this directory. The native launcher supplies the known-folder path.
    $file = $env:NOTCHERA_RECEIPT
    $raw = [Security.Cryptography.ProtectedData]::Unprotect([IO.File]::ReadAllBytes($file),$null,'CurrentUser')
    $data = [Text.Encoding]::UTF8.GetString($raw) | ConvertFrom-Json
    [Array]::Clear($raw,0,$raw.Length)
    if ($data.id -isnot [string] -or $data.id -cne $id -or $data.password -isnot [string] -or
        $data.password -cnotmatch '^Aa7![A-Z2-7]{26}\z' -or $data.pending -isnot [bool] -or !$data.pending -or
        $data.folder.write -isnot [bool] -or $data.folder.unencrypted -isnot [bool] -or $data.folder.path -isnot [string]) { throw 'input' }
    $exitCode = 10
    Check-Network
    $exitCode = 11
    $config = Get-SmbServerConfiguration
    $encrypt = !$data.folder.unencrypted
    if ($config.EnableSMB1Protocol -ne $false -or !$config.EnableSMB2Protocol -or
        ($encrypt -and !$config.RejectUnencryptedAccess) -or (Get-Service LanmanServer).Status -ne 'Running' -or
        $machine.OpenSubKey('SYSTEM\CurrentControlSet\Control\Lsa').GetValue('forceguest',0) -ne 0) { throw 'server' }
    $exitCode = 14
    $existing = $machine.OpenSubKey($list)
    if ($machine.OpenSubKey($key) -or ($existing -and $existing.GetValueNames() -contains $user) -or
        (Get-LocalUser | Where-Object Name -eq $user) -or (Get-SmbShare | Where-Object Name -eq Notchera) -or
        (Get-NetFirewallRule | Where-Object Name -eq $rule)) { throw 'collision' }
    $exitCode = 12
    Check-Isolation
    $exitCode = 13
    $folder = $data.folder.path
    Lock-Folder $folder
    Check-Children $folder

    $exitCode = 1
    $actions = @{
        Journal = {
            $record = $machine.CreateSubKey($key)
            $record.SetValue('Owner',$owner)
            $record.SetValue('Id',$id)
            $record.SetValue('Path',$folder)
        }
        Account = {
            $pw = [Security.SecureString]::new()
            foreach ($c in $data.password.ToCharArray()) { $pw.AppendChar($c) }
            $pw.MakeReadOnly()
            $account = New-LocalUser -Name $user -Description $tag -Password $pw -Disabled -UserMayNotChangePassword -PasswordNeverExpires
            $pw.Dispose()
            $sid = $account.SID
            $record.SetValue('Sid',$sid.Value)
            if (Get-LocalGroupMember -SID 'S-1-5-32-544' | Where-Object SID -eq $sid) { throw 'admin' }
        }
        Rights = {
            [PhonePolicy]::Rights($sid,$true)
        }
        Hide = {
            if (!$machine.OpenSubKey($winlogon)) { $record.SetValue('NewParent',1) }
            if (!$existing) { $record.SetValue('NewList',1) }
            $record.SetValue('Hide',1)
            $k = $machine.CreateSubKey($list)
            $k.SetValue($user,0,[Microsoft.Win32.RegistryValueKind]::DWord)
            $k.Close()
        }
        Access = {
            $acl = [IO.Directory]::GetAccessControl($folder)
            # Never grant DELETE on the share root itself.
            $rights = if ($data.folder.write) { 'ReadAndExecute,Write' } else { 'ReadAndExecute' }
            $acl.AddAccessRule([Security.AccessControl.FileSystemAccessRule]::new($sid,$rights,'ContainerInherit,ObjectInherit','None','Allow'))
            if ($data.folder.write) {
                $acl.AddAccessRule([Security.AccessControl.FileSystemAccessRule]::new($sid,'Modify','ContainerInherit,ObjectInherit','InheritOnly','Allow'))
            }
            $record.SetValue('Acl',1)
            [IO.Directory]::SetAccessControl($folder,$acl)
        }
        Share = {
            $params = @{ Name='Notchera'; Path=$folder; Description=$tag; EncryptData=$encrypt; CachingMode='None' }
            $login = [Environment]::MachineName + '\' + $user
            if ($data.folder.write) { $params.ChangeAccess=$login } else { $params.ReadAccess=$login }
            $share = New-SmbShare @params
            $access = @(Get-SmbShareAccess -Name Notchera)
            if ($access.Count -ne 1 -or $access[0].AccountName -ne $login -or ($encrypt -and !$share.EncryptData)) { throw 'share ACL' }
        }
        Firewall = {
            New-NetFirewallRule -Name $rule -DisplayName 'Notchera iPhone folder' -Description $tag -Direction Inbound -Action Allow -Program System -Protocol TCP -LocalPort 445 -RemoteAddress LocalSubnet -Profile Private -EdgeTraversalPolicy Block | Out-Null
            if (!(Get-NetFirewallRule -PolicyStore ActiveStore -Name $rule)) { throw 'inactive' }
        }
        Activate = {
            Check-Network
            Enable-LocalUser -SID $sid
            $record.SetValue('Ready',$id)
            $record.Close()
        }
        Undo = { Undo-Setup }
    }
    exit (Invoke-FolderPlan $actions)
} catch {
    exit $exitCode
} finally {
    foreach ($handle in $locks) { $handle.Dispose() }
    if ($held) { $mutex.ReleaseMutex() }
    if ($mutex) { $mutex.Dispose() }
}
