# Build the patched fastboot.exe (byte-level transfer progress) and img2simg.exe (scan/write progress) for Windows.
#
# Requirements:
#   - git, CMake (3.20+)
#   - MSYS2 with the 32-bit MinGW toolchain:
#       C:\msys64\usr\bin\bash.exe -lc "pacman -S --needed mingw-w64-i686-gcc mingw-w64-i686-zlib mingw-w64-i686-make mingw-w64-i686-tools-git"
#     32-bit because Google's AdbWinApi.dll (the USB layer fastboot loads) is a 32-bit DLL.
#
# Output: src-tauri\resources\platform-tools\fastboot.exe (with -Install), otherwise <WorkDir>\build\fastboot.exe;
#         <WorkDir>\build\img2simg.exe goes into ROM packages as tools\img2simg.exe
param(
    [string]$WorkDir = "D:\Prjs\fastboot-src",
    [string]$Msys = "C:\msys64",
    [switch]$Install
)
$ErrorActionPreference = "Stop"

# android-tools commit whose vendor/ submodules are pinned to platform-tools 37.0.1
$AndroidToolsRepo = "https://github.com/nmeum/android-tools"
$AndroidToolsCommit = "376103af28f505d73b3a7fceec21d3c3af549c43"
$Submodules = "vendor/core vendor/libbase vendor/libziparchive vendor/logging vendor/fmtlib vendor/extras vendor/mkbootimg vendor/fs_mgr vendor/avb vendor/boringssl"
$AdbApiUrl = "https://android.googlesource.com/platform/development/+/refs/heads/main/host/windows/usb/api/adb_api.h?format=TEXT"

$Here = $PSScriptRoot
$Repo = Resolve-Path (Join-Path $Here "..\..")
$Patches = Get-ChildItem (Join-Path $Here "patches") -Filter *.patch | Sort-Object Name
$PlatformTools = Join-Path $Repo "src-tauri\resources\platform-tools"
$MinGW = Join-Path $Msys "mingw32\bin"
if (-not (Test-Path (Join-Path $MinGW "g++.exe"))) { throw "32-bit MinGW not found in $MinGW (see requirements above)" }
$env:PATH = "$MinGW;$env:PATH"

# 1. Sources
if (-not (Test-Path (Join-Path $WorkDir ".git"))) {
    git clone $AndroidToolsRepo $WorkDir
}
git -C $WorkDir fetch --depth 1 origin $AndroidToolsCommit 2>$null
git -C $WorkDir checkout -q $AndroidToolsCommit
Invoke-Expression "git -C `"$WorkDir`" submodule update --init --depth 1 $Submodules"
if ($LASTEXITCODE -ne 0) { throw "submodule update failed" }

# 2. Patches (idempotent: skip the ones already applied)
#    0001: fastboot byte-level transfer progress; 0002: img2simg scan/write progress (libsparse)
$Core = Join-Path $WorkDir "vendor\core"
foreach ($Patch in $Patches) {
    git -C $Core apply --check --reverse $Patch.FullName 2>$null
    if ($LASTEXITCODE -ne 0) {
        git -C $Core apply $Patch.FullName
        if ($LASTEXITCODE -ne 0) { throw "$($Patch.Name) does not apply to vendor/core" }
    }
}

# 3. AdbWinApi header + import library made from the bundled 32-bit DLL
$Api = Join-Path $WorkDir "winusb_api"
New-Item -ItemType Directory -Force $Api | Out-Null
if (-not (Test-Path (Join-Path $Api "adb_api.h"))) {
    $b64 = (Invoke-WebRequest -UseBasicParsing $AdbApiUrl).Content
    [IO.File]::WriteAllBytes((Join-Path $Api "adb_api.h"), [Convert]::FromBase64String($b64))
}
Copy-Item -Force (Join-Path $PlatformTools "AdbWinApi.dll") $Api
Push-Location $Api
try {
    gendef AdbWinApi.dll | Out-Null
    dlltool -d AdbWinApi.def -D AdbWinApi.dll -l libAdbWinApi.a
    if ($LASTEXITCODE -ne 0) { throw "dlltool failed" }
} finally { Pop-Location }

# 4. Configure + build
$Build = Join-Path $WorkDir "build"
cmake -S $Here -B $Build -G "MinGW Makefiles" -DCMAKE_BUILD_TYPE=Release `
    -DCMAKE_C_COMPILER=gcc -DCMAKE_CXX_COMPILER=g++ `
    "-DFASTBOOT_SRC=$WorkDir" "-DADBWINAPI_DIR=$Api"
if ($LASTEXITCODE -ne 0) { throw "cmake configure failed" }
cmake --build $Build --target fastboot img2simg -j $env:NUMBER_OF_PROCESSORS
if ($LASTEXITCODE -ne 0) { throw "build failed" }
strip (Join-Path $Build "fastboot.exe") (Join-Path $Build "img2simg.exe")
# img2simg 属于刷机包（tools\img2simg.exe），不打进 App；静态链接，不再需要 cygwin1.dll
Write-Host "img2simg: $(Join-Path $Build 'img2simg.exe')" -ForegroundColor Green

& (Join-Path $Build "fastboot.exe") --version
if ($Install) {
    Copy-Item -Force (Join-Path $Build "fastboot.exe") (Join-Path $PlatformTools "fastboot.exe")
    Write-Host "Installed into $PlatformTools" -ForegroundColor Green
}
