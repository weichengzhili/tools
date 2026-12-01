param(
    [switch]$Uninstall
)

$ErrorActionPreference = 'Stop'

$exe = Join-Path $PSScriptRoot 'target\release\docview-gui.exe'
$toolDir = Split-Path $exe -Parent
$extensions = @('.pdf', '.docx', '.txt', '.md')
$menuName = 'DocView'

if ($Uninstall) {
    $oldPath = [Environment]::GetEnvironmentVariable('Path', 'User')
    if ($oldPath) {
        $parts = $oldPath -split ';' | Where-Object { $_ -and $_ -ne $toolDir }
        [Environment]::SetEnvironmentVariable('Path', ($parts -join ';'), 'User')
    }

    foreach ($ext in $extensions) {
        $key = "HKCU:\Software\Classes\SystemFileAssociations\$ext\shell\$menuName"
        Remove-Item -Path $key -Recurse -Force -ErrorAction SilentlyContinue
    }

    Write-Host 'docview 已从 PATH 和右键菜单移除。重新打开终端生效。'
    exit 0
}

if (-not (Test-Path $exe)) {
    throw "未找到 $exe，请先执行：cargo build --release --manifest-path tools/docview/Cargo.toml --bin docview-gui"
}

$oldPath = [Environment]::GetEnvironmentVariable('Path', 'User')
if (-not $oldPath) {
    $oldPath = ''
}
$parts = @($toolDir) + @($oldPath -split ';' | Where-Object { $_ -and $_ -ne $toolDir })
[Environment]::SetEnvironmentVariable('Path', ($parts -join ';'), 'User')

foreach ($ext in $extensions) {
    $key = "HKCU:\Software\Classes\SystemFileAssociations\$ext\shell\$menuName"
    New-Item -Path $key -Force | Out-Null
    Set-ItemProperty -Path $key -Name '(Default)' -Value '用 docview 查看'
    Set-ItemProperty -Path $key -Name 'Icon' -Value $exe

    $commandKey = Join-Path $key 'command'
    New-Item -Path $commandKey -Force | Out-Null
    Set-ItemProperty -Path $commandKey -Name '(Default)' -Value ('"{0}" "%1"' -f $exe)
}

Write-Host '完成：'
Write-Host "  PATH 已加入: $toolDir"
Write-Host '  右键菜单: PDF / DOCX / TXT / MD -> 用 docview 查看'
Write-Host '请重新打开终端；如右键菜单未出现，重启资源管理器或重新登录。'
