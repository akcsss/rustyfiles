# Signs the Setups of a release for the small installer (crates/rf-setup): writes <file>.sig beside each file. PowerShell 7.
# The private key (PEM, P-256) comes from the environment variable RF_SETUP_PRIVATE_KEY and is never written anywhere.
param([Parameter(Mandatory = $true)][string[]]$File)
$ErrorActionPreference = 'Stop'
if (-not $env:RF_SETUP_PRIVATE_KEY) { throw 'RF_SETUP_PRIVATE_KEY is not set' }
$key = [System.Security.Cryptography.ECDsa]::Create()
$key.ImportFromPem($env:RF_SETUP_PRIVATE_KEY)
foreach ($f in $File) {
    $sum = (Get-FileHash -LiteralPath $f -Algorithm SHA256).Hash.ToLowerInvariant()
    # (the same text as rf_setup::message)
    $text = "rustyfiles setup 1`n$(Split-Path $f -Leaf)`n$sum`n"
    $sig = $key.SignData([System.Text.Encoding]::UTF8.GetBytes($text), [System.Security.Cryptography.HashAlgorithmName]::SHA256)
    [System.IO.File]::WriteAllText("$f.sig", [Convert]::ToHexString($sig).ToLowerInvariant() + "`n")
    Write-Host "signed $(Split-Path $f -Leaf)"
}
