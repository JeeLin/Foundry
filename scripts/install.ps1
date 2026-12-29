# Install fdnode on Windows from the current Foundry Hub.
# Downloads the Windows node binary for this Hub, verifies its SHA256,
# installs it into PATH, and optionally registers a logon scheduled task.
# Subsequent upgrades are performed by fdnode itself against the Hub version.
#
#   iwr -useb http://<hub>:8080/install.ps1 | iex
#   $env:FDHUB_URL="http://<hub>:8080"; $env:FDJOIN_TOKEN="..."; iwr -useb http://<hub>:8080/install.ps1 | iex
#
# Overridable: FDHUB_URL (required), FDJOIN_TOKEN, FDNODE_NAME, FDNODE_DATA_DIR,
#              FDNODE_WORK_DIR, FDNODE_SERVICE=auto|scheduled|none,
#              FOUNDRY_INSTALL_DIR (defaults to %LOCALAPPDATA%\Foundry\bin).
$ErrorActionPreference = 'Stop'

$base = $env:FDHUB_URL
if ([string]::IsNullOrWhiteSpace($base)) {
    throw 'fdnode: FDHUB_URL is required (e.g. FDHUB_URL=http://127.0.0.1:8080)'
}
$base = $base.TrimEnd('/')

$arch = $env:PROCESSOR_ARCHITECTURE
if ([string]::IsNullOrWhiteSpace($arch)) { $arch = 'AMD64' }
if ($arch -notin @('AMD64', 'x86_64')) {
    throw "fdnode: unsupported Windows architecture $arch; only amd64 is published"
}

$installDir = $env:FOUNDRY_INSTALL_DIR
if ([string]::IsNullOrWhiteSpace($installDir)) {
    if ([string]::IsNullOrWhiteSpace($env:LOCALAPPDATA)) {
        throw 'fdnode: LOCALAPPDATA is unset; set FOUNDRY_INSTALL_DIR'
    }
    $installDir = Join-Path $env:LOCALAPPDATA 'Foundry\bin'
}
$target = Join-Path $installDir 'fdnode.exe'
$dataDir = $env:FDNODE_DATA_DIR
if ([string]::IsNullOrWhiteSpace($dataDir)) {
    if ([string]::IsNullOrWhiteSpace($env:LOCALAPPDATA)) {
        throw 'fdnode: LOCALAPPDATA is unset; set FDNODE_DATA_DIR'
    }
    $dataDir = Join-Path $env:LOCALAPPDATA 'Foundry\node'
}

$tmp = Join-Path ([System.IO.Path]::GetTempPath()) ("fdnode-install-" + [System.Guid]::NewGuid().ToString('N'))
New-Item -ItemType Directory -Path $tmp -Force | Out-Null
try {
    if ($PSVersionTable.PSVersion.Major -lt 6) {
        [Net.ServicePointManager]::SecurityProtocol = [Net.SecurityProtocolType]::Tls12
    }
    $binaryUrl = "$base/api/node-binary?platform=windows&arch=amd64"
    $checksumUrl = "$base/api/node-binary.sha256?platform=windows&arch=amd64"
    $download = Join-Path $tmp 'fdnode.exe'
    $checksumFile = Join-Path $tmp 'node-binary.sha256'
    Invoke-WebRequest -UseBasicParsing -Uri $binaryUrl -OutFile $download
    Invoke-WebRequest -UseBasicParsing -Uri $checksumUrl -OutFile $checksumFile

    $expected = ((Get-Content -Raw -Path $checksumFile).Trim() -split '\s+')[0]
    if ([string]::IsNullOrWhiteSpace($expected)) {
        throw 'fdnode: empty checksum from Hub'
    }
    $actual = (Get-FileHash -Algorithm SHA256 -Path $download).Hash.ToLowerInvariant()
    if ($actual -ne $expected.ToLowerInvariant()) {
        throw 'fdnode: checksum mismatch for the Hub-provided binary'
    }

    New-Item -ItemType Directory -Path $installDir -Force | Out-Null
    $staged = Join-Path $installDir ('.fdnode.new.' + [System.Guid]::NewGuid().ToString('N') + '.exe')
    Copy-Item -Path $download -Destination $staged -Force
    try {
        Move-Item -Path $staged -Destination $target -Force
    } catch {
        Remove-Item -Path $staged -Force -ErrorAction SilentlyContinue
        throw "fdnode: cannot replace $target (stop any running fdnode and retry): $_"
    }
} finally {
    Remove-Item -Path $tmp -Recurse -Force -ErrorAction SilentlyContinue
}

