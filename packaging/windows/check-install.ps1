# SPDX-License-Identifier: AGPL-3.0-or-later
#
# check-install.ps1 - what the Aurora installer left on this Windows account (desktop shell
# spec §10.4; #544, #614). For Charles's hand check (docs/acceptance/shell.md) and for the
# release workflow's installer smoke test.
#
#   powershell -NoProfile -ExecutionPolicy Bypass -File packaging\windows\check-install.ps1 [-InstallRoot <folder>] [-RequireShortcuts]
#   powershell -NoProfile -ExecutionPolicy Bypass -File packaging\windows\check-install.ps1 -ShortcutFile <file.lnk>
#
# Prints, for the installed client: each shortcut (Desktop, Start menu) with its target and its
# System.AppUserModel.ID, the uninstall entry, the autostart `Run` value, who handles the
# `flaxative` and `fluxer` URL schemes, and the install folder.
#
# Exit codes:
#   0  every shortcut found carries the expected AppUserModelID
#   1  a shortcut's AppUserModelID differs (or cannot be read), or nothing is installed
#   2  -RequireShortcuts and a shortcut is missing
#
# It changes nothing. The shortcut's AppUserModelID is read from the .lnk file itself (its
# PropertyStoreDataBlock, [MS-SHLLINK] 2.5.7, and [MS-PROPSTORE]), not through the Windows
# shell, so it works on Server Core too. Windows PowerShell 5.1 compatible.

[CmdletBinding()]
param(
    # The install folder; default: the uninstall entry's InstallLocation, else %LocalAppData%\AuroraFluxer.
    [string]$InstallRoot = '',
    # Missing shortcuts fail the check (exit 2) instead of being reported only.
    [switch]$RequireShortcuts,
    # Only print this one shortcut's target, arguments and AppUserModelID (e.g. a pinned
    # task bar shortcut); exits 1 when its AppUserModelID is not the expected one.
    [string]$ShortcutFile = '',
    [switch]$Preview
)

$ErrorActionPreference = 'Stop'
Set-StrictMode -Version 2.0

# The values `cargo xtask package --target windows` packs with (xtask/src/package/velopack.rs;
# a test there checks this script names them).
$ExpectedAumid = 'AuroraContributors.AuroraFluxer'      # SHORTCUT_AUMID, flaxative_platform::WINDOWS_APP_USER_MODEL_ID
$PackId = 'AuroraFluxer'                    # PACK_ID: the install folder and the uninstall key
$ShortcutName = 'Aurora.lnk'          # PACK_TITLE + .lnk
$MainExe = 'flaxative.exe'               # MAIN_EXE
$LegacyFolder = 'Charles Daoust'
$Publisher = 'Aurora contributors'
$Schemes = @('flaxative', 'fluxer')
if ($Preview) {
    $ExpectedAumid = 'AuroraContributors.AuroraFluxerPreview'
    $PackId = 'AuroraFluxerPreview'
    $ShortcutName = 'Aurora Preview.lnk'
    $Schemes = @('flaxative-preview')
}
$RunKey = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Run'
$UninstallKey = "HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\$PackId"

# PKEY_AppUserModel_ID = {9F4C2855-9F79-4B39-A8D0-E1D42DE1D5F3}, 5
$AumidFormat = [Guid]'9f4c2855-9f79-4b39-a8d0-e1d42de1d5f3'
$AumidPid = 5
# PropertyStoreDataBlock's signature 0xA0000009, as a number: a hex literal with the top bit
# set is a negative Int32 in PowerShell.
$PropertyStoreSignature = [long]2684354569

function Read-U16([byte[]]$b, [int]$at) {
    if ($at -lt 0 -or $at + 2 -gt $b.Length) { throw "truncated shortcut file" }
    return [int][BitConverter]::ToUInt16($b, $at)
}

function Read-U32([byte[]]$b, [int]$at) {
    if ($at -lt 0 -or $at + 4 -gt $b.Length) { throw "truncated shortcut file" }
    return [long][BitConverter]::ToUInt32($b, $at)
}

