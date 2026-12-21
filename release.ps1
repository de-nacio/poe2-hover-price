# Publica uma versão nova para todo mundo que instalou (atualização automática).
#
# 1. Suba "version" em Cargo.toml e installer\Cargo.toml (ex.: 1.1.0 -> 1.1.1).
# 2. .\release.ps1 "O que mudou nesta versão"
#
# Gera o instalador, calcula o SHA-256, faz commit/push do código e cria a release
# vX.Y.Z no GitHub com o instalador e o .sha256. Os apps instalados acham a versão nova
# em até 4 horas (ou na hora, em "Procurar atualizações" no menu da bandeja).
param([string]$Notes = "")
Set-Location $PSScriptRoot

$version = (Select-String -Path Cargo.toml -Pattern '^version = "(.+)"').Matches[0].Groups[1].Value
$tag = "v$version"
gh release view $tag 2>$null | Out-Null
if ($LASTEXITCODE -eq 0) { throw "a release $tag já existe: suba a versão no Cargo.toml antes" }

.\build-installer.ps1
if ($LASTEXITCODE -ne 0 -and $LASTEXITCODE -ne $null) { throw "falhou o build" }

$setup = Join-Path $PSScriptRoot "dist\instalador\poe2-hover-price-setup-$version.exe"
if (-not (Test-Path $setup)) { throw "não achei $setup" }
$hash = (Get-FileHash $setup -Algorithm SHA256).Hash.ToLower()
$shaFile = "$setup.sha256"
[IO.File]::WriteAllText($shaFile, "$hash  poe2-hover-price-setup-$version.exe`n")

git add -A
git commit -q -m "Versão $version" 2>$null
git tag -f $tag
git push -q origin HEAD
git push -q -f origin $tag

if (-not $Notes) { $Notes = "Versão $version" }
$body = "$Notes`n`nInstalação: baixe **poe2-hover-price-setup-$version.exe** e abra. Quem já tem o programa recebe esta versão sozinho.`n`nSHA-256: ``$hash``"
# notas por arquivo: aspas no texto quebram o argumento no PowerShell 5.1
$notesFile = Join-Path $env:TEMP "poe2-release-notes.md"
[IO.File]::WriteAllText($notesFile, $body)
gh release create $tag $setup $shaFile --title "poe2-hover-price $version" --notes-file $notesFile
if ($LASTEXITCODE -ne 0) { throw "falhou criar a release" }
Write-Host "Publicado: $tag"
