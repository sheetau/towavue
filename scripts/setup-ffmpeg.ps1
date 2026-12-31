[CmdletBinding()]
param(
    [switch]$ExportGitHubEnvironment
)

$ErrorActionPreference = 'Stop'
$repositoryRoot = Split-Path -Parent $PSScriptRoot
$distributionRoot = Join-Path $repositoryRoot 'vendor/ffmpeg/development-109'
if (-not (Test-Path -LiteralPath $distributionRoot)) {
    & "$PSScriptRoot/build-development-ffmpeg.ps1" -OutputDirectory $distributionRoot
}
$stamp = Join-Path $distributionRoot 'codec-policy.sha256'
if (!(Test-Path -LiteralPath $stamp) -or
    (Get-Content -LiteralPath $stamp -Encoding UTF8 -Raw) -ne (Get-FileHash -LiteralPath "$PSScriptRoot/ffmpeg-codec-policy.patch").Hash) {
    throw 'Development codec policy has changed. Move the old prefix aside and run setup again.'
}
$prerollStamp = Join-Path $distributionRoot 'preroll.sha256'
if (!(Test-Path -LiteralPath $prerollStamp) -or
    (Get-Content -LiteralPath $prerollStamp -Encoding UTF8 -Raw) -ne (Get-FileHash -LiteralPath "$PSScriptRoot/ffmpeg-preroll/metadata-preroll.patch").Hash) {
    throw 'Development preroll patch has changed. Move the old prefix aside and run setup again.'
}
$binDirectory = Join-Path $distributionRoot 'bin'
$cli = Join-Path $binDirectory 'ffmpeg.exe'
if (-not (Test-Path -LiteralPath "$distributionRoot/include/libavcodec/avcodec.h") -or
    (Get-ChildItem -LiteralPath $binDirectory -File | Where-Object Name -Match 'openh264|kvazaar|vvenc|vvdec|x265|vvc|h266')) {
    throw 'Invalid development FFmpeg prefix.'
}
foreach ($list in @('-decoders','-encoders','-bsfs','-demuxers','-muxers')) {
    $features = & $cli -hide_banner $list
    if ($LASTEXITCODE -ne 0 -or $features -match 'openh264|vvc|vvenc|vvdec|h266|kvazaar|x265' -or
        ($list -eq '-encoders' -and ($features -match '\bhevc' -or -not ($features -match '\bh264_mf\s'))) -or
        ($list -eq '-decoders' -and (-not ($features -match '\bh264\s') -or -not ($features -match '\bhevc\s'))) -or
        ($list -eq '-muxers' -and (-not ($features -match '\bmpegts\s') -or $features -match '\bhevc\s'))) {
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
