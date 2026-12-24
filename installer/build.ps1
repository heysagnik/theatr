<#
Builds Theatr-Setup-<version>.exe.

    installer\build.ps1 [-Iscc path\to\ISCC.exe] [-Out folder]

Needs Rust and Inno Setup 6.3 or later. The result is not code-signed.
#>
param([string]$Iscc = 'ISCC.exe', [string]$Out = "$PSScriptRoot\..\target\installer")
$ErrorActionPreference = 'Stop'
$root = (Resolve-Path "$PSScriptRoot\..").Path
Push-Location $root
try {
    $meta = cargo metadata --no-deps --format-version 1 --locked | ConvertFrom-Json
    $version = $meta.packages[0].version
    # Error messages carry source paths: leave out whose computer this was built on.
    $env:RUSTFLAGS = "--remap-path-prefix=$root=theatr --remap-path-prefix=$HOME=home"
    cargo build --release --locked --target-dir "$($meta.target_directory)\installer-build"
    if ($LASTEXITCODE) { throw 'the build failed' }
    $exe = "$($meta.target_directory)\installer-build\release\theatr.exe"
    $raw = [IO.File]::ReadAllBytes($exe)
    if ([BitConverter]::ToUInt16($raw, [BitConverter]::ToInt32($raw, 0x3c) + 92) -ne 2) { throw 'it would open a terminal' }
    $bytes = [Text.Encoding]::Latin1.GetString($raw)
    if ($bytes.Contains($env:USERNAME)) { throw 'the program still contains your user name' }

    $runtime = "$env:SystemRoot\System32"
    foreach ($dll in 'msvcp140', 'msvcp140_1', 'vcruntime140', 'vcruntime140_1') {
        $sign = Get-AuthenticodeSignature "$runtime\$dll.dll"
        if ($sign.Status -ne 'Valid' -or $sign.SignerCertificate.Subject -notmatch 'O=Microsoft Corporation') {
            throw "$dll.dll is not signed by Microsoft"
        }
    }
    New-Item -ItemType Directory -Force $Out | Out-Null
    $Out = (Resolve-Path $Out).Path
    & $Iscc /Qp "/DVersion=$version" "/DExe=$exe" "/DRuntime=$runtime" "/DOut=$Out" "$PSScriptRoot\theatr.iss"
    if ($LASTEXITCODE) { throw 'the installer could not be made' }
    $setup = "$Out\Theatr-Setup-$version.exe"
    $hash = (Get-FileHash $setup -Algorithm SHA256).Hash.ToLower()
    "$hash  Theatr-Setup-$version.exe" | Set-Content "$setup.sha256"
    "$setup  $([math]::Round((Get-Item $setup).Length / 1MB, 1)) MB  $hash"
}
finally {
    Remove-Item Env:RUSTFLAGS -ErrorAction SilentlyContinue
    Pop-Location
}
