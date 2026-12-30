$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue'
[Console]::OutputEncoding = [System.Text.UTF8Encoding]::new($false)
$platform = 'x86_64-pc-windows-msvc'
$workspace = Split-Path -Parent $PSScriptRoot

Push-Location -LiteralPath $workspace
try {
    $env:CARGO_TARGET_X86_64_PC_WINDOWS_MSVC_RUSTFLAGS = '-C target-feature=+crt-static'
    cargo build --release --locked --target $platform
    if ($LASTEXITCODE -ne 0) { throw 'Cargo release build failed.' }

    $metadataText = cargo metadata --locked --filter-platform $platform --format-version 1
    if ($LASTEXITCODE -ne 0) { throw 'Cargo metadata failed.' }
    $metadata = ($metadataText -join "`n") | ConvertFrom-Json
    $project = $metadata.packages | Where-Object id -eq $metadata.resolve.root
    $exe = Join-Path $metadata.target_directory "$platform/release/catandfish.exe"
    $product = [Diagnostics.FileVersionInfo]::GetVersionInfo($exe).ProductName
    if (!$product) { throw 'The executable has no product name.' }
    $output = Join-Path $metadata.target_directory 'installer'
    New-Item -ItemType Directory -Path $output -Force | Out-Null

    $notice = Join-Path $output 'ThirdPartyNotices.txt'
    $writer = [IO.StreamWriter]::new($notice, $false, [Text.UTF8Encoding]::new($false))
    try {
        $writer.WriteLine("$product $($project.version) - third-party notices")
        $writer.WriteLine('Includes the IEEE registration data snapshot and Rust dependencies listed below.')
        foreach ($file in @('assets/ieee/NOTICE', 'assets/ieee/LICENSE')) {
            $writer.WriteLine()
            $writer.WriteLine([IO.File]::ReadAllText((Resolve-Path -LiteralPath $file).Path))
        }
        $resolved = @{}
        foreach ($node in $metadata.resolve.nodes) { $resolved[$node.id] = $true }
        foreach ($crate in ($metadata.packages | Where-Object { $_.source -and $resolved.ContainsKey($_.id) } | Sort-Object name,version)) {
            $writer.WriteLine()
            $writer.WriteLine(('=' * 72))
            $writer.WriteLine("$($crate.name) $($crate.version) - $($crate.license)")
            $writer.WriteLine("Source: https://crates.io/crates/$($crate.name)/$($crate.version)")
            if ($crate.authors) { $writer.WriteLine(($crate.authors -join ', ')) }
            $crateDir = Split-Path -Parent $crate.manifest_path
            $licenseFiles = @(Get-ChildItem -LiteralPath $crateDir -File | Where-Object Name -Match '^(licen[sc]e|copying|notice|copyright|unlicense)([._-].*)?$')
            if ($crate.license_file) {
                $licenseFiles += Get-Item -LiteralPath (Join-Path $crateDir $crate.license_file)
            }
            foreach ($file in ($licenseFiles | Sort-Object FullName -Unique)) {
                $writer.WriteLine()
                $writer.WriteLine($file.Name)
                $writer.WriteLine([IO.File]::ReadAllText($file.FullName))
            }
        }
    } finally {
        $writer.Dispose()
    }

    $msi = Join-Path $output "${product}-$($project.version)-x64.msi"
    $icon = Join-Path $workspace 'assets/logo.ico'
    $license = Join-Path $workspace 'LICENSE'
    & (Join-Path $PSScriptRoot 'package-msi.ps1') $exe $notice $icon $license $product $project.version $msi
} finally {
    Pop-Location
}
