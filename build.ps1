# Builds ImgHostX with the Rust GNU toolchain.
# The GNU toolchain needs dlltool from MinGW binutils (installed via winget: BrechtSanders.WinLibs.POSIX.UCRT).
# Usage:  .\build.ps1          -> release build
#         .\build.ps1 run      -> build and launch

$mingw = Get-ChildItem "$env:LOCALAPPDATA\Microsoft\WinGet\Packages" -Recurse -Filter dlltool.exe -ErrorAction SilentlyContinue |
    Where-Object { $_.DirectoryName -like "*mingw64\bin" } | Select-Object -First 1
if (-not $mingw) { Write-Error "dlltool not found. Run: winget install BrechtSanders.WinLibs.POSIX.UCRT"; exit 1 }
$env:Path = "$env:USERPROFILE\.cargo\bin;$($mingw.DirectoryName);$env:Path"

Set-Location $PSScriptRoot
if ($args[0] -eq "run") { cargo run --release } else { cargo build --release }
