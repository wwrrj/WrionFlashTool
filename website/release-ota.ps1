# 验证本地签名产物并更新 OTA 渠道；不上传 payload，不部署网站。
[CmdletBinding()]
param(
    [Parameter(Mandatory)][string]$ReleaseDirectory,
    [Parameter(Mandatory)][uri]$Url,
    [string]$WrionOta = "$PSScriptRoot\..\..\WrionSettings\native\wrion-patch\target\release\wrion-ota.exe",
    [string]$Website = $PSScriptRoot,
    [switch]$OfflinePreview,
    [switch]$AllowTestEntry
)
$ErrorActionPreference = "Stop"
$Website = [IO.Path]::GetFullPath($Website)
if (($OfflinePreview -or $AllowTestEntry) -and
    [IO.Path]::GetFullPath($PSScriptRoot).TrimEnd('\') -eq $Website.TrimEnd('\')) {
    throw "离线/测试条目仅允许写入独立的预览 Website"
}
if ($Url.Scheme -ne "https" -or $Url.UserInfo -or $Url.Fragment -or $Url.Host -eq "flash.wwrrj.cn") {
    throw "payload 必须使用独立对象存储的 HTTPS URL，不能含凭据/fragment，也不能放到 flash.wwrrj.cn"
}
$ReleaseDirectory = [IO.Path]::GetFullPath($ReleaseDirectory)
$Descriptor = Join-Path $ReleaseDirectory "release.json"
$Signature = Join-Path $ReleaseDirectory "release.sig"
$Payload = Join-Path $ReleaseDirectory "payload.bin"
$DescriptorBytes = [IO.File]::ReadAllBytes($Descriptor)
$SignatureBytes = [IO.File]::ReadAllBytes($Signature)
$Before = (Get-FileHash -LiteralPath $Payload -Algorithm SHA256).Hash
$Verified = & $WrionOta verify $Descriptor $Signature $Payload
if ($LASTEXITCODE -ne 0) { throw "OTA 描述符签名或 payload 校验失败" }
$Release = ($Verified -join "`n") | ConvertFrom-Json -AsHashtable
if ($Release.test_only -and -not $AllowTestEntry) { throw "隔离测试产物禁止发布" }
if ($Before -ne (Get-FileHash -LiteralPath $Payload -Algorithm SHA256).Hash) {
    throw "校验期间 payload 发生变化"
}
if ([Convert]::ToHexString($DescriptorBytes) -ne [Convert]::ToHexString([IO.File]::ReadAllBytes($Descriptor)) -or
    [Convert]::ToHexString($SignatureBytes) -ne [Convert]::ToHexString([IO.File]::ReadAllBytes($Signature))) {
    throw "校验期间描述符或签名发生变化"
}
if (-not $OfflinePreview) {
    $Handler = [Net.Http.HttpClientHandler]::new()
    $Handler.AllowAutoRedirect = $false
    $Client = [Net.Http.HttpClient]::new($Handler)
    try {
        $Request = [Net.Http.HttpRequestMessage]::new([Net.Http.HttpMethod]::Get, $Url)
        $Request.Headers.Range = [Net.Http.Headers.RangeHeaderValue]::new(0, 23)
        $Response = $Client.Send($Request, [Net.Http.HttpCompletionOption]::ResponseHeadersRead)
        try {
            if ([int]$Response.StatusCode -ne 206) { throw "对象存储必须支持 Range（期望 206）" }
            $Range = $Response.Content.Headers.ContentRange
            if ($Range.From -ne 0 -or $Range.To -ne 23 -or $Range.Length -ne $Release.size) {
                throw "对象存储 Content-Range 与签名产物不符"
            }
            $Stream = $Response.Content.ReadAsStream()
            $RemoteHeader = [byte[]]::new(24)
            $Stream.ReadExactly($RemoteHeader)
            $Local = [IO.File]::OpenRead($Payload)
            try {
                $LocalHeader = [byte[]]::new(24)
                $Local.ReadExactly($LocalHeader)
                if ([Convert]::ToHexString($RemoteHeader) -ne [Convert]::ToHexString($LocalHeader)) {
                    throw "对象存储 payload header 与本地产物不同"
                }
            } finally { $Local.Dispose() }
        } finally { $Response.Dispose(); $Request.Dispose() }
    } finally { $Client.Dispose() }
}
$VersionPath = Join-Path $Website "version.json"
$Original = [IO.File]::ReadAllBytes($VersionPath)
$Root = [Text.Encoding]::UTF8.GetString($Original) | ConvertFrom-Json -AsHashtable
$Entries = @($Root.wrion_ota | Where-Object { $null -ne $_ })
function Compare-Baseline([string]$Left, [string]$Right) {
    if ($Left -notmatch '^(\d{8})\.(\d+)$') { throw "渠道中基线号非法：$Left" }
    $LeftDate = [long]$Matches[1]
    $LeftSequence = [bigint]::Parse($Matches[2])
    if ($Right -notmatch '^(\d{8})\.(\d+)$') { throw "渠道中基线号非法：$Right" }
    $DateComparison = $LeftDate.CompareTo([long]$Matches[1])
    if ($DateComparison -ne 0) { return $DateComparison }
    return $LeftSequence.CompareTo([bigint]::Parse($Matches[2]))
}
$Entry = [ordered]@{}
foreach ($Key in @("device", "from_base", "to_base", "type", "version", "date", "title", "notes",
                   "size", "sha256", "payload_properties", "required_space", "min_settings_version_code")) {
    $Entry[$Key] = $Release[$Key]
}
$Entry.url = $Url.AbsoluteUri
$Entry.descriptor = [Convert]::ToBase64String($DescriptorBytes)
$Entry.signature = [Convert]::ToBase64String($SignatureBytes)
foreach ($Old in $Entries) {
    if ($Old.device -eq $Entry.device -and $Old.from_base -eq $Entry.from_base) {
        if ((Compare-Baseline $Old.to_base $Entry.to_base) -gt 0) {
            throw "禁止渠道目标基线倒退"
        }
        if ($Old.to_base -eq $Entry.to_base -and $Old.sha256 -ne $Entry.sha256) {
            throw "同一 from/to 基线不能换成不同 payload"
        }
    }
}
$Root.wrion_ota = @($Entries | Where-Object {
    $_.device -ne $Entry.device -or $_.from_base -ne $Entry.from_base
}) + @($Entry)
$Root.wrion_ota = @($Root.wrion_ota | Sort-Object device, from_base)
$Text = ($Root | ConvertTo-Json -Depth 30) + "`n"
$Bytes = [Text.UTF8Encoding]::new($false).GetBytes($Text)
if ($Bytes.Length -gt 60KB) { throw "version.json 超过 60 KiB；请裁剪过期基线渠道" }
# 写入前再次检测渠道，避免覆盖并行维护者的修改。
if ([Convert]::ToHexString([IO.File]::ReadAllBytes($VersionPath)) -ne [Convert]::ToHexString($Original)) {
    throw "version.json 已被其他操作修改，请重试"
}
$Temporary = Join-Path $Website ("version.ota-" + [guid]::NewGuid().ToString("N") + ".tmp")
try {
    [IO.File]::WriteAllBytes($Temporary, $Bytes)
    Move-Item -LiteralPath $Temporary -Destination $VersionPath -Force
} finally {
    if (Test-Path -LiteralPath $Temporary) { Remove-Item -LiteralPath $Temporary }
}
Write-Host "已更新本地 OTA 渠道：$($Entry.device) $($Entry.from_base) -> $($Entry.to_base)"
Write-Host "payload 留在对象存储；未上传、未部署网站。"