# A NUL-terminated string at $at: ANSI (the system code page) or UTF-16LE.
function Read-CString([byte[]]$b, [int]$at, [bool]$unicode) {
    if ($at -lt 0 -or $at -ge $b.Length) { throw "truncated shortcut file" }
    $end = $at
    if ($unicode) {
        while ($end + 1 -lt $b.Length -and ($b[$end] -ne 0 -or $b[$end + 1] -ne 0)) { $end += 2 }
        return [Text.Encoding]::Unicode.GetString($b, $at, $end - $at)
    }
    while ($end -lt $b.Length -and $b[$end] -ne 0) { $end += 1 }
    return [Text.Encoding]::Default.GetString($b, $at, $end - $at)
}

# Parses a .lnk file ([MS-SHLLINK]): its target path, arguments and AppUserModelID ($null when
# it has none).
function Read-Shortcut([string]$path) {
    $b = [IO.File]::ReadAllBytes($path)
    if ((Read-U32 $b 0) -ne 0x4C) { throw "not a shortcut file (header size)" }
    $flags = Read-U32 $b 20
    $unicode = ($flags -band 0x80) -ne 0
    $at = 76
    if ($flags -band 0x1) {                       # HasLinkTargetIDList
        $at += 2 + (Read-U16 $b $at)
    }
    $target = $null
    if ($flags -band 0x2) {                       # HasLinkInfo
        $infoSize = Read-U32 $b $at
        $headerSize = Read-U32 $b ($at + 4)
        $infoFlags = Read-U32 $b ($at + 8)
        if ($infoFlags -band 0x1) {               # VolumeIDAndLocalBasePath
            if ($headerSize -ge 0x24) {
                $base = Read-CString $b ($at + (Read-U32 $b ($at + 28))) $true
                $suffix = Read-CString $b ($at + (Read-U32 $b ($at + 32))) $true
            } else {
                $base = Read-CString $b ($at + (Read-U32 $b ($at + 16))) $false
                $suffix = Read-CString $b ($at + (Read-U32 $b ($at + 24))) $false
            }
            $target = $base + $suffix
        }
        $at += $infoSize
    }
    # StringData: NAME, RELATIVE_PATH, WORKING_DIR, COMMAND_LINE_ARGUMENTS, ICON_LOCATION.
    $strings = @{}
    $index = 0
    foreach ($name in @('Name', 'RelativePath', 'WorkingDir', 'Arguments', 'IconLocation')) {
        $bit = 0x4 -shl $index
        $index += 1
        if (-not ($flags -band $bit)) { continue }
        $count = Read-U16 $b $at
        $at += 2
        $bytes = if ($unicode) { 2 * $count } else { $count }
        if ($at + $bytes -gt $b.Length) { throw "truncated shortcut file" }
        $encoding = if ($unicode) { [Text.Encoding]::Unicode } else { [Text.Encoding]::Default }
        $strings[$name] = $encoding.GetString($b, $at, $bytes)
        $at += $bytes
    }
    if (-not $target -and $strings.ContainsKey('RelativePath')) {
        $target = Join-Path (Split-Path -Parent $path) $strings['RelativePath']
    }
    # ExtraData blocks until a terminal block (size < 4).
    $aumid = $null
    while ($at + 8 -le $b.Length) {
        $size = Read-U32 $b $at
        if ($size -lt 8) { break }
        $signature = Read-U32 $b ($at + 4)
        if ($at + $size -gt $b.Length) { throw "truncated shortcut file" }
        if ($signature -eq $PropertyStoreSignature) {
            $found = Read-AumidFromStore $b ($at + 8) ($at + $size)
            if ($null -ne $found) { $aumid = $found }
        }
        $at += $size
    }
    $arguments = $null
    if ($strings.ContainsKey('Arguments')) { $arguments = $strings['Arguments'] }
    return [pscustomobject]@{ Target = $target; Arguments = $arguments; Aumid = $aumid }
}

