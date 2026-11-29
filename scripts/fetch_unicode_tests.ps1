# Fetch the Unicode bidi conformance files that the tests of rf-text run in
# full (crates/rf-text/tests/bidi.rs). The same as fetch_unicode_tests.sh,
# for Windows:
#
#   powershell -ExecutionPolicy Bypass -File scripts/fetch_unicode_tests.ps1
#
# The files go to third_party/unicode/ (ignored by git). For a new Unicode
# version, change $Version and the two checksums, here and in the .sh file.
Set-StrictMode -Version Latest
$ErrorActionPreference = "Stop"

$Version = "18.0.0"
$Base = "https://www.unicode.org/Public/$Version/ucd"
$Dir = Join-Path (Split-Path -Parent $PSScriptRoot) "third_party/unicode"
$Files = @{
    "BidiTest.txt"          = "9af2f882a4ab50912e388f069a673b94eacd82fa6d07d20a3ff7f3c759e905aa"
    "BidiCharacterTest.txt" = "045b24d2c8ab066951bd32fe8c6b4de34647f72b5b1c7df0265f24ab53573e01"
}

New-Item -ItemType Directory -Force -Path $Dir | Out-Null
foreach ($name in $Files.Keys) {
    $file = Join-Path $Dir $name
    $sum = $Files[$name]
    if ((Test-Path $file) -and ((Get-FileHash $file -Algorithm SHA256).Hash.ToLower() -eq $sum)) {
        Write-Host "${name}: already there"
        continue
    }
    Write-Host "${name}: download $Base/$name"
    Invoke-WebRequest -Uri "$Base/$name" -OutFile "$file.part"
    $got = (Get-FileHash "$file.part" -Algorithm SHA256).Hash.ToLower()
    if ($got -ne $sum) {
        Remove-Item "$file.part"
        throw "${name}: wrong SHA-256: got $got, expected $sum"
    }
    Move-Item -Force "$file.part" $file
}
Write-Host "The files are in $Dir"
