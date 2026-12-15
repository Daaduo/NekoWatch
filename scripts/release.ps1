[CmdletBinding()]
param([string]$Ref,[string]$Compiler,[switch]$ValidateOnly)
$ErrorActionPreference='Stop'
$root=Split-Path -Parent $PSScriptRoot
Push-Location -LiteralPath $root
try {
    $manifest=[IO.File]::ReadAllText("$root\Cargo.toml")
    $version=[regex]::Match($manifest,'(?m)^version\s*=\s*"((?:0|[1-9]\d*)\.(?:0|[1-9]\d*)\.(?:0|[1-9]\d*))"').Groups[1].Value
    if(!$version){throw 'Expected stable major.minor.patch in Cargo.toml'}
    if($Ref -like 'refs/tags/*' -and $Ref -cne "refs/tags/v$version"){throw "Tag must be v$version"}
    if($ValidateOnly){Write-Host "Validated NekoWatch $version";return}
    if((git status --porcelain --untracked-files=normal) -or $LASTEXITCODE){throw 'Build from a clean Git checkout'}
    $commit=git rev-parse HEAD
    if($LASTEXITCODE -or !$commit){throw 'Missing Git commit'}
    if($env:GITHUB_ACTIONS -eq 'true' -and $env:GITHUB_SHA -ne $commit){throw 'Unexpected checkout'}
    $tracked=git -c core.quotepath=false ls-files
    if($LASTEXITCODE -or !$tracked){throw 'Missing source files'}
    foreach($file in $tracked){
        if($file -match '(^|/)(data|logs|profiles|target|dist|\.tools|backups|updates|exports)/|(^|/)(config\.toml|tray\.toml|profiles\.yaml|clash-verge\.yaml|\.env(\..*)?)$|\.(db(-.*)?|sqlite3?|log(\.\d+)?|exe|zip|pem|pfx|key|p12|ppk|csv)$'){
            throw "Private or generated file tracked: $file"
        }
    }
    foreach($line in Get-Content -LiteralPath assets/brand/SHA256SUMS.txt){
        $hash,$file=$line -split '  ',2
        if((Get-FileHash -LiteralPath "assets/brand/$file").Hash -ne $hash){throw "Brand checksum mismatch: $file"}
    }
    $example=[IO.File]::ReadAllText("$root\config.example.toml")
    if($example -notmatch '(?m)^enabled\s*=\s*false\s*$' -or $example -notmatch '(?m)^profile\s*=\s*"REPLACE_ME"'){throw 'Unsafe example configuration'}
    & "$PSScriptRoot\package.ps1" -SkipBuild -Compiler $Compiler
    $base="NekoWatch-$version"
    $output=Join-Path $root 'dist\release'
    [void](New-Item -ItemType Directory -Force -Path $output)
    $names=@("$base-Setup-x64.exe","$base-Portable-x64.zip","$base-Source.zip")
    if(Get-ChildItem $output -Force | Where-Object {$_.Name -notin ($names+'checksums.txt')}){throw 'Unexpected file in release directory'}
    foreach($name in $names[0..1]){Copy-Item -LiteralPath "$root\dist\$name" -Destination "$output\$name"}
    git archive --format=zip "--prefix=$base/" "--output=$output\$base-Source.zip" $commit
    if($LASTEXITCODE){throw 'Cannot export source'}
    $zip=[IO.Compression.ZipFile]::OpenRead("$output\$base-Portable-x64.zip")
    try{
        $files=@{
            'app/ClashNodeWatchRust.exe'='target/release/ClashNodeWatchRust.exe'
            'app/ClashNodeWatchUI.exe'='target/release/ClashNodeWatchUI.exe'
            'Guide.html'='dist/build/Guide.html'
            'LICENSE.txt'='LICENSE'
            'THIRD_PARTY_NOTICES.txt'='THIRD_PARTY_NOTICES.txt'
        }
        if($zip.Entries.Count -ne $files.Count){throw 'Unexpected portable files'}
        foreach($name in $files.Keys){
            $inputFile=$zip.GetEntry("NekoWatch/$name").Open()
            try{$hash=(Get-FileHash -InputStream $inputFile).Hash}finally{$inputFile.Dispose()}
            if($hash -ne (Get-FileHash -LiteralPath $files[$name]).Hash){throw "Portable file mismatch: $name"}
        }
    }finally{$zip.Dispose()}
    $lines=foreach($name in $names){
        $hash=(Get-FileHash -LiteralPath "$output\$name").Hash.ToLowerInvariant()
        "$hash  $name"
    }
    [IO.File]::WriteAllText("$output\checksums.txt",($lines -join [char]10)+[char]10,[Text.Encoding]::ASCII)
    Write-Host "Checked $($tracked.Count) source files at $commit. Assets: $output"
}finally{Pop-Location}
