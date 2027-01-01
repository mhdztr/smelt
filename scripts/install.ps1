$ErrorActionPreference = "Stop"

$Repo = "mhdztr/smelt"
$Version = if ($env:SMELT_VERSION) { $env:SMELT_VERSION } else { "latest" }
$InstallDir = if ($env:SMELT_INSTALL_DIR) { $env:SMELT_INSTALL_DIR } else { Join-Path $env:LOCALAPPDATA "smelt\bin" }
$Archive = "smelt-x86_64-pc-windows-msvc.zip"

if ($Version -eq "latest") {
    $BaseUrl = "https://github.com/$Repo/releases/latest/download"
} else {
    $BaseUrl = "https://github.com/$Repo/releases/download/$Version"
}

$TmpDir = Join-Path ([System.IO.Path]::GetTempPath()) ("smelt-install-" + [System.Guid]::NewGuid().ToString("N"))
New-Item -ItemType Directory -Force -Path $TmpDir | Out-Null

try {
    $ArchivePath = Join-Path $TmpDir $Archive
    $SumsPath = Join-Path $TmpDir "checksums.sha256"

    Write-Host "Downloading $Archive ($Version)..."
    Invoke-WebRequest -Uri "$BaseUrl/$Archive" -OutFile $ArchivePath -UseBasicParsing
    Invoke-WebRequest -Uri "$BaseUrl/checksums.sha256" -OutFile $SumsPath -UseBasicParsing

    $Expected = $null
    foreach ($Line in Get-Content $SumsPath) {
        $Parts = $Line.Trim() -split '\s+'
        if ($Parts.Length -ge 2) {
            $Name = $Parts[1].TrimStart('.','/','\')
            if ($Name -eq $Archive) {
                $Expected = $Parts[0].ToLowerInvariant()
                break
            }
        }
    }
    if (-not $Expected) {
        throw "Checksum entry missing for $Archive"
    }

    $Actual = (Get-FileHash -Path $ArchivePath -Algorithm SHA256).Hash.ToLowerInvariant()
    if ($Actual -ne $Expected) {
        throw "Checksum mismatch for $Archive (expected $Expected, got $Actual)"
    }

    $ExtractDir = Join-Path $TmpDir "extract"
    Expand-Archive -Path $ArchivePath -DestinationPath $ExtractDir -Force

    New-Item -ItemType Directory -Force -Path $InstallDir | Out-Null
    Copy-Item -Path (Join-Path $ExtractDir "smelt.exe") -Destination (Join-Path $InstallDir "smelt.exe") -Force

    $UserPath = [Environment]::GetEnvironmentVariable("Path", "User")
    $PathParts = if ($UserPath) { $UserPath.Split(';') | Where-Object { $_ -ne "" } } else { @() }
    $AlreadyInPath = $PathParts | Where-Object { $_.TrimEnd('\') -ieq $InstallDir.TrimEnd('\') }
    if (-not $AlreadyInPath) {
        $NewPath = if ($UserPath -and -not $UserPath.EndsWith(';')) { "$UserPath;$InstallDir" } else { "$UserPath$InstallDir" }
        [Environment]::SetEnvironmentVariable("Path", $NewPath, "User")
        $env:Path = "$env:Path;$InstallDir"
        Write-Host "Added $InstallDir to your User PATH (restart open terminals to pick it up)."
    }

    $BinPath = Join-Path $InstallDir "smelt.exe"
    $Ver = & $BinPath --version
    Write-Host "Installed $Ver to $BinPath"
} finally {
    Remove-Item -Path $TmpDir -Recurse -Force -ErrorAction SilentlyContinue
}
