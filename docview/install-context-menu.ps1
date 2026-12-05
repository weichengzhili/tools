param(
    [switch]$Uninstall
)

$ErrorActionPreference = 'Stop'

$exe = Join-Path $PSScriptRoot 'target\release\docview-gui.exe'
$toolDir = Split-Path $exe -Parent
$extensions = @('.pdf', '.docx', '.txt', '.md')
$menuName = 'DocView'
$desktopShortcut = Join-Path ([Environment]::GetFolderPath('Desktop')) 'docview.lnk'

function Get-ProgId {
    param([string]$Extension)
    $name = $Extension.TrimStart('.').ToUpperInvariant()
    return ('DocView.' + $name)
}

function Get-OpenCommand {
    $quoted = '"' + $exe + '"'
    return ($quoted + ' "%1"')
}

if ($Uninstall) {
    $oldPath = [Environment]::GetEnvironmentVariable('Path', 'User')
    if ($oldPath) {
        $parts = @($oldPath -split ';' | Where-Object { $_ -and $_ -ne $toolDir })
        $newPath = [string]::Join(';', $parts)
        [Environment]::SetEnvironmentVariable('Path', $newPath, 'User')
    }

    foreach ($ext in $extensions) {
        $progId = Get-ProgId -Extension $ext
        $menuKey = "HKCU:\Software\Classes\SystemFileAssociations\$ext\shell\$menuName"
        $openKey = "HKCU:\Software\Classes\SystemFileAssociations\$ext\shell\Open"
        $classKey = "HKCU:\Software\Classes\$ext"
        $progKey = "HKCU:\Software\Classes\$progId"

        Remove-Item -Path $menuKey -Recurse -Force -ErrorAction SilentlyContinue
        Remove-Item -Path $progKey -Recurse -Force -ErrorAction SilentlyContinue

        if (Test-Path $openKey) {
            $commandKey = Join-Path $openKey 'command'
            $openCommand = (Get-ItemProperty -Path $commandKey -ErrorAction SilentlyContinue).'(Default)'
            if ($openCommand -and $openCommand -like '*docview-gui.exe*') {
                Remove-Item -Path $openKey -Recurse -Force -ErrorAction SilentlyContinue
            }
        }

        if (Test-Path $classKey) {
            $classValue = (Get-ItemProperty -Path $classKey -ErrorAction SilentlyContinue).'(Default)'
            if ($classValue -eq $progId) {
                Remove-ItemProperty -Path $classKey -Name '(Default)' -ErrorAction SilentlyContinue
            }
        }
    }

    Remove-Item -Path $desktopShortcut -Force -ErrorAction SilentlyContinue
    Write-Host 'docview removed from PATH, file associations, context menu and desktop shortcut.'
    exit 0
}

if (-not (Test-Path $exe)) {
    $message = 'Cannot find ' + $exe
    throw $message
}

$oldPath = [Environment]::GetEnvironmentVariable('Path', 'User')
if (-not $oldPath) {
    $oldPath = ''
}
$parts = @($toolDir) + @($oldPath -split ';' | Where-Object { $_ -and $_ -ne $toolDir })
$newPath = [string]::Join(';', $parts)
[Environment]::SetEnvironmentVariable('Path', $newPath, 'User')

$command = Get-OpenCommand
foreach ($ext in $extensions) {
    $progId = Get-ProgId -Extension $ext
    $progKey = "HKCU:\Software\Classes\$progId"
    $progCommandKey = Join-Path $progKey 'shell\Open\command'
    $classKey = "HKCU:\Software\Classes\$ext"
    $menuKey = "HKCU:\Software\Classes\SystemFileAssociations\$ext\shell\$menuName"
    $menuCommandKey = Join-Path $menuKey 'command'
    $openKey = "HKCU:\Software\Classes\SystemFileAssociations\$ext\shell\Open"
    $openCommandKey = Join-Path $openKey 'command'

    New-Item -Path $progKey -Force | Out-Null
    Set-ItemProperty -Path $progKey -Name '(Default)' -Value 'docview document'
    Set-ItemProperty -Path $progKey -Name 'Icon' -Value $exe

    New-Item -Path $progCommandKey -Force | Out-Null
    Set-ItemProperty -Path $progCommandKey -Name '(Default)' -Value $command

    New-Item -Path $classKey -Force | Out-Null
    Set-ItemProperty -Path $classKey -Name '(Default)' -Value $progId

    New-Item -Path $menuKey -Force | Out-Null
    Set-ItemProperty -Path $menuKey -Name '(Default)' -Value 'Open with docview'
    Set-ItemProperty -Path $menuKey -Name 'Icon' -Value $exe

    New-Item -Path $menuCommandKey -Force | Out-Null
    Set-ItemProperty -Path $menuCommandKey -Name '(Default)' -Value $command

    New-Item -Path $openKey -Force | Out-Null
    Set-ItemProperty -Path $openKey -Name '(Default)' -Value 'Open with docview'
    Set-ItemProperty -Path $openKey -Name 'Icon' -Value $exe

    New-Item -Path $openCommandKey -Force | Out-Null
    Set-ItemProperty -Path $openCommandKey -Name '(Default)' -Value $command
}

$wsh = New-Object -ComObject WScript.Shell
$shortcut = $wsh.CreateShortcut($desktopShortcut)
$shortcut.TargetPath = $exe
$shortcut.WorkingDirectory = $toolDir
$shortcut.IconLocation = ($exe + ',0')
$shortcut.Description = 'docview document viewer'
$shortcut.Save()

Write-Host 'Done:'
Write-Host ("  PATH: " + $toolDir)
Write-Host ("  Desktop shortcut: " + $desktopShortcut)
Write-Host '  Double-click association: PDF / DOCX / TXT / MD -> docview'
Write-Host '  Context menu: PDF / DOCX / TXT / MD -> Open with docview'
Write-Host 'If double-click still uses another app, choose Open with -> docview -> Set as default.'
