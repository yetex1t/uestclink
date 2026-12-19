# Publish the Windows executable or a ZIP containing it.
$ErrorActionPreference = 'Stop'
$usage = 'Usage: .\build-windows.ps1 [--package]'
if ($args.Count -gt 1) { throw $usage }
$package = $false
if ($args.Count -eq 1) {
    switch -CaseSensitive ($args[0]) {
        '--package' { $package = $true }
        '--help'    { Write-Output $usage; return }
        '-h'        { Write-Output $usage; return }
        default     { throw $usage }
    }
}

function Get-ExecutableArchitecture([string]$Path) {
    # Read the PE machine type, which can differ from the build host.
    $reader = [IO.BinaryReader]::new([IO.File]::OpenRead($Path))
    try {
        # The DOS header stores the PE signature offset at byte 0x3c.
        $reader.BaseStream.Position = 0x3c
        $reader.BaseStream.Position = $reader.ReadUInt32()
        if ($reader.ReadUInt32() -ne 0x4550) { throw "Invalid Windows executable: $Path" }
        $machine = $reader.ReadUInt16()
        if ($machine -eq 0x8664) { return 'amd64' }
        if ($machine -eq 0xaa64) { return 'arm64' }
        throw "Unsupported Windows machine type: $machine"
    }
    finally {
        $reader.Dispose()
    }
}

function Write-ExecutableZip([string]$Path, [string]$Source) {
    Add-Type -AssemblyName System.IO.Compression.FileSystem
    $archive = [IO.Compression.ZipFile]::Open($Path, 'Create')
    try {
        # Give the extracted file the same name as the standalone release.
        [IO.Compression.ZipFileExtensions]::CreateEntryFromFile(
            $archive, $Source, 'UESTCLink.exe'
        ) | Out-Null
    }
    finally {
        # Closing the archive writes the ZIP directory before publication.
        $archive.Dispose()
    }
}

# Cargo reports the actual output path, including target and target-dir overrides.
Push-Location -LiteralPath $PSScriptRoot
try {
    # Cargo also emits records for dependencies and build scripts.
    $artifacts = @(cargo build --locked --release --bin uestclink --message-format=json-render-diagnostics |
        Where-Object { $_ -match '"executable"\s*:\s*"' } |
        ConvertFrom-Json |
        Where-Object { $_.reason -eq 'compiler-artifact' -and $_.target.name -eq 'uestclink' })
    if ($LASTEXITCODE -ne 0) { throw "Cargo build failed ($LASTEXITCODE)" }
    if ($artifacts.Count -ne 1) { throw 'Expected one uestclink executable from Cargo.' }
    $binary = Get-Item -LiteralPath $artifacts[0].executable
}
finally {
    Pop-Location
}

$dist = Join-Path $PSScriptRoot 'dist\windows'
[IO.Directory]::CreateDirectory($dist) | Out-Null
$name = 'UESTCLink.exe'
if ($package) {
    # Derive the ZIP name from the version and architecture embedded in the EXE.
    $version = $binary.VersionInfo.ProductVersion
    if (-not $version) { throw 'Missing product version in UESTCLink.exe' }
    $arch = Get-ExecutableArchitecture $binary.FullName
    $name = "UESTCLink-$version-windows-$arch.zip"
}

# Stage both formats on the destination volume before replacing a previous build.
$destination = Join-Path $dist $name
$temp = Join-Path $dist ([IO.Path]::GetRandomFileName())
try {
    if ($package) {
        Write-ExecutableZip $temp $binary.FullName
    } else {
        [IO.File]::Copy($binary.FullName, $temp)
    }
    if ([IO.File]::Exists($destination)) {
        # Pass a null backup path so Replace leaves no extra copy.
        [IO.File]::Replace($temp, $destination, [NullString]::Value)
    } else {
        [IO.File]::Move($temp, $destination)
    }
    Write-Output $destination
}
finally {
    if ([IO.File]::Exists($temp)) { [IO.File]::Delete($temp) }
}
