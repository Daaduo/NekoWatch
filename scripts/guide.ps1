[CmdletBinding()]
param([Parameter(Mandatory)][string]$OutFile)
$ErrorActionPreference='Stop'
$project=Split-Path -Parent $PSScriptRoot
$version=[regex]::Match([IO.File]::ReadAllText("$project\Cargo.toml"),'(?m)^version\s*=\s*"([^"]+)"').Groups[1].Value
$text=[IO.File]::ReadAllText("$project\docs\guide.template.html").Replace('{{VERSION}}',$version)
$mark=[Convert]::ToBase64String([IO.File]::ReadAllBytes("$project\assets\brand\app\NekoWatch-64.png"))
$text=$text.Replace('{{BRAND_MARK}}',('data:image/png;base64,'+$mark))
foreach($state in 'good','attention','fault','paused','locked','starting'){
    $icon=Join-Path $project "assets\brand\tray\light\$state\$state-light-32.png"
    $text=$text.Replace("{{tray-$state}}",('data:image/png;base64,'+[Convert]::ToBase64String([IO.File]::ReadAllBytes($icon))))
}
$images=[regex]::Matches($text,'src="images/([a-z0-9-]+\.png)"')
if($images.Count -lt 1 -or !$version){throw 'Guide inputs missing'}
foreach($img in $images){
    $path=Join-Path "$project\docs\images" $img.Groups[1].Value
    $data=[Convert]::ToBase64String([IO.File]::ReadAllBytes($path))
    $text=$text.Replace($img.Value,('src="data:image/png;base64,'+$data+'"'))
}
if($text.Contains('src="images/') -or $text.Contains('{{')){throw 'Unresolved reference'}
[IO.File]::WriteAllText($OutFile,$text,[Text.UTF8Encoding]::new($false))
Write-Host "Embedded $($images.Count) screenshots"
