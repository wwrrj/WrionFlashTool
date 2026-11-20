# 发布新版本：生成 website/version.json（网站下载按钮和工具内检查更新都读它）
#   ./website/release.ps1 -Url https://xxx.share.123pan.cn/123pan/xxxx -Notes "更新内容 1", "更新内容 2"
#   ./website/release.ps1 -Url ... -Notes ... -MinVersion 2.1.0   # 低于 2.1.0 的版本必须更新才能继续使用
# 版本号取自 src-tauri/Cargo.toml，SHA256 取自 dist/WrionFlashTool.exe；生成后用 deploy.ps1 部署网站即可生效。
#   ./website/release.ps1 -Notes "更新内容"      # 不给 -Url：exe 复制到 website/downloads/，随 deploy.ps1 发布，用官网直链下载
param(
    [string]$Url = "",
    [string[]]$Notes = @(),
    [string]$MinVersion = "",
    [string]$Exe = (Join-Path $PSScriptRoot "..\dist\WrionFlashTool.exe"),
    [string]$Label = "",
    [string]$BaseUrl = "https://flash.wwrrj.cn"
)
$ErrorActionPreference = "Stop"

if ($Url -and $Url -notmatch '^https://') { throw "下载链接必须以 https:// 开头" }
if ($MinVersion -and $MinVersion -notmatch '^\d+\.\d+\.\d+$') { throw "MinVersion 必须是 x.y.z 格式" }

$Cargo = Get-Content (Join-Path $PSScriptRoot "..\src-tauri\Cargo.toml") -Raw
if ($Cargo -notmatch '(?m)^version\s*=\s*"(\d+\.\d+\.\d+)"') { throw "无法从 Cargo.toml 读取版本号" }
$Version = $Matches[1]

if (-not (Test-Path $Exe)) { throw "找不到 $Exe，请先运行 build.ps1" }
$Hash = (Get-FileHash $Exe -Algorithm SHA256).Hash.ToLower()

if (-not $Url) {
    # 自托管：只保留当前版本，文件名带版本号避免缓存到旧文件
    $Dir = Join-Path $PSScriptRoot "downloads"
    New-Item -ItemType Directory -Force $Dir | Out-Null
    Get-ChildItem $Dir -Filter "WrionFlashTool-*.exe" | Remove-Item
    $Name = "WrionFlashTool-$Version.exe"
    Copy-Item $Exe (Join-Path $Dir $Name)
    $Url = "$($BaseUrl.TrimEnd('/'))/downloads/$Name"
    if (-not $Label) { $Label = "官网直链" }
}
if (-not $Label) { $Label = "123 云盘" }

$Manifest = [ordered]@{
    version        = $Version
    date           = (Get-Date -Format "yyyy-MM-dd")
    notes          = @($Notes)
    download_url   = $Url
    download_label = $Label
    min_version    = $MinVersion
    files          = @([ordered]@{ name = "WrionFlashTool.exe"; label = "Windows x64"; sha256 = $Hash })
}
$Out = Join-Path $PSScriptRoot "version.json"
# 保留 version.json 里其它工具的字段（如 wrion_settings，由 release-settings.ps1 维护）
if (Test-Path $Out) {
    $Existing = [IO.File]::ReadAllText($Out, [Text.Encoding]::UTF8) | ConvertFrom-Json
    foreach ($Prop in $Existing.PSObject.Properties) {
        if (-not $Manifest.Contains($Prop.Name)) { $Manifest[$Prop.Name] = $Prop.Value }
    }
}
# 不带 BOM 的 UTF-8，浏览器和工具都能直接解析
[IO.File]::WriteAllText($Out, ($Manifest | ConvertTo-Json -Depth 8) + "`n", (New-Object Text.UTF8Encoding $false))

Write-Host "==> 已生成 version.json：v$Version  SHA256 $Hash" -ForegroundColor Green
Write-Host "    运行 ./website/deploy.ps1 -Server <服务器> 发布；使用外部下载链接时请先确认文件已上传" -ForegroundColor Yellow
