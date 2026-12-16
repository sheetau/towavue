# Application licensing for current releases and retained evaluation inputs.
# Third-party licenses are selected by their own pinned inventories.
function Get-TowavueLicenseProfile([string]$ReleaseVersion) {
    if ($ReleaseVersion -and $ReleaseVersion -cnotmatch '^(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)\z') {
        throw 'Invalid application license release version.'
    }
    if ($ReleaseVersion -and [version]$ReleaseVersion -ge [version]'1.0.2') {
        $materials = @('LICENSE-APACHE','NOTICE')
        if ([version]$ReleaseVersion -ge [version]'1.1.0') { $materials += 'CODEC-PATENTS.txt' }
        return [pscustomobject]@{id='Apache-2.0';materials=$materials}
    }
    return [pscustomobject]@{id='MIT OR Apache-2.0';materials=@('LICENSE-MIT','LICENSE-APACHE')}
}

# Setup archives include this helper. Preserve verification of earlier manifests.
function Get-TowavueRuntimeCount([string]$ReleaseVersion) {
    if ($ReleaseVersion -and [version]$ReleaseVersion -ge [version]'1.1.0') { return 91 }
    return 94
}

function Assert-TowavueCodecPolicy([string]$ReleaseVersion, $Files) {
    if (-not $ReleaseVersion -or [version]$ReleaseVersion -lt [version]'1.1.0') { return }
    foreach ($file in $Files) {
        if ($file.name -match 'openh264' -or $file.imports.name -match 'openh264') {
            throw 'OpenH264 is prohibited in the runtime and its imports.'
        }
        if ($file.name -match 'kvazaar|vvenc|vvdec|x265|vvc|h266' -or $file.imports.name -match 'kvazaar|vvenc|vvdec|x265|vvc|h266') {
            throw 'HEVC encoders and VVC are prohibited in the runtime and its imports.'
        }
    }
}

function Resolve-TowavueLicenseMaterial([string]$RepositoryRoot, [string]$Name) {
    if ($Name -eq 'LICENSE-MIT') {
        return Join-Path $RepositoryRoot 'third-party/towavue-legacy/LICENSE-MIT'
    }
    return Join-Path $RepositoryRoot $Name
}

function Assert-TowavueReleaseLicense([string]$RepositoryRoot, [string]$ReleaseVersion) {
    $cargo = Get-Content -LiteralPath (Join-Path $RepositoryRoot 'Cargo.toml') -Raw -Encoding UTF8
    $declarations = [regex]::Matches($cargo, '(?m)^license\s*=\s*"([^"]+)"\s*$')
    $profile = Get-TowavueLicenseProfile $ReleaseVersion
    if ($declarations.Count -ne 1 -or $declarations[0].Groups[1].Value -cne $profile.id) {
        throw 'Application license and release version differ. Apache-2.0-only development must ship as 1.0.2 or later.'
    }
}

function Get-TowavueLicenseLinks([string]$ReleaseVersion, [hashtable]$Links) {
    $profile = Get-TowavueLicenseProfile $ReleaseVersion
    foreach ($name in $profile.materials) {
        if (-not $Links.ContainsKey($name) -or -not $Links[$name]) {
            throw "Missing application license link: $name"
        }
    }
    $apache = '<a href="' + [Net.WebUtility]::HtmlEncode($Links['LICENSE-APACHE']) + '">Apache-2.0</a>'
    if ($profile.id -eq 'Apache-2.0') {
        return $apache + ' &middot; <a href="' + [Net.WebUtility]::HtmlEncode($Links['NOTICE']) + '">NOTICE</a>'
    }
    return '<a href="' + [Net.WebUtility]::HtmlEncode($Links['LICENSE-MIT']) + '">MIT</a> OR ' + $apache
}

# Keep the project statement separate from the links to the license terms.
function Get-TowavueCodecPatentGuide([hashtable]$Links) {
    if (-not $Links.ContainsKey('CODEC-PATENTS.txt')) { return }
    $url = [Net.WebUtility]::HtmlEncode($Links['CODEC-PATENTS.txt'])
    return '<h2>Codec patents</h2><p>Our <a href="' + $url + '">codec patent position</a> is that third-party codec patents do not apply to our free distribution of towavue for Windows.</p><p>H.264 playback uses FFmpeg. H.264 export uses Windows Media Foundation. No OpenH264 module is bundled or downloaded. HEVC is playback-only. No VVC implementation is included.</p>'
}
