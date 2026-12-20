# Install an image/next program from its archive at pkg.imagenext.net (Windows).
#
#   & ([scriptblock]::Create((irm https://pkg.imagenext.net/install.ps1))) imagenext-batch [-Dir DIR] [-Version 1.4.0]
#
# Picks the Windows archive, verifies it against the release's SHA256SUMS and copies the programs in it to -Dir
# (default: %ProgramFiles%\imagenext as Administrator, %LOCALAPPDATA%\Programs\imagenext otherwise), then adds -Dir
# to the PATH. As Administrator, a -Dir outside %ProgramFiles% gets the same protection (only Administrators and
# SYSTEM may change it): services run the programs installed there.
param(
  [Parameter(Position = 0)] [string] $Package,
  [string] $Dir,
  [string] $Version = 'latest'
)
$ErrorActionPreference = 'Stop'
$BaseUrl = if ($env:IMAGENEXT_PKG_URL) { $env:IMAGENEXT_PKG_URL } else { 'https://pkg.imagenext.net' }

if (-not $Package) { throw 'usage: install.ps1 <package> [-Dir DIR] [-Version VERSION]' }
if ($Package -notmatch '^[a-z0-9_.-]+$') { throw "not a package name: $Package" }
if ($Version -notmatch '^[A-Za-z0-9_.+~-]+$') { throw "not a version: $Version" }

$arch = switch ($env:PROCESSOR_ARCHITECTURE) { 'AMD64' { 'amd64' } 'ARM64' { 'arm64' } default { throw "unsupported architecture $env:PROCESSOR_ARCHITECTURE" } }
$admin = ([Security.Principal.WindowsPrincipal][Security.Principal.WindowsIdentity]::GetCurrent()).IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)
if (-not $Dir) { $Dir = if ($admin) { Join-Path $env:ProgramFiles 'imagenext' } else { Join-Path $env:LOCALAPPDATA 'Programs\imagenext' } }

[Net.ServicePointManager]::SecurityProtocol = [Net.ServicePointManager]::SecurityProtocol -bor [Net.SecurityProtocolType]::Tls12
$url = "$BaseUrl/download/$Package/$Version"
$tmp = Join-Path ([IO.Path]::GetTempPath()) ("imagenext-" + [Guid]::NewGuid())
New-Item -ItemType Directory -Path $tmp | Out-Null
try {
  $sums = (Invoke-WebRequest -UseBasicParsing "$url/SHA256SUMS").Content
  if ($sums -is [byte[]]) { $sums = [Text.Encoding]::UTF8.GetString($sums) }
  $line = $sums -split "`n" | Where-Object { $_ -match "\s\*?(\S+_windows_${arch}\.zip)\s*$" } | Select-Object -First 1
  if (-not $line) { throw "$Package $Version has no archive for windows/$arch" }
  $want, $file = ($line.Trim() -split '\s+', 2)
  $file = $file.TrimStart('*')
  if ($file -match '[\\/]' -or $file.StartsWith('.')) { throw "unexpected file name in SHA256SUMS: $file" }

  Write-Host "Downloading $url/$file"
  $zip = Join-Path $tmp $file
  Invoke-WebRequest -UseBasicParsing "$url/$file" -OutFile $zip
  $got = (Get-FileHash -Algorithm SHA256 $zip).Hash.ToLower()
  if ($got -ne $want.ToLower()) { throw "checksum mismatch for $file (expected $want, got $got)" }
  Write-Host "Checksum OK (SHA256 $got)"

  $x = Join-Path $tmp 'x'
  Expand-Archive -Path $zip -DestinationPath $x
  $progs = Get-ChildItem -Path $x -Recurse -File -Filter *.exe
  if (-not $progs) { throw "no program in $file" }
  New-Item -ItemType Directory -Force -Path $Dir | Out-Null
  if ($admin) {
    $full = [IO.Path]::GetFullPath($Dir).TrimEnd('\') + '\'
    $pf = [IO.Path]::GetFullPath($env:ProgramFiles).TrimEnd('\') + '\'
    if (-not $full.StartsWith($pf, [StringComparison]::OrdinalIgnoreCase)) {
      # Elsewhere (C:\ gives Authenticated Users modify access) anyone could replace a program a service runs.
      # Administrators and SYSTEM: full control; Users: read and execute. Not inherited from the parent.
      & icacls.exe $Dir /inheritance:r /grant:r '*S-1-5-32-544:(OI)(CI)F' '*S-1-5-18:(OI)(CI)F' '*S-1-5-32-545:(OI)(CI)RX' /T /Q | Out-Null
      if ($LASTEXITCODE -ne 0) { throw "icacls failed on $Dir" }
      Write-Host "Restricted $Dir to Administrators and SYSTEM (Users: read and execute)"
    }
  }
  foreach ($p in $progs) {
    Copy-Item -Force $p.FullName (Join-Path $Dir $p.Name)
    Write-Host "Installed $(Join-Path $Dir $p.Name)"
  }

  $scope = if ($admin) { 'Machine' } else { 'User' }
  $path = [Environment]::GetEnvironmentVariable('Path', $scope)
  if (($path -split ';') -notcontains $Dir) {
    [Environment]::SetEnvironmentVariable('Path', (($path.TrimEnd(';'), $Dir) -join ';'), $scope)
    Write-Host "Added $Dir to the $scope PATH (open a new terminal to use it)"
  }
} finally {
  Remove-Item -Recurse -Force $tmp -ErrorAction SilentlyContinue
}