# The AppUserModelID in a serialized property store ([MS-PROPSTORE] 2.2) between $at and $end.
function Read-AumidFromStore([byte[]]$b, [int]$at, [int]$end) {
    while ($at + 4 -le $end) {
        $storageSize = Read-U32 $b $at
        if ($storageSize -eq 0) { break }
        if ($storageSize -lt 24 -or $at + $storageSize -gt $end) { throw "bad property storage" }
        $guidBytes = New-Object byte[] 16
        [Array]::Copy($b, $at + 8, $guidBytes, 0, 16)
        $format = [Guid]::new([byte[]]$guidBytes)
        $storageEnd = $at + $storageSize
        if ($format -eq $AumidFormat) {
            $p = $at + 24
            while ($p + 4 -le $storageEnd) {
                $valueSize = Read-U32 $b $p
                if ($valueSize -eq 0) { break }
                if ($valueSize -lt 13 -or $p + $valueSize -gt $storageEnd) { throw "bad property value" }
                $id = Read-U32 $b ($p + 4)
                $type = Read-U16 $b ($p + 9)
                if ($id -eq $AumidPid -and $type -eq 0x1F) {   # VT_LPWSTR
                    $chars = Read-U32 $b ($p + 13)
                    $text = Read-CString $b ($p + 17) $true
                    if ($text.Length -gt $chars) { $text = $text.Substring(0, [int]$chars) }
                    return $text
                }
                $p += $valueSize
            }
        }
        $at = $storageEnd
    }
    return $null
}

function Get-RegValue([string]$key, [string]$name) {
    $item = Get-ItemProperty -LiteralPath $key -ErrorAction SilentlyContinue
    if ($null -eq $item) { return $null }
    $prop = $item.PSObject.Properties[$name]
    if ($null -eq $prop) { return $null }
    return [string]$prop.Value
}

function Get-RegDefault([string]$key) {
    $item = Get-Item -LiteralPath $key -ErrorAction SilentlyContinue
    if ($null -eq $item) { return $null }
    $value = $item.GetValue('')
    if ($null -eq $value) { return $null }
    return [string]$value
}

