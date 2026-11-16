# 发布 Wrion 附加设置（WrionSettings）新版本：只更新 version.json 的 wrion_settings 字段，不动刷机工具的字段
#   ./website/release-settings.ps1 -Notes "更新内容 1", "更新内容 2"
#   ./website/release-settings.ps1 -Notes ... -MinVersion 1.1.0      # 低于 1.1.0 的版本提示必须更新
#   ./website/release-settings.ps1 -Notes ... -PageUrl https://xxx.share.123pan.cn/...   # 另给一个手动下载页
# 版本号取自 WrionSettings/app/build.gradle.kts；APK 复制到 website/wrion-settings/，随 deploy.ps1 一起发布，
# 应用内直接下载这个文件并核对 SHA256。生成后运行 ./website/deploy.ps1 -Server <服务器> 生效。
param(
    [string[]]$Notes = @(),
    [string]$MinVersion = "",
    [string]$Project = (Join-Path $PSScriptRoot "..\..\WrionSettings"),
    [string]$Apk = "",
    [string]$BaseUrl = "https://flash.wwrrj.cn",
    [string]$PageUrl = ""
)
$ErrorActionPreference = "Stop"

if ($MinVersion -and $MinVersion -notmatch '^\d+\.\d+\.\d+$') { throw "MinVersion 必须是 x.y.z 格式" }
if ($BaseUrl -notmatch '^https://') { throw "BaseUrl 必须以 https:// 开头" }
if ($PageUrl -and $PageUrl -notmatch '^https://') { throw "PageUrl 必须以 https:// 开头" }
$BaseUrl = $BaseUrl.TrimEnd('/')

$Gradle = Get-Content (Join-Path $Project "app\build.gradle.kts") -Raw
if ($Gradle -notmatch '(?m)^\s*versionName\s*=\s*"(\d+\.\d+\.\d+)"') { throw "无法从 build.gradle.kts 读取 versionName（需要 x.y.z）" }
$Version = $Matches[1]
if ($Gradle -notmatch '(?m)^\s*versionCode\s*=\s*(\d+)') { throw "无法从 build.gradle.kts 读取 versionCode" }
$VersionCode = [int]$Matches[1]

if (-not $Apk) { $Apk = Join-Path $Project "app\build\outputs\apk\release\app-release.apk" }
if (-not (Test-Path $Apk)) { throw "找不到 $Apk，请先在 WrionSettings 里运行 .\gradlew.bat :app:assembleRelease" }
$ApkItem = Get-Item $Apk
if ($ApkItem.LastWriteTime -lt (Get-Item (Join-Path $Project "app\build.gradle.kts")).LastWriteTime) {
    Write-Host "!!  APK 比 build.gradle.kts 旧，确认已经重新构建过" -ForegroundColor Yellow
}

# 只保留当前版本的安装包；文件名带版本号，避免 CDN/浏览器缓存到旧文件
$Dir = Join-Path $PSScriptRoot "wrion-settings"
New-Item -ItemType Directory -Force $Dir | Out-Null
Get-ChildItem $Dir -Filter "WrionSettings-*.apk" | Remove-Item
$Name = "WrionSettings-$Version.apk"
Copy-Item $Apk (Join-Path $Dir $Name)
$Hash = (Get-FileHash (Join-Path $Dir $Name) -Algorithm SHA256).Hash.ToLower()

$Settings = [ordered]@{
    version      = $Version
    version_code = $VersionCode
    date         = (Get-Date -Format "yyyy-MM-dd")
    notes        = @($Notes)
    # 应用内直接下载的地址；download_url 是给人打开的下载页，没有单独的页面时与它相同
    apk_url      = "$BaseUrl/wrion-settings/$Name"
    download_url = $(if ($PageUrl) { $PageUrl } else { "$BaseUrl/wrion-settings/$Name" })
    min_version  = $MinVersion
    size         = $ApkItem.Length
    sha256       = $Hash
}

$Out = Join-Path $PSScriptRoot "version.json"
if (-not (Test-Path $Out)) { throw "找不到 $Out，请先用 release.ps1 生成刷机工具的版本信息" }
$Manifest = [IO.File]::ReadAllText($Out, [Text.Encoding]::UTF8) | ConvertFrom-Json
$Manifest | Add-Member -NotePropertyName wrion_settings -NotePropertyValue ([pscustomobject]$Settings) -Force
$Json = ($Manifest | ConvertTo-Json -Depth 8) + "`n"
# 刷机工具只读取前 64 KiB，超出会导致它检查更新失败
if ([Text.Encoding]::UTF8.GetByteCount($Json) -gt 60KB) { throw "version.json 超过 60 KiB，刷机工具会读不完，请精简更新说明" }
[IO.File]::WriteAllText($Out, $Json, (New-Object Text.UTF8Encoding $false))

Write-Host "==> 已更新 version.json 的 wrion_settings：v$Version ($VersionCode)  SHA256 $Hash" -ForegroundColor Green
Write-Host "    运行 ./website/deploy.ps1 -Server <服务器> 发布后，设备上的附加设置会在下次检查时提醒更新" -ForegroundColor Yellow
