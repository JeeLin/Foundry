# Foundry fsnode 一键安装（Windows）。
#
# 从当前 Hub 下载 node 二进制，校验 X-SHA256，join 后注册 user 级登录任务。
# Hub 是唯一的二进制来源；脚本不含任何 GitHub / 外部 releases fallback。
#
# 直接执行：
#   powershell -File install.ps1 -Hub http://127.0.0.1:8080 -Token <t>
# 一键管道（先定义函数，再调用，避免 iex 无法给 param 块传参）：
#   irm "$HUB/install.ps1" | iex; Install-Fsnode -Hub "$HUB" -Token "$TOKEN"

function Install-Fsnode {
  param(
    [Parameter(Mandatory = $true)][string]$Hub,
    [Parameter(Mandatory = $true)][string]$Token,
    [string]$Os = '',
    [string]$Arch = ''
  )

  $ErrorActionPreference = 'Stop'

  function Get-HubBase([string]$value) {
    $trimmed = $value.TrimEnd('/')
    if ($trimmed -match '^https?://') { return $trimmed }
    if ($trimmed -match '^ws://') { return 'http://' + $trimmed.Substring(5) }
    if ($trimmed -match '^wss://') { return 'https://' + $trimmed.Substring(6) }
    throw "fsnode-install: Hub 地址必须是 http://、https://、ws:// 或 wss://，收到：$value"
  }

  function Get-HubWebSocket([string]$base) {
    if ($base -match '^http://') { return 'ws://' + $base.Substring(7) }
    if ($base -match '^https://') { return 'wss://' + $base.Substring(8) }
    throw "fsnode-install: Hub 基址必须是 http(s)://，收到：$base"
  }

  $base = Get-HubBase $Hub
  $hubWs = Get-HubWebSocket $base

  $detectedOs = 'windows'
  $machine = [string]$env:PROCESSOR_ARCHITECTURE
  switch -Exact ($machine) {
    'AMD64' { $detectedArch = 'amd64' }
    'ARM64' { $detectedArch = 'arm64' }
    default { throw "fsnode-install: 不支持的 CPU 架构：$machine（仅 AMD64 / ARM64）" }
  }
  $targetOs = if ([string]::IsNullOrWhiteSpace($Os)) { $detectedOs } else { $Os }
  $targetArch = if ([string]::IsNullOrWhiteSpace($Arch)) { $detectedArch } else { $Arch }
  if ($targetOs -ne 'windows') {
    throw "fsnode-install: install.ps1 只支持 windows，收到 os=$targetOs"
  }
  if ($targetArch -notin @('amd64', 'arm64')) {
    throw "fsnode-install: 不支持的 arch=$targetArch（仅 amd64|arm64）"
  }
  if ($targetArch -eq 'arm64') {
    throw 'fsnode-install: 当前 Release 未提供 windows/arm64 的 fsnode 二进制，拒绝下载'
  }

  $url = "$base/api/node-binary?os=windows&arch=$targetArch"
  $tmp = Join-Path ([IO.Path]::GetTempPath()) ('fsnode-' + [guid]::NewGuid().ToString('N') + '.exe')
  try {
    $response = Invoke-WebRequest -Uri $url -UseBasicParsing -OutFile $tmp -PassThru
    $expected = $response.Headers['x-sha256']
    if (-not $expected) {
      throw 'fsnode-install: Hub 响应缺少 X-SHA256 头，拒绝执行未校验的二进制'
    }
    if ($expected -is [array]) { $expected = $expected[0] }
    $expected = ([string]$expected -replace '\s', '').ToLowerInvariant()
    if ($expected -notmatch '^[0-9a-f]{64}$') {
      throw "fsnode-install: Hub 返回的 X-SHA256 不是 64 位十六进制摘要：$expected"
    }
    $actual = (Get-FileHash -Algorithm SHA256 -Path $tmp).Hash.ToLowerInvariant()
    if ($actual -ne $expected) {
      throw "fsnode-install: SHA256 校验失败：期望 $expected，实际 $actual；已删除临时文件"
    }

    $homeDir = if ($env:FSNODE_HOME) { $env:FSNODE_HOME } else { Join-Path $env:USERPROFILE '.fsnode\bin' }
    New-Item -ItemType Directory -Force -Path $homeDir | Out-Null
    $bin = Join-Path $homeDir 'fsnode.exe'
    Move-Item -Force -Path $tmp -Destination $bin

    & $bin join --hub $hubWs --token $Token
    if ($LASTEXITCODE -ne 0) {
      throw 'fsnode-install: fsnode join 失败；请确认 Hub 可达且 token 未被使用'
    }

    # /sc onlogon 是 user 级计划任务，不需要管理员权限；绝对路径指向刚下载的二进制。
    & schtasks /create /sc onlogon /tn fsnode /tr "`"$bin`"" /f
    if ($LASTEXITCODE -ne 0) {
      throw 'fsnode-install: 注册 fsnode 登录任务失败'
    }
    Write-Output "fsnode 已安装：$bin（已接入并注册 user 级登录任务）"
  } catch {
    if (Test-Path -LiteralPath $tmp) {
      Remove-Item -LiteralPath $tmp -Force
    }
    throw
  }
}

# 直接以 -File 执行时，$args 由 PowerShell 按名字填充；管道 iex 时只定义函数。
if ($PSCommandPath) {
  $named = @{}
  for ($i = 0; $i -lt $args.Count; $i++) {
    $arg = [string]$args[$i]
    if ($arg -notin @('-Hub', '-Token', '-Os', '-Arch')) {
      throw "fsnode-install: 未知参数：$arg"
    }
    if ($i + 1 -ge $args.Count) {
      throw "fsnode-install: $arg 缺少参数值"
    }
    $i++
    $named[$arg.Substring(1)] = [string]$args[$i]
  }
  if (-not $named.ContainsKey('Hub') -or -not $named.ContainsKey('Token')) {
    throw 'fsnode-install: 缺少必填参数 -Hub 或 -Token'
  }
  Install-Fsnode -Hub $named['Hub'] -Token $named['Token'] -Os $named['Os'] -Arch $named['Arch']
}
