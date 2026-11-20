# 校验签名补丁并只更新 wrion_patches；发布网站仍由 deploy.ps1 执行。
param(
    [Parameter(Mandatory = $true)][string]$Package,
    [string]$Project = (Join-Path $PSScriptRoot "..\..\WrionSettings"),
    [string]$Tool = "",
    [string]$BaseUrl = "https://flash.wwrrj.cn",
    [string]$Website = $PSScriptRoot
)
$ErrorActionPreference = "Stop"
if ($BaseUrl -notmatch '^https://[^/]+') { throw "BaseUrl 必须是 HTTPS 地址" }
$BaseUrl = $BaseUrl.TrimEnd('/')
$Package = (Resolve-Path -LiteralPath $Package).Path
if (-not $Tool) { $Tool = Join-Path $Project "native\wrion-patch\target\release\wrion-patch.exe" }
if (-not (Test-Path -LiteralPath $Tool)) { throw "找不到 wrion-patch，请先 cargo build --release --bin wrion-patch" }
$Item = Get-Item -LiteralPath $Package
if ($Item.Length -le 0 -or $Item.Length -gt 1GB) { throw "补丁包大小必须在 1 字节至 1 GiB" }
# 用工具内置的正式公钥，禁止发布端另外指定公钥。
$HashBefore = (Get-FileHash -LiteralPath $Package -Algorithm SHA256).Hash.ToLowerInvariant()
$Verified = & $Tool verify $Package --json
if ($LASTEXITCODE -ne 0) { throw "补丁验签/文件校验失败，未修改渠道" }
# 直接读取验签工具解析的清单，避免两个 ZIP 实现遇到重复名字时选中不同条目。
$Patch = ($Verified -join "`n") | ConvertFrom-Json
if ($Patch.id -notmatch '^[A-Za-z0-9._-]{1,64}$' -or $Patch.device -notmatch '^[A-Za-z0-9._-]{1,64}$') { throw "补丁 id/device 无效" }
if ([long]$Patch.seq -le 0) { throw "发布补丁必须设置正整数 seq" }
$Bases = @($Patch.base)
if ($Bases.Count -eq 0) { throw "补丁没有 base" }
$Out = Join-Path $Website "version.json"
if (-not (Test-Path -LiteralPath $Out)) { throw "找不到 $Out" }
$Manifest = [IO.File]::ReadAllText($Out, [Text.Encoding]::UTF8) | ConvertFrom-Json
$Hash = (Get-FileHash -LiteralPath $Package -Algorithm SHA256).Hash.ToLowerInvariant()
if ($Hash -ne $HashBefore) { throw "补丁包在校验期间发生变化" }
$Name = "$($Patch.id).zip"
$Release = [ordered]@{
    id = $Patch.id; device = $Patch.device; version = $Patch.version; seq = [long]$Patch.seq
    base = $Bases; title = $Patch.title; notes = @($Patch.notes)
    url = "$BaseUrl/wrion-patches/$Name"; size = $Item.Length; sha256 = $Hash
}
# 每个机型/基线只保留最新一项；多基线的旧项只裁掉发生重叠的基线。
$Kept = @()
$Old = if ($Manifest.PSObject.Properties.Name -contains "wrion_patches") { @($Manifest.wrion_patches) } else { @() }
foreach ($Existing in $Old) {
    if ($Existing.id -eq $Patch.id -and $Existing.sha256 -ne $Hash) { throw "id 已发布为不同内容，必须使用新 id" }
    if ($Existing.device -eq $Patch.device) {
        $Overlap = @($Existing.base | Where-Object { $_ -in $Bases })
        if ($Overlap.Count -gt 0) {
            if ([long]$Existing.seq -ge [long]$Patch.seq -and
                -not ($Existing.id -eq $Patch.id -and $Existing.sha256 -eq $Hash)) {
                throw "基线 $($Overlap -join ',') 的 seq 未递增"
            }
            $Remaining = @($Existing.base | Where-Object { $_ -notin $Bases })
            if ($Remaining.Count -eq 0) { continue }
            $Existing.base = $Remaining
        }
    }
    $Kept += $Existing
}
$Manifest | Add-Member -NotePropertyName wrion_patches -NotePropertyValue @($Kept + [pscustomobject]$Release) -Force
$Json = ($Manifest | ConvertTo-Json -Depth 12) + "`n"
if ([Text.Encoding]::UTF8.GetByteCount($Json) -gt 60KB) { throw "version.json 超过 60 KiB，请精简说明和过期基线" }
$Dir = Join-Path $Website "wrion-patches"
New-Item -ItemType Directory -Path $Dir -Force | Out-Null
$Target = Join-Path $Dir $Name
if (Test-Path -LiteralPath $Target) {
    if ((Get-FileHash -LiteralPath $Target -Algorithm SHA256).Hash.ToLowerInvariant() -ne $Hash) {
        throw "目标文件已存在且内容不同，必须使用新 id"
    }
} else {
    $Temporary = "$Target.tmp"
    Copy-Item -LiteralPath $Package -Destination $Temporary
    if ((Get-FileHash -LiteralPath $Temporary -Algorithm SHA256).Hash.ToLowerInvariant() -ne $Hash) {
        Remove-Item -LiteralPath $Temporary
        throw "复制补丁时校验失败"
    }
    Move-Item -LiteralPath $Temporary -Destination $Target
}
# 先放好包再原子替换渠道文件；旧 URL 的包继续保留以兼容缓存中的渠道。
$Next = "$Out.next"
[IO.File]::WriteAllText($Next, $Json, [Text.UTF8Encoding]::new($false))
[IO.File]::Move($Next, $Out, $true)
Write-Host "已更新 wrion_patches：$($Patch.device) / $($Bases -join ',') / $($Patch.id)，SHA256 $Hash"
