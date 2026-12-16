[CmdletBinding()]
param(
    [Parameter(Mandatory = $true)][string]$MsysRoot,
    [Parameter(Mandatory = $true)][string]$BuildDirectory,
    [Parameter(Mandatory = $true)][string]$Aribb24Prefix,
    [Parameter(Mandatory = $true)][string]$LcevcPrefix,
    [Parameter(Mandatory = $true)][string]$LibristPrefix,
    [Parameter(Mandatory = $true)][string]$Uavs3dPrefix,
    [string]$ZvbiPrefix,
    [string]$SourceArchive,
    [switch]$SeekOptimized
)

$ErrorActionPreference = 'Stop'
$repositoryRoot = Split-Path -Parent $PSScriptRoot
$features = Get-Content -LiteralPath (Join-Path $repositoryRoot 'docs/ffmpeg-native-features.json') -Raw -Encoding UTF8 | ConvertFrom-Json
$baseline = Get-Content -LiteralPath (Join-Path $repositoryRoot 'docs/native-runtime-package-audit.json') -Raw -Encoding UTF8 | ConvertFrom-Json
$toolchain = Get-Content -LiteralPath (Join-Path $repositoryRoot 'docs/msys2-toolchain-inputs.json') -Raw -Encoding UTF8 | ConvertFrom-Json
$media = Get-Content -LiteralPath (Join-Path $repositoryRoot 'docs/msys2-media-inputs.json') -Raw -Encoding UTF8 | ConvertFrom-Json
# Exclude retired packages from the archived runtime inventory.
$baseline.packages = @($baseline.packages | Where-Object name -NotIn @('mingw-w64-x86_64-openh264','mingw-w64-x86_64-kvazaar','mingw-w64-x86_64-crypto++'))
$baseline.runtime = @($baseline.runtime | Where-Object name -NotIn @('libopenh264-7.dll','libkvazaar-7.dll','libcryptopp.dll'))
$codec = $baseline.runtime | Where-Object name -eq 'avcodec-63.dll'
$codec.imports = @($codec.imports | Where-Object name -NotIn @('libopenh264-7.dll','libkvazaar-7.dll','libcryptopp.dll'))
$staticProfile = if ($SeekOptimized) {
    if (-not $ZvbiPrefix) { throw 'The seek-optimized profile requires the verified ZVBI prefix.' }
    Get-Content -LiteralPath (Join-Path $PSScriptRoot 'ffmpeg-preroll/static-runtime.json') -Raw -Encoding UTF8 | ConvertFrom-Json
} else { $null }
if (-not $SourceArchive) { $SourceArchive = Join-Path $repositoryRoot 'vendor/ffmpeg/source-e47273f4d9227152dcbf543cebaf9e2430ddbcc4.tar.gz' }
if (-not (Test-Path -LiteralPath $SourceArchive -PathType Leaf)) { throw 'Missing pinned FFmpeg source archive.' }
if ((Get-Item -LiteralPath $SourceArchive).Length -ne 17323649 -or
    (Get-FileHash -LiteralPath $SourceArchive).Hash -ne '6491dae95e3cf3cdbac02933b55860e782b0c4f0a6bd8f37cef30fded259283c') {
    throw 'FFmpeg source archive checksum mismatch.'
}
$SourceArchive = (Resolve-Path -LiteralPath $SourceArchive).Path
$MsysRoot = (Resolve-Path -LiteralPath $MsysRoot).Path.Replace('\', '/')
$BuildDirectory = $ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($BuildDirectory).Replace('\', '/')
$prefixes = @($Aribb24Prefix, $LcevcPrefix, $LibristPrefix, $Uavs3dPrefix) |
    ForEach-Object { (Resolve-Path -LiteralPath $_).Path.Replace('\', '/') }
if ($ZvbiPrefix) {
    $ZvbiPrefix = (Resolve-Path -LiteralPath $ZvbiPrefix).Path.Replace('\', '/')
    $prefixes += $ZvbiPrefix
    if ((Get-FileHash -LiteralPath "$ZvbiPrefix/include/libzvbi.h").Hash -ne '8e2a467f9ac02022a147470c868553eb563636b56b67b8f16da4aec8a8a14acc' -or
        (Get-FileHash -LiteralPath "$ZvbiPrefix/bin/libzvbi-0.dll").Hash -eq 'fa1b722aa22739a9b147f7c918a981c51fc48ebd1269b192e412b6f346f816cc') {
        throw 'Use the verified limited ZVBI experiment header and a rebuilt DLL.'
    }
}
foreach ($path in @($MsysRoot, $BuildDirectory) + $prefixes) {
    if ($path -notmatch '^[A-Za-z]:/[A-Za-z0-9_./-]+$') { throw 'Use ASCII paths without spaces for this native build.' }
}
if (Test-Path -LiteralPath $BuildDirectory) { throw 'Use a fresh FFmpeg build directory; existing output is preserved.' }
foreach ($path in @($MsysRoot, $SourceArchive.Replace('\', '/')) + $prefixes) {
    if ($path.StartsWith($BuildDirectory.TrimEnd('/') + '/', [StringComparison]::OrdinalIgnoreCase)) { throw 'FFmpeg build output overlaps an input.' }
}
& (Join-Path $PSScriptRoot 'test-ffmpeg-native-features.ps1')
$packageNames = @('aribb24', 'lcevc_dec', 'librist', 'uavs3d')
$linkLibraries = @('libaribb24.a', 'liblcevc_dec_api.a', 'librist.a', 'libuavs3d.a')
if ($ZvbiPrefix) {
    $packageNames += 'zvbi-0.2'
    $linkLibraries += 'libzvbi.dll.a'
}
$prefixInputs = @(for ($i = 0; $i -lt $prefixes.Count; $i++) {
    if (-not (Test-Path -LiteralPath ($prefixes[$i] + '/lib/' + $linkLibraries[$i]) -PathType Leaf)) { throw "Missing native link library: $($packageNames[$i])" }
    [ordered]@{
        package = $packageNames[$i]
        prefix = $prefixes[$i]
        files = @(Get-ChildItem -LiteralPath $prefixes[$i] -Recurse -File | Sort-Object FullName | ForEach-Object {
            [ordered]@{ name = $_.FullName.Replace('\', '/').Substring($prefixes[$i].Length + 1); bytes = $_.Length; sha256 = (Get-FileHash -LiteralPath $_.FullName).Hash.ToLowerInvariant() }
        })
    }
})
$git = (Get-Command git.exe -CommandType Application | Select-Object -First 1).Source
$policy = Join-Path $PSScriptRoot 'ffmpeg-codec-policy.patch'
if ((Get-FileHash -LiteralPath $policy).Hash -ne '306a4ec398f07a4c1535b79dbc59c0593ff986b6ad36da2b716f27129c0fc659') {
    throw 'FFmpeg codec policy patch checksum mismatch.'
}
$saved = @{}
foreach ($name in @('PATH', 'PKG_CONFIG_PATH', 'PKG_CONFIG_LIBDIR', 'PKG_CONFIG', 'BASH_ENV', 'ENV', 'CC', 'CXX', 'AR', 'LD', 'NM',
        'CFLAGS', 'CXXFLAGS', 'CPPFLAGS', 'LDFLAGS', 'LIBRARY_PATH', 'CPATH', 'C_INCLUDE_PATH', 'CPLUS_INCLUDE_PATH', 'GCC_EXEC_PREFIX',
        'COMPILER_PATH', 'MAKEFLAGS', 'MFLAGS', 'INCLUDE', 'LIB')) {
    $saved[$name] = [Environment]::GetEnvironmentVariable($name, 'Process')
}
function Invoke-BuildCommand([string]$Command, [string]$Log) {
    & "$MsysRoot/usr/bin/bash.exe" --noprofile --norc -c "set -e; $Command >$buildUnix/$Log 2>&1"
    if ($LASTEXITCODE -ne 0) { throw "Native FFmpeg step failed; see $BuildDirectory/$Log" }
}
function Write-Evidence([string]$Name, $Value) {
    [IO.File]::WriteAllText("$BuildDirectory/$Name", ($Value | ConvertTo-Json -Depth 12) + "`n", [Text.UTF8Encoding]::new($false))
}
try {
    # Some PowerShell versions pass $null as an empty string. An empty
    # GCC_EXEC_PREFIX prevents gcc from locating cc1 relative to itself.
    foreach ($name in $saved.Keys) { Remove-Item -LiteralPath "Env:$name" -ErrorAction SilentlyContinue }
    $env:PATH = "$MsysRoot/mingw64/bin;$MsysRoot/usr/bin;" + (Join-Path $env:SystemRoot 'System32')
    $env:PKG_CONFIG_LIBDIR = (@($prefixes | ForEach-Object { "$_/lib/pkgconfig" }) + "$MsysRoot/mingw64/lib/pkgconfig") -join ';'
    $installed = @(& "$MsysRoot/usr/bin/pacman.exe" --config (Join-Path $PSScriptRoot 'fixtures/msys2-smoke/pacman.conf') -Q)
    if ($LASTEXITCODE -ne 0) { throw 'Cannot query the native build environment.' }
    $expected = @(@($toolchain.packages) + @($media.packages) | ForEach-Object { $_.name + ' ' + $_.version })
    if (@(Compare-Object ($expected | Sort-Object) ($installed | Sort-Object)).Count) { throw 'Native build packages differ from the pinned snapshot.' }
    for ($i = 0; $i -lt $prefixes.Count; $i++) {
        $selected = & "$MsysRoot/mingw64/bin/pkg-config.exe" --variable=prefix $packageNames[$i]
        if ($LASTEXITCODE -ne 0 -or $selected.Replace('\', '/') -ne $prefixes[$i]) { throw "Wrong native prefix selected: $($packageNames[$i])" }
    }
    New-Item -ItemType Directory -Path "$BuildDirectory/source", "$BuildDirectory/build" | Out-Null
    # This exact archive was audited: 10548 regular/directory entries, one root, no links or traversal.
    & (Join-Path $env:SystemRoot 'System32/tar.exe') -xf $SourceArchive -C "$BuildDirectory/source"
    if ($LASTEXITCODE -ne 0) { throw 'Pinned FFmpeg source extraction failed.' }
    $buildUnix = '/' + $BuildDirectory.Substring(0, 1).ToLowerInvariant() + $BuildDirectory.Substring(2)
    $sourceUnix = "$buildUnix/source/FFmpeg-$($features.ffmpeg_commit)"
    & $git -C "$BuildDirectory/source/FFmpeg-$($features.ffmpeg_commit)" -c core.autocrlf=false apply --no-index --unidiff-zero $policy
    if ($LASTEXITCODE) { throw 'FFmpeg codec policy patch failed.' }
    $preroll = if ($SeekOptimized) {
        & (Join-Path $PSScriptRoot 'apply-ffmpeg-preroll.ps1') `
            -SourceDirectory "$BuildDirectory/source/FFmpeg-$($features.ffmpeg_commit)" -MsysRoot $MsysRoot
    } else { $null }
    $prefix = "$BuildDirectory/prefix"
    $cflags = ($prefixes | ForEach-Object { "-I$_/include" }) -join ' '
    $ldflags = ($prefixes | ForEach-Object { "-L$_/lib" }) -join ' '
    $flags = @($features.configure_flags) + @('--target-os=mingw32', '--arch=x86_64', '--pkg-config-flags=--static',
        "--prefix=$buildUnix/prefix", "--extra-cflags='$cflags'", "--extra-ldflags='$ldflags'")
    Write-Evidence 'build-inputs.json' ([ordered]@{
        source_sha256 = (Get-FileHash -LiteralPath $SourceArchive).Hash.ToLowerInvariant()
        codec_policy_sha256 = (Get-FileHash -LiteralPath $policy).Hash.ToLowerInvariant()
        configure_flags = $flags; packages = $installed; source_prefixes = $prefixInputs
        profile = if ($SeekOptimized) { 'seek-optimized-v1' } else { 'standard' }
        preroll = $preroll
    })
    Write-Output "Configuring $($features.configure_flags.Count) native flags: $BuildDirectory/configure.log"
    Invoke-BuildCommand "cd $buildUnix/build; $sourceUnix/configure $($flags -join ' ')" 'configure.log'
    $config = Get-Content -LiteralPath "$BuildDirectory/build/config.h" -Raw -Encoding UTF8
    foreach ($flag in $features.configure_flags | Where-Object { $_ -like '--enable-*' }) {
        $macro = $flag.Substring(9).Replace('-', '_').ToUpperInvariant()
        if ($config -notmatch "(?m)^#define (CONFIG|HAVE)_$macro 1\r?$" ) { throw "Native feature was not enabled: $flag" }
    }
    foreach ($macro in @('GPL', 'NONFREE', 'GPLV3', 'LIBOPENH264', 'LIBKVAZAAR', 'LIBVVENC', 'CBS_H266', 'VVC_SEI')) {
        if ($config -notmatch "(?m)^#define CONFIG_$macro 0\r?$") { throw "Unexpected native license configuration: $macro" }
    }
    $components = Get-Content -LiteralPath "$BuildDirectory/build/config_components.h" -Raw -Encoding UTF8
    if ($components -match '(?m)^#define CONFIG_(?:.*(?:VVC|H266|KVAZAAR|X265).*|HEVC_.*ENCODER|HEVC_MUXER|HEVC_METADATA_BSF) 1\r?$' -or
        $components -notmatch '(?m)^#define CONFIG_HEVC_DECODER 1\r?$' -or
        $components -notmatch '(?m)^#define CONFIG_HEVC_D3D11VA_HWACCEL 1\r?$' -or
        $components -notmatch '(?m)^#define CONFIG_MPEGTS_MUXER 1\r?$') {
        throw 'Unexpected codec components or missing HEVC playback/MPEG-TS support.'
    }
    if ($config -notmatch '(?m)^#define HAVE_SPIRV_UNIFIED1_SPIRV_H 1\r?$') { throw 'Required SPIR-V headers were not found.' }
    $configMake = Get-Content -LiteralPath "$BuildDirectory/build/ffbuild/config.mak" -Raw -Encoding UTF8
    foreach ($entry in @(@{ key = 'CFLAGS'; first = $cflags }, @{ key = 'LDFLAGS'; first = $ldflags })) {
        if ($configMake -notmatch ('(?m)^' + $entry.key + '=[ \t]*' + [regex]::Escape($entry.first))) { throw "Native prefix order is wrong in $($entry.key)." }
    }
    if ($SeekOptimized) {
        $featureHashes = @('config.h', 'config_components.h') | ForEach-Object {
            [pscustomobject]@{ name = $_; sha256 = (Get-FileHash -LiteralPath "$BuildDirectory/build/$_").Hash }
        }
        Copy-Item -LiteralPath "$BuildDirectory/build/ffbuild/config.mak" -Destination "$BuildDirectory/config-before-static.mak"
        & (Join-Path $PSScriptRoot 'set-ffmpeg-static-link.ps1') -ConfigPath "$BuildDirectory/build/ffbuild/config.mak" `
            -MsysRoot $MsysRoot -EvidencePath "$BuildDirectory/static-link.json"
        foreach ($featureHash in $featureHashes) {
            if ((Get-FileHash -LiteralPath "$BuildDirectory/build/$($featureHash.name)").Hash -ne $featureHash.sha256) {
                throw 'Static linking changed a configured feature.'
            }
        }
    }
    Write-Output "Building native FFmpeg (8 jobs): $BuildDirectory/build.log"
    Invoke-BuildCommand "cd $buildUnix/build; make -j8" 'build.log'
    if ($ZvbiPrefix) {
        $dependencies = Get-Content -LiteralPath "$BuildDirectory/build/libavcodec/libzvbi-teletextdec.d" -Raw -Encoding UTF8
        if (-not $dependencies.Contains("$ZvbiPrefix/include/libzvbi.h") -or
            $dependencies -match 'mingw64/include/libzvbi\.h') {
            throw 'FFmpeg did not compile against the verified experimental ZVBI header.'
        }
    }
    $symbols = @(& "$MsysRoot/mingw64/bin/nm.exe" --defined-only "$BuildDirectory/build/libavcodec/avcodec-63.dll")
    if ($LASTEXITCODE -ne 0) { throw 'Cannot inspect native ARIB definitions.' }
    # mfenc.o is shared by H.264 and audio. Its unregistered HEVC encoder
    # would otherwise survive --disable-encoder even when absent from -encoders.
    if ($symbols -match '\sff_(?:hevc_\w+_encoder|MFVideoFormat_HEVC\w*|\w*(?:vvc|h266|kvazaar|x265)\w*)$') {
        throw 'Excluded codec definition in avcodec.'
    }
    foreach ($symbol in @('arib_instance_new', 'arib_decode_buffer')) {
        if (-not ($symbols | Where-Object { $_ -match ('\sT\s' + $symbol + '$') })) { throw "Missing source-built ARIB definition: $symbol" }
    }
    Write-Output "Installing into isolated developer prefix: $BuildDirectory/install.log"
    Invoke-BuildCommand "cd $buildUnix/build; make install" 'install.log'
    $libraries = @('avcodec', 'avdevice', 'avfilter', 'avformat', 'avutil', 'swresample', 'swscale')
    foreach ($library in $libraries) {
        Copy-Item -LiteralPath "$prefix/bin/$library.lib" -Destination "$prefix/lib/$library.lib"
        if ((Get-FileHash -LiteralPath "$prefix/bin/$library.lib").Hash -ne (Get-FileHash -LiteralPath "$prefix/lib/$library.lib").Hash) { throw 'MSVC import library copy mismatch.' }
    }
    $inspector = Join-Path $PSScriptRoot 'get-native-runtime-dependencies.ps1'
    # Stage the exact package list before inspection, so no duplicate ZVBI location is allowed.
    $externalDlls = if ($SeekOptimized) { @($staticProfile.external_dlls) } else { @($baseline.packages.runtime_dlls) }
    foreach ($name in $externalDlls) {
        $original = $baseline.runtime | Where-Object { $_.name -eq $name }
        $runtimeInput = "$MsysRoot/mingw64/bin/$name"
        if ($ZvbiPrefix -and $name -eq 'libzvbi-0.dll') {
            $runtimeInput = "$ZvbiPrefix/bin/$name"
            $original = $prefixInputs[-1].files | Where-Object { $_.name -eq 'bin/libzvbi-0.dll' }
        }
        if ((Get-FileHash -LiteralPath $runtimeInput).Hash -ne $original.sha256 -or (Get-Item -LiteralPath $runtimeInput).Length -ne $original.bytes) {
            throw "Native runtime input differs from recorded bytes: $name"
        }
        Copy-Item -LiteralPath $runtimeInput -Destination "$prefix/bin/$name"
        if ((Get-FileHash -LiteralPath "$prefix/bin/$name").Hash -ne $original.sha256) { throw 'Runtime DLL copy mismatch.' }
    }
    $entryPoints = @("$prefix/bin/ffmpeg.exe", "$prefix/bin/ffprobe.exe")
    if ($SeekOptimized) { $entryPoints += "$prefix/bin/ffplay.exe" }
    $graph = @(& $inspector -EntryPoints $entryPoints -SearchDirectories "$prefix/bin" -ObjdumpExecutable "$MsysRoot/mingw64/bin/objdump.exe")
    if ($SeekOptimized) {
        if ($graph.Count -ne $staticProfile.runtime_files -or
            @(Compare-Object ($staticProfile.modules.name | Sort-Object) ($graph.name | Sort-Object)).Count) {
            throw 'Static-preferred runtime closure differs from its qualified profile.'
        }
        foreach ($file in $graph) {
            $expectedModule = $staticProfile.modules | Where-Object { $_.name -eq $file.name }
            $actualImports = @($file.imports | ForEach-Object { $_.name.ToLowerInvariant() } | Sort-Object)
            if (@(Compare-Object @($expectedModule.imports | Sort-Object) $actualImports).Count) {
                throw "Static-preferred runtime import edges changed: $($file.name)"
            }
        }
    } else {
        if (@(Compare-Object ($baseline.runtime.name | Sort-Object) ($graph.name | Sort-Object)).Count) { throw 'Native runtime closure differs from the audited candidate.' }
        foreach ($file in $graph) {
            $original = $baseline.runtime | Where-Object { $_.name -eq $file.name }
            $actualImports = @($file.imports | ForEach-Object { $_.kind + ':' + $_.name } | Sort-Object)
            $expectedImports = @($original.imports | ForEach-Object { $_.kind + ':' + $_.name } | Sort-Object)
            if (@(Compare-Object $expectedImports $actualImports).Count) { throw "Native runtime import edges changed: $($file.name)" }
        }
    }
    $staged = @(& $inspector -EntryPoints $entryPoints -SearchDirectories "$prefix/bin" -ObjdumpExecutable "$MsysRoot/mingw64/bin/objdump.exe")
    if ($staged.name -match 'openh264|kvazaar|vvenc|vvdec|x265' -or $staged.imports.name -match 'openh264|kvazaar|vvenc|vvdec|x265') {
        throw 'Forbidden codec module or import.'
    }
    Write-Evidence 'runtime.json' $staged
    Write-Evidence 'COMPLETE.json' ([ordered]@{ status = 'native-build-and-developer-staging-verified'; runtime_files = $staged.Count; prefix = $prefix; distribution_approved = $false })
    Write-Output "Native FFmpeg developer prefix: $prefix"
    Write-Output 'No package update, WSL, product replacement, publication or complete distribution approval. Separate runtime/media/performance tests remain required.'
}
finally {
    foreach ($name in $saved.Keys) {
        if ($null -eq $saved[$name]) { Remove-Item -LiteralPath "Env:$name" -ErrorAction SilentlyContinue }
        else { [Environment]::SetEnvironmentVariable($name, $saved[$name], 'Process') }
    }
}
