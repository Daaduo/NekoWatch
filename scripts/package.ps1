[CmdletBinding()]
param([string]$Compiler,[switch]$SkipBuild)
$ErrorActionPreference='Stop'
$project=Split-Path -Parent $PSScriptRoot
Push-Location -LiteralPath $project
try {
    if(!$SkipBuild){ & "$project\build.ps1" }
    $version=[regex]::Match((Get-Content "$project\Cargo.toml" -Raw -Encoding utf8),'(?m)^version\s*=\s*"([0-9]+\.[0-9]+\.[0-9]+)"').Groups[1].Value
    if(!$version){ throw 'Expected a stable Cargo version' }
    $dist=Join-Path $project 'dist'
    $work=Join-Path $dist 'build'
    [void](New-Item -ItemType Directory -Path $work -Force)
    $release=Join-Path $project 'target\release'
    $bins=@('ClashNodeWatchRust.exe','ClashNodeWatchUI.exe')
    $notices=@{'LICENSE'='LICENSE.txt'; 'THIRD_PARTY_NOTICES.txt'='THIRD_PARTY_NOTICES.txt'}
    foreach($source in $notices.Keys){
        if(!(Test-Path -LiteralPath "$project\$source" -PathType Leaf)){throw "Missing distribution notice: $source"}
    }
    $digest=(Get-FileHash -LiteralPath "$project\Cargo.lock" -Algorithm SHA256).Hash
    if((Get-Content -LiteralPath "$project\THIRD_PARTY_NOTICES.txt" -TotalCount 2 -Encoding utf8)[1] -ne "Cargo.lock SHA256 $digest"){
        throw 'Dependencies changed. Review the new licenses and run scripts\notices.ps1 before packaging.'
    }
    foreach($file in $bins){
        $v=(Get-Item "$release\$file").VersionInfo
        if($v.ProductName -ne 'NekoWatch' -or $v.ProductVersion -ne $version -or $v.OriginalFilename -ne $file){ throw "Invalid product or version: $file" }
    }
    & "$PSScriptRoot\guide.ps1" -OutFile "$work\Guide.html"
    if(!$Compiler -and (Test-Path -LiteralPath "$project\.tools\inno7\ISCC.exe")){$Compiler="$project\.tools\inno7\ISCC.exe"}
    if(!$Compiler){$Compiler=(Get-Command ISCC.exe -ErrorAction Stop).Source}
    & $Compiler "/DVersion=$version" "$project\installer\NodeWatch.iss"
    if($LASTEXITCODE -ne 0){throw 'Installer compilation failed'}
    Add-Type -AssemblyName System.IO.Compression.FileSystem
    $zip="$dist\NekoWatch-$version-Portable-x64.zip"
    $temp="$zip.$([guid]::NewGuid().ToString('N')).next"
    $archive=[IO.Compression.ZipFile]::Open($temp,[IO.Compression.ZipArchiveMode]::Create)
    try{
        foreach($name in $bins){
            [void][IO.Compression.ZipFileExtensions]::CreateEntryFromFile($archive,"$release\$name","NekoWatch/app/$name")
        }
        [void][IO.Compression.ZipFileExtensions]::CreateEntryFromFile($archive,"$work\Guide.html",'NekoWatch/Guide.html')
        foreach($source in ($notices.Keys | Sort-Object)){
            [void][IO.Compression.ZipFileExtensions]::CreateEntryFromFile($archive,"$project\$source","NekoWatch/$($notices[$source])")
        }
    }finally{$archive.Dispose()}
    Move-Item -LiteralPath $temp -Destination $zip -Force
    $hashes=Get-FileHash -Algorithm SHA256 -LiteralPath "$dist\NekoWatch-$version-Setup-x64.exe",$zip
    $hashes|ForEach-Object { "$($_.Hash)  $(Split-Path -Leaf $_.Path)" }|Set-Content -LiteralPath "$dist\checksums.txt" -Encoding ascii
    $hashes |Format-List Path,Hash
}finally{Pop-Location}
