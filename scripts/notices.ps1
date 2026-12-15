[CmdletBinding()]
param()
$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
$target = 'x86_64-pc-windows-gnu'
$utf8 = [Text.UTF8Encoding]::new($false)

# Group identical upstream files without conflating different copyright notices.
$texts = [Collections.Specialized.OrderedDictionary]::new([StringComparer]::Ordinal)
$index = [Collections.Generic.List[string]]::new()
function Add-NekoNotice([string]$component, [string]$file) {
    $text = [IO.File]::ReadAllText($file).Replace("`r`n","`n").TrimEnd()
    $text = [regex]::Replace($text, '(?m)[ \t]+$', '')
    if(!$text){ throw "Empty notice for $component" }
    if(!$texts.Contains($text)){ $texts[$text] = [Collections.Generic.List[string]]::new() }
    $texts[$text].Add($component)
}

Push-Location -LiteralPath $root
$previous = [Console]::OutputEncoding
try {
    [Console]::OutputEncoding = $utf8
    $json = & cargo.exe metadata --locked --format-version 1 --filter-platform $target
    if($LASTEXITCODE){throw 'Cargo metadata failed'}
    $meta = ($json -join "`n") | ConvertFrom-Json
    $crates = @($meta.packages | Where-Object { $_.id -ne $meta.resolve.root } | Sort-Object name,version)
    if(!$crates.Count){throw 'No dependencies found'}
    $apache = Join-Path (Split-Path -Parent ($crates | Where-Object name -eq 'anyhow').manifest_path) 'LICENSE-APACHE'
    $boost = Join-Path (Split-Path -Parent ($crates | Where-Object name -eq 'error-code').manifest_path) 'LICENSE'
    foreach($p in $crates){
        if(!$p.license -or $p.source -notlike 'registry+*'){throw "Review license for $($p.name)"}
        $dir = Split-Path -Parent $p.manifest_path
        $label = "$($p.name) $($p.version)"
        $index.Add("$label | $($p.license) | https://crates.io/crates/$($p.name)/$($p.version)")
        $files = @(Get-ChildItem -LiteralPath $dir -File | Where-Object {
            $_.Name -match '^(LICEN[CS]E|COPYING|COPYRIGHT|NOTICE|UNLICENSE)' } | Sort-Object Name)
        foreach($file in $files){Add-NekoNotice "$label / $($file.Name)" $file.FullName}
        if(!$files.Count){
            # A few crates publish license expressions without the workspace license files.
            if($p.license -match 'Apache-2.0'){Add-NekoNotice "$label / Apache-2.0" $apache}
            elseif($p.license -eq 'BSL-1.0'){Add-NekoNotice "$label / BSL-1.0" $boost}
            else{throw "Missing license for $label"}
        }
        if($p.name -eq 'epaint_default_fonts'){
            foreach($name in 'Hack-Regular.txt','OFL.txt','UFL.txt','emoji-icon-font-mit-license.txt'){
                Add-NekoNotice "$label / fonts/$name" (Join-Path $dir "fonts\$name")
            }
        }
    }
    $digest = (Get-FileHash -LiteralPath "$root\Cargo.lock" -Algorithm SHA256).Hash
    $lines = @('NekoWatch - Third-party notices', "Cargo.lock SHA256 $digest",
        "Cargo target: $target. Includes build dependencies and alternative license texts.",
        'The licenses below apply to the respective third-party components.',
        'For the NekoWatch source and original artwork see LICENSE (GPL-3.0-only).',
        'Default fonts: Hack, Noto Emoji, Ubuntu Light and emoji-icon-font.',
        'Inno Setup is used to build the Windows installer. https://jrsoftware.org/',
        '', 'Package / version | declared license | source') + $index.ToArray()
    foreach($text in $texts.Keys){
        $lines += @('', ('=' * 72), ($texts[$text] -join "`n"), '', $text)
    }
    [IO.File]::WriteAllText("$root\THIRD_PARTY_NOTICES.txt", ($lines -join "`n") + "`n", $utf8)
    Write-Host "Collected $($crates.Count) packages and $($texts.Count) unique notice texts."
} finally {
    [Console]::OutputEncoding = $previous
    Pop-Location
}
