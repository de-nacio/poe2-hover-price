use serde::{Deserialize, Serialize};
use std::path::PathBuf;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    /// "auto" = liga temporária atual (primeira da lista do poe.ninja)
    pub league: String,
    /// auto | divine | exalted | chaos
    pub display_currency: String,
    /// Tempo com o mouse parado antes de ler o tooltip
    pub dwell_ms: u64,
    /// Largura da área capturada em volta do mouse (px)
    pub capture_width: i32,
    /// Altura da área capturada; 0 = altura inteira do monitor
    pub capture_height: i32,
    pub ocr_language: String,
    pub ocr_preprocess: bool,
    pub ocr_scale: f32,
    pub require_game_focus: bool,
    pub refresh_minutes: u64,
    pub label_offset_x: i32,
    pub label_offset_y: i32,
    pub hide_distance: i32,
    pub max_match_distance: i32,
    pub panel_x: i32,
    pub panel_y: i32,
    pub panel_max_items: usize,
    pub panel_start_visible: bool,
    pub hotkey_toggle: String,
    pub hotkey_panel: String,
    pub hotkey_clear: String,
    /// painel com o valor de todas as recompensas de runeshape
    pub hotkey_runeshape: String,
    /// < 0 = distância da borda direita do monitor principal
    pub runeshape_x: i32,
    pub runeshape_y: i32,
    pub runeshape_max_items: usize,
    /// lê a janela "Runeshape Combinations" do jogo e põe o preço ao lado de cada linha
    pub runeshape_auto: bool,
    /// abre o launcher (janela de configurações) quando o programa inicia
    pub open_launcher: bool,
    /// ritual: prende o preço em cima de cada item da janela de favores
    pub ritual_pins: bool,
    /// monstro preso por essências: preço ao lado de cada essência no painel dele
    pub essence_prices: bool,
    /// essências no stash: moldura colorida (vender / Vaal / Greater boa) e preço em cada uma
    pub stash_essences: bool,
    /// rótulo com detalhes: mods usados na busca, menor preço, categoria, aviso de OCR
    pub hud_details: bool,
    /// itens com preço do trade (brancos, mágicos, raros, gemas): só busca ao apertar o atalho
    pub trade_on_hotkey: bool,
    /// atalho que busca o preço no trade do item sob o mouse
    pub hotkey_trade: String,
    /// atualizações: "ask" (avisa), "auto" (instala sozinho fora do jogo) ou "off"
    pub update_mode: String,
    pub trade_enabled: bool,
    /// busca de mágicos/raros: cada mod com valor >= o do item menos esta % (0 = exato)
    pub trade_margin: u32,
    pub trade_status: String,
    pub trade_dwell_ms: u64,
    pub trade_cache_minutes: u64,
    pub debug: bool,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            league: "auto".into(),
            display_currency: "auto".into(),
            dwell_ms: 150,
            capture_width: 1100,
            capture_height: 0,
            ocr_language: "en-US".into(),
            ocr_preprocess: true,
            ocr_scale: 1.0,
            require_game_focus: true,
            refresh_minutes: 30,
            label_offset_x: 24,
            label_offset_y: 24,
            hide_distance: 30,
            max_match_distance: 900,
            panel_x: 20,
            panel_y: 200,
            panel_max_items: 15,
            panel_start_visible: false,
            hotkey_toggle: "F8".into(),
            hotkey_panel: "F7".into(),
            hotkey_clear: "F6".into(),
            hotkey_runeshape: "F9".into(),
            runeshape_x: -20,
            runeshape_y: 120,
            runeshape_max_items: 25,
            runeshape_auto: true,
            open_launcher: true,
            ritual_pins: true,
            essence_prices: true,
            stash_essences: true,
            hud_details: false,
            trade_on_hotkey: true,
            hotkey_trade: "Alt+F".into(),
            update_mode: "ask".into(),
            trade_enabled: true,
            trade_margin: 10,
            trade_status: "online".into(),
            trade_dwell_ms: 400,
            trade_cache_minutes: 15,
            debug: false,
        }
    }
}

