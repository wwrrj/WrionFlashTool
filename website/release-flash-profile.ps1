# 发布云端刷机方案：给已经发出去的刷机包补文件或替换刷机方案，不必重新打包。
#
#   ./website/release-flash-profile.ps1 -Id houji-20261116.1-super-empty `
#       -Package E:\...\Xiaomi14_..._build261117.zip `
#       -Title "补齐空 super 布局" -Notes "首次线刷需要的 16 GiB 空 super" `
#       -Files @{ "images/super_empty_16g.img" = "D:\...\super_empty_16g.img" }
#   ./website/release-flash-profile.ps1 -Id ... -Package ... -Profile D:\...\flash_profile.toml   # 替换刷机方案
#   ./website/release-flash-profile.ps1 -Id ... -Remove                                         # 撤下条目
#
# -Package 可以是刷机包 zip、解压目录或 flash_profile.toml，用其中原始 flash_profile.toml 的 SHA-256 匹配。
# 结果写到 website/flash-profiles/（index.json + index.sig + 文件），审核后用 deploy.ps1 发布。
param(
    [Parameter(Mandatory = $true)][string]$Id,
    [string]$Package = "",
    [string]$Title = "",
    [string[]]$Notes = @(),
    [hashtable]$Files = @{},
    [string]$Profile = "",
    [string]$Key = "E:\WrionTools\keys\wrion-flash\flash-profile.key.pem",
    [string]$OpenSsl = "C:\Program Files\Git\mingw64\bin\openssl.exe",
    [switch]$Remove
)
$ErrorActionPreference = "Stop"
$Root = Join-Path $PSScriptRoot "flash-profiles"
$BaseUrl = "https://flash.wwrrj.cn/flash-profiles"
if ($Id -notmatch '^[A-Za-z0-9._-]{1,64}$') { throw "Id 只能用字母、数字、. _ -，最长 64" }

function Get-Sha([byte[]]$Bytes) {
    $sha = [Security.Cryptography.SHA256]::Create()
    try { return ([BitConverter]::ToString($sha.ComputeHash($Bytes)) -replace '-', '').ToLower() } finally { $sha.Dispose() }
}
function Get-FileSha([string]$Path) { (Get-FileHash -Algorithm SHA256 -LiteralPath $Path).Hash.ToLower() }

function Get-PackageProfileSha([string]$Path) {
    $Rel = "META-INF/com/android/flash_profile.toml"
    if (Test-Path -LiteralPath $Path -PathType Container) { return Get-FileSha (Join-Path $Path $Rel) }
    if ($Path.ToLower().EndsWith(".zip")) {
        Add-Type -AssemblyName System.IO.Compression.FileSystem
        $Zip = [IO.Compression.ZipFile]::OpenRead($Path)
        try {
            $Entry = $Zip.GetEntry($Rel)
            if (-not $Entry) { throw "zip 里没有 $Rel" }
            $Stream = $Entry.Open(); $Mem = New-Object IO.MemoryStream
            try { $Stream.CopyTo($Mem) } finally { $Stream.Dispose() }
            return Get-Sha $Mem.ToArray()
        } finally { $Zip.Dispose() }
    }
    return Get-FileSha $Path
}

New-Item -ItemType Directory -Force $Root | Out-Null
$IndexPath = Join-Path $Root "index.json"
$Index = if (Test-Path $IndexPath) { Get-Content $IndexPath -Raw -Encoding utf8 | ConvertFrom-Json } else { [pscustomobject]@{ schema = 1; entries = @() } }
if ($Index.schema -ne 1) { throw "index.json schema 不是 1" }
$Entries = @($Index.entries | Where-Object { $_.id -ne $Id })
$EntryDir = Join-Path $Root $Id

if ($Remove) {
    if (Test-Path $EntryDir) { Remove-Item -Recurse -Force $EntryDir }
} else {
    if (-not $Package) { throw "需要 -Package" }
    if (-not $Title) { throw "需要 -Title" }
    if ($Files.Count -eq 0 -and -not $Profile) { throw "至少需要 -Files 或 -Profile" }
    $Match = Get-PackageProfileSha $Package
    $Clash = $Entries | Where-Object { $_.match_profile_sha256 -eq $Match }
    if ($Clash) { throw "条目 $($Clash.id) 已经匹配同一个刷机包；同一个包只能有一个条目" }
    if (Test-Path $EntryDir) { Remove-Item -Recurse -Force $EntryDir }
    New-Item -ItemType Directory -Force $EntryDir | Out-Null

    $FileList = @()
    foreach ($Rel in ($Files.Keys | Sort-Object)) {
        if ($Rel -notmatch '^images(/[A-Za-z0-9._-]+)+$' -or $Rel -match '(^|/)\.\.?(/|$)') { throw "文件路径只能在 images/ 下：$Rel" }
        $Src = $Files[$Rel]
        $Dest = Join-Path $EntryDir ($Rel -replace '/', '\')
        New-Item -ItemType Directory -Force (Split-Path $Dest) | Out-Null
        Copy-Item -LiteralPath $Src -Destination $Dest
        $FileList += [ordered]@{ path = $Rel; url = "$BaseUrl/$Id/$Rel"; size = (Get-Item $Dest).Length; sha256 = Get-FileSha $Dest }
    }
    $Entry = [ordered]@{ id = $Id; match_profile_sha256 = $Match; title = $Title; notes = @($Notes); files = $FileList }
    if ($Profile) {
        $Dest = Join-Path $EntryDir "flash_profile.toml"
        Copy-Item -LiteralPath $Profile -Destination $Dest
        $Entry.profile = [ordered]@{ url = "$BaseUrl/$Id/flash_profile.toml"; size = (Get-Item $Dest).Length; sha256 = Get-FileSha $Dest }
    }
    $Entries += [pscustomobject]$Entry
}

$Json = [ordered]@{ schema = 1; entries = @($Entries) } | ConvertTo-Json -Depth 8
[IO.File]::WriteAllText($IndexPath, $Json + "`n", (New-Object Text.UTF8Encoding $false))
if ((Get-Item $IndexPath).Length -gt 256KB) { throw "index.json 超过 256 KiB" }

# Ed25519 签名覆盖 index.json 原始字节；签名后立即用公钥验一次。
$SigBin = Join-Path ([IO.Path]::GetTempPath()) "wrion-flash-index.sig"
$PubPem = Join-Path ([IO.Path]::GetTempPath()) "wrion-flash-pub.pem"
& $OpenSsl pkeyutl -sign -rawin -inkey $Key -in $IndexPath -out $SigBin
if ($LASTEXITCODE -ne 0) { throw "签名失败" }
& $OpenSsl pkey -in $Key -pubout -out $PubPem
& $OpenSsl pkeyutl -verify -rawin -pubin -inkey $PubPem -in $IndexPath -sigfile $SigBin | Out-Null
if ($LASTEXITCODE -ne 0) { throw "签名自检失败" }
[IO.File]::WriteAllText((Join-Path $Root "index.sig"), [Convert]::ToBase64String([IO.File]::ReadAllBytes($SigBin)) + "`n")
Remove-Item $SigBin, $PubPem -ErrorAction SilentlyContinue

Write-Host "==> 已更新 $IndexPath（$(@($Entries).Count) 个条目），审核后运行 deploy.ps1 发布" -ForegroundColor Green
