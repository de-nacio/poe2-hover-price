# Gera o instalador para distribuir: dist\instalador\poe2-hover-price-setup-<versão>.exe
# Uso: .\build-installer.ps1
# Se o link falhar com LNK1104 (caminho longo), defina antes: $env:CARGO_TARGET_DIR = "C:\t"
# o cargo escreve o progresso no stderr: não usar ErrorActionPreference=Stop (o PowerShell 5.1 trataria como erro)
Set-Location $PSScriptRoot
$target = if ($env:CARGO_TARGET_DIR) { $env:CARGO_TARGET_DIR } else { Join-Path $PSScriptRoot "target" }

# repositório das atualizações automáticas: o "origin" do git (github.com/dono/nome)
if (-not $env:UPDATE_REPO) {
    $origin = git config --get remote.origin.url 2>$null
    if ($origin -match 'github\.com[:/]([^/]+/[^/]+?)(\.git)?$') { $env:UPDATE_REPO = $Matches[1] }
}
if ($env:UPDATE_REPO) { Write-Host "Atualizações: github.com/$env:UPDATE_REPO" } else { Write-Warning "sem repositório no git: este build não vai procurar atualizações" }

cargo build --release
if ($LASTEXITCODE -ne 0) { throw "falhou o build do programa" }

$env:PAYLOAD_EXE = Join-Path $target "release\poe2-hover-price.exe"
Push-Location installer
try {
    cargo build --release
    if ($LASTEXITCODE -ne 0) { throw "falhou o build do instalador" }
} finally {
    Pop-Location
}

$version = (Select-String -Path Cargo.toml -Pattern '^version = "(.+)"').Matches[0].Groups[1].Value
$out = Join-Path $PSScriptRoot "dist\instalador"
New-Item -ItemType Directory -Force $out | Out-Null
$setup = Join-Path $out "poe2-hover-price-setup-$version.exe"
Copy-Item (Join-Path $target "release\poe2-hover-price-setup.exe") $setup -Force
Write-Host "Instalador: $setup ($([math]::Round((Get-Item $setup).Length / 1MB, 1)) MB)"
