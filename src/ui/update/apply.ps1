# This script is compiled into the manager. No instructions come from the release.
$ErrorActionPreference = 'Stop'
$root = (Get-Location).Path
$folder = Join-Path $root 'updates'
$target = $env:NW_VERSION
$manifest = @('app\ClashNodeWatchRust.exe','app\ClashNodeWatchUI.exe','Guide.html','LICENSE.txt','THIRD_PARTY_NOTICES.txt')
$accepted = $false
$changed = $false
$guard = $null
$backup = $null
$code = 16
function Get-NekoDigest([IO.Stream]$stream) {
    $sha = [Security.Cryptography.SHA256]::Create()
    try { return [BitConverter]::ToString($sha.ComputeHash($stream)).Replace('-','') }
    finally { $sha.Dispose() }
}
function Check-Binary([string]$file, [string]$original) {
    $info = [Diagnostics.FileVersionInfo]::GetVersionInfo($file)
    if ($info.ProductName.Trim() -ne 'NekoWatch' -or $info.ProductVersion.Trim() -ne $target -or
        ($original -and $info.OriginalFilename.Trim() -ne $original)) { throw 'version' }
}
function Assert-Regular([string]$path) {
    if ((Get-Item -LiteralPath $path -Force).Attributes -band [IO.FileAttributes]::ReparsePoint) { throw 'junction' }
}
try {
    if ($env:NW_HASH -notmatch '^[a-f0-9]{64}$' -or $target -notmatch '^\d+\.\d+\.\d+$') { throw 'metadata' }
    $package = Join-Path $folder ($env:NW_HASH + '.pkg')
    $gui = Get-Process -Id ([int]$env:NW_UI)
    if ($gui.Path -ne (Join-Path $root $manifest[1])) { throw 'manager' }
    $monitor = $null
    if ([int]$env:NW_MONITOR -gt 0) {
        $monitor = Get-Process -Id ([int]$env:NW_MONITOR)
        if ($monitor.Path -ne (Join-Path $root $manifest[0])) { throw 'monitor' }
    }
    Assert-Regular $folder
    Assert-Regular $package
    Assert-Regular (Join-Path $root 'app')
    foreach ($name in $manifest) {
        $path = Join-Path $root $name
        if (Test-Path -LiteralPath $path) { Assert-Regular $path }
    }
    $installed = Test-Path -LiteralPath (Join-Path $root 'uninstall\unins000.dat') -PathType Leaf
    if ($installed -ne ($env:NW_SETUP -eq '1')) { throw 'layout' }
    $code = 12
    $guard = [IO.File]::Open($package,'Open','Read','Read')
    if ($guard.Length -ne [long]$env:NW_SIZE -or (Get-NekoDigest $guard) -ne $env:NW_HASH) { throw 'hash' }
    $guard.Position = 0
    $stage = Join-Path $folder ([Guid]::NewGuid().ToString('N'))
    [void][IO.Directory]::CreateDirectory((Join-Path $stage 'app'))
    if ($installed) {
        $installer = Join-Path $stage 'setup.exe'
        [IO.File]::Copy($package,$installer)
        $guard.Dispose()
        $guard = [IO.File]::Open($installer,'Open','Read','Read')
        if ((Get-NekoDigest $guard) -ne $env:NW_HASH) { throw 'copy' }
        Check-Binary $installer ''
        if ([Diagnostics.FileVersionInfo]::GetVersionInfo($installer).FileDescription.Trim() -ne 'NekoWatch Setup') { throw 'setup' }
    } else {
        Add-Type -AssemblyName System.IO.Compression
        $archive = [IO.Compression.ZipArchive]::new($guard,[IO.Compression.ZipArchiveMode]::Read,$true)
        try {
            if ($archive.Entries.Count -ne $manifest.Count) { throw 'file list' }
            foreach ($name in $manifest) {
                $entry = $archive.GetEntry('NekoWatch/' + $name.Replace('\','/'))
                if (!$entry -or $entry.Length -lt 1 -or $entry.Length -gt 67108864) { throw 'entry' }
                $inputStream = $entry.Open()
                $outputStream = [IO.File]::Open((Join-Path $stage $name),'CreateNew','Write','None')
                try {
                    $buffer = [byte[]]::new(65536)
                    while (($n = $inputStream.Read($buffer,0,$buffer.Length)) -gt 0) {
                        if ($outputStream.Length + $n -gt $entry.Length) { throw 'overflow' }
                        $outputStream.Write($buffer,0,$n)
                    }
                    if ($outputStream.Length -ne $entry.Length) { throw 'truncated' }
                } finally { $outputStream.Dispose(); $inputStream.Dispose() }
            }
        } finally { $archive.Dispose() }
        foreach ($name in $manifest[0..1]) { Check-Binary (Join-Path $stage $name) ([IO.Path]::GetFileName($name)) }
    }
    $code = 16
    # Do not touch a running installation until the UI acknowledges successful preflight.
    [Console]::WriteLine('READY')
    if ([Console]::ReadLine() -cne 'APPLY') { throw 'cancelled' }
    $accepted = $true
    if (!$gui.WaitForExit(30000)) { throw 'manager still active' }
    if ($monitor -and !$monitor.WaitForExit(30000)) { throw 'background still active' }
    $backup = Join-Path $folder ('backup-' + [Guid]::NewGuid().ToString('N'))
    [void][IO.Directory]::CreateDirectory((Join-Path $backup 'app'))
    foreach ($name in $manifest) {
        $old = Join-Path $root $name
        if ([IO.File]::Exists($old)) { [IO.File]::Copy($old,(Join-Path $backup $name)) }
    }
    $changed = $true
    if ($installed) {
        $quote = [char]34
        $settings = [Diagnostics.ProcessStartInfo]::new()
        $settings.FileName = $installer
        $settings.WorkingDirectory = $stage
        $settings.UseShellExecute = $false
        $settings.Arguments = '/SP- /SILENT /NORESTART /SUPPRESSMSGBOXES /TASKS=' + $quote + $quote + ' /DIR=' + $quote + $root + $quote
        $proc = [Diagnostics.Process]::Start($settings)
        $proc.WaitForExit()
        if ($proc.ExitCode -ne 0) { throw 'installer failed' }
    } else {
        foreach ($name in $manifest) {
            $src = Join-Path $stage $name
            $dst = Join-Path $root $name
            if ([IO.File]::Exists($dst)) { [IO.File]::Replace($src,$dst,[NullString]::Value) }
            else { [IO.File]::Move($src,$dst) }
        }
    }
    foreach ($name in $manifest[0..1]) { Check-Binary (Join-Path $root $name) ([IO.Path]::GetFileName($name)) }
    $code = 0
} catch {
    if ($changed) {
        $code = 17
        foreach ($name in $manifest) {
            $original = Join-Path $backup $name
            if ([IO.File]::Exists($original)) {
                try { [IO.File]::Copy($original,(Join-Path $root $name),$true) } catch { $code = 18 }
            }
        }
    }
} finally {
    if ($guard) { $guard.Dispose() }
    if ($stage) {
        foreach ($name in ($manifest + 'setup.exe')) {
            try { [IO.File]::Delete((Join-Path $stage $name)) } catch {}
        }
        try { [IO.Directory]::Delete((Join-Path $stage 'app')); [IO.Directory]::Delete($stage) } catch {}
    }
    if ($accepted) {
        try { [IO.File]::WriteAllText((Join-Path $folder 'result.txt'),[string]$code) } catch {}
        if ($code -eq 0) { try { [IO.File]::Delete($package) } catch {} }
        if ($code -ne 18) {
            $app = Join-Path $root 'app'
            Start-Process -FilePath (Join-Path $root $manifest[0]) -WorkingDirectory $app -WindowStyle Hidden
            Start-Process -FilePath (Join-Path $root $manifest[1]) -WorkingDirectory $app -ArgumentList '--page','5'
        } else {
            Add-Type -AssemblyName System.Windows.Forms
            [void][Windows.Forms.MessageBox]::Show(('Update failed. Restore the previous files from ' + $backup),'NekoWatch')
        }
    }
}
exit $code
