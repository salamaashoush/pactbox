# PactBox one-shot Windows PowerShell installer (https://salamaashoush.github.io/pactbox/)
#
# Usage:
#   irm https://salamaashoush.github.io/pactbox/install.ps1 | iex
#
# Non-interactive / customized:
#   $env:PACTUP_YES = "1"; irm https://salamaashoush.github.io/pactbox/install.ps1 | iex
#   & ([scriptblock]::Create((irm https://salamaashoush.github.io/pactbox/install.ps1))) -Yes -Profile minimal

[CmdletBinding()]
param(
  [switch]$Yes,
  [string]$Profile = "",
  [string]$Tools = "",
  [string]$Version = "",
  [switch]$NoModifyPath,
  [switch]$NoUseOnCd
)

$ErrorActionPreference = "Stop"
[Net.ServicePointManager]::SecurityProtocol = [Net.SecurityProtocolType]::Tls12

function Resolve-Target {
  if ($env:PACTUP_TARGET) {
    return $env:PACTUP_TARGET
  }
  $arch = [System.Runtime.InteropServices.RuntimeInformation]::OSArchitecture.ToString()
  if ($arch -ne "X64") {
    throw "Unsupported Windows architecture '$arch'. Prebuilt Windows binaries currently target x86_64-pc-windows-msvc."
  }
  return "x86_64-pc-windows-msvc"
}

function Resolve-Tag([string]$Repo, [string]$Requested) {
  if ($Requested -and $Requested -ne "latest") {
    if ($Requested.StartsWith("v")) { return $Requested }
    return "v$Requested"
  }
  $latestUrl = "https://github.com/$Repo/releases/latest"
  $resp = Invoke-WebRequest -Uri $latestUrl -MaximumRedirection 5 -UseBasicParsing -Headers @{ "User-Agent" = "pactbox-install" }
  $finalUrl = $resp.BaseResponse.ResponseUri.AbsoluteUri
  if (-not $finalUrl) {
    $finalUrl = $resp.BaseResponse.RequestMessage.RequestUri.AbsoluteUri
  }
  if ($finalUrl -match "/releases/tag/([^/?#]+)$") {
    return $Matches[1]
  }
  throw "Could not determine latest release tag for $Repo (no published release found?)."
}

function Verify-Checksum([string]$SumsPath, [string]$AssetName, [string]$ArchivePath) {
  $expected = $null
  foreach ($line in Get-Content -Path $SumsPath) {
    $trimmed = $line.Trim()
    if (-not $trimmed -or $trimmed.StartsWith("#")) { continue }
    $parts = $trimmed -split '\s+', 2
    if ($parts.Length -lt 2) { continue }
    $fname = $parts[1].Trim().TrimStart('*')
    if ($fname.StartsWith("./")) { $fname = $fname.Substring(2) }
    if ($fname -eq $AssetName) {
      $expected = $parts[0].ToLowerInvariant()
      break
    }
  }
  if (-not $expected) {
    throw "SHA256SUMS does not contain an entry for $AssetName."
  }
  $actual = (Get-FileHash -Path $ArchivePath -Algorithm SHA256).Hash.ToLowerInvariant()
  if ($actual -ne $expected) {
    throw "SHA-256 mismatch for ${AssetName}: expected $expected, got $actual."
  }
}

$repo = if ($env:PACTUP_REPO) { $env:PACTUP_REPO } else { "salamaashoush/pactbox" }
$reqVersion = if ($Version) { $Version } elseif ($env:PACTUP_VERSION) { $env:PACTUP_VERSION } else { "latest" }
$target = Resolve-Target
$tag = Resolve-Tag -Repo $repo -Requested $reqVersion
$asset = "pactup-$target.zip"
$baseUrl = "https://github.com/$repo/releases/download/$tag"

$tmpDir = Join-Path ([System.IO.Path]::GetTempPath()) ("pactbox-install-" + [System.Guid]::NewGuid().ToString("N"))
New-Item -ItemType Directory -Force -Path $tmpDir | Out-Null

try {
  Write-Host "pactbox-install: Downloading pactup $tag ($target)..."
  $sumsPath = Join-Path $tmpDir "SHA256SUMS"
  $archivePath = Join-Path $tmpDir $asset
  Invoke-WebRequest -Uri "$baseUrl/SHA256SUMS" -OutFile $sumsPath -UseBasicParsing -Headers @{ "User-Agent" = "pactbox-install" }
  Invoke-WebRequest -Uri "$baseUrl/$asset" -OutFile $archivePath -UseBasicParsing -Headers @{ "User-Agent" = "pactbox-install" }

  Write-Host "pactbox-install: Verifying SHA-256 checksum..."
  Verify-Checksum -SumsPath $sumsPath -AssetName $asset -ArchivePath $archivePath

  $extractDir = Join-Path $tmpDir "extract"
  Expand-Archive -LiteralPath $archivePath -DestinationPath $extractDir -Force
  $pactupExe = Join-Path $extractDir "pactup.exe"
  if (-not (Test-Path $pactupExe)) {
    throw "Archive $asset did not contain expected pactup.exe binary."
  }

  $initArgs = @("init")
  if ($Yes -or $env:PACTUP_YES -eq "1") { $initArgs += "-y" }
  if ($Profile) { $initArgs += @("--profile", $Profile) } elseif ($env:PACTUP_PROFILE) { $initArgs += @("--profile", $env:PACTUP_PROFILE) }
  if ($Tools) { $initArgs += @("--tools", $Tools) } elseif ($env:PACTUP_TOOLS) { $initArgs += @("--tools", $env:PACTUP_TOOLS) }
  if ($reqVersion -and $reqVersion -ne "latest") { $initArgs += @("--version", $reqVersion) }
  if ($NoModifyPath) { $initArgs += "--no-modify-path" }
  if ($NoUseOnCd) { $initArgs += "--no-use-on-cd" }

  & $pactupExe @initArgs
  if ($LASTEXITCODE -ne 0) {
    exit $LASTEXITCODE
  }
} finally {
  Remove-Item -Recurse -Force -ErrorAction SilentlyContinue $tmpDir
}