& $target --version
if ($LASTEXITCODE -ne 0) {
    throw "fdnode: $target --version failed with exit code $LASTEXITCODE"
}
Write-Host "fdnode installed to $target"

$userPath = [Environment]::GetEnvironmentVariable('Path', 'User')
$pathEntries = @()
if (-not [string]::IsNullOrWhiteSpace($userPath)) {
    $pathEntries = $userPath.Split(';') | Where-Object { $_ -ne '' }
}
if ($pathEntries -notcontains $installDir) {
    $nextPath = (@($pathEntries) + @($installDir)) -join ';'
    [Environment]::SetEnvironmentVariable('Path', $nextPath, 'User')
    Write-Host "note: added $installDir to your user PATH; open a new terminal to use fdnode directly"
}

$serviceMode = $env:FDNODE_SERVICE
if ([string]::IsNullOrWhiteSpace($serviceMode)) { $serviceMode = 'auto' }
if ($serviceMode -notin @('auto', 'scheduled', 'none')) {
    throw "fdnode: FDNODE_SERVICE must be auto, scheduled or none (got '$serviceMode')"
}
if ($serviceMode -eq 'auto') { $serviceMode = 'scheduled' }

$keyPath = Join-Path $dataDir 'node.key'
$hasToken = -not [string]::IsNullOrWhiteSpace($env:FDJOIN_TOKEN)
if ($serviceMode -ne 'none' -and -not $hasToken -and -not (Test-Path -Path $keyPath)) {
    Write-Host 'fdnode: FDJOIN_TOKEN not set; skipping scheduled task registration'
    $serviceMode = 'none'
}

$serviceInstalled = $false
if ($serviceMode -eq 'scheduled') {
    New-Item -ItemType Directory -Path $dataDir -Force | Out-Null
    $launcher = Join-Path $dataDir 'fdnode-launch.cmd'
    $nodeName = $env:FDNODE_NAME
    if ([string]::IsNullOrWhiteSpace($nodeName)) { $nodeName = $env:COMPUTERNAME }
    $lines = @(
        '@echo off',
        "set `"FDHUB_URL=$base`"",
        "set `"FDNODE_NAME=$nodeName`"",
        "set `"FDNODE_DATA_DIR=$dataDir`""
    )
    if ($hasToken) {
        $lines += "set `"FDJOIN_TOKEN=$($env:FDJOIN_TOKEN)`""
    }
    if (-not [string]::IsNullOrWhiteSpace($env:FDNODE_WORK_DIR)) {
        $lines += "set `"FDNODE_WORK_DIR=$($env:FDNODE_WORK_DIR)`""
    }
    $lines += "`"$target`""
    Set-Content -Path $launcher -Value $lines -Encoding ASCII

    $taskName = 'FoundryNode'
    try {
        $existing = Get-ScheduledTask -TaskName $taskName -ErrorAction SilentlyContinue
        if ($null -ne $existing) {
            Stop-ScheduledTask -TaskName $taskName -ErrorAction SilentlyContinue
        }
        $action = New-ScheduledTaskAction -Execute $env:ComSpec -Argument "/c `"$launcher`""
        $trigger = New-ScheduledTaskTrigger -AtLogOn
        $settings = New-ScheduledTaskSettingsSet -RestartCount 3 -RestartInterval (New-TimeSpan -Seconds 30) -ExecutionTimeLimit (New-TimeSpan -Days 0)
        Register-ScheduledTask -TaskName $taskName -Action $action -Trigger $trigger -Settings $settings -Force | Out-Null
        Start-ScheduledTask -TaskName $taskName
        $serviceInstalled = $true
        Write-Host "fdnode scheduled task installed and started (task: $taskName)"
    } catch {
        Write-Warning "fdnode: wrote $launcher but could not register the scheduled task: $_"
        Write-Host "start it manually: `"$launcher`""
    }
}

if ($serviceInstalled) {
    Write-Host 'the scheduled task keeps running; fdnode upgrades itself when the Hub has a new version'
} else {
    Write-Host "start it with: `$env:FDHUB_URL='$base'; `$env:FDJOIN_TOKEN='...'; `$env:FDNODE_DATA_DIR='$dataDir'; & '$target'"
}
