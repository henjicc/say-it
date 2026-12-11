# CI 用：transcribe.cpp 的 Vulkan 后端在构建时用 SDK 里的 glslc 编译着色器。
# 只把 SDK 复制到 runner 的临时目录，不改系统设置；本机开发按官方安装器装一次即可。
$ErrorActionPreference = "Stop"
$ProgressPreference = "SilentlyContinue"
if ([string]::IsNullOrWhiteSpace($env:RUNNER_TEMP)) {
    throw "RUNNER_TEMP 环境变量未设置，拒绝下载安装 Vulkan SDK"
}
$version = "1.4.363.1"
$expectedSha256 = "c02932bd9a968b22d404536108adaacac908c081cd6b0113f5bfefc523dd0a6a"
$installer = Join-Path $env:RUNNER_TEMP "vulkansdk.exe"
$root = Join-Path $env:RUNNER_TEMP "VulkanSDK"
if (Test-Path (Join-Path $root "Bin/glslc.exe")) {
    "VULKAN_SDK=$root" >> $env:GITHUB_ENV
    exit 0
}
Invoke-WebRequest "https://sdk.lunarg.com/sdk/download/$version/windows/vulkansdk-windows-X64-$version.exe" -OutFile $installer
$actualSha256 = (Get-FileHash -LiteralPath $installer -Algorithm SHA256).Hash.ToLowerInvariant()
if ($actualSha256 -ne $expectedSha256) {
    Remove-Item -LiteralPath $installer -Force -ErrorAction SilentlyContinue
    throw "Vulkan SDK SHA-256 校验失败：期望 $expectedSha256，实际 $actualSha256"
}
$sig = Get-AuthenticodeSignature -LiteralPath $installer
if ($sig.Status -ne "Valid") {
    Remove-Item -LiteralPath $installer -Force -ErrorAction SilentlyContinue
    throw "Vulkan SDK 数字签名校验失败：$($sig.Status)"
}
$install = Start-Process $installer -Wait -PassThru -ArgumentList "--root", $root, "--accept-licenses", "--default-answer", "--confirm-command", "install", "copy_only=1"
if ($install.ExitCode -ne 0) { throw "Vulkan SDK 安装失败：$($install.ExitCode)" }
if (-not (Test-Path (Join-Path $root "Bin/glslc.exe"))) { throw "Vulkan SDK 里没有 glslc" }
"VULKAN_SDK=$root" >> $env:GITHUB_ENV
