# Foundry fdnode 一键卸载（Windows）。镜像 install.ps1 的落点清单逐项清理：
#   登录任务 fdnode（schtasks /tn fdnode）
#   默认根 $env:USERPROFILE\.fdnode 下的 fdnode.exe、device.key、hub.json 等全部；
#   FDNODE_HOME 是 bin 目录（与 install.ps1 一致），其父目录即根目录
# 本地卸载只清本机文件，不删 Hub 设备记录。脚本不联网、不调用 Hub。

function Uninstall-Fdnode {
  param(
    [string]$HomeDir = ''
  )

  $ErrorActionPreference = 'Stop'

  $root = if (-not [string]::IsNullOrWhiteSpace($HomeDir)) {
    $HomeDir
  } elseif ($env:FDNODE_HOME) {
    # FDNODE_HOME 是 bin 目录（与 install.ps1 一致），根目录为其父目录。
    Split-Path -Parent $env:FDNODE_HOME
  } else {
    Join-Path $env:USERPROFILE '.fdnode'
  }

  # 安全守卫：拒绝盘符根、用户目录本身与空路径，防止递归删除扩散到系统目录。
  $resolved = [IO.Path]::GetFullPath($root)
  $rootDir = [IO.Path]::GetPathRoot($resolved)
  if ([string]::IsNullOrWhiteSpace($resolved) -or $resolved.TrimEnd('\\') -eq $rootDir.TrimEnd('\\')) {
    throw "fdnode-uninstall: 拒绝卸载：不允许把盘符根目录作为 fdnode 根目录：$root"
  }
  $userDir = if ($env:USERPROFILE) { [IO.Path]::GetFullPath($env:USERPROFILE).TrimEnd('\\') } else { '' }
  $resolvedTrimmed = $resolved.TrimEnd('\\')
  if ($userDir -ne '' -and $resolvedTrimmed -ieq $userDir) {
    throw "fdnode-uninstall: 拒绝卸载：不允许把用户目录本身作为 fdnode 根目录：$root"
  }
  $root = $resolved

  # 先删登录任务（不存在时 /delete 返回非零是正常清理路径），再删文件，
  # 避免任务下次登录又拉起已删的二进制报错。
  & schtasks /delete /tn fdnode /f 2>$null | Out-Null
  if (Test-Path -LiteralPath $root) {
    Remove-Item -LiteralPath $root -Recurse -Force
  }
  Write-Output "fdnode 已卸载：$root（Hub 设备记录未删除，如需清理请在页面上处理）"
}

# 直接以 -File 执行时，$args 由 PowerShell 按名字填充；管道 iex 时只定义函数。
if ($PSCommandPath) {
  $named = @{}
  for ($i = 0; $i -lt $args.Count; $i++) {
    $arg = [string]$args[$i]
    if ($arg -notin @('-HomeDir')) {
      throw "fdnode-uninstall: 未知参数：$arg"
    }
    if ($i + 1 -ge $args.Count) {
      throw "fdnode-uninstall: $arg 缺少参数值"
    }
    $i++
    $named[$arg.Substring(1)] = [string]$args[$i]
  }
  Uninstall-Fdnode -HomeDir $named['HomeDir']
}
