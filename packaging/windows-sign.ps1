param([Parameter(Mandatory)][string]$File)
$ErrorActionPreference = "Stop"
if (-not $env:WINDOWS_CERTIFICATE_PFX) { throw "Missing signing certificate" }
$tool = Get-ChildItem "${env:ProgramFiles(x86)}\Windows Kits\10\bin\*\x64\signtool.exe" | Sort-Object FullName -Descending | Select-Object -First 1
if (-not $tool) { throw "Windows SDK signtool required" }
$filePath = [IO.Path]::GetTempFileName()
try {
    [IO.File]::WriteAllBytes($filePath, [Convert]::FromBase64String($env:WINDOWS_CERTIFICATE_PFX))
    $password = ConvertTo-SecureString $env:WINDOWS_CERTIFICATE_PASSWORD -AsPlainText -Force
    $cert = Import-PfxCertificate -FilePath $filePath -CertStoreLocation Cert:\CurrentUser\My -Password $password
    $thumb = ($cert | Where-Object HasPrivateKey | Select-Object -First 1).Thumbprint
    if (-not $thumb) { throw "Signing certificate needs a private key" }
    & $tool.FullName sign /sha1 $thumb /fd SHA256 /tr https://timestamp.digicert.com /td SHA256 $File
    if ($LASTEXITCODE) { throw "Authenticode signing failed" }
    & $tool.FullName verify /pa /all $File
    if ($LASTEXITCODE) { throw "Authenticode verification failed" }
} finally {
    if ($thumb) { Remove-Item "Cert:\CurrentUser\My\$thumb" -DeleteKey }
    Remove-Item $filePath -Force
}
