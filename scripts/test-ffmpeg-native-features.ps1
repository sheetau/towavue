[CmdletBinding()]
param()

$ErrorActionPreference = 'Stop'
$repositoryRoot = Split-Path -Parent $PSScriptRoot
$features = Get-Content (Join-Path $repositoryRoot 'docs/ffmpeg-native-features.json') -Raw -Encoding UTF8 | ConvertFrom-Json
$base = Get-Content (Join-Path $repositoryRoot 'docs/msys2-toolchain-inputs.json') -Raw -Encoding UTF8 | ConvertFrom-Json
$media = Get-Content (Join-Path $repositoryRoot 'docs/msys2-media-inputs.json') -Raw -Encoding UTF8 | ConvertFrom-Json
$sources = Get-Content (Join-Path $repositoryRoot 'docs/ffmpeg-build-inputs.json') -Raw -Encoding UTF8 | ConvertFrom-Json
$enabled = @($features.configure_flags | Where-Object { $_ -like '--enable-*' } | ForEach-Object { $_.Substring(9) })
if ($features.schema_version -ne 1 -or $features.configure_flags.Count -ne 88 -or
    @($features.configure_flags | Sort-Object -Unique).Count -ne 88 -or $enabled.Count -ne 58) {
    throw 'The retained native FFmpeg feature set is incomplete or duplicated.'
}
$mapped = @($features.package_features.PSObject.Properties.Name) + @($features.source_features.PSObject.Properties.Name) + @($features.builtin_features)
if ($mapped.Count -ne 58 -or @(Compare-Object ($enabled | Sort-Object) ($mapped | Sort-Object)).Count -ne 0) {
    throw 'Every enabled FFmpeg feature must have exactly one preparation route.'
}
$packages = @($base.packages.name) + @($media.packages.name)
$exclusions = @(
    '--disable-encoder=hevc_amf,hevc_d3d12va,hevc_mf,hevc_nvenc,hevc_qsv,hevc_vaapi,hevc_vulkan'
    '--disable-decoder=vvc,vvc_qsv'
    '--disable-hwaccel=vvc_vaapi'
    '--disable-parser=vvc'
    '--disable-bsf=vvc_metadata,vvc_mp4toannexb,hevc_metadata'
    '--disable-demuxer=vvc'
    '--disable-muxer=vvc,hevc'
)
foreach ($flag in $exclusions + @('--disable-libkvazaar','--disable-libvvenc','--disable-libopenh264','--disable-libx265')) {
    if ($flag -cnotin $features.configure_flags) { throw "Missing native codec exclusion: $flag" }
}
if (
    $features.configure_flags -match '^--enable-libopenh264' -or
    ($packages + $media.roots) -match 'openh264|kvazaar|vvenc|vvdec|x265') {
    throw 'The Windows build must exclude OpenH264, HEVC encoders and VVC.'
}
foreach ($name in $features.package_features.PSObject.Properties.Value | ForEach-Object { $_ }) {
    if (('mingw-w64-x86_64-' + $name) -notin $packages) { throw "Unpinned native feature package: $name" }
}
foreach ($revision in $features.source_features.PSObject.Properties.Value) {
    if ($revision -notin $sources.inputs.revision) { throw "Unpinned source feature: $revision" }
}
$baseline = Join-Path $repositoryRoot 'target/tmp/ffmpeg-registry-provenance-20260903/image-config.json'
if (Test-Path -LiteralPath $baseline) {
    if ((Get-FileHash $baseline).Hash.ToLowerInvariant() -ne $features.baseline_config_sha256) { throw 'Original image configuration hash mismatch.' }
    $config = Get-Content $baseline -Raw -Encoding UTF8 | ConvertFrom-Json
    $original = ($config.config.Env | Where-Object { $_ -like 'FF_CONFIGURE=*' }).Substring(13)
    $expected = $original -replace '--enable-(libopenh264|libkvazaar|libvvenc)\b','--disable-$1'
    if (($features.configure_flags -join ' ') -cne "$expected $($exclusions -join ' ')") { throw 'Native flags differ from the original configuration.' }
    Write-Output 'Verified the original configuration apart from the specified codec exclusions.'
} else {
    Write-Output 'SKIP original image configuration comparison: ignored provenance input is absent.'
}
Write-Output 'Native preparation map passed: 50 package features, four source features and four built-in features. This does not prove successful FFmpeg configuration or equivalent binaries.'
