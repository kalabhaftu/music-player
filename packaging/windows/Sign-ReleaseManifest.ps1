param(
    [Parameter(Mandatory = $true)]
    [string] $ArtifactDirectory,

    [Parameter(Mandatory = $true)]
    [string] $Version,

    [Parameter(Mandatory = $true)]
    [string] $PfxPath,

    [Parameter(Mandatory = $true)]
    [string] $Password
)

$ErrorActionPreference = 'Stop'

if ($Version -notmatch '^\d+\.\d+\.\d+(-preview\.\d+)?$') {
    throw 'Version must use MAJOR.MINOR.PATCH or MAJOR.MINOR.PATCH-preview.N.'
}

$artifactRoot = (Resolve-Path -LiteralPath $ArtifactDirectory).Path
$manifestName = "MusicPlayer-$Version-SHA256SUMS.txt"
$manifestPath = Join-Path $artifactRoot $manifestName
$signaturePath = "$manifestPath.p7s"

$candidateAssetNames = @(
    "MusicPlayer-$Version-x64-portable.zip",
    'MusicPlayer-Portable-win-x64.zip',
    'MusicPlayer-Setup-x64.exe'
)

$assetNames = @()
foreach ($assetName in $candidateAssetNames) {
    $assetPath = Join-Path $artifactRoot $assetName
    if (Test-Path -LiteralPath $assetPath -PathType Leaf) {
        $assetNames += $assetName
    }
}

if ($assetNames.Count -eq 0) {
    throw "No release assets found in $artifactRoot to sign."
}

$sortedAssetNames = $assetNames | Sort-Object -CaseSensitive
$manifestLines = foreach ($assetName in $sortedAssetNames) {
    $assetPath = Join-Path $artifactRoot $assetName
    $hash = (Get-FileHash -LiteralPath $assetPath -Algorithm SHA256).Hash.ToLowerInvariant()
    "$hash  $assetName"
}
[IO.File]::WriteAllText(
    $manifestPath,
    ($manifestLines -join "`n") + "`n",
    [Text.UTF8Encoding]::new($false)
)

Add-Type -AssemblyName System.Security.Cryptography.Pkcs
$certificate = $null
try {
    $certificate = [System.Security.Cryptography.X509Certificates.X509Certificate2]::new(
        (Resolve-Path -LiteralPath $PfxPath).Path,
        $Password,
        [System.Security.Cryptography.X509Certificates.X509KeyStorageFlags]::EphemeralKeySet
    )
    if (-not $certificate.HasPrivateKey) { throw 'Signing certificate has no private key.' }
    if ($certificate.Subject -ne 'CN=Kalabhaftu') { throw 'Signing certificate subject does not match CN=Kalabhaftu.' }

    $content = [System.Security.Cryptography.Pkcs.ContentInfo]::new([IO.File]::ReadAllBytes($manifestPath))
    $signedManifest = [System.Security.Cryptography.Pkcs.SignedCms]::new($content, $true)
    $signer = [System.Security.Cryptography.Pkcs.CmsSigner]::new(
        [System.Security.Cryptography.Pkcs.SubjectIdentifierType]::IssuerAndSerialNumber,
        $certificate
    )
    $signer.IncludeOption = [System.Security.Cryptography.X509Certificates.X509IncludeOption]::EndCertOnly
    $signer.DigestAlgorithm = [System.Security.Cryptography.Oid]::new('2.16.840.1.101.3.4.2.1')
    $signedManifest.ComputeSignature($signer)
    [IO.File]::WriteAllBytes($signaturePath, $signedManifest.Encode())

    $verifiedCms = [System.Security.Cryptography.Pkcs.SignedCms]::new($content, $true)
    $verifiedCms.Decode([IO.File]::ReadAllBytes($signaturePath))
    if ($verifiedCms.SignerInfos.Count -ne 1) { throw 'Release manifest must have exactly one signer.' }
    $verifiedCms.CheckSignature($true)
} finally {
    if ($null -ne $certificate) { $certificate.Dispose() }
}

Write-Host "Created detached CMS signature: $signaturePath"
