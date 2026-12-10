<#
  Signiert riddle-vault.exe mit einem Code-Signing-Zertifikat aus dem Windows-Zertifikatsspeicher
  (z. B. Certum über SimplySign Desktop – vorher in SimplySign Desktop anmelden).

  Aufruf (PowerShell im Ordner mit der EXE):
    .\sign-windows.ps1 -Exe .\riddle-vault.exe
    .\sign-windows.ps1 -Exe .\riddle-vault.exe -Thumbprint <SHA1 des Zertifikats>

  Ohne -Thumbprint wird das passende Zertifikat automatisch gewählt (/a).
#>
param(
  [Parameter(Mandatory = $true)][string]$Exe,
  [string]$Thumbprint = "",
  [string]$Timestamp = "http://time.certum.pl"
)

$ErrorActionPreference = "Stop"

# signtool aus dem Windows SDK suchen
$signtool = Get-ChildItem "${env:ProgramFiles(x86)}\Windows Kits\10\bin" -Recurse -Filter signtool.exe -ErrorAction SilentlyContinue |
  Where-Object { $_.FullName -match "\\x64\\" } | Sort-Object FullName -Descending | Select-Object -First 1
if (-not $signtool) {
  Write-Error "signtool.exe nicht gefunden. Bitte das Windows SDK installieren (Komponente 'Signing Tools')."
}

$args = @("sign", "/fd", "sha256", "/tr", $Timestamp, "/td", "sha256", "/d", "riddle-vault")
if ($Thumbprint) { $args += @("/sha1", $Thumbprint) } else { $args += "/a" }
$args += $Exe

& $signtool.FullName @args
if ($LASTEXITCODE -ne 0) { Write-Error "Signieren fehlgeschlagen ($LASTEXITCODE)." }

& $signtool.FullName verify /pa /v $Exe | Select-String "Issued to|Signing Certificate|Successfully verified"
Write-Host "Fertig: $Exe ist signiert."
