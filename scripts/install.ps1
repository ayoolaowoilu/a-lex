$ErrorActionPreference = "Stop"

$asset = "alex-windows-x86_64.exe"
$repo = "ayoolaowoilu/a-lex"
$releaseUrl = "https://github.com/$repo/releases/latest/download"
$tempDir = Join-Path ([System.IO.Path]::GetTempPath()) ("alex-install-" + [guid]::NewGuid().ToString("N"))

New-Item -ItemType Directory -Path $tempDir | Out-Null

try {
    $binaryPath = Join-Path $tempDir $asset
    $checksumsPath = Join-Path $tempDir "SHA256SUMS.txt"
    Invoke-WebRequest -Uri "$releaseUrl/$asset" -OutFile $binaryPath
    Invoke-WebRequest -Uri "$releaseUrl/SHA256SUMS.txt" -OutFile $checksumsPath

    $checksumPattern = "^([0-9a-fA-F]{64})\s+\*?$([regex]::Escape($asset))$"
    $checksumLine = Select-String -Path $checksumsPath -Pattern $checksumPattern | Select-Object -First 1
    if (-not $checksumLine) {
        throw "No checksum found for release asset $asset."
    }

    $expected = $checksumLine.Matches[0].Groups[1].Value.ToLowerInvariant()
    $actual = (Get-FileHash -Path $binaryPath -Algorithm SHA256).Hash.ToLowerInvariant()
    if ($actual -ne $expected) {
        throw "A-LEX download checksum verification failed."
    }

    $installDir = Join-Path $env:LOCALAPPDATA "Programs\A-LEX"
    New-Item -ItemType Directory -Force -Path $installDir | Out-Null
    $destination = Join-Path $installDir "alex.exe"
    Move-Item -Path $binaryPath -Destination $destination -Force

    $userPath = [Environment]::GetEnvironmentVariable("Path", "User")
    $pathEntries = @($userPath -split ";" | Where-Object { $_ })
    if (-not ($pathEntries | Where-Object { $_.TrimEnd("\") -ieq $installDir.TrimEnd("\") })) {
        $newUserPath = (@($pathEntries) + $installDir) -join ";"
        [Environment]::SetEnvironmentVariable("Path", $newUserPath, "User")
    }
    if (($env:Path -split ";" | Where-Object { $_.TrimEnd("\") -ieq $installDir.TrimEnd("\") }).Count -eq 0) {
        $env:Path = "$installDir;$env:Path"
    }

    Write-Host "Installed A-LEX CLI to $destination"
    & $destination --version
    Write-Host "Open a new terminal to use the 'alex' command."
}
finally {
    Remove-Item -LiteralPath $tempDir -Recurse -Force -ErrorAction SilentlyContinue
}
