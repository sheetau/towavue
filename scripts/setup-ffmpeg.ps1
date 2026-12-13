[CmdletBinding()]
param(
    [switch]$ExportGitHubEnvironment
)

$ErrorActionPreference = 'Stop'
# GPL development/test runtime only. Release builds use the pinned native LGPL kit.
$release = '9.0.2'
$asset = "ffmpeg-$release-full_build-shared.zip"
$expectedSha256 = '8d31e162f1616e37aab3fa2db991b97e1b8dbeb1c8465fd81a81be16ff91b328'
$repositoryRoot = Split-Path -Parent $PSScriptRoot
$vendorDirectory = Join-Path $repositoryRoot ('vendor/ffmpeg/gyan-' + $release)
$archivePath = Join-Path $vendorDirectory $asset
$distributionName = [IO.Path]::GetFileNameWithoutExtension($asset)
$distributionRoot = Join-Path $vendorDirectory $distributionName
$headerPath = Join-Path $distributionRoot 'include\libavcodec\avcodec.h'
$downloadUri = "https://github.com/GyanD/codexffmpeg/releases/download/$release/$asset"

New-Item -ItemType Directory -Path $vendorDirectory -Force | Out-Null

if (-not (Test-Path -LiteralPath $archivePath)) {
    Invoke-WebRequest -Uri $downloadUri -OutFile $archivePath
}

$actualSha256 = (Get-FileHash -LiteralPath $archivePath -Algorithm SHA256).Hash.ToLowerInvariant()
if ($actualSha256 -ne $expectedSha256) {
    throw "FFmpeg archive checksum mismatch. Expected $expectedSha256, got $actualSha256."
}

if (-not (Test-Path -LiteralPath $headerPath)) {
    Expand-Archive -LiteralPath $archivePath -DestinationPath $vendorDirectory
}

if (-not (Test-Path -LiteralPath $headerPath)) {
    throw "FFmpeg archive did not contain the expected development files at $distributionRoot."
}

$binDirectory = Join-Path $distributionRoot 'bin'
$cli = Join-Path $binDirectory 'ffmpeg.exe'
foreach ($list in @('-decoders','-encoders')) {
    $features = & $cli -hide_banner $list
    if ($LASTEXITCODE -ne 0 -or $features -match 'openh264' -or
        ($list -eq '-encoders' -and -not ($features -match '\bh264_mf\b')) -or
        ($list -eq '-decoders' -and -not ($features -match '\bh264\s'))) {
        throw "Unsupported development FFmpeg $list."
    }
}
$libclangDirectory = Join-Path $env:ProgramFiles 'LLVM\bin'
$libclangPath = Join-Path $libclangDirectory 'libclang.dll'
if (-not (Test-Path -LiteralPath $libclangPath)) {
    throw 'libclang.dll was not found. Install LLVM.LLVM before building towavue.'
}

$env:FFMPEG_DIR = $distributionRoot
$env:LIBCLANG_PATH = $libclangDirectory
$env:PATH = "$binDirectory;$env:PATH"

if ($ExportGitHubEnvironment) {
    if ([string]::IsNullOrWhiteSpace($env:GITHUB_ENV)) {
        throw 'GITHUB_ENV is not available.'
    }

    "FFMPEG_DIR=$distributionRoot" | Out-File -LiteralPath $env:GITHUB_ENV -Encoding utf8 -Append
    "LIBCLANG_PATH=$libclangDirectory" | Out-File -LiteralPath $env:GITHUB_ENV -Encoding utf8 -Append
    $binDirectory | Out-File -LiteralPath $env:GITHUB_PATH -Encoding utf8 -Append
}

Write-Output $distributionRoot
