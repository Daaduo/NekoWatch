[CmdletBinding()]
param([switch]$TestOnly,[string]$Replay)
$ErrorActionPreference='Stop'
$vars = 'Path','CARGO_HOME','CARGO_TARGET_DIR','CARGO_NET_OFFLINE','CLASH_WATCH_REPLAY','RUSTC','RUSTDOC','CARGO_ENCODED_RUSTFLAGS'
$before=@{}
foreach($name in $vars){$before[$name]=[Environment]::GetEnvironmentVariable($name)}
function Invoke-WatchCargo {
    & cargo.exe @args
    if ($LASTEXITCODE -ne 0) { throw "cargo $args failed ($LASTEXITCODE)" }
}
if($Replay){$Replay=(Resolve-Path -LiteralPath $Replay).Path}
Push-Location -LiteralPath $PSScriptRoot
try {
    $tools=Join-Path $PSScriptRoot '.tools'
    if(Test-Path -LiteralPath "$tools\rust\bin\rustc.exe"){
        $env:Path="$tools\rust\bin;$tools\mingw64\bin;$tools\rust\lib\rustlib\x86_64-pc-windows-gnu\bin\self-contained;$env:Path"
        if(!(Test-Path -LiteralPath "$tools\mingw64\bin\windres.exe") -and !$env:WINDRES){
            throw 'Set WINDRES to the path of GNU windres.exe'
        }
        $env:CARGO_HOME="$tools\cargo"
        $env:CARGO_NET_OFFLINE='true'
        $env:RUSTC="$tools\rust\bin\rustc.exe"
        $env:RUSTDOC="$tools\rust\bin\rustdoc.exe"
    }
    $env:CARGO_TARGET_DIR=Join-Path $PSScriptRoot 'target'
    # Rust panic locations can otherwise disclose absolute dependency paths.
    $separator=[char]31
    $flags=@()
    if($env:CARGO_ENCODED_RUSTFLAGS){
        $flags+=@($env:CARGO_ENCODED_RUSTFLAGS.Split($separator))
    }elseif($env:RUSTFLAGS){
        $flags+=@($env:RUSTFLAGS -split '\s+' | Where-Object {$_})
    }
    if(Test-Path -LiteralPath "$tools\rust\lib\rustlib\x86_64-pc-windows-gnu\bin\self-contained\ld.exe") {
        $flags+='-Clink-self-contained=yes'
    }
    if($env:USERPROFILE){$flags+="--remap-path-prefix=$env:USERPROFILE=/user"}
    $flags+="--remap-path-prefix=$PSScriptRoot=/nodewatch"
    if($env:CARGO_HOME){$flags+="--remap-path-prefix=$env:CARGO_HOME=/cargo"}
    $env:CARGO_ENCODED_RUSTFLAGS=$flags -join $separator
    if($Replay){$env:CLASH_WATCH_REPLAY=$Replay}
    else{[Environment]::SetEnvironmentVariable('CLASH_WATCH_REPLAY',[NullString]::Value,'Process')}
    rustc.exe -V
    Invoke-WatchCargo fmt --all --check
    Invoke-WatchCargo clippy --release --locked --all-targets '--' -D warnings
    Invoke-WatchCargo test --release --locked '--' --nocapture
    if(!$TestOnly){
        Invoke-WatchCargo build --locked --release
        $release=Join-Path $env:CARGO_TARGET_DIR 'release'
        $manifest=Get-Content -LiteralPath '.\Cargo.toml' -Raw -Encoding UTF8
        $version=[regex]::Match($manifest,'(?m)^version\s*=\s*"([^"]+)"').Groups[1].Value
        if(!$version){throw 'Missing Cargo package version'}
        Write-Host "NekoWatch $version"
        Get-FileHash -LiteralPath "$release\ClashNodeWatchRust.exe","$release\ClashNodeWatchUI.exe"
    }
} finally {
    Pop-Location
    foreach($name in $vars){
        if($null -eq $before[$name]){[Environment]::SetEnvironmentVariable($name,[NullString]::Value,'Process')}
        else{[Environment]::SetEnvironmentVariable($name,$before[$name],'Process')}
    }
}
