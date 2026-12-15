# Embedded by the Rust client. All requests use HTTPS, including redirects.
$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue'
Add-Type -AssemblyName System.Net.Http
[Net.ServicePointManager]::SecurityProtocol = [Net.SecurityProtocolType]::Tls12
$handler = [Net.Http.HttpClientHandler]::new()
$handler.AllowAutoRedirect = $false
$handler.UseCookies = $false
$http = [Net.Http.HttpClient]::new($handler)
$http.DefaultRequestHeaders.UserAgent.ParseAdd('NekoWatch-Updater')
$http.Timeout = [TimeSpan]::FromSeconds(45)
$download = $env:NW_ID -ne '0'
$api = 'https://api.github.com/repos/Daaduo/NekoWatch/releases/'
$token = $null
$part = $null
$code = 10
try {
    if ($env:NW_PRIVATE -eq '1') {
        # Auth is session-only. Never call a helper from the current directory or PATH.
        $code = 11
        $git = Get-ItemPropertyValue 'HKLM:\SOFTWARE\GitForWindows' -Name InstallPath
        $manager = @('ucrt64','mingw64') | ForEach-Object {
            Join-Path $git ($_ + '\bin\git-credential-manager.exe')
        } | Where-Object { Test-Path -LiteralPath $_ -PathType Leaf } | Select-Object -First 1
        if (!$manager) { throw 'GCM' }
        $env:GCM_INTERACTIVE = 'Never'
        $env:GIT_TERMINAL_PROMPT = '0'
        $login = @('protocol=https','host=github.com','username=Daaduo','') | & $manager get 2>$null
        if ($LASTEXITCODE) { throw 'GCM' }
        $token = ($login | Where-Object { $_.StartsWith('password=') } | Select-Object -First 1) -replace '^password=',''
        if (!$token) { throw 'GCM' }
    }
    $code = 12
    if ($download) {
        if ($env:NW_ID -notmatch '^[1-9][0-9]{0,19}$' -or $env:NW_HASH -notmatch '^[a-f0-9]{64}$') { throw 'asset' }
        $limit = [long]$env:NW_SIZE
        if ($limit -lt 1 -or $limit -gt 67108864) { throw 'size' }
        $url = $api + 'assets/' + $env:NW_ID
    } else {
        $limit = 1048576
        $url = $api + 'latest'
    }
    for ($hop=0; $hop -lt 4; $hop++) {
        $code = 10
        $request = [Net.Http.HttpRequestMessage]::new([Net.Http.HttpMethod]::Get, [Uri]$url)
        if ($hop -eq 0) {
            if ($token) { $request.Headers.Authorization = [Net.Http.Headers.AuthenticationHeaderValue]::new('Bearer',$token) }
            if ($download) { $request.Headers.Accept.ParseAdd('application/octet-stream') }
            else { $request.Headers.Accept.ParseAdd('application/vnd.github+json') }
        }
        $result = $http.SendAsync($request,[Net.Http.HttpCompletionOption]::ResponseHeadersRead).GetAwaiter().GetResult()
        $status = [int]$result.StatusCode
        if ($status -eq 200) { break }
        if ($status -eq 404) { $code = 13; throw 'missing' }
        if ($status -in 401,403,429) { $code = 14; throw 'denied' }
        if (!$download -or $status -notin 301,302,303,307,308) { throw 'network' }
        $url = $result.Headers.Location
        $code = 12
        if (!$url.IsAbsoluteUri -or $url.Scheme -ne 'https' -or !$url.IsDefaultPort -or $url.UserInfo -or
            $url.Host -notin 'release-assets.githubusercontent.com','objects.githubusercontent.com','github-releases.githubusercontent.com') {
            throw 'redirect'
        }
        $result.Dispose()
    }
    if ($status -ne 200) { throw 'redirect' }
    $code = 12
    if ($result.Content.Headers.ContentLength -gt $limit) { throw 'length' }
    if ($download) {
        $code = 15
        $folder = Join-Path (Get-Location).Path 'updates'
        [void][IO.Directory]::CreateDirectory($folder)
        if ((Get-Item -LiteralPath $folder -Force).Attributes -band [IO.FileAttributes]::ReparsePoint) { throw 'junction' }
        $dest = Join-Path $folder ($env:NW_HASH + '.pkg')
        $part = $dest + '.' + [Guid]::NewGuid().ToString('N') + '.part'
        $sink = [IO.File]::Open($part,'CreateNew','Write','None')
    } else { $sink = [IO.MemoryStream]::new() }
    try {
        $code = 10
        $stream = $result.Content.ReadAsStreamAsync().GetAwaiter().GetResult()
        $buffer = [byte[]]::new(65536)
        $timer = [Diagnostics.Stopwatch]::StartNew()
        while ($true) {
            $read = $stream.ReadAsync($buffer,0,$buffer.Length)
            if (!$read.Wait(20000) -or $timer.Elapsed.TotalSeconds -gt 180) { throw 'timeout' }
            $n = $read.Result
            if ($n -eq 0) { break }
            if ($sink.Length + $n -gt $limit) { $code=12; throw 'length' }
            $sink.Write($buffer,0,$n)
        }
        if (!$download) {
            [Console]::OpenStandardOutput().Write($sink.ToArray(),0,[int]$sink.Length)
        } elseif ($sink.Length -ne $limit) { $code=12; throw 'length' }
    } finally { $sink.Dispose() }
    if ($download) {
        $code = 12
        $sha = [Security.Cryptography.SHA256]::Create()
        $inputFile = [IO.File]::OpenRead($part)
        try { $digest = [BitConverter]::ToString($sha.ComputeHash($inputFile)).Replace('-','') }
        finally { $inputFile.Dispose(); $sha.Dispose() }
        if ($digest -ne $env:NW_HASH) { throw 'hash' }
        $code = 15
        if ([IO.File]::Exists($dest)) { [IO.File]::Replace($part,$dest,[NullString]::Value) }
        else { [IO.File]::Move($part,$dest) }
        $part = $null
    }
    $code = 0
} catch {
    # Deliberately do not log HTTP headers, private URLs, credentials or exception contents.
} finally {
    if ($part -and [IO.File]::Exists($part)) { [IO.File]::Delete($part) }
    $http.Dispose()
}
exit $code
