# poe2-hover-price

Overlay leve para Path of Exile 2: **aponte para o item, aperte Alt+F e o preço aparece**.

## Como funciona

1. Com o jogo em foco, você aperta **Alt+F**.
2. O programa tira **um** print do monitor naquele instante.
3. O **OCR nativo do Windows** lê o texto. Não precisa de Tesseract nem de outras dependências.
4. O preço do item sob o mouse aparece ao lado dele. Se houver uma janela conhecida aberta (ritual, runeshapes, essências), os preços dela aparecem no mesmo aperto.

Os preços do **poe.ninja** são baixados de uma vez (cerca de 25 requisições a cada 30 min) e ficam em memória. Itens mágicos, raros, brancos e gemas são buscados no trade oficial.

## Regras da GGG

A [política de ferramentas da GGG](https://www.pathofexile.com/developer/docs#policy) diz que a tela só pode ser lida **uma vez por tecla apertada**, e que o usuário precisa saber o que é feito com os dados. Descumprir pode encerrar a conta de quem cria e de quem usa.

- **Um aperto = um print.** Nada é lido por tempo, por movimento do mouse ou em nova tentativa. Só `Shot::take` (`src/main.rs`) lê a tela.
- O print é lido no seu computador e descartado. Para o trade vai só a descrição do item (base, mods, nível), nunca a imagem.
- O programa não lê a memória nem os arquivos do jogo e não envia teclas nem cliques para ele.

**As versões até a 1.2.7 liam a tela sozinhas, o que não segue essa regra. Não use essas versões.** O programa não é aprovado pela GGG, e é ela quem decide o que os termos permitem.

## Instalador e atualização automática

Quem instala recebe as versões novas sozinho: o app consulta a última release do GitHub ao abrir e a cada 4 horas. Quando há versão nova, aparece uma notificação na bandeja e o botão **Atualizar para X** no launcher e no menu. Ao clicar, o app baixa o instalador da release, confere o SHA-256 publicado junto, fecha, atualiza e reabre, mantendo `config.toml` e os preços. Em "Atualizações" no launcher dá para escolher entre *avisar*, *instalar sozinho* (só com o jogo fora de foco) e *desligado*. O menu da bandeja também tem "Procurar atualizações".

**Publicar uma versão nova** (precisa do GitHub CLI logado: `gh auth login`):

1. Suba `version` em `Cargo.toml` e `installer/Cargo.toml`.
2. Rode:

```powershell
.\release.ps1 "O que mudou"
```

O script gera o instalador, faz commit e push e cria a release `vX.Y.Z` com o `poe2-hover-price-setup-X.Y.Z.exe` e o `.sha256`. O repositório das atualizações é o `origin` do git, gravado no programa durante o build.

**Só gerar o instalador** (sem publicar): `.\build-installer.ps1`. Ele cria `dist\instalador\poe2-hover-price-setup-<versão>.exe`, um único arquivo com o programa dentro:
- Instala só para o usuário, sem administrador, em `%LOCALAPPDATA%\Programs\poe2-hover-price`.
- Cria atalhos no Menu Iniciar e na Área de Trabalho.
- Aparece em Configurações > Aplicativos, com desinstalador.
- Rodar de novo atualiza e mantém as configurações.

O .exe não é assinado, então o Windows SmartScreen mostra um aviso na primeira instalação manual ("Mais informações" > "Executar assim mesmo"). As atualizações automáticas não passam por esse aviso.

## O que ele precifica

O poe.ninja tem preço para:

| Categoria | Exemplos |
|---|---|
| Currency, Fragments, Abyss, Breach, Delirium | Divine, Exalted, Catalysts, Liquid Emotions |
| **Ritual** | Omens |
| **Expedition** | Flux, Logbooks, Artifacts |
| Essences, Soul Cores, Runes, Idols, Verisium, Forgemarks | |
| Uncut Gems, Lineage Support Gems | Uncut Skill Gem (Level 20), suportes de linhagem |
| Únicos e tablets | Armas, armaduras, acessórios, frascos, charms, joias, relíquias, Precursor Tablets |

**Ritual, expedição e stash:** aperte **F7** para abrir o painel de histórico. Cada item que você consulta com Alt+F entra no painel, **ordenado do mais caro para o mais barato** e multiplicado pelo tamanho da pilha. Aperte **F6** para limpar o painel antes do próximo ritual.

## Runeshapes da expedição

Com a janela **Runeshape Combinations** do jogo aberta, aperte **Alt+F**: o preço de cada recompensa aparece **ao lado da linha** (já multiplicado pela quantidade, ex.: "2x Divine Orb"). Rolou a lista? Aperte de novo. Os preços somem com Esc, Espaço, W/A/S/D ou depois de 2 min. Gemas que ainda não têm preço passam na frente da fila do trade. Desligue em Configurações → "Runeshapes da expedição" (`runeshape_auto`).

Para testar num print da tela inteira: `.\poe2-hover-price.exe --runeshape-file print.png`.

**Lista completa:** aperte **F9** (ou bandeja → Valores dos runeshapes) para abrir um painel no canto direito da tela com **todas as recompensas de runeshape, da mais cara para a mais barata**, cada uma com as runas da receita. Não precisa passar o mouse em nada.

- A lista de receitas (283 runeshapes: moedas, gemas, runas, ligas e únicos) vem embutida no programa, extraída de [pathofexile2.th.gl](https://pathofexile2.th.gl/guides/all-runeshape-combinations). Se a GGG mudar as receitas num patch, ela precisa ser atualizada.
- Moedas, runas e ligas usam o preço do poe.ninja.
- As 58 gemas são buscadas no trade **em segundo plano**, uma a cada 20 s (nível 20 primeiro), para sobrar limite para as suas consultas. A primeira volta leva uns 20 min; os preços ficam em `runeshape_trade.json` e valem por 6 h. O título do painel mostra o andamento ("gemas no trade 12/58").
- Únicos aleatórios ("Unique Ring", "Rare Unique Item") e "5x Random Currency" não têm preço fixo e ficam de fora.

Posição e tamanho: `runeshape_x` (negativo = distância da borda direita), `runeshape_y` e `runeshape_max_items` no `config.toml`. Para ver o painel no terminal: `.\poe2-hover-price.exe --runeshapes`.

## Gemas

O poe.ninja só tem preço de gemas brutas (Uncut) e suportes de linhagem. As demais gemas vão pelo trade oficial:

- **Gema de habilidade/espírito:** lê o nome, `Level: N`, `Quality: +N%` e se está corrompida. Busca a mesma gema com nível ≥ e qualidade ≥ as dela, corrompida igual. Sem anúncios, ele tira a qualidade da busca e, depois, o nível. O rótulo avisa ("busca sem a qualidade", "busca só pelo nome").
- **Gema de suporte** (não tem nível no PoE2): busca pelo nome. Para não confundir com textos parecidos, o nome precisa ser lido sem erro de OCR.
- **Recompensas de runeshape** da expedição (ex.: Powered by Verisium, Verisium Manifestations) são gemas e são buscadas do mesmo jeito.
- **Gema bruta** ("Uncut Skill Gem" com `Level: 20` embaixo): usa o preço do poe.ninja daquele nível.

A lista de nomes de gemas vem do trade e fica no `mods_cache.json`.

## Itens mágicos e raros

Nesses itens o preço depende dos mods, então o poe.ninja não serve. O overlay faz assim:

1. **Raridade** pela cor do nome (amarelo = raro, azul = mágico). A **base** vem da 2ª linha do raro ou do meio do nome do mágico.
2. **Tier de cada mod:** cada linha de mod é comparada com os dados do jogo ([RePoE](https://repoe-fork.github.io/poe2/)). Entram a base, o valor e o nível exigido de cada tier, e T1 é o melhor tier que pode aparecer naquela base.
3. **Os 3 mods de melhor tier** viram filtros numa busca no [trade oficial](https://www.pathofexile.com/trade2): mesma base, não-único, cada mod com valor ≥ o mínimo do seu tier.
4. **Se não houver anúncios**, ele busca de novo só com os 2 melhores e avisa no rótulo ("busca com 2 de 3 mods").

O rótulo mostra na hora os tiers (T1 dourado, T2 verde). O preço aparece logo depois: ≈ mediana dos 5 mais baratos, com o número de anúncios e o mínimo. O link da busca vai para o log (bandeja → Ver log), para você abrir no navegador.

**Limite do trade:** o site permite ~5 buscas a cada 10 s e ~30 a cada 5 min, e bloqueia por até 30 min quem passa disso. O overlay:
- só busca o item quando você aperta o atalho;
- guarda resultados por 15 min;
- lê os cabeçalhos de limite do site e sempre deixa 1 de margem.

Se chegar no limite, o rótulo mostra "trade: limite, N s" e ele tenta de novo sozinho.

Na primeira execução ele baixa ~25 MB de dados de mods (fica em `mods_cache.json`, atualizado 1× por semana).

**Limitações:** o tier é calculado pelo valor. Quando dois mods somam na mesma linha (ex.: vida de um prefixo + vida de um híbrido), o valor fica fora de qualquer faixa. Nesse caso ele assume o melhor tier que o valor alcança e marca com "~". Mods de runa e implícitos são ignorados.

**Não precifica:** únicos não identificados (o tooltip só mostra a base).

## Requisitos

- Windows 10 2004+ ou Windows 11.
- PoE2 em **modo janela ou janela sem bordas** (overlays não aparecem sobre tela cheia exclusiva).
- Cliente do jogo **em inglês**, porque os nomes do poe.ninja estão em inglês.
- Recomendado: o pacote de OCR em inglês. Sem ele, o programa usa o OCR do idioma do Windows (pt-BR), que também lê alfabeto latino, só que um pouco pior. Para instalar, rode no PowerShell **como administrador**:

  ```powershell
  Add-WindowsCapability -Online -Name "Language.OCR~~~en-US~0.0.1.0"
  ```

## Compilar

Precisa do Rust (https://rustup.rs) e do Visual Studio Build Tools com C++.

```powershell
cargo build --release
```

O executável fica em `target\release\poe2-hover-price.exe` (~2 MB, ~30 MB de RAM rodando).

Se o link falhar com `LNK1104`, o caminho da pasta é longo demais para o linker do MSVC. Compile com o build num caminho curto: `$env:CARGO_TARGET_DIR="C:\t"; cargo build --release`. No primeiro uso ele cria `config.toml` ao lado do .exe.

## Usar

```powershell
.\target\release\poe2-hover-price.exe
```

| Tecla | Ação |
|---|---|
| Alt+F | lê a tela uma vez e mostra os preços |
| F8 | liga/desliga o overlay |
| F7 | mostra/oculta o painel de histórico |
| F6 | limpa o histórico |
| F9 | mostra/oculta o painel de runeshapes |

Aberto com duplo clique, ele não mostra janela de console: fica só uma **moeda dourada na bandeja**, perto do relógio (cinza quando pausado). Se ela estiver escondida, clique na setinha `^` da bandeja; dá para arrastá-la para ficar sempre visível.

- **Clique esquerdo:** abre o launcher.
- **Clique direito:** menu com Configurações, Pausado, Painel de histórico, Limpar histórico, Atualizar preços agora, Abrir pasta do programa, Ver log e Sair.

**Launcher:** abre ao iniciar o programa (desligue em "Abrir esta janela ao iniciar") e pelo clique esquerdo na moeda. Tema escuro, e no topo o status: ativo/pausado, liga, idade dos preços e andamento das gemas de runeshape. Logo abaixo ficam os botões Pausar, Histórico, Runeshapes, Atualizar preços, Abrir pasta, Ver log e Sair, e as opções em cartões com interruptores. **Salvar** grava no `config.toml` e aplica na hora, sem reiniciar. A janela continua aberta e mostra "✓ Salvo e aplicado". Opções menos usadas (idioma do OCR, posição do rótulo, altura da captura) continuam só no arquivo.

O texto que antes ia para o console fica em `poe2-hover-price.log`, ao lado do .exe (recriado a cada abertura). Aberto de um terminal, ele continua escrevendo no terminal. Só abre um overlay por vez.

### Testes e ajuste

```powershell
# testa a busca de preço sem o jogo (aceita erros de OCR)
.\poe2-hover-price.exe --lookup Divine 0rb

# em 3 s lê a tela em volta do mouse e mostra cada linha lida + o item achado;
# salva debug_capture.bmp com a imagem exata que foi para o OCR
.\poe2-hover-price.exe --ocr-test 3

# roda o OCR num print do jogo (PNG/JPG/BMP); x y = onde estava o mouse no print
.\poe2-hover-price.exe --ocr-file print.png 820 600

# tudo o que um Alt+F leria num print da tela inteira, com o mouse em x y
.\poe2-hover-price.exe --press-file print.png 820 600

# força baixar os preços agora
.\poe2-hover-price.exe --refresh
```

Se ele não reconhecer itens, rode `--ocr-test` com o mouse sobre o item no jogo e veja o que o OCR leu. Ajustes comuns em `config.toml`:

- `ocr_scale = 1.5` em 1080p, quando o texto é pequeno.
- `capture_width` maior, quando o tooltip aparece longe do mouse.
- `debug = true` (ou "Log detalhado" nas configurações) para ver no log tudo o que foi lido a cada aperto.

## Estrutura

| Arquivo | Função |
|---|---|
| `src/main.rs` | loop principal: atalho → um print → leitura → mostra os preços; atalhos; histórico |
| `src/prices.rs` | baixa e guarda os preços do poe.ninja (`/poe2/api/economy/...`), cache em disco |
| `src/matcher.rs` | encontra o nome do item nas linhas do OCR (exato, trecho ou aproximado) e lê "Stack Size" |
| `src/item.rs` | reconhece mágico/raro: raridade pela cor, base, mods e tier de cada mod |
| `src/moddata.rs` | dados de bases/mods (RePoE) + ids de stats do trade, cache `mods_cache.json` |
| `src/runeshape.rs` + `src/runeshapes.json` | receitas de runeshape, preço das recompensas e painel |
| `src/gem.rs` | reconhece gemas: nome, nível, qualidade, corrompida |
| `src/trade.rs` | busca no trade oficial com limitador de requisições e cache |
| `src/ocr.rs` | Windows.Media.Ocr + pré-processamento da imagem |
| `src/win.rs` | captura de tela GDI, monitor, detecção do jogo em foco |
| `src/overlay.rs` | janelas Win32 transparentes ao clique, fora da captura de tela |
| `src/ui.rs` | ícone na bandeja com menu e janela de configurações |
| `src/updater.rs` | atualização automática pelo GitHub Releases (verifica, baixa, confere o SHA-256 e instala) |
| `installer/` | instalador (um .exe com o programa dentro) e desinstalador |
| `build-installer.ps1`, `release.ps1` | gerar o instalador / publicar uma versão nova |
| `src/config.rs` | `config.toml`: leitura, valores padrão e gravação com comentários |
| `build.rs` | embute o manifesto que dá o visual moderno aos controles da janela |

Dados: [poe.ninja API](https://poe.ninja/docs/api).
