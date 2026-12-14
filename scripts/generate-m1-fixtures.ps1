[CmdletBinding()]
param()

$ErrorActionPreference = 'Stop'
$repositoryRoot = Split-Path -Parent $PSScriptRoot
$ffmpegRoot = & (Join-Path $PSScriptRoot 'setup-ffmpeg.ps1')
$ffmpeg = Join-Path $ffmpegRoot 'bin\ffmpeg.exe'
$ffprobe = Join-Path $ffmpegRoot 'bin\ffprobe.exe'
$outputDirectory = Join-Path $repositoryRoot 'tests\generated\m1'
$mp4 = Join-Path $outputDirectory 'h264-aac.mp4'
$mkv = Join-Path $outputDirectory 'hevc-aac.mkv'
$webm = Join-Path $outputDirectory 'vp9-opus.webm'

New-Item -ItemType Directory -Path $outputDirectory -Force | Out-Null

function New-Fixture {
    param(
        [string]$Path,
        [string]$VideoCodec,
        [string]$AudioCodec,
        [string[]]$VideoOptions
    )

    $arguments = @(
        '-hide_banner', '-loglevel', 'error', '-y',
        '-f', 'lavfi', '-i', 'testsrc2=size=160x96:rate=30:duration=2',
        '-f', 'lavfi', '-i', 'sine=frequency=440:sample_rate=48000:duration=2',
        '-map', '0:v:0', '-map', '1:a:0',
        '-c:v', $VideoCodec, '-pix_fmt', 'yuv420p'
    )
    $arguments += $VideoOptions
    $arguments += @('-c:a', $AudioCodec, '-shortest', $Path)
    & $ffmpeg $arguments
    if ($LASTEXITCODE -ne 0) {
        throw "FFmpeg failed to generate $Path."
    }
}

function Assert-Codec {
    param(
        [string]$Path,
        [string]$ExpectedVideo,
        [string]$ExpectedAudio
    )

    $videoCodec = & $ffprobe -v error -select_streams v:0 -show_entries stream=codec_name -of default=nw=1:nk=1 $Path
    $audioCodec = & $ffprobe -v error -select_streams a:0 -show_entries stream=codec_name -of default=nw=1:nk=1 $Path
    if ($videoCodec.Trim() -ne $ExpectedVideo -or $audioCodec.Trim() -ne $ExpectedAudio) {
        throw "Unexpected codecs in ${Path}: video=$videoCodec audio=$audioCodec."
    }
}

New-Fixture -Path $mp4 -VideoCodec 'h264_mf' -AudioCodec 'aac' -VideoOptions @('-b:v', '250k')
# Only the synthetic HEVC input needs encoding. Keep that tool out of every
# FFmpeg prefix, PATH and product kit. Use the pinned MSYS2 snapshot digest.
function New-HevcFixture {
    $name = 'mingw-w64-x86_64-x265-4.2-2-any.pkg.tar.zst'
    $digest = '50cbdd812725f42b7c3513b242c5140949d4f018ccf821cf651c67de86b5cc96'
    $cache = Join-Path $repositoryRoot 'vendor/msys2/packages-20260908'
    $archive = Join-Path $cache $name
    if (-not (Test-Path -LiteralPath $archive)) {
        $null = New-Item -ItemType Directory -Force -Path $cache
        $temp = Join-Path $cache ([IO.Path]::GetRandomFileName())
        & curl.exe --disable -fsSL --retry 2 --max-time 180 -o $temp "https://repo.msys2.org/mingw/mingw64/$name"
        if ($LASTEXITCODE -or (Get-FileHash -LiteralPath $temp).Hash -ne $digest) { throw 'Unverified HEVC fixture tool download.' }
        Move-Item -LiteralPath $temp -Destination $archive
    }
    if ((Get-FileHash -LiteralPath $archive).Hash -ne $digest) { throw 'HEVC fixture tool checksum mismatch.' }
    $scratch = Join-Path $repositoryRoot ('target/tmp/hevc-fixture-' + [guid]::NewGuid().ToString('N'))
    $null = New-Item -ItemType Directory -Path $scratch
    try {
        $tar = Join-Path $env:SystemRoot 'System32/tar.exe'
        if (Test-Path -LiteralPath 'C:\msys64\usr\bin\bsdtar.exe') { $tar = 'C:\msys64\usr\bin\bsdtar.exe' }
        & $tar -xf $archive -C $scratch 'mingw64/bin/x265.exe'
        if ($LASTEXITCODE) { throw 'HEVC fixture extraction requires tar with Zstandard support.' }
        $yuv = Join-Path $scratch 'frames.y4m'
        $raw = Join-Path $scratch 'frames.hevc'
        & $ffmpeg -v error -nostdin -f lavfi -i 'testsrc2=size=160x96:rate=30:duration=2' -pix_fmt yuv420p $yuv
        if ($LASTEXITCODE) { throw 'HEVC fixture pattern failed.' }
        # Raw HEVC carries no container timestamps. Avoid reordering so the
        # generated DTS/PTS are unambiguous when muxing the 60 access units.
        & "$scratch/mingw64/bin/x265.exe" --preset ultrafast --pools 2 --frame-threads 1 --bframes 0 --log-level error --bitrate 250 --y4m $yuv -o $raw
        if ($LASTEXITCODE) { throw 'HEVC fixture encoding failed.' }
        & $ffmpeg -v error -nostdin -y -r 30 -i $raw -f lavfi -i 'sine=frequency=440:sample_rate=48000:duration=2' -c:v copy -c:a aac $mkv
        if ($LASTEXITCODE) { throw 'HEVC fixture muxing failed.' }
    } finally {
        $resolved = (Resolve-Path -LiteralPath $scratch).Path
        if ($resolved -eq [IO.Path]::GetFullPath($scratch) -and (Split-Path $resolved -Parent) -eq (Resolve-Path -LiteralPath "$repositoryRoot/target/tmp").Path -and
            (Split-Path $resolved -Leaf) -match '^hevc-fixture-[a-f0-9]{32}$') {
            Remove-Item -LiteralPath $resolved -Force -Recurse
        }
    }
}
New-HevcFixture
New-Fixture -Path $webm -VideoCodec 'libvpx-vp9' -AudioCodec 'libopus' -VideoOptions @('-deadline', 'realtime', '-cpu-used', '8', '-b:v', '250k')

Assert-Codec -Path $mp4 -ExpectedVideo 'h264' -ExpectedAudio 'aac'
Assert-Codec -Path $mkv -ExpectedVideo 'hevc' -ExpectedAudio 'aac'
Assert-Codec -Path $webm -ExpectedVideo 'vp9' -ExpectedAudio 'opus'

Write-Output $outputDirectory