/// Arquivo config.toml com comentários e os valores de `c`.
pub fn render(c: &Config) -> String {
    let q = |s: &str| toml::Value::String(s.to_string()).to_string();
    format!(
        r#"# poe2-hover-price - configuração
# Também dá para editar pela janela de configurações (ícone na bandeja).
# Apague este arquivo para voltar aos padrões.

# Liga do poe.ninja. "auto" = liga temporária atual. Ex.: "Standard"
league = {league}

# Moeda exibida: auto | divine | exalted | chaos
# auto = divine se valer >= 1 div, senão exalted
display_currency = {display_currency}

# Milissegundos com o mouse parado antes de ler o tooltip
dwell_ms = {dwell_ms}

# Área capturada em volta do mouse para achar o tooltip (pixels físicos)
capture_width = {capture_width}
capture_height = {capture_height}          # 0 = altura inteira do monitor

# OCR do Windows. Se o pacote en-US não estiver instalado, usa o idioma do Windows.
ocr_language = {ocr_language}
ocr_preprocess = {ocr_preprocess}       # escala de cinza + inverte cores (ajuda o OCR)
ocr_scale = {ocr_scale:?}             # 1.5 ou 2.0 ajudam em 1080p, mas deixam mais lento

# Só lê a tela quando o Path of Exile está em foco
require_game_focus = {require_game_focus}

# Atualização dos preços (minutos)
refresh_minutes = {refresh_minutes}

# Posição do preço em relação ao mouse
label_offset_x = {label_offset_x}
label_offset_y = {label_offset_y}
hide_distance = {hide_distance}          # some quando o mouse anda mais que isso
max_match_distance = {max_match_distance}    # ignora nomes reconhecidos longe demais do mouse

# Painel de histórico (ritual, expedição, stash): itens vistos ordenados por valor
panel_x = {panel_x}
panel_y = {panel_y}
panel_max_items = {panel_max_items}
panel_start_visible = {panel_start_visible}

# Atalhos (F1..F24)
hotkey_toggle = {hotkey_toggle}        # liga/desliga o overlay
hotkey_panel = {hotkey_panel}         # mostra/oculta o painel de histórico
hotkey_clear = {hotkey_clear}         # limpa o histórico

# Painel de runeshapes da expedição: valor de todas as recompensas, sem passar o mouse.
# Moedas, runas e ligas vêm do poe.ninja; gemas são buscadas aos poucos no trade.
hotkey_runeshape = {hotkey_runeshape}     # mostra/oculta o painel
runeshape_x = {runeshape_x}            # negativo = distância da borda direita da tela
runeshape_y = {runeshape_y}
runeshape_max_items = {runeshape_max_items}
# Com a janela "Runeshape Combinations" aberta, mostra o preço ao lado de cada linha.
# Lê o lado esquerdo da tela ~1x por segundo enquanto o jogo está em foco.
runeshape_auto = {runeshape_auto}

# Ritual: com a janela de favores aberta, o preço de cada item em que você passa o mouse
# fica preso em cima dele, e o mais valioso ganha destaque
ritual_pins = {ritual_pins}

# Monstro preso por essências: com o mouse nele, o preço de cada essência aparece ao lado
# do nome no painel do monstro (topo da tela), e o total quando há mais de uma
essence_prices = {essence_prices}

# Essências no stash: reconhece cada uma pelo ícone e mostra o preço e uma moldura,
# pela conta com os preços do poe.ninja e as receitas do Forgemaster:
# vermelho = vender, azul = subir (3 iguais = 1 do nível acima), verde = fundir
# (3 Greater/Perfect = 1 aleatória do mesmo nível); "a→b" = vale a, passa a valer b
stash_essences = {stash_essences}

# Rótulo com detalhes: mods usados na busca, menor preço, categoria e aviso de OCR
hud_details = {hud_details}

# Itens cujo preço vem do trade (brancos, mágicos, raros, não identificados, gemas):
# true = só busca quando você aperta o atalho (evita gastar o limite do trade à toa);
# false = busca sozinho ao parar o mouse. Itens do poe.ninja sempre aparecem só com o mouse.
trade_on_hotkey = {trade_on_hotkey}
hotkey_trade = {hotkey_trade}

# Abre a janela do launcher ao iniciar (depois ela fica no ícone da bandeja)
open_launcher = {open_launcher}

# Atualizações pelo GitHub: "ask" = avisa na bandeja, "auto" = instala sozinho
# (só com o jogo fora de foco), "off" = não procura
update_mode = {update_mode}

# Itens mágicos e raros: lê os mods e busca no trade o item completo: todos os mods,
# cada um com valor >= o do item menos trade_margin % (resistências, vida e mana viram
# totais). Sem anúncios, tenta qualquer base da categoria e depois N-1 e N-2 mods.
# O trade permite ~30 buscas a cada 5 min; buscas repetidas usam cache.
trade_enabled = {trade_enabled}
trade_margin = {trade_margin}          # % abaixo do valor de cada mod
trade_status = {trade_status}     # online | securable (só compra instantânea) | any
trade_dwell_ms = {trade_dwell_ms}        # tempo extra parado no item antes de buscar no trade
trade_cache_minutes = {trade_cache_minutes}

# Log detalhado (linhas lidas pelo OCR); o --ocr-test salva debug_capture.bmp
debug = {debug}
"#,
        league = q(&c.league),
        display_currency = q(&c.display_currency),
        dwell_ms = c.dwell_ms,
        capture_width = c.capture_width,
        capture_height = c.capture_height,
        ocr_language = q(&c.ocr_language),
        ocr_preprocess = c.ocr_preprocess,
        ocr_scale = c.ocr_scale,
        require_game_focus = c.require_game_focus,
        refresh_minutes = c.refresh_minutes,
        label_offset_x = c.label_offset_x,
        label_offset_y = c.label_offset_y,
        hide_distance = c.hide_distance,
        max_match_distance = c.max_match_distance,
        panel_x = c.panel_x,
        panel_y = c.panel_y,
        panel_max_items = c.panel_max_items,
        panel_start_visible = c.panel_start_visible,
        hotkey_toggle = q(&c.hotkey_toggle),
        hotkey_panel = q(&c.hotkey_panel),
        hotkey_clear = q(&c.hotkey_clear),
        hotkey_runeshape = q(&c.hotkey_runeshape),
        runeshape_x = c.runeshape_x,
        runeshape_y = c.runeshape_y,
        runeshape_max_items = c.runeshape_max_items,
        runeshape_auto = c.runeshape_auto,
        open_launcher = c.open_launcher,
        ritual_pins = c.ritual_pins,
        essence_prices = c.essence_prices,
        stash_essences = c.stash_essences,
        hud_details = c.hud_details,
        trade_on_hotkey = c.trade_on_hotkey,
        hotkey_trade = q(&c.hotkey_trade),
        update_mode = q(&c.update_mode),
        trade_enabled = c.trade_enabled,
        trade_margin = c.trade_margin,
        trade_status = q(&c.trade_status),
        trade_dwell_ms = c.trade_dwell_ms,
        trade_cache_minutes = c.trade_cache_minutes,
        debug = c.debug,
    )
}

