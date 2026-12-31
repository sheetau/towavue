[CmdletBinding()]
param([Parameter(Mandatory=$true)][string]$OutputDirectory)

# Development and CI only. Use the same source and codec restrictions as the
# release without having to prepare its additional third-party source prefixes.
$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
$features = Get-Content "$root/docs/ffmpeg-native-features.json" -Encoding UTF8 -Raw | ConvertFrom-Json
$base = Get-Content "$root/docs/msys2-toolchain-inputs.json" -Encoding UTF8 -Raw | ConvertFrom-Json
$media = Get-Content "$root/docs/msys2-media-inputs.json" -Encoding UTF8 -Raw | ConvertFrom-Json
$packages = @($base.packages) + @($media.packages)
$cache = Join-Path $root 'vendor/msys2/packages-20260908'
$commit = $features.ffmpeg_commit
$archive = Join-Path $root "vendor/ffmpeg/source-$commit.tar.gz"
$patch = Join-Path $PSScriptRoot 'ffmpeg-codec-policy.patch'
if ((Get-FileHash -LiteralPath $patch).Hash -ne '306a4ec398f07a4c1535b79dbc59c0593ff986b6ad36da2b716f27129c0fc659') {
    throw 'FFmpeg codec policy patch checksum mismatch.'
}
function Get-PinnedFile($Path, $Url, $Digest) {
    if (-not (Test-Path -LiteralPath $Path)) {
        $temp = "$Path.$([guid]::NewGuid().ToString('N')).tmp"
        & curl.exe --disable -fsSL --retry 2 --max-time 180 -o $temp $Url
        if ($LASTEXITCODE -or (Get-FileHash -LiteralPath $temp).Hash -ne $Digest) { throw "Download failed or unverified: $Url" }
        Move-Item -LiteralPath $temp -Destination $Path
    }
    if ((Get-FileHash -LiteralPath $Path).Hash -ne $Digest) { throw "Checksum mismatch: $Path" }
}
if (Test-Path -LiteralPath $OutputDirectory) { throw 'Development FFmpeg destination already exists.' }
$null = New-Item -ItemType Directory -Force -Path $cache,"$root/vendor/ffmpeg"
$null = & "$PSScriptRoot/get-msys2-bootstrap.ps1" -Download
Get-PinnedFile $archive "https://codeload.github.com/FFmpeg/FFmpeg/tar.gz/$commit" '6491dae95e3cf3cdbac02933b55860e782b0c4f0a6bd8f37cef30fded259283c'
$names = 'aom binutils crt dav1d gcc gcc-libs gettext-runtime giflib gmp headers isl jbigkit lame lerc libdeflate libiconv libjpeg-turbo libogg libpng libsoxr libtiff libvorbis libvpx libwebp libwinpthread mpc mpfr nasm opus pkgconf svt-av1 tzdata windows-default-manifest winpthreads xz zimg zlib zstd'.Split(' ')
$inputs = foreach ($name in (@('diffutils','make') + @($names | ForEach-Object { "mingw-w64-x86_64-$_" }))) {
    $inputFile = @($packages | Where-Object name -eq $name)
    if ($inputFile.Count -ne 1) { throw "Unpinned build input: $name" }
    $p = $inputFile[0]
    $path = Join-Path $cache ([uri]$p.url).Segments[-1]
    Get-PinnedFile $path $p.url $p.sha256
    $path
}
$work = Join-Path ([IO.Path]::GetTempPath()) ('tvff-' + [guid]::NewGuid().ToString('N').Substring(0,10))
$null = New-Item -Path $work -ItemType Directory
$msys = "$work/msys64"
$source = "$work/FFmpeg-$commit"
$bootstrap = "$root/vendor/msys2/bootstrap-20260611/msys2-base-x86_64-20260611.sfx.exe"
Write-Host "Preparing isolated FFmpeg build in $work"
$proc = Start-Process -FilePath $bootstrap -ArgumentList "-y -o""$work""" -Wait -PassThru -WindowStyle Hidden
if ($proc.ExitCode) { throw 'MSYS2 extraction failed.' }
& "$env:SystemRoot/System32/tar.exe" -xf $archive -C $work
if ($LASTEXITCODE) { throw 'FFmpeg extraction failed.' }
& git -C $source -c core.autocrlf=false apply --no-index --unidiff-zero $patch
if ($LASTEXITCODE) { throw 'FFmpeg codec policy patch failed.' }
$preroll = & "$PSScriptRoot/apply-ffmpeg-preroll.ps1" -SourceDirectory $source
$saved = @{}
foreach ($name in @('PATH','PKG_CONFIG','PKG_CONFIG_PATH','PKG_CONFIG_LIBDIR','BASH_ENV','ENV','CC','CXX','AR','LD','NM',
        'CFLAGS','CXXFLAGS','CPPFLAGS','LDFLAGS','LIBRARY_PATH','CPATH','C_INCLUDE_PATH','CPLUS_INCLUDE_PATH',
        'GCC_EXEC_PREFIX','COMPILER_PATH','MAKEFLAGS','MFLAGS','INCLUDE','LIB')) {
    $saved[$name] = [Environment]::GetEnvironmentVariable($name, 'Process')
}
try {
    foreach ($name in $saved.Keys) { Remove-Item -LiteralPath "Env:$name" -ErrorAction SilentlyContinue }
    $env:PATH = "$msys/mingw64/bin;$msys/usr/bin;$env:SystemRoot/System32"
    foreach ($path in $inputs) {
        & "$msys/usr/bin/bsdtar.exe" -xf $path -C $msys
        if ($LASTEXITCODE) { throw "Extraction failed: $path" }
    }
    $flags = @('--target-os=mingw32','--arch=x86_64','--pkg-config-flags=--static','--disable-autodetect','--disable-doc','--disable-debug','--enable-shared','--disable-static','--disable-ffplay',
        '--enable-zlib','--enable-libvpx','--enable-libaom','--enable-libdav1d','--enable-libsvtav1','--enable-libmp3lame',
        '--enable-libwebp','--enable-libvorbis','--enable-libopus','--enable-libsoxr','--enable-libzimg',
        '--enable-d3d11va','--enable-dxva2','--enable-mediafoundation','--disable-w32threads','--enable-pthreads',
        '--disable-libopenh264','--disable-libkvazaar','--disable-libvvenc','--disable-libx265') +
        @($features.configure_flags | Where-Object { $_ -like '--disable-*=*' })
    Push-Location $source
    try {
        & "$msys/usr/bin/bash.exe" --norc --noprofile -c "set -e; export PATH=/mingw64/bin:/usr/bin; unset PKG_CONFIG_PATH PKG_CONFIG_LIBDIR; ./configure --prefix=/tvprefix $($flags -join ' ') >../configure.log 2>&1; make -j8 >../make.log 2>&1; make install >../install.log 2>&1"
        if ($LASTEXITCODE) { throw "Development build failed. See logs under $work" }
    } finally { Pop-Location }
    $prefix = "$msys/tvprefix"
    $bin = "$prefix/bin"
    $symbols = @(& "$msys/mingw64/bin/nm.exe" -g "$source/libavcodec/avcodec-63.dll")
    if ($LASTEXITCODE -or !($symbols -match '\sff_h264_mf_encoder$') -or
        $symbols -match '\sff_(?:hevc_\w+_encoder|MFVideoFormat_HEVC\w*|\w*(?:vvc|h266|kvazaar|x265)\w*)$') {
        throw 'Unexpected development codec definitions.'
    }
    [IO.File]::WriteAllText("$prefix/codec-policy.sha256",(Get-FileHash -LiteralPath $patch).Hash)
    [IO.File]::WriteAllText("$prefix/preroll.sha256",$preroll.patch_sha256)
    foreach ($lib in 'avcodec','avformat','avutil','avfilter','avdevice','swscale','swresample') {
        Copy-Item -LiteralPath "$bin/$lib.lib" -Destination "$prefix/lib"
    }
    $deps = & "$PSScriptRoot/get-native-runtime-dependencies.ps1" -EntryPoints "$bin/ffmpeg.exe","$bin/ffprobe.exe" -SearchDirectories $bin,"$msys/mingw64/bin" -ObjdumpExecutable "$msys/mingw64/bin/objdump.exe"
    foreach ($dep in $deps) {
        if (-not (Test-Path -LiteralPath "$bin/$($dep.name)")) { Copy-Item -LiteralPath $dep.path -Destination $bin }
    }
    Copy-Item -LiteralPath $prefix -Destination $OutputDirectory -Recurse
} finally {
    foreach ($name in $saved.Keys) {
        if ($null -eq $saved[$name]) { Remove-Item -LiteralPath "Env:$name" -ErrorAction SilentlyContinue }
        else { [Environment]::SetEnvironmentVariable($name, $saved[$name], 'Process') }
    }
}
# Retain failed builds for diagnostics. Remove only this invocation's scratch tree.
$resolved = (Resolve-Path -LiteralPath $work).Path
if ($resolved -eq [IO.Path]::GetFullPath($work) -and (Split-Path $resolved -Leaf) -match '^tvff-[a-f0-9]{10}$' -and
    (Split-Path $resolved -Parent) -eq (Resolve-Path -LiteralPath ([IO.Path]::GetTempPath())).Path.TrimEnd('\')) {
    Remove-Item -LiteralPath $resolved -Force -Recurse
}
