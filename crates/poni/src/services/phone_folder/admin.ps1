# The elevated setup and clean-up. Embedded verb, random receipt ID and typed
# LAN endpoint. The app has already saved a per-user DPAPI receipt. No
# profile, script file or user module. Follows plan.ps1 and common.ps1.
# Each stage has its own exit code (see admin.rs).
$exitCode = 21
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
            [PhoneRights]::Rights($principal,$false)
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
    $exitCode = 20
    foreach ($module in $inbox) { Import-Inbox $module }
    $exitCode = 22
    Add-FolderTypes
    Add-Type -TypeDefinition @'
using System;
using System.Runtime.InteropServices;
using System.Security.Principal;
// The native launcher's DLL search policy is process-local.
[assembly: DefaultDllImportSearchPaths(DllImportSearchPath.System32)]
public static class PhoneRights {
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
    $exitCode = 20
    foreach ($module in $inboxLan) { Import-Inbox $module }
    $exitCode = 16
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
    $encrypt = !$data.folder.unencrypted
    Check-Server $encrypt
    $exitCode = 14
    $existing = $machine.OpenSubKey($list)
    Check-Collision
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
            [PhoneRights]::Rights($sid,$true)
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
            $own = [string[]]@(Get-FolderAliases @(Get-NetAdapter -Physical))
            if (!$own.Count) { throw 'adapter' }
            New-NetFirewallRule -InterfaceAlias $own -Name $rule -DisplayName 'Notchera iPhone folder' -Description $tag -Direction Inbound -Action Allow -Program System -Protocol TCP -LocalPort 445 -RemoteAddress LocalSubnet -Profile Private -EdgeTraversalPolicy Block | Out-Null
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