pub fn path() -> PathBuf {
    app_dir().join("config.toml")
}

pub fn save(c: &Config) -> std::io::Result<()> {
    std::fs::write(path(), render(c))
}

pub fn app_dir() -> PathBuf {
    std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|p| p.to_path_buf()))
        .unwrap_or_else(|| PathBuf::from("."))
}

pub fn load() -> Config {
    let path = path();
    match std::fs::read_to_string(&path) {
        Ok(text) => match toml::from_str::<Config>(&text) {
            Ok(cfg) => {
                // arquivo de uma versão anterior: acrescenta as opções novas (com comentários)
                let have: Vec<String> = toml::from_str::<toml::Table>(&text).map(|t| t.keys().cloned().collect()).unwrap_or_default();
                let all = serde_json::to_value(&cfg).ok().and_then(|v| v.as_object().map(|m| m.keys().cloned().collect::<Vec<_>>())).unwrap_or_default();
                if all.iter().any(|k| !have.contains(k)) {
                    match save(&cfg) {
                        Ok(()) => println!("[config] opções novas acrescentadas em {}", path.display()),
                        Err(e) => eprintln!("[config] não consegui atualizar {}: {e}", path.display()),
                    }
                }
                cfg
            }
            Err(e) => {
                eprintln!("[config] erro em {}: {e}. Usando padrões.", path.display());
                Config::default()
            }
        },
        Err(_) => {
            if let Err(e) = save(&Config::default()) {
                eprintln!("[config] não consegui criar {}: {e}", path.display());
            } else {
                println!("[config] criado {}", path.display());
            }
            Config::default()
        }
    }
}

/// "F1".."F24" ou "0x7B" -> código de tecla virtual
/// Atalho com modificadores: "Ctrl+F", "Alt+Shift+D", "F8". -> (ctrl, alt, shift, tecla virtual)
pub fn parse_combo(s: &str) -> Option<(bool, bool, bool, i32)> {
    let up = s.trim().to_ascii_uppercase();
    let parts: Vec<&str> = up.split('+').map(str::trim).filter(|p| !p.is_empty()).collect();
    let (key, mods) = parts.split_last()?;
    let (mut ctrl, mut alt, mut shift) = (false, false, false);
    for m in mods {
        match *m {
            "CTRL" | "CONTROL" => ctrl = true,
            "ALT" => alt = true,
            "SHIFT" => shift = true,
            _ => return None,
        }
    }
    let vk = match key.as_bytes() {
        [c] if c.is_ascii_uppercase() || c.is_ascii_digit() => *c as i32,
        _ => parse_hotkey(key)?,
    };
    Some((ctrl, alt, shift, vk))
}

pub fn parse_hotkey(s: &str) -> Option<i32> {
    let s = s.trim().to_ascii_uppercase();
    if let Some(hex) = s.strip_prefix("0X") {
        return i32::from_str_radix(hex, 16).ok();
    }
    if let Some(n) = s.strip_prefix('F') {
        let n: i32 = n.parse().ok()?;
        if (1..=24).contains(&n) {
            return Some(0x70 + n - 1);
        }
    }
    None
}
