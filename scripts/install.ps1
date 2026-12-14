# taskmgr-tui 安装脚本（Windows x86_64）

$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue'
[Net.ServicePointManager]::SecurityProtocol = [Net.SecurityProtocolType]::Tls12

$Repo = 'LeonardoTan19/taskmgr-tui'
$Bin = 'taskmgr-tui'
$Target = 'x86_64-pc-windows-msvc'
$Version = $env:TASKMRG_TUI_VERSION
$InstallDir = if ($env:TASKMRG_TUI_INSTALL_DIR) {
    $env:TASKMRG_TUI_INSTALL_DIR
} else {
    Join-Path $env:LOCALAPPDATA 'Programs\taskmgr-tui'
}

$architecture = [System.Runtime.InteropServices.RuntimeInformation]::OSArchitecture
if ($architecture -ne [System.Runtime.InteropServices.Architecture]::X64) {
    throw "暂不支持 Windows $architecture，请从源码构建。"
}

$headers = @{ 'User-Agent' = 'taskmgr-tui-installer' }

if (-not $Version) {
    $release = Invoke-RestMethod -Uri "https://api.github.com/repos/$Repo/releases/latest" -Headers $headers
    $Version = $release.tag_name
}
if (-not $Version) {
    throw '无法获取最新版本，请设置 TASKMRG_TUI_VERSION，例如 "v0.1.0"。'
}
if (-not $Version.StartsWith('v')) {
    $Version = "v$Version"
}

$archive = "$Bin-$Version-$Target.zip"
# 校验文件以压缩包基名命名（不含 .zip），与 release 工作流生成的一致
$checksumFile = "$Bin-$Version-$Target.sha256"
$baseUrl = "https://github.com/$Repo/releases/download/$Version"
$tempDir = Join-Path ([System.IO.Path]::GetTempPath()) ("taskmgr-tui-" + [guid]::NewGuid().ToString('N'))
New-Item -ItemType Directory -Path $tempDir | Out-Null

try {
    $zipPath = Join-Path $tempDir $archive
    $shaPath = Join-Path $tempDir $checksumFile

    Write-Host "下载 $archive ..."
    Invoke-WebRequest -Uri "$baseUrl/$archive" -OutFile $zipPath -Headers $headers
    Invoke-WebRequest -Uri "$baseUrl/$checksumFile" -OutFile $shaPath -Headers $headers

    Write-Host '校验 SHA256 ...'
    $expected = ((Get-Content -Path $shaPath -Raw).Trim() -split '\s+')[0].ToLowerInvariant()
    $actual = (Get-FileHash -Path $zipPath -Algorithm SHA256).Hash.ToLowerInvariant()
    if ($expected -ne $actual) {
        throw 'SHA256 校验失败'
    }

    $extractDir = Join-Path $tempDir 'extract'
    Expand-Archive -Path $zipPath -DestinationPath $extractDir -Force
    $exePath = Join-Path $extractDir "$Bin.exe"
    if (-not (Test-Path -Path $exePath)) {
        throw "压缩包中未找到 $Bin.exe"
    }

    New-Item -ItemType Directory -Path $InstallDir -Force | Out-Null
    $targetExe = Join-Path $InstallDir "$Bin.exe"
    Copy-Item -Path $exePath -Destination $targetExe -Force

    $userPath = [Environment]::GetEnvironmentVariable('Path', 'User')
    $pathParts = @()
    if ($userPath) {
        $pathParts = @($userPath -split ';' | Where-Object { $_ })
    }
    if ($pathParts -notcontains $InstallDir) {
        $newPath = (@($pathParts) + $InstallDir) -join ';'
        [Environment]::SetEnvironmentVariable('Path', $newPath, 'User')
        Write-Host "已将 $InstallDir 加入用户 PATH，重新打开终端后生效。"
    }
    $env:Path = "$env:Path;$InstallDir"

    Write-Host "已安装 $Bin $Version 到 $targetExe"
    Write-Host "运行: $Bin"
}
finally {
    Remove-Item -Path $tempDir -Recurse -Force -ErrorAction SilentlyContinue
}
