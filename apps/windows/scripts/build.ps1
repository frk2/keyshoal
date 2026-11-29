<#
.SYNOPSIS
Builds the portable Keyshoal for Windows ZIP: the Rust core, the C# bindings
check, the Chrome relay, the WinUI app and the ZIP.

.DESCRIPTION
Run from a Visual Studio x64 Developer PowerShell (link.exe and dumpbin.exe on PATH)
with Rust, the .NET 10 SDK and uniffi-bindgen-cs v0.12.0+v0.32.0 installed.
See docs/windows.md.
#>
[CmdletBinding()]
param(
    [string] $Out = 'dist',
    [string] $Name = 'keyshoal-winui-x64'
)
$ErrorActionPreference = 'Stop'
Set-StrictMode -Version 3.0
$root = (Resolve-Path (Join-Path $PSScriptRoot '..\..\..')).Path
$windows = Join-Path $root 'apps\windows'
Push-Location $root
try {
    function Invoke([string] $exe, [string[]] $arguments) {
        & $exe @arguments
        if ($LASTEXITCODE -ne 0) { throw "$exe failed with exit code $LASTEXITCODE" }
    }

    Write-Host '== Rust core: keyshoal_ffi.dll (x86_64-pc-windows-msvc, --features lan)'
    Invoke cargo @('build', '--locked', '--release', '-p', 'keyshoal-ffi', '--features', 'lan', '--target', 'x86_64-pc-windows-msvc')
    $dll = Join-Path $root 'target\x86_64-pc-windows-msvc\release\keyshoal_ffi.dll'

    Write-Host '== C# bindings: regenerate from the DLL and compare with the committed file'
    $generated = Join-Path $root 'build\winui\bindings'
    New-Item -ItemType Directory -Force -Path $generated | Out-Null
    Invoke uniffi-bindgen-cs @('--library', $dll, '--config', (Join-Path $windows 'uniffi.toml'), '--no-format', '--out-dir', $generated)
    $committed = Join-Path $windows 'src\Keyshoal.Core\Generated\keyshoal_ffi.cs'
    # Records are made partial so Keyshoal.Core/Redaction.cs can hide secrets in ToString.
    $fresh = ((Get-Content -Raw -LiteralPath (Join-Path $generated 'keyshoal_ffi.cs')) -replace "`r`n", "`n") -replace '(?m)^public record (\w+) \(', 'public partial record $1 ('

    $current = (Get-Content -Raw -LiteralPath $committed) -replace "`r`n", "`n"
    if ($fresh -ne $current) {
        throw 'apps/windows/src/Keyshoal.Core/Generated/keyshoal_ffi.cs is out of date. Regenerate it as docs/windows.md describes.'
    }

    Write-Host '== Chrome relay: keyshoal-chrome-host.exe (crates/keyshoal-chrome-host)'
    # The C runtime is linked in (crt-static): Chrome starts the relay from the
    # chrome folder, and Windows does not always have vcruntime140.dll.
    # Control Flow Guard as well; ASLR, high-entropy ASLR and DEP are the defaults.
    Invoke cargo @('rustc', '--locked', '--release', '-p', 'keyshoal-chrome-host', '--bin', 'keyshoal-chrome-host',
        '--target', 'x86_64-pc-windows-msvc', '--', '-C', 'target-feature=+crt-static', '-C', 'control-flow-guard')
    $relay = Join-Path $root 'target\x86_64-pc-windows-msvc\release\keyshoal-chrome-host.exe'
    $imports = & dumpbin.exe /nologo /dependents $relay
    if ($LASTEXITCODE -ne 0) { throw "dumpbin failed with exit code $LASTEXITCODE" }
    if ($imports -match '(?i)vcruntime|msvcp|api-ms-win-crt|ucrtbase') {
        throw "keyshoal-chrome-host.exe needs the C runtime DLLs:`n$($imports -join "`n")"
    }
    $headers = & dumpbin.exe /nologo /headers $relay
    if (!($headers -match 'Control Flow Guard') -or !($headers -match 'Dynamic base') -or !($headers -match 'NX compatible')) {
        throw "keyshoal-chrome-host.exe lacks CFG, ASLR or DEP:`n$($headers -join "`n")"
    }

    Write-Host '== WinUI app: dotnet publish (self-contained, unpackaged)'
    $package = Join-Path $root (Join-Path $Out $Name)
    if (Test-Path -LiteralPath $package) { Remove-Item -Recurse -Force -LiteralPath $package }
    Invoke dotnet @('publish', (Join-Path $windows 'src\Keyshoal.App\Keyshoal.App.csproj'), '-c', 'Release', '-r', 'win-x64',
        '--self-contained', 'true', '-p:Platform=x64', "-p:KeyshoalFfiDll=$dll", '-o', $package, '-nologo')
    if (!(Test-Path -LiteralPath (Join-Path $package 'keyshoal_ffi.dll'))) { throw 'keyshoal_ffi.dll is missing from the app folder.' }

    Write-Host '== Chrome extension and relay'
    $chrome = Join-Path $package 'chrome'
    New-Item -ItemType Directory -Force -Path $chrome | Out-Null
    Copy-Item -Recurse -Force -LiteralPath (Join-Path $root 'extension') -Destination (Join-Path $chrome 'extension')
    Copy-Item -Force -LiteralPath $relay -Destination $chrome
    Copy-Item -Force -LiteralPath (Join-Path $root 'scripts\install-chrome-host.ps1') -Destination $chrome

    Write-Host '== ZIP'
    $zip = Join-Path $root (Join-Path $Out ($Name + '.zip'))
    if (Test-Path -LiteralPath $zip) { Remove-Item -Force -LiteralPath $zip }
    $tar = Join-Path $env:SystemRoot 'System32\tar.exe'
    Invoke $tar @('-acf', $zip, '-C', (Split-Path -Parent $package), $Name)
    Write-Output $zip
}
finally {
    Pop-Location
}