function Test-UnderRoot([string]$path, [string]$root) {
    if (-not $path -or -not $root) { return $false }
    $full = [IO.Path]::GetFullPath($path).TrimEnd('\')
    $base = [IO.Path]::GetFullPath($root).TrimEnd('\')
    return $full.StartsWith($base + '\', [StringComparison]::OrdinalIgnoreCase)
}

# A known folder, or $null when this account has none (a service account on Server Core).
function Get-KnownFolder([string]$name) {
    $path = [Environment]::GetFolderPath($name)
    if ([string]::IsNullOrEmpty($path)) { return $null }
    return $path
}

if ($ShortcutFile) {
    $link = Read-Shortcut $ShortcutFile
    Write-Output "Shortcut: $ShortcutFile"
    Write-Output "  target: $($link.Target)"
    if ($link.Arguments) { Write-Output "  arguments: $($link.Arguments)" }
    $shown = if ($null -eq $link.Aumid) { '(none)' } else { $link.Aumid }
    Write-Output "  System.AppUserModel.ID: $shown"
    if ($link.Aumid -eq $ExpectedAumid) { exit 0 }
    Write-Output "Result: FAIL (expected $ExpectedAumid)"
    exit 1
}

# The install folder.
$uninstallLocation = Get-RegValue $UninstallKey 'InstallLocation'
if (-not $InstallRoot) {
    if ($uninstallLocation) { $InstallRoot = $uninstallLocation }
    else { $InstallRoot = Join-Path $env:LOCALAPPDATA $PackId }
}
$InstallRoot = $InstallRoot.TrimEnd('\')
$failed = $false
$missing = $false

Write-Output "Install folder: $InstallRoot"
$currentExe = Join-Path $InstallRoot "current\$MainExe"
if (Test-Path -LiteralPath $currentExe) {
    $version = (Get-Item -LiteralPath $currentExe).VersionInfo.ProductVersion
    Write-Output "  $currentExe (version $version)"
} else {
    Write-Output "  FAIL: no $currentExe (is Aurora installed?)"
    $failed = $true
}
foreach ($name in @('Update.exe', $MainExe)) {
    $file = Join-Path $InstallRoot $name
    $state = if (Test-Path -LiteralPath $file) { 'present' } else { 'absent' }
    Write-Output "  $file : $state"
}

Write-Output ''
Write-Output "Shortcuts (expected AppUserModelID: $ExpectedAumid)"
$desktop = Get-KnownFolder 'Desktop'
$programs = Get-KnownFolder 'Programs'
$shortcuts = @(
    @{ Where = 'Desktop'; Folder = $desktop; Required = $true },
    @{ Where = 'Start menu'; Folder = $programs; Required = $true },
    @{ Where = "Start menu\$LegacyFolder (older installs)"; Folder = $(if ($programs) { Join-Path $programs $LegacyFolder } else { $null }); Required = $false }
)
foreach ($shortcut in $shortcuts) {
    if ($null -eq $shortcut.Folder) {
        Write-Output "  $($shortcut.Where): this account has no such folder"
        if ($shortcut.Required) { $missing = $true }
        continue
    }
    $path = Join-Path $shortcut.Folder $ShortcutName
    if (-not (Test-Path -LiteralPath $path)) {
        if ($shortcut.Required) {
            Write-Output "  $($shortcut.Where): MISSING ($path)"
            $missing = $true
        } else {
            Write-Output "  $($shortcut.Where): none"
        }
        continue
    }
    Write-Output "  $($shortcut.Where): $path"
    try {
        $link = Read-Shortcut $path
    } catch {
        Write-Output "    FAIL: cannot read the shortcut: $($_.Exception.Message)"
        $failed = $true
        continue
    }
    Write-Output "    target: $($link.Target)"
    if ($link.Arguments) { Write-Output "    arguments: $($link.Arguments)" }
    $inRoot = Test-UnderRoot $link.Target $InstallRoot
    $note = if ($inRoot) { 'in the install folder' } else { 'NOT in the install folder' }
    Write-Output "    ($note)"
    if (-not $inRoot) {
        if ($shortcut.Required) {
            Write-Output "    FAIL: required Aurora shortcut points outside $InstallRoot"
            $failed = $true
        } else {
            Write-Output '    Existing shortcut for a different install; ignored.'
        }
        continue
    }
    if ($link.Aumid -eq $ExpectedAumid) {
        Write-Output "    System.AppUserModel.ID: $($link.Aumid) (ok)"
    } else {
        $shown = if ($null -eq $link.Aumid) { '(none)' } else { $link.Aumid }
        Write-Output "    FAIL: System.AppUserModel.ID is $shown, expected $ExpectedAumid"
        $failed = $true
    }
}

Write-Output ''
Write-Output "Uninstall entry: $UninstallKey"
if (Test-Path -LiteralPath $UninstallKey) {
    Write-Output "  (expected publisher: $Publisher)"
    foreach ($name in @('DisplayName', 'DisplayVersion', 'Publisher', 'InstallLocation', 'UninstallString', 'DisplayIcon')) {
        Write-Output "  ${name}: $(Get-RegValue $UninstallKey $name)"
    }
    if ((Get-RegValue $UninstallKey 'Publisher') -cne $Publisher) {
        Write-Output "  FAIL: expected publisher $Publisher"
        $failed = $true
    }
} else {
    Write-Output '  none'
}

Write-Output ''
Write-Output "Autostart: $RunKey\$ExpectedAumid"
$run = Get-RegValue $RunKey $ExpectedAumid
if ($null -eq $run) {
    Write-Output '  not set'
} else {
    Write-Output "  $run"
}

Write-Output ''
Write-Output 'URL schemes'
foreach ($scheme in $Schemes) {
    $command = Get-RegDefault "HKCU:\Software\Classes\$scheme\shell\open\command"
    $hive = 'HKCU'
    if ($null -eq $command) {
        $command = Get-RegDefault "HKLM:\Software\Classes\$scheme\shell\open\command"
        $hive = 'HKLM'
    }
    if ($null -eq $command) {
        Write-Output "  ${scheme}: nobody"
        continue
    }
    $owner = if ($command.IndexOf($InstallRoot.TrimEnd('\') + '\', [StringComparison]::OrdinalIgnoreCase) -ge 0) { 'Aurora' } else { 'another program' }
    Write-Output "  ${scheme}: $owner ($hive) $command"
}

Write-Output ''
if ($failed) {
    Write-Output 'Result: FAIL'
    exit 1
}
if ($missing -and $RequireShortcuts) {
    Write-Output 'Result: FAIL (a shortcut is missing)'
    exit 2
}
if ($missing) {
    Write-Output 'Result: ok (a shortcut is missing; -RequireShortcuts makes that a failure)'
} else {
    Write-Output 'Result: ok'
}
exit 0
