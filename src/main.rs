//! poe2-hover-price: aponte para o item, aperte o atalho (Alt+F), veja o preço.
//!
//! Regra da GGG (https://www.pathofexile.com/developer/docs#policy): a tela só pode ser lida uma
//! vez por tecla apertada. Por isso existe um único lugar que tira o print (`Shot::take`), chamado
//! só no aperto do atalho. Nada de leitura por tempo, por movimento do mouse ou nova tentativa.
//!
//! Fluxo: atalho -> um print do monitor -> OCR do Windows em pedaços desse print ->
//!   - item com preço por nome (currency, omen, único...) -> preço do poe.ninja
//!   - item mágico/raro -> tier de cada mod -> busca no trade com os 3 melhores tiers

mod config;
mod essence;
mod gem;
mod icons;
mod item;
mod matcher;
mod moddata;
mod ocr;
mod overlay;
mod prices;
mod ritual;
mod runeshape;
mod stash;
mod trade;
mod ui;
mod updater;
mod win;

use config::Config;
use gem::GemInfo;
use item::{ItemInfo, Rarity};
use matcher::Found;
use moddata::ModIndex;
use overlay::{Line, Overlay, GOLD, GRAY, GREEN, WHITE};
use prices::{PriceDb, PriceEntry};
use serde_json::Value;
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, RwLock};
use std::time::{Duration, Instant};
use trade::TradeOut;
use windows::Win32::Foundation::{POINT, RECT};
use windows::Win32::System::WinRT::{RoInitialize, RO_INIT_MULTITHREADED};
use windows::Win32::UI::HiDpi::{SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2};
use windows::Win32::UI::Input::KeyboardAndMouse::GetAsyncKeyState;
use windows::Win32::UI::WindowsAndMessaging::GetCursorPos;

type SharedDb = Arc<RwLock<Arc<PriceDb>>>;
type SharedMods = Arc<RwLock<Option<Arc<ModIndex>>>>;
/// configuração atual; a janela de configurações troca o conteúdo
type SharedCfg = Arc<RwLock<Config>>;
/// preços das gemas dos runeshapes, buscados aos poucos no trade
type SharedRs = Arc<RwLock<runeshape::GemPrices>>;

enum Detection {
    Priced(Found),
    Item(ItemInfo),
    Gem(GemInfo),
}

/// O print tirado no aperto do atalho (monitor inteiro). Toda a leitura sai dele.
struct Shot {
    px: Vec<u8>,
    m: RECT,
}

impl Shot {
    /// Único ponto do overlay que olha a tela: um aperto do atalho = uma chamada.
    fn take(p: POINT) -> Result<Self, String> {
        let m = win::monitor_rect(p);
        let px = win::capture(m.left, m.top, m.right - m.left, m.bottom - m.top)?;
        Ok(Self { px, m })
    }

    /// Pedaço do print; `rect` em coordenadas da tela, dentro do monitor.
    fn crop(&self, (x, y, w, h): (i32, i32, i32, i32)) -> Vec<u8> {
        let mw = self.m.right - self.m.left;
        let (x, y) = (x - self.m.left, y - self.m.top);
        let mut out = Vec::with_capacity((w * h * 4) as usize);
        for row in y..y + h {
            let start = ((row * mw + x) * 4) as usize;
            out.extend_from_slice(&self.px[start..start + (w * 4) as usize]);
        }
        out
    }
}

struct ScanReq {
    shot: Shot,
    cursor: POINT,
    /// mouse em cima de um item da grade do ritual já lida: o tooltip cobre parte dela
    skip_grid: bool,
    /// idem para as essências do stash
    skip_stash: bool,
}

struct TradeReq {
    key: String,
    /// (quantos mods, query) — tenta em ordem enquanto não houver anúncios
    queries: Vec<(usize, Value)>,
}

struct TradeRes {
    key: String,
    out: TradeOut,
    used: usize,
}

fn main() {
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    }
    let cfg = config::load();
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        Some("--lookup") => cli_lookup(&cfg, &args[1..].join(" ")),
        Some("--ocr-file") => cli_ocr_file(&cfg, &args[1..]),
        Some("--ocr-test") => cli_ocr_test(&cfg, args.get(1).and_then(|s| s.parse().ok()).unwrap_or(3)),
        Some("--refresh") => {
            let db = fetch_and_save(&cfg);
            println!("{} itens com preço na liga '{}'", db.items.len(), db.league);
        }
        Some("--runeshape-file") => cli_runeshape_file(&cfg, &args[1..]),
        Some("--ritual-file") => cli_ritual_file(&cfg, &args[1..]),
        Some("--essence-file") => cli_essence_file(&cfg, &args[1..]),
        Some("--stash-file") => cli_stash_file(&cfg, &args[1..]),
        Some("--press-file") => cli_press_file(&cfg, &args[1..]),
        Some("--hud-gallery") => cli_hud_gallery(&cfg, &args[1..]),
        Some("--runeshapes") => {
            let db = load_db_blocking(&cfg);
            let gp = runeshape::GemPrices::load();
            let lines = runeshape::panel_lines(&db, &gp, &cfg.display_currency, cfg.runeshape_max_items, &cfg.hotkey_runeshape, |_| 0);
            for l in lines {
                println!("{}", l.text);
            }
        }
        Some("--settings-snapshot") => {
            let out = args.get(1).cloned().unwrap_or_else(|| "settings.bmp".into());
            let status = ui::Status {
                league: "Conquerors of Wraeclast".into(),
                items: 1201,
                age_secs: 720,
                gems_done: 23,
                gems_total: 58,
                ..Default::default()
            };
            let num = |i: usize| args.get(i).and_then(|a| a.parse::<i32>().ok());
            let size = num(2).zip(num(3));
            if args.iter().any(|a| a == "adv") {
                ui::set_advanced(true);
            }
            match ui::snapshot(&cfg, &["Conquerors of Wraeclast".into()], status, std::path::Path::new(&out), size, num(4).unwrap_or(0)) {
                Ok(()) => println!("salvo em {out}"),
                Err(e) => eprintln!("erro: {e}"),
            }
        }
        Some("-h") | Some("--help") => print_help(),
        _ => run(cfg),
    }
}

fn print_help() {
    println!(
        "poe2-hover-price\n\
         \n  (sem argumentos)        roda o overlay\
         \n  --lookup <nome>         testa a busca de preço por texto (ex.: --lookup Divine 0rb)\
         \n  --ocr-test [segundos]   espera N s, lê a tela em volta do mouse e mostra o que achou\
         \n  --ocr-file <img> [x y]  roda tudo num print (png/jpg/bmp); x y = posição do mouse no print\
         \n  --refresh               baixa os preços agora\
         \n  --runeshapes            mostra o painel de runeshapes no terminal\n"
    );
}

// ---------------- preços e dados ----------------

fn fetch_and_save(cfg: &Config) -> PriceDb {
    println!("[preços] baixando do poe.ninja...");
    match prices::fetch_all(&cfg.league) {
        Ok(db) => {
            prices::save_cache(&db);
            println!("[preços] {} itens, liga '{}'", db.items.len(), db.league);
            db
        }
        Err(e) => {
            eprintln!("[preços] falhou: {e}");
            prices::load_cache().unwrap_or_default()
        }
    }
}

fn league_ok(cfg: &Config, db: &PriceDb) -> bool {
    cfg.league.eq_ignore_ascii_case("auto") || db.league == cfg.league
}

fn load_db_blocking(cfg: &Config) -> PriceDb {
    match prices::load_cache() {
        Some(db) if league_ok(cfg, &db) && db.age_secs() < cfg.refresh_minutes * 60 && !db.by_id.is_empty() => db,
        _ => fetch_and_save(cfg),
    }
}

/// Mantém os preços atualizados. Uma mensagem em `wake` força a atualização na hora.
fn spawn_refresher(scfg: SharedCfg, shared: SharedDb, wake: Receiver<()>) {
    std::thread::spawn(move || {
        let mut force = false;
        loop {
            let cfg = scfg.read().unwrap().clone();
            let (age, ok) = {
                let db = shared.read().unwrap();
                (db.age_secs(), league_ok(&cfg, &db) && !db.items.is_empty() && !db.by_id.is_empty())
            };
            let period = cfg.refresh_minutes.max(5) * 60;
            let wait = if force || !ok || age >= period {
                let db = fetch_and_save(&cfg);
                let good = !db.items.is_empty();
                if good {
                    *shared.write().unwrap() = Arc::new(db);
                }
                if good { period } else { 120 }
            } else {
                period - age
            };
            force = match wake.recv_timeout(Duration::from_secs(wait)) {
                Ok(()) => true,
                Err(mpsc::RecvTimeoutError::Timeout) => false,
                Err(mpsc::RecvTimeoutError::Disconnected) => return,
            };
        }
    });
}

fn load_mods() -> Option<Arc<ModIndex>> {
    match moddata::load_or_download() {
        Ok(d) => Some(Arc::new(ModIndex::new(d))),
        Err(e) => {
            eprintln!("[mods] sem dados de mods ({e}); itens raros/mágicos desativados");
            None
        }
    }
}

// ---------------- leitura da tela ----------------

fn scan_rect(cfg: &Config, m: RECT, p: POINT) -> (i32, i32, i32, i32) {
    let (mw, mh) = (m.right - m.left, m.bottom - m.top);
    let w = cfg.capture_width.clamp(100, mw);
    let x = (p.x - w / 2).clamp(m.left, m.right - w);
    let (y, h) = if cfg.capture_height <= 0 {
        (m.top, mh)
    } else {
        let h = cfg.capture_height.clamp(100, mh);
        ((p.y - h / 2).clamp(m.top, m.bottom - h), h)
    };
    (x, y, w, h)
}

struct Analysis {
    det: Option<Detection>,
    lines: Vec<matcher::OcrLine>,
    /// imagem exatamente como foi para o OCR
    img: Vec<u8>,
    w: i32,
    h: i32,
}

/// OCR + reconhecimento numa imagem BGRA; (cx, cy) = posição do mouse dentro da imagem.
#[allow(clippy::too_many_arguments)]
fn analyze(
    cfg: &Config,
    engine: &ocr::Ocr,
    db: &PriceDb,
    mods: Option<&ModIndex>,
    raw: Vec<u8>,
    w: i32,
    h: i32,
    cx: f32,
    cy: f32,
) -> Result<Analysis, String> {
    let mut img = raw.clone();
    if cfg.ocr_preprocess {
        ocr::preprocess(&mut img);
    }
    let max_dim = ocr::Ocr::max_dimension() as f32;
    let scale = cfg.ocr_scale.clamp(0.5, 3.0).min(max_dim / w.max(h) as f32);
    let (img, iw, ih) = if (scale - 1.0).abs() > 0.01 {
        ocr::upscale(&img, w, h, scale)
    } else {
        (img, w, h)
    };
    let mut lines = engine.recognize(&img, iw, ih).map_err(|e| format!("OCR: {e}"))?;
    for l in &mut lines {
        l.x /= scale;
        l.y /= scale;
        l.w /= scale;
        l.h /= scale;
    }
    let max_dist = cfg.max_match_distance as f32;
    let priced = matcher::find(db, &lines, cx, cy, max_dist);
    let item = mods.and_then(|m| item::analyze(m, &lines, &raw, w, h, cx, cy, max_dist));
    let gem = mods.and_then(|m| gem::analyze(m, &lines, cx, cy, max_dist));
    let det = choose(priced, item, gem);
    Ok(Analysis { det, lines, img, w: iw, h: ih })
}

/// Qual leitura vale quando mais de uma achou algo.
fn choose(priced: Option<Found>, item: Option<ItemInfo>, gem: Option<GemInfo>) -> Option<Detection> {
    let unique = item.as_ref().is_some_and(|i| i.rarity == Rarity::Unique);
    // brancos, mágicos e raros; únicos só quando não identificados (sem nome não há preço direto)
    let item = item.filter(|i| match i.rarity {
        Rarity::Normal | Rarity::Magic | Rarity::Rare => true,
        Rarity::Unique => i.unidentified,
    });
    let (item_d, gem_d) = (item.as_ref().map(|i| i.dist), gem.as_ref().map(|g| g.dist));
    if let Some(p) = priced {
        // nome com preço no poe.ninja (único, gema bruta, suporte de linhagem...) ganha,
        // a não ser que outra leitura esteja bem mais perto do mouse
        let near = |d: Option<f32>| d.map_or(true, |d| p.dist <= d + 60.0);
        // o poe.ninja dá o preço da base (ex.: "Breach Tablet"); mágico/raro com mods vai pelo trade
        let base_only = item.as_ref().is_some_and(|i| {
            matches!(i.rarity, Rarity::Magic | Rarity::Rare)
                && !i.unidentified
                && !i.trade_mods().is_empty()
                && prices::normalize(&p.entry.name) == prices::normalize(&i.base)
        });
        if !base_only && (unique || (near(item_d) && near(gem_d))) {
            return Some(Detection::Priced(p));
        }
    }
    match (item, gem) {
        (Some(i), Some(g)) if g.dist < i.dist => Some(Detection::Gem(g)),
        (Some(i), _) => Some(Detection::Item(i)),
        (None, Some(g)) => Some(Detection::Gem(g)),
        (None, None) => None,
    }
}

/// O que foi achado num print, na ordem em que fica pronto.
enum Scan {
    /// a janela de favores do ritual está aberta?
    Ritual(bool),
    /// item sob o mouse
    Item(Option<Detection>, u128),
    /// grade do ritual: casas ocupadas e itens reconhecidos pelo ícone (com valor)
    RitualItems(ritual::Grid, Vec<bool>, Vec<(ritual::Found, f64)>),
    /// linhas da janela de runeshapes
    Rows(Vec<runeshape::Row>),
    /// essências reconhecidas no stash
    Stash(Vec<stash::Mark>),
    /// essências do monstro preso sob o mouse
    Essences(Vec<essence::EssRow>),
    Fail(String),
    /// acabou esta leitura
    Done,
}

/// Lê tudo o que interessa num print: o item sob o mouse e as janelas do jogo abertas.
fn read_shot(
    cfg: &Config,
    engine: &ocr::Ocr,
    db: &PriceDb,
    mods: Option<&ModIndex>,
    icons: &icons::IconDb,
    req: &ScanReq,
    mut emit: impl FnMut(Scan),
) {
    let (shot, m) = (&req.shot, req.shot.m);
    let screen_h = (m.bottom - m.top) as f32;
    // o ritual vem antes do item: se a janela está aberta, o preço do item fica preso nela
    let anchor = if cfg.ritual_pins {
        let r = ritual::title_rect(m);
        scan_ritual(engine, r, shot.crop(r))
    } else {
        None
    };
    emit(Scan::Ritual(anchor.is_some()));

    // monstro preso: não há item sob o mouse, e o nome do monstro pode parecer um
    if cfg.essence_prices && anchor.is_none() && !req.skip_grid {
        let r = essence::panel_rect(m);
        let img = shot.crop(r);
        if essence::has_essence_color(&img, r.2 as usize, r.3 as usize) {
            let rows = scan_essences(cfg, engine, db, r, img);
            if !rows.is_empty() {
                return emit(Scan::Essences(rows));
            }
        }
    }

    let t = Instant::now();
    let r = scan_rect(cfg, m, req.cursor);
    let (cx, cy) = ((req.cursor.x - r.0) as f32, (req.cursor.y - r.1) as f32);
    match analyze(cfg, engine, db, mods, shot.crop(r), r.2, r.3, cx, cy) {
        Ok(a) => {
            if cfg.debug {
                println!("--- OCR ({} linhas, {} ms)", a.lines.len(), t.elapsed().as_millis());
                for l in &a.lines {
                    println!("  [{:>4.0},{:>4.0}] {}", l.x, l.y, l.text);
                }
            }
            emit(Scan::Item(a.det, t.elapsed().as_millis()));
        }
        Err(e) => return emit(Scan::Fail(e)),
    }

    // só uma janela dessas fica aberta por vez: achou uma, não procura as outras
    if anchor.is_some() || req.skip_grid {
        if let (Some(a), false) = (anchor, req.skip_grid) {
            let r = ritual::grid_capture_rect(a, m);
            if let Some((g, occ, items)) = read_ritual_grid(db, icons, &shot.crop(r), r, a, screen_h) {
                emit(Scan::RitualItems(g, occ, items));
            }
        }
        return;
    }
    if cfg.runeshape_auto {
        let r = rows_rect(m);
        let rows = scan_rows(cfg, engine, r, shot.crop(r));
        if !rows.is_empty() {
            return emit(Scan::Rows(rows));
        }
    }
    if req.skip_stash {
        return;
    }
    if cfg.stash_essences {
        let r = stash::stash_rect(m);
        let marks = stash::read(&shot.crop(r), r.2 as usize, r.3 as usize, r.0, r.1, screen_h, db, &icons.icons);
        if !marks.is_empty() {
            return emit(Scan::Stash(marks));
        }
    }
}

/// Lê os prints que o loop principal manda (um por aperto do atalho).
fn spawn_worker(scfg: SharedCfg, shared: SharedDb, mods: SharedMods, icons: icons::SharedIcons, rx: Receiver<ScanReq>, tx: Sender<Scan>) {
    std::thread::spawn(move || {
        unsafe {
            let _ = RoInitialize(RO_INIT_MULTITHREADED);
        }
        let mut lang = String::new();
        let mut engine: Option<ocr::Ocr> = None;
        for req in rx {
            let cfg = scfg.read().unwrap().clone();
            if engine.is_none() || lang != cfg.ocr_language {
                lang = cfg.ocr_language.clone();
                engine = match ocr::Ocr::new(&lang) {
                    Ok(e) => {
                        println!("[ocr] idioma: {}", e.lang);
                        Some(e)
                    }
                    Err(e) => {
                        let _ = tx.send(Scan::Fail(e.to_string()));
                        None
                    }
                };
            }
            if let Some(e) = &engine {
                let db = shared.read().unwrap().clone();
                let md = mods.read().unwrap().clone();
                let ic = icons.read().unwrap().clone();
                read_shot(&cfg, e, &db, md.as_deref(), &ic, &req, |s| {
                    let _ = tx.send(s);
                });
            }
            let _ = tx.send(Scan::Done);
        }
    });
}

/// Parte da tela onde o jogo abre a janela "Runeshape Combinations" (lado esquerdo).
fn rows_rect(m: RECT) -> (i32, i32, i32, i32) {
    let (mw, mh) = (m.right - m.left, m.bottom - m.top);
    (m.left, m.top + mh * 6 / 100, mw * 31 / 100, mh * 84 / 100)
}

/// Lê a janela de runeshapes do jogo e devolve as linhas achadas (posições na tela).
fn scan_rows(cfg: &Config, engine: &ocr::Ocr, rect: (i32, i32, i32, i32), mut img: Vec<u8>) -> Vec<runeshape::Row> {
    let (x, y, w, h) = rect;
    if cfg.ocr_preprocess {
        ocr::preprocess(&mut img);
    }
    let Ok(lines) = engine.recognize(&img, w, h) else { return Vec::new() };
    let mut rows = runeshape::find_rows(&lines);
    for r in &mut rows {
        r.y += y as f32;
        r.right += x as f32;
    }
    rows
}

/// Lê o painel do monstro no topo da tela e devolve as essências (posições na tela).
fn scan_essences(cfg: &Config, engine: &ocr::Ocr, db: &PriceDb, rect: (i32, i32, i32, i32), mut img: Vec<u8>) -> Vec<essence::EssRow> {
    let (x, y, w, h) = rect;
    if cfg.ocr_preprocess {
        ocr::preprocess(&mut img);
    }
    let Ok(lines) = engine.recognize(&img, w, h) else { return Vec::new() };
    let mut rows = essence::find(&lines, db);
    for r in &mut rows {
        r.y += y as f32;
        r.right += x as f32;
    }
    rows
}

/// Preço ao lado de cada essência (depois do ícone) e o total quando há mais de uma.
fn essence_lines(cfg: &Config, db: &PriceDb, rows: &[essence::EssRow]) -> (Vec<Line>, i32, i32) {
    let lh = overlay::small_line_height();
    let top = rows.iter().map(|r| (r.y + r.h / 2.0) as i32 - lh / 2).min().unwrap_or(0);
    // o ícone da essência fica logo depois do texto, mais ou menos do tamanho de 1,6 linha
    let right = rows.iter().map(|r| (r.right + r.h * 1.8) as i32).max().unwrap_or(0);
    let mode = cfg.display_currency.as_str();
    let priced: Vec<f64> = rows.iter().filter_map(|r| r.value).collect();
    let best = rows
        .iter()
        .enumerate()
        .filter_map(|(i, r)| r.value.map(|v| (i, v)))
        .max_by(|a, b| a.1.total_cmp(&b.1))
        .map(|(i, _)| i)
        .filter(|_| priced.len() > 1);
    let mut lines: Vec<Line> = rows
        .iter()
        .enumerate()
        .map(|(i, r)| {
            let at = (r.y + r.h / 2.0) as i32 - lh / 2 - top;
            let line = match r.value {
                Some(v) if best == Some(i) => Line::small(format!("★ {}", prices::fmt_value(db, v, mode)), value_color(db, v)).hl(),
                Some(v) => Line::small(prices::fmt_value(db, v, mode), value_color(db, v)),
                None => Line::small("—", GRAY),
            };
            line.at(at)
        })
        .collect();
    if priced.len() > 1 {
        let total: f64 = priced.iter().sum();
        let last = rows.iter().map(|r| (r.y + r.h / 2.0) as i32 - lh / 2 - top).max().unwrap_or(0);
        lines.push(Line::small(format!("= {}", prices::fmt_value(db, total, mode)), GRAY).at(last + lh + 4));
    }
    (lines, right + 8, top)
}

/// A janela "Favours" do ritual está na tela?
/// Procura o título da janela de favores; devolve onde ele está na tela.
fn scan_ritual(engine: &ocr::Ocr, rect: (i32, i32, i32, i32), img: Vec<u8>) -> Option<(f32, f32, bool)> {
    let (x, y, w, h) = rect;
    let lines = engine.recognize(&img, w, h).ok()?;
    ritual::anchor(&lines, x as f32, y as f32)
}

/// Lê a grade do ritual e reconhece os itens pelo ícone. `img` é o pedaço da tela em `rect`.
fn read_ritual_grid(
    db: &PriceDb,
    icons: &icons::IconDb,
    img: &[u8],
    rect: (i32, i32, i32, i32),
    anchor: (f32, f32, bool),
    screen_h: f32,
) -> Option<(ritual::Grid, Vec<bool>, Vec<(ritual::Found, f64)>)> {
    let im = ritual::Img { px: img, w: rect.2 as usize, h: rect.3 as usize, ox: rect.0, oy: rect.1 };
    let g = ritual::find_grid(&im, anchor, screen_h)?;
    let occ = ritual::occupancy(&im, &g)?;
    let found = ritual::match_items(&im, &g, &occ, &icons.icons)
        .into_iter()
        .filter_map(|f| {
            let v = db.items.get(&prices::normalize(&f.name))?.min;
            Some((f, v))
        })
        .collect();
    Some((g, occ, found))
}

/// Preço ao lado de cada linha, alinhado com ela. Devolve (linhas, x, y) para o overlay.
fn row_lines(cfg: &Config, db: &PriceDb, gp: &runeshape::GemPrices, rows: &[runeshape::Row]) -> (Vec<Line>, i32, i32) {
    let lh = overlay::small_line_height();
    let top = rows.iter().map(|r| (r.y + r.h / 2.0) as i32 - lh / 2).min().unwrap_or(0);
    let right = rows.iter().map(|r| r.right as i32).max().unwrap_or(0);
    // o mais valioso da janela ganha destaque (só se houver mais de uma linha com preço)
    let values: Vec<Option<f64>> = rows.iter().map(|r| runeshape::row_value(db, gp, r)).collect();
    let priced = values.iter().flatten().count();
    let best = values
        .iter()
        .enumerate()
        .filter_map(|(i, v)| v.map(|v| (i, v)))
        .max_by(|a, b| a.1.total_cmp(&b.1))
        .map(|(i, _)| i)
        .filter(|_| priced > 1);
    let lines = rows
        .iter()
        .zip(&values)
        .enumerate()
        .map(|(i, (r, v))| {
            let at = (r.y + r.h / 2.0) as i32 - lh / 2 - top;
            let line = match *v {
                Some(v) if best == Some(i) => {
                    Line::small(format!("★ {}", prices::fmt_value(db, v, &cfg.display_currency)), value_color(db, v)).hl()
                }
                Some(v) => Line::small(prices::fmt_value(db, v, &cfg.display_currency), value_color(db, v)),
                None if r.recipe.needs_trade() => Line::small("…", GRAY),
                None => Line::small("—", GRAY),
            };
            line.at(at)
        })
        .collect();
    (lines, right + 18, top)
}

/// Tamanho aproximado de uma casa da grade do jogo (~5% da altura do monitor).
fn cell_size(p: POINT) -> i32 {
    let m = win::monitor_rect(p);
    ((m.bottom - m.top) * 5 / 100).max(20)
}

/// Etiquetas do ritual: o preço de cada item preso onde ele está; o mais valioso em destaque.
fn pin_lines(cfg: &Config, db: &PriceDb, pins: &ritual::Pins) -> Vec<(i32, i32, Line)> {
    let best = pins.best();
    pins.items
        .iter()
        .enumerate()
        .map(|(i, p)| {
            let text = prices::fmt_value(db, p.value, &cfg.display_currency);
            let line = if best == Some(i) {
                Line::small(format!("★ {text}"), value_color(db, p.value)).hl()
            } else {
                Line::small(text, value_color(db, p.value))
            };
            (p.x, p.y, line)
        })
        .collect()
}

/// Uma busca de gema de runeshape a cada tanto, em segundo plano: ~15 de 30 buscas a cada
/// 5 min ficam livres para os itens que você consulta.
const RUNESHAPE_EVERY: Duration = Duration::from_secs(20);

fn spawn_trade(scfg: SharedCfg, shared: SharedDb, rs: SharedRs, rx: Receiver<TradeReq>, tx: Sender<TradeRes>) {
    std::thread::spawn(move || {
        let mut t = trade::Trade::new(scfg.read().unwrap().trade_cache_minutes);
        // começa depois de uns segundos, para não competir com a primeira consulta
        let mut bg_after = Instant::now() + Duration::from_secs(10);
        loop {
            let mut req = match rx.recv_timeout(Duration::from_millis(500)) {
                Ok(r) => r,
                Err(mpsc::RecvTimeoutError::Timeout) => {
                    if Instant::now() >= bg_after {
                        // gema na tela do jogo esperando preço: vai mais rápido
                        let hurry = rs.read().unwrap().has_wanted(&shared.read().unwrap().league, prices::now_secs());
                        bg_after = Instant::now() + if hurry { Duration::from_secs(4) } else { RUNESHAPE_EVERY };
                        if let Some(wait) = runeshape_job(&mut t, &scfg, &shared, &rs) {
                            bg_after = Instant::now() + wait.max(Duration::from_secs(4));
                        }
                    }
                    continue;
                }
                Err(mpsc::RecvTimeoutError::Disconnected) => return,
            };
            // só a busca mais recente importa
            while let Ok(newer) = rx.try_recv() {
                req = newer;
            }
            t.set_cache_minutes(scfg.read().unwrap().trade_cache_minutes);
            let db = shared.read().unwrap().clone();
            let (out, used) = run_queries(&mut t, &db, &req.queries);
            match &out {
                TradeOut::Prices { total, url, .. } => println!("[trade] {total} anúncios · {url}"),
                TradeOut::Throttled(s) => println!("[trade] limite de requisições, aguardando {s} s"),
                TradeOut::Error(e) => eprintln!("[trade] {e}"),
            }
            let _ = tx.send(TradeRes { key: req.key, out, used });
        }
    });
}

/// Busca o preço de uma gema de runeshape. Devolve quanto esperar se o trade pediu calma.
fn runeshape_job(t: &mut trade::Trade, scfg: &SharedCfg, shared: &SharedDb, rs: &SharedRs) -> Option<Duration> {
    let cfg = scfg.read().unwrap().clone();
    let db = shared.read().unwrap().clone();
    if !cfg.trade_enabled || db.items.is_empty() {
        return None;
    }
    let now = prices::now_secs();
    let recipe = rs.read().unwrap().next_job(&db.league, now)?;
    // só a busca exata (nível 20 não pode cair para "qualquer nível")
    let (_, q) = trade::build_gem_queries(&recipe.gem(), &cfg.trade_status).into_iter().next()?;
    let out = t.run(&db.league, &q, &db);
    let price = match &out {
        TradeOut::Throttled(s) => return Some(Duration::from_secs(*s)),
        TradeOut::Prices { total, .. } => runeshape::GemPrice { value: out.estimate(), listings: *total, at: now, error: false },
        TradeOut::Error(e) => {
            eprintln!("[runeshape] {}: {e}", recipe.key());
            runeshape::GemPrice { value: None, listings: 0, at: now, error: true }
        }
    };
    if cfg.debug {
        println!("[runeshape] {} -> {:?}", recipe.key(), price.value);
    }
    let mut g = rs.write().unwrap();
    g.set(&db.league, recipe.key(), price);
    g.save();
    None
}

fn run_queries(t: &mut trade::Trade, db: &PriceDb, queries: &[(usize, Value)]) -> (TradeOut, usize) {
    let mut last = (TradeOut::Error("sem query".into()), 0);
    for (n, q) in queries {
        let out = t.run(&db.league, q, db);
        let empty = matches!(&out, TradeOut::Prices { prices, .. } if prices.is_empty());
        last = (out, *n);
        if !empty {
            break;
        }
    }
    last
}

// ---------------- exibição ----------------

fn value_color(db: &PriceDb, v: f64) -> u32 {
    let div = db.rate("divine").map(|r| v * r).unwrap_or(v);
    if div >= 1.0 {
        GOLD
    } else if div >= 0.1 {
        GREEN
    } else {
        WHITE
    }
}

fn price_text(db: &PriceDb, e: &PriceEntry, mul: f64, mode: &str) -> String {
    let a = prices::fmt_value(db, e.min * mul, mode);
    if e.max > e.min * 1.05 {
        format!("{a} – {}", prices::fmt_value(db, e.max * mul, mode))
    } else {
        a
    }
}

fn label_lines(cfg: &Config, db: &PriceDb, f: &Found) -> Vec<Line> {
    let e = &f.entry;
    let mode = cfg.display_currency.as_str();
    let mut lines = vec![Line::big(price_text(db, e, 1.0, mode), value_color(db, e.min))];
    if let Some(n) = f.stack {
        lines.push(Line::small(
            format!("x{n} = {}", price_text(db, e, n as f64, mode)),
            value_color(db, e.min * n as f64),
        ));
    }
    let mut info = e.name.clone();
    if let Some(l) = e.listings.filter(|l| *l < 5) {
        info.push_str(&format!(" · só {l} anúncios"));
    }
    if cfg.hud_details {
        info.push_str(&format!(" · {}", e.category));
        if !f.exact {
            info.push_str(" · ~OCR");
        }
    }
    lines.push(Line::small(info, GRAY));
    lines
}

fn tier_color(tier: u32) -> u32 {
    match tier {
        1 => GOLD,
        2 => GREEN,
        _ => WHITE,
    }
}

/// Primeira linha do rótulo quando já há resposta do trade.
fn trade_head(db: &PriceDb, mode: &str, t: &TradeOut) -> Line {
    match t {
        TradeOut::Prices { prices, .. } => match t.estimate() {
            Some(v) => Line::big(format!("≈ {}", prices::fmt_value(db, v, mode)), value_color(db, v)),
            None if prices.is_empty() => Line::big("sem anúncios parecidos", GRAY),
            None => Line::big("?", GRAY),
        },
        TradeOut::Throttled(s) => Line::big(format!("trade: limite, {s} s"), GRAY),
        TradeOut::Error(_) => Line::big("trade: erro (ver log)", GRAY),
    }
}

fn gem_lines(cfg: &Config, db: &PriceDb, g: &GemInfo, trade: Option<&TradeOut>, used: usize, wait: Wait) -> Vec<Line> {
    let mode = cfg.display_currency.as_str();
    let head = match trade {
        Some(t) => trade_head(db, mode, t),
        None if !cfg.trade_enabled => Line::big("trade desligado", GRAY),
        None => wait_head(wait),
    };
    let mut desc = g.name.clone();
    if g.level > 0 {
        desc.push_str(&format!(" · nível {}", g.level));
    }
    if g.quality > 0 {
        desc.push_str(&format!(" · {}%", g.quality));
    }
    if g.corrupted {
        desc.push_str(" · corrompida");
    }
    let mut lines = vec![head, Line::small(desc, WHITE)];
    if let Some(TradeOut::Prices { prices, total, .. }) = trade {
        let mut info = format!("{total} anúncios");
        match used {
            2 if g.quality > 0 => info.push_str(" · sem a qualidade"),
            1 if g.level > 0 || g.quality > 0 => info.push_str(" · só pelo nome"),
            _ => {}
        }
        if cfg.hud_details {
            if let Some(min) = prices.first() {
                info.push_str(&format!(" · mín {}", prices::fmt_value(db, *min, mode)));
            }
        }
        lines.push(Line::small(info, GRAY));
    }
    lines
}

/// O que está no rótulo esperando o trade: item mágico/raro ou gema.
enum Target {
    Item(ItemInfo),
    Gem(GemInfo),
}

impl Target {
    fn lines(&self, cfg: &Config, db: &PriceDb, trade: Option<&TradeOut>, used: usize, wait: Wait) -> Vec<Line> {
        match self {
            Target::Item(it) => item_lines(cfg, db, it, trade, used, wait),
            Target::Gem(g) => gem_lines(cfg, db, g, trade, used, wait),
        }
    }

    fn history_name(&self) -> String {
        match self {
            Target::Item(it) => format!("{} {}", it.rarity.label(), it.base),
            Target::Gem(g) => {
                let lv = if g.level > 0 { format!(" {}", g.level) } else { String::new() };
                let q = if g.quality > 0 { format!("/{}%", g.quality) } else { String::new() };
                format!("{}{lv}{q}{}", g.name, if g.corrupted { " corr." } else { "" })
            }
        }
    }
}

fn wait_head(wait: Wait) -> Line {
    match wait {
        Wait::Searching => Line::big("buscando…", GRAY),
        Wait::Idle => Line::big("…", GRAY),
    }
}

/// Branco, não identificado ou sem mods reconhecidos: busca pela base em vez dos mods.
fn uses_base_search(it: &ItemInfo) -> bool {
    it.rarity == Rarity::Normal || it.unidentified || it.trade_mods().is_empty()
}

/// Único não identificado: quais únicos essa base pode ser, do mais caro ao mais barato.
fn unid_unique_lines(db: &PriceDb, mode: &str, it: &ItemInfo) -> Vec<Line> {
    let Some(list) = db.uniques_by_base.get(&prices::normalize(&it.base)).filter(|v| !v.is_empty()) else {
        return vec![
            Line::big("único não identificado", GRAY),
            Line::small(format!("{} · sem únicos com preço nessa base", it.base), GRAY),
        ];
    };
    let (hi, lo) = (list[0].1, list[list.len() - 1].1);
    let head = if list.len() == 1 || (hi - lo).abs() < f64::EPSILON {
        Line::big(prices::fmt_value(db, hi, mode), value_color(db, hi))
    } else {
        Line::big(format!("{} – {}", prices::fmt_value(db, lo, mode), prices::fmt_value(db, hi, mode)), value_color(db, hi))
    };
    let mut lines = vec![
        head,
        Line::small(format!("{} não identificado, pode ser:", it.base), GRAY),
    ];
    for (name, v) in list.iter().take(5) {
        lines.push(Line::small(format!("{}\t{name}", prices::fmt_value(db, *v, mode)), value_color(db, *v)));
    }
    if list.len() > 5 {
        lines.push(Line::small(format!("+{} mais baratos", list.len() - 5), GRAY));
    }
    lines
}

fn item_lines(
    cfg: &Config,
    db: &PriceDb,
    it: &ItemInfo,
    trade: Option<&TradeOut>,
    used: usize,
    wait: Wait,
) -> Vec<Line> {
    let mode = cfg.display_currency.as_str();
    if it.rarity == Rarity::Unique {
        return unid_unique_lines(db, mode, it);
    }
    let filters = trade::stat_filters(it, cfg.trade_margin);
    let base_search = uses_base_search(it);
    let head = match trade {
        Some(t) => trade_head(db, mode, t),
        None if !cfg.trade_enabled => Line::big("trade desligado", GRAY),
        None => wait_head(wait),
    };
    let mut lines = vec![head];
    let mut info = if cfg.hud_details { format!("{} {}", it.rarity.label(), it.base) } else { it.base.clone() };
    if it.unidentified {
        info.push_str(" · não id.");
    }
    if let Some(l) = it.item_level {
        info.push_str(&format!(" · ilvl {l}"));
    }
    if it.quality > 0 {
        info.push_str(&format!(" · {}%", it.quality));
    }
    if let Some(u) = it.uses {
        info.push_str(&format!(" · {u} usos"));
    }
    if it.corrupted {
        info.push_str(" · corrompido");
    }
    lines.push(Line::small(info, GRAY));
    if let Some(TradeOut::Prices { prices, total, .. }) = trade {
        let mut stats = format!("{total} anúncios");
        if base_search {
            stats.push_str(match used {
                3 => " · base, ilvl e qualidade",
                2 if it.item_level.is_some() => " · base e ilvl",
                2 => " · base e qualidade",
                _ => " · só a base",
            });
        } else if used > 0 {
            let (need, n) = (used / 10, filters.len());
            stats.push_str(&if need >= n { format!(" · todos os {n} mods") } else { format!(" · {need} de {n} mods") });
        }
        if cfg.hud_details {
            if let Some(min) = prices.first() {
                stats.push_str(&format!(" · mín {}", prices::fmt_value(db, *min, mode)));
            }
        }
        lines.push(Line::small(stats, GRAY));
    } else if base_search && !it.unidentified && it.rarity != Rarity::Normal {
        lines.push(Line::small("mods não reconhecidos: preço da base", GRAY));
    }
    if base_search || !cfg.hud_details {
        return lines;
    }
    for f in &filters {
        let num = |v: f64| if v.fract().abs() < 0.01 { format!("{v:.0}") } else { format!("{v:.1}") };
        let min = match (f.min, f.max) {
            (Some(v), _) => format!("   ≥ {}", num(v)),
            // "reduced" buscado como "increased" negativo: mostra o valor positivo
            (None, Some(v)) => format!("   ≥ {}", num(-v)),
            (None, None) => String::new(),
        };
        lines.push(Line::small(format!("{}{min}", f.label), tier_color(f.tier)));
    }
    lines
}

struct Seen {
    entry: PriceEntry,
    stack: u32,
}

fn panel_lines(cfg: &Config, db: &PriceDb, hist: &[Seen], paused: bool) -> Vec<Line> {
    let mut v: Vec<&Seen> = hist.iter().collect();
    v.sort_by(|a, b| (b.entry.min * b.stack as f64).total_cmp(&(a.entry.min * a.stack as f64)));
    let mode = cfg.display_currency.as_str();
    let mut lines = vec![Line::small(if paused { "Histórico · pausado" } else { "Histórico" }, GRAY)];
    if v.is_empty() {
        lines.push(Line::small(format!("aponte para um item e aperte {}", cfg.hotkey_trade), GRAY));
    }
    for s in v.into_iter().take(cfg.panel_max_items) {
        let total = s.entry.min * s.stack as f64;
        let qty = if s.stack > 1 { format!("  x{}", s.stack) } else { String::new() };
        lines.push(Line::small(
            format!("{}\t{}{}", prices::fmt_value(db, total, mode), s.entry.name, qty),
            value_color(db, total),
        ));
    }
    lines
}

fn remember(history: &mut Vec<Seen>, entry: PriceEntry, stack: u32) {
    if let Some(s) = history.iter_mut().find(|s| s.entry.name == entry.name) {
        s.entry = entry;
        s.stack = stack;
    } else {
        history.push(Seen { entry, stack });
    }
}

// ---------------- loop principal ----------------

struct Key {
    vk: i32,
    ctrl: bool,
    alt: bool,
    shift: bool,
    down: bool,
}

fn key_down(vk: i32) -> bool {
    unsafe { GetAsyncKeyState(vk) as u16 & 0x8000 != 0 }
}

impl Key {
    fn new(name: &str) -> Option<Self> {
        config::parse_combo(name).map(|(ctrl, alt, shift, vk)| Self { vk, ctrl, alt, shift, down: false })
    }
    /// true na transição solta -> apertada (com os modificadores pedidos apertados)
    fn pressed(&mut self) -> bool {
        let now = key_down(self.vk);
        let hit = now
            && !self.down
            && key_down(0x11) == self.ctrl // VK_CONTROL
            && key_down(0x12) == self.alt // VK_MENU
            && (!self.shift || key_down(0x10)); // VK_SHIFT
        self.down = now;
        hit
    }
}

/// Estado da busca no trade de um item em exibição (para o rótulo).
#[derive(Clone, Copy, PartialEq)]
enum Wait {
    /// buscando agora
    Searching,
    Idle,
}

fn dist(a: POINT, b: POINT) -> i32 {
    (a.x - b.x).abs().max((a.y - b.y).abs())
}

/// Item mágico/raro em exibição, esperando (ou com) resultado do trade.
struct ShownItem {
    item: Target,
    key: Option<String>,
    trade: Option<TradeOut>,
    used: usize,
    queries: Vec<(usize, Value)>,
    next_try: Instant,
    in_flight: bool,
}

/// Texto do botão/menu de atualizar (None = nada a atualizar ou já atualizando).
fn upd_button(st: &updater::State, rel: &Option<updater::Release>) -> Option<String> {
    match (st, rel) {
        (updater::State::Downloading(..) | updater::State::Installing(_), _) => None,
        (_, Some(r)) => Some(format!("Atualizar para {}", r.version)),
        _ => None,
    }
}

fn launcher_status(
    shared: &SharedDb,
    rs: &SharedRs,
    paused: bool,
    ov: &Overlay,
    upd: &updater::State,
    upd_release: &Option<updater::Release>,
) -> ui::Status {
    let db = shared.read().unwrap().clone();
    let (gems_done, gems_total) = rs.read().unwrap().progress(&db.league);
    ui::Status {
        paused,
        league: db.league.clone(),
        items: db.items.len(),
        age_secs: db.age_secs(),
        gems_done,
        gems_total,
        panel: ov.panel_visible,
        runes: ov.runes_visible,
        checking: matches!(upd, updater::State::Checking),
        update_label: match upd {
            updater::State::Failed(e) if upd_release.is_some() => Some(format!("falha na atualização: {e}")),
            updater::State::Checking => Some("procurando atualização…".into()),
            updater::State::UpToDate => Some("você tem a versão mais nova".into()),
            updater::State::Failed(e) => Some(format!("não consegui procurar atualização: {e}")),
            st => updater::label(st),
        },
        update_button: upd_button(upd, upd_release),
    }
}

struct Hotkeys {
    toggle: Option<Key>,
    panel: Option<Key>,
    clear: Option<Key>,
    runes: Option<Key>,
    read: Option<Key>,
}

impl Hotkeys {
    fn new(cfg: &Config) -> Self {
        Self {
            toggle: Key::new(&cfg.hotkey_toggle),
            panel: Key::new(&cfg.hotkey_panel),
            clear: Key::new(&cfg.hotkey_clear),
            runes: Key::new(&cfg.hotkey_runeshape),
            // sem este atalho o overlay não faz nada: atalho inválido volta para o padrão
            read: Key::new(&cfg.hotkey_trade).or_else(|| Key::new(&Config::default().hotkey_trade)),
        }
    }
}

/// false se já existe outro overlay aberto.
fn single_instance() -> bool {
    use windows::Win32::Foundation::{GetLastError, ERROR_ALREADY_EXISTS};
    use windows::Win32::System::Threading::CreateMutexW;
    unsafe {
        // o handle fica aberto até o processo terminar
        let ok = CreateMutexW(None, true, windows::core::w!("Local\\poe2-hover-price")).is_ok();
        ok && GetLastError() != ERROR_ALREADY_EXISTS
    }
}

/// Aberto com duplo clique: some com a janela do console e manda o texto para um arquivo de log.
/// Aberto de um terminal: continua escrevendo nele.
fn detach_console() {
    use std::os::windows::io::IntoRawHandle;
    use windows::Win32::Foundation::HANDLE;
    use windows::Win32::System::Console::{FreeConsole, GetConsoleProcessList, SetStdHandle, STD_ERROR_HANDLE, STD_OUTPUT_HANDLE};
    unsafe {
        let mut procs = [0u32; 4];
        if GetConsoleProcessList(&mut procs) > 1 {
            return;
        }
        let path = config::app_dir().join("poe2-hover-price.log");
        let Ok(file) = std::fs::File::create(&path) else { return };
        let _ = FreeConsole();
        let h = HANDLE(file.into_raw_handle());
        let _ = SetStdHandle(STD_OUTPUT_HANDLE, h);
        let _ = SetStdHandle(STD_ERROR_HANDLE, h);
        let _ = ui::LOG_PATH.set(path);
    }
}

fn run(mut cfg: Config) {
    if !single_instance() {
        ui::message("O poe2-hover-price já está aberto.\nProcure a moeda dourada na bandeja, perto do relógio.");
        return;
    }
    detach_console();
    println!("poe2-hover-price — aponte para um item no jogo e aperte {} (modo janela/sem bordas).", cfg.hotkey_trade);
    println!(
        "{} liga/desliga · {} histórico · {} limpa histórico · {} runeshapes · ícone na bandeja: configurações e Sair",
        cfg.hotkey_toggle, cfg.hotkey_panel, cfg.hotkey_clear, cfg.hotkey_runeshape
    );

    let initial = prices::load_cache().unwrap_or_default();
    if !initial.items.is_empty() {
        println!("[preços] cache: {} itens, liga '{}'", initial.items.len(), initial.league);
    }
    let shared: SharedDb = Arc::new(RwLock::new(Arc::new(initial)));
    let scfg: SharedCfg = Arc::new(RwLock::new(cfg.clone()));
    let (wake_tx, wake_rx) = mpsc::channel::<()>();
    spawn_refresher(scfg.clone(), shared.clone(), wake_rx);

    let mods: SharedMods = Arc::new(RwLock::new(None));
    {
        let mods = mods.clone();
        std::thread::spawn(move || {
            let m = load_mods();
            *mods.write().unwrap() = m;
        });
    }

    let (req_tx, req_rx) = mpsc::channel::<ScanReq>();
    let (res_tx, res_rx) = mpsc::channel::<Scan>();
    let icon_db: icons::SharedIcons = Arc::new(RwLock::new(Arc::new(icons::IconDb::load())));
    icons::spawn_builder(shared.clone(), icon_db.clone());
    spawn_worker(scfg.clone(), shared.clone(), mods.clone(), icon_db, req_rx, res_tx);
    let (trade_tx, trade_rx) = mpsc::channel::<TradeReq>();
    let (tres_tx, tres_rx) = mpsc::channel::<TradeRes>();
    let rs: SharedRs = Arc::new(RwLock::new(runeshape::GemPrices::load()));
    spawn_trade(scfg.clone(), shared.clone(), rs.clone(), trade_rx, tres_tx);
    // ritual: preços presos nos itens da janela de favores
    let mut ritual_open = false;
    let mut ritual_missing = 0u32;
    let mut pins = ritual::Pins::default();
    let mut pins_dirty = false;
    // última grade lida, para saber se o mouse está em cima de um item dela
    let mut last_grid: Option<(ritual::Grid, Vec<bool>)> = None;
    let mut rows: Vec<runeshape::Row> = Vec::new();
    let mut essences: Vec<essence::EssRow> = Vec::new();
    let mut stash_marks: Vec<stash::Mark> = Vec::new();
    let mut stash_dirty = false;
    let mut rows_drawn = Instant::now();

    // atualização automática (GitHub Releases)
    let upd: updater::Shared = Default::default();
    let (upd_tx, upd_rx) = mpsc::channel::<()>();
    {
        let scfg = scfg.clone();
        updater::spawn_checker(upd.clone(), move || scfg.read().unwrap().update_mode != "off", upd_rx);
    }
    let mut upd_seen = updater::State::Idle;
    let mut upd_release: Option<updater::Release> = None;
    let mut upd_notified: Option<String> = None;
    let mut upd_polled = Instant::now();
    let mut upd_manual = false;
    let mut upd_auto_tried: Option<String> = None;

    let mut ov = match Overlay::new() {
        Ok(o) => o,
        Err(e) => {
            eprintln!("não consegui criar o overlay: {e}");
            return;
        }
    };
    let mut tray = match ui::Tray::new() {
        Ok(t) => Some(t),
        Err(e) => {
            eprintln!("[bandeja] não consegui criar o ícone: {e}");
            None
        }
    };

    let mut keys = Hotkeys::new(&cfg);
    // fechar a janela do jogo ou andar: os preços presos na tela somem (sem reler a tela)
    let mut dismiss = [0x1B, 0x20, 0x57, 0x41, 0x53, 0x44] // Esc, Espaço, W A S D
        .map(|vk| Key { vk, ctrl: false, alt: false, shift: false, down: false });
    let mut paused = false;
    let mut history: Vec<Seen> = Vec::new();
    let mut panel_dirty = true;
    if cfg.panel_start_visible {
        ov.show_panel(cfg.panel_x, cfg.panel_y);
    }
    let mut menu_state = None;
    let mut status_sent = Instant::now();
    if cfg.open_launcher {
        ui::push_cmd(ui::Cmd::OpenSettings);
    }
    let mut runes_drawn: Option<Instant> = None;

    // leitura em andamento (o print já foi tirado) e se ela achou alguma coisa
    let mut in_flight = false;
    let mut found_any = false;
    let mut skip_grid = false;
    /// quanto tempo os preços presos na tela ficam, se nada os fechar antes
    const LISTS_FOR: Duration = Duration::from_secs(120);
    let mut read_at = Instant::now();
    // onde o mouse estava no aperto do atalho
    let mut anchor = POINT::default();
    // o rótulo é um aviso ("lendo…"), não um preço; e quando ele some
    let mut note = false;
    let mut note_until: Option<Instant> = None;
    let mut focus_ok = false;
    let mut focus_checked = Instant::now() - Duration::from_secs(1);
    let mut shown: Option<ShownItem> = None;

    loop {
        Overlay::pump();

        let mut toggle_pause = keys.toggle.as_mut().is_some_and(Key::pressed);
        let mut toggle_panel = keys.panel.as_mut().is_some_and(Key::pressed);
        let mut clear = keys.clear.as_mut().is_some_and(Key::pressed);
        let mut toggle_runes = keys.runes.as_mut().is_some_and(Key::pressed);
        let read = keys.read.as_mut().is_some_and(Key::pressed);
        let mut drop_lists = dismiss.iter_mut().fold(false, |hit, k| k.pressed() | hit) || read_at.elapsed() > LISTS_FOR;
        let mut pos = POINT::default();
        unsafe {
            let _ = GetCursorPos(&mut pos);
        }

        // Um aperto do atalho = um print. É o único lugar do loop que lê a tela.
        if read && !paused && !in_flight && (!cfg.require_game_focus || win::game_focused()) {
            focus_ok = true;
            focus_checked = Instant::now();
            anchor = pos;
            note = true;
            note_until = None;
            drop_lists = false;
            read_at = Instant::now();
            let say = |ov: &mut Overlay, t: &str| {
                ov.show_label(vec![Line::small(t, GRAY)], pos.x + cfg.label_offset_x, pos.y + cfg.label_offset_y);
            };
            if shared.read().unwrap().items.is_empty() {
                say(&mut ov, "baixando os preços, tente daqui a pouco");
                note_until = Some(Instant::now() + Duration::from_secs(2));
            } else {
                match Shot::take(pos) {
                    Ok(shot) => {
                        skip_grid = ritual_open
                            && last_grid
                                .as_ref()
                                .is_some_and(|(g, occ)| g.cell_at(pos.x, pos.y).is_some_and(|(c, r)| occ[r * ritual::COLS + c]));
                        let skip_stash = stash_marks.iter().any(|mk| {
                            let s = mk.slot;
                            pos.x >= s.x && pos.x < s.x + s.w && pos.y >= s.y && pos.y < s.y + s.h
                        });
                        rows.clear();
                        essences.clear();
                        if !skip_stash {
                            stash_marks.clear();
                        }
                        if req_tx.send(ScanReq { shot, cursor: pos, skip_grid, skip_stash }).is_ok() {
                            in_flight = true;
                            found_any = false;
                            say(&mut ov, "lendo…");
                        }
                    }
                    Err(e) => {
                        eprintln!("[leitura] {e}");
                        say(&mut ov, "não consegui ler a tela");
                        note_until = Some(Instant::now() + Duration::from_secs(2));
                    }
                }
            }
        }

        for cmd in ui::take() {
            match cmd {
                ui::Cmd::TogglePause => toggle_pause = true,
                ui::Cmd::TogglePanel => toggle_panel = true,
                ui::Cmd::ClearHistory => clear = true,
                ui::Cmd::ToggleRuneshapes => toggle_runes = true,
                ui::Cmd::OpenSettings => {
                    let league = shared.read().unwrap().league.clone();
                    let icon = tray.as_ref().map(|t| t.icon()).unwrap_or_default();
                    let st = launcher_status(&shared, &rs, paused, &ov, &upd_seen, &upd_release);
                    ui::open_settings(&cfg, &[league], icon, st);
                    status_sent = Instant::now();
                }
                ui::Cmd::Apply(new) => {
                    let league_changed = new.league != cfg.league;
                    cfg = new;
                    *scfg.write().unwrap() = cfg.clone();
                    keys = Hotkeys::new(&cfg);
                    if league_changed {
                        let _ = wake_tx.send(());
                    }
                    if ov.panel_visible {
                        ov.show_panel(cfg.panel_x, cfg.panel_y);
                    }
                    runes_drawn = None;
                    ov.hide_label();
                    shown = None;
                    panel_dirty = true;
                    menu_state = None;
                    println!("[config] nova configuração aplicada");
                }
                ui::Cmd::RefreshPrices => {
                    let _ = wake_tx.send(());
                }
                ui::Cmd::OpenFolder => {
                    let _ = updater::spawn_detached("explorer", &[config::app_dir().as_os_str()]);
                }
                ui::Cmd::OpenLog => {
                    if let Some(p) = ui::LOG_PATH.get() {
                        let _ = updater::spawn_detached("notepad", &[p.as_os_str()]);
                    }
                }
                ui::Cmd::ReaddTray => {
                    if let Some(t) = &tray {
                        t.add();
                    }
                }
                ui::Cmd::Update => {
                    let busy = matches!(updater::get(&upd), updater::State::Downloading(..) | updater::State::Installing(_));
                    match (&upd_release, busy) {
                        (Some(r), false) => updater::install(r.clone(), upd.clone()),
                        (None, _) => {
                            upd_manual = true;
                            let _ = upd_tx.send(());
                        }
                        _ => {}
                    }
                }
                ui::Cmd::CheckUpdate => {
                    upd_manual = true;
                    let _ = upd_tx.send(());
                }
                ui::Cmd::Quit => {
                    println!("[overlay] encerrado pela bandeja");
                    drop(tray.take());
                    std::process::exit(0);
                }
            }
        }

        if toggle_pause {
            paused = !paused;
            println!("{}", if paused { "[overlay] pausado" } else { "[overlay] ativo" });
            ov.hide_label();
            panel_dirty = true;
        }
        if toggle_panel {
            if ov.panel_visible {
                ov.hide_panel();
            } else {
                ov.show_panel(cfg.panel_x, cfg.panel_y);
                panel_dirty = true;
            }
        }
        if clear {
            history.clear();
            panel_dirty = true;
        }
        let mut open_runes = false;
        if toggle_runes {
            if ov.runes_visible {
                ov.hide_runes();
            } else {
                open_runes = true;
            }
        }
        // painel de runeshapes: redesenha a cada 2 s, enquanto chegam preços de gemas
        if open_runes || (ov.runes_visible && runes_drawn.map_or(true, |t| t.elapsed() > Duration::from_secs(2))) {
            let db = shared.read().unwrap().clone();
            let lines = {
                let gp = rs.read().unwrap();
                runeshape::panel_lines(&db, &gp, &cfg.display_currency, cfg.runeshape_max_items, &cfg.hotkey_runeshape, |v| {
                    value_color(&db, v)
                })
            };
            ov.show_runes(lines, cfg.runeshape_x, cfg.runeshape_y);
            runes_drawn = Some(Instant::now());
        }
        if ui::settings_open()
            && (status_sent.elapsed() > Duration::from_secs(1) || menu_state != Some((paused, ov.panel_visible, ov.runes_visible)))
        {
            ui::set_status(launcher_status(&shared, &rs, paused, &ov, &upd_seen, &upd_release));
            status_sent = Instant::now();
        }
        if menu_state != Some((paused, ov.panel_visible, ov.runes_visible)) {
            menu_state = Some((paused, ov.panel_visible, ov.runes_visible));
            ui::set_menu_state(paused, ov.panel_visible, ov.runes_visible, &cfg);
            if let Some(t) = tray.as_mut() {
                t.set_paused(paused);
            }
        }

        if upd_polled.elapsed() > Duration::from_millis(400) {
            upd_polled = Instant::now();
            let st = updater::get(&upd);
            if st != upd_seen {
                match &st {
                    updater::State::Available(r) => {
                        upd_release = Some(r.clone());
                        if upd_notified.as_deref() != Some(r.version.as_str()) && cfg.update_mode != "auto" {
                            upd_notified = Some(r.version.clone());
                            if let Some(t) = &tray {
                                t.notify(
                                    &format!("poe2-hover-price {} disponível", r.version),
                                    "Clique aqui para atualizar. Suas configurações são mantidas.",
                                );
                            }
                        }
                    }
                    updater::State::UpToDate if upd_manual => {
                        if let Some(t) = &tray {
                            t.notify("poe2-hover-price", &format!("Você já tem a versão mais nova ({}).", updater::VERSION));
                        }
                    }
                    updater::State::Failed(e) if upd_manual || upd_release.is_some() => {
                        if let Some(t) = &tray {
                            t.notify("Não consegui atualizar", e);
                        }
                    }
                    _ => {}
                }
                if !matches!(st, updater::State::Checking | updater::State::Idle) {
                    upd_manual = false;
                }
                ui::set_update_menu(upd_button(&st, &upd_release));
                upd_seen = st;
                status_sent = Instant::now() - Duration::from_secs(5);
            }
            // modo automático: instala quando o jogo não está em foco
            if cfg.update_mode == "auto" && matches!(upd_seen, updater::State::Available(_)) && !win::game_focused() {
                if let Some(r) = upd_release.clone() {
                    if upd_auto_tried.as_deref() != Some(r.version.as_str()) {
                        upd_auto_tried = Some(r.version.clone());
                        updater::install(r, upd.clone());
                    }
                }
            }
        }

        if focus_checked.elapsed() > Duration::from_millis(250) {
            focus_ok = !cfg.require_game_focus || win::game_focused();
            focus_checked = Instant::now();
        }

        // Preços presos na tela: somem quando a janela do jogo fecha
        if paused || !focus_ok || drop_lists {
            rows.clear();
            essences.clear();
            stash_marks.clear();
            ritual_open = false;
            last_grid = None;
            pins.clear();
        }
        // o painel do monstro só existe com o mouse nele
        if dist(pos, anchor) > cfg.hide_distance * 4 {
            essences.clear();
        }
        if ov.label_visible && (dist(pos, anchor) > cfg.hide_distance || drop_lists) {
            ov.hide_label();
        }
        if paused || !focus_ok || note_until.is_some_and(|t| Instant::now() >= t) {
            ov.hide_label();
            note_until = None;
        }
        if !ov.label_visible && shown.as_ref().is_some_and(|s| !s.in_flight) {
            shown = None;
        }

        // Resultados da leitura
        let mut rows_changed = false;
        let mut essences_changed = false;
        while let Ok(res) = res_rx.try_recv() {
            let det = match res {
                Scan::Done => {
                    in_flight = false;
                    if note && ov.label_visible {
                        if found_any {
                            ov.hide_label();
                        } else {
                            let line = Line::small("nada para precificar aqui", GRAY);
                            ov.show_label(vec![line], anchor.x + cfg.label_offset_x, anchor.y + cfg.label_offset_y);
                            note_until = Some(Instant::now() + Duration::from_millis(1500));
                        }
                    }
                    continue;
                }
                Scan::Fail(e) => {
                    eprintln!("[leitura] {e}");
                    continue;
                }
                // pausou ou saiu do jogo no meio da leitura
                _ if paused || !focus_ok => continue,
                Scan::Rows(r) => {
                    found_any = true;
                    rows = r;
                    rows_changed = true;
                    let gems: Vec<String> = rows.iter().filter(|r| r.recipe.needs_trade()).map(|r| r.recipe.key()).collect();
                    rs.write().unwrap().wanted = gems;
                    continue;
                }
                Scan::Stash(mk) => {
                    found_any = true;
                    stash_marks = mk;
                    stash_dirty = true;
                    continue;
                }
                Scan::Essences(e) => {
                    found_any = true;
                    essences = e;
                    essences_changed = true;
                    continue;
                }
                Scan::RitualItems(g, occ, items) => {
                    if cfg.debug {
                        println!("[ritual] {} itens reconhecidos", items.len());
                    }
                    pins.set_auto(&g, &occ, items);
                    pins_dirty = true;
                    last_grid = Some((g, occ));
                    continue;
                }
                Scan::Ritual(true) => {
                    found_any = true;
                    ritual_open = true;
                    ritual_missing = 0;
                    continue;
                }
                Scan::Ritual(false) => {
                    // com o mouse num item da grade o tooltip pode cobrir o título: tolera 2 faltas
                    ritual_missing += 1;
                    if ritual_open && (!skip_grid || ritual_missing > 2) {
                        ritual_open = false;
                        last_grid = None;
                        pins.clear();
                    }
                    continue;
                }
                Scan::Item(None, ms) => {
                    if cfg.debug {
                        println!("[nada] ({ms} ms)");
                    }
                    continue;
                }
                Scan::Item(Some(d), ms) => {
                    if cfg.debug {
                        println!("[item] lido em {ms} ms");
                    }
                    d
                }
            };
            found_any = true;
            note = false;
            let near = dist(pos, anchor) <= cfg.hide_distance;
            let db = shared.read().unwrap().clone();
            let label_at = (anchor.x + cfg.label_offset_x, anchor.y + cfg.label_offset_y);
            let mut target: Option<(Target, Vec<(usize, Value)>)> = None;
            match det {
                Detection::Priced(f) => {
                    if cfg.debug {
                        println!("[achou] '{}' -> {}", f.ocr_text, f.entry.name);
                    }
                    shown = None;
                    if near {
                        ov.show_label(label_lines(&cfg, &db, &f), label_at.0, label_at.1);
                    }
                    if ritual_open {
                        pins.add(&f.entry.name, f.entry.min * f.stack.unwrap_or(1) as f64, anchor.x, anchor.y, cell_size(anchor));
                        pins_dirty = true;
                    }
                    remember(&mut history, f.entry, f.stack.unwrap_or(1));
                    panel_dirty = true;
                }
                Detection::Item(it) => {
                    if cfg.debug {
                        println!("[item] {} {} · {} mods", it.rarity.label(), it.base, it.mods.len());
                        for m in &it.mods {
                            println!("    T{}/{} {}{}", m.tier, m.ntiers, m.text, if m.approx { " ~" } else { "" });
                        }
                    }
                    let queries = if !cfg.trade_enabled || it.rarity == Rarity::Unique {
                        Vec::new()
                    } else if uses_base_search(&it) {
                        trade::build_base_queries(&it, &cfg.trade_status)
                    } else {
                        trade::build_queries(&it, cfg.trade_margin, &cfg.trade_status)
                    };
                    // único não identificado: faixa de preço dos únicos dessa base (poe.ninja)
                    if it.rarity == Rarity::Unique {
                        if let Some(&(_, low)) = db.uniques_by_base.get(&prices::normalize(&it.base)).and_then(|v| v.last()) {
                            let name = format!("Único não id. {}", it.base);
                            if ritual_open {
                                pins.add(&name, low, anchor.x, anchor.y, cell_size(anchor));
                                pins_dirty = true;
                            }
                            remember(
                                &mut history,
                                PriceEntry { name, category: "unid".into(), min: low, max: low, listings: None },
                                1,
                            );
                            panel_dirty = true;
                        }
                    }
                    target = Some((Target::Item(it), queries));
                }
                Detection::Gem(g) => {
                    if cfg.debug {
                        println!("[gema] {} nível {} qualidade {} corrompida {}", g.name, g.level, g.quality, g.corrupted);
                    }
                    let queries =
                        if cfg.trade_enabled { trade::build_gem_queries(&g, &cfg.trade_status) } else { Vec::new() };
                    target = Some((Target::Gem(g), queries));
                }
            }
            if let Some((t, queries)) = target.filter(|_| near) {
                let key = queries.first().map(|(_, q)| q.to_string());
                // mesmo item de antes: aproveita o preço ou a busca em andamento
                let prev = shown.as_ref().filter(|s| s.key.is_some() && s.key == key);
                let keep = prev.and_then(|s| s.trade.clone()).filter(|t| matches!(t, TradeOut::Prices { .. }));
                let used = prev.map_or(0, |s| s.used);
                let busy = prev.is_some_and(|s| s.in_flight);
                let wait = if queries.is_empty() || keep.is_some() { Wait::Idle } else { Wait::Searching };
                ov.show_label(t.lines(&cfg, &db, keep.as_ref(), used, wait), label_at.0, label_at.1);
                shown = Some(ShownItem { item: t, key, queries, used, trade: keep, next_try: Instant::now(), in_flight: busy });
            }
        }

        if !ritual_open || paused || !focus_ok || pins.items.is_empty() {
            ov.hide_pins();
        } else if pins_dirty || !ov.pins_visible {
            let db = shared.read().unwrap().clone();
            ov.show_pins(pin_lines(&cfg, &db, &pins));
        }
        pins_dirty = false;
        if stash_marks.is_empty() || paused || !focus_ok {
            ov.hide_marks();
        } else if stash_dirty || !ov.marks_visible {
            let db = shared.read().unwrap().clone();
            let marks = stash_marks
                .iter()
                .map(|m| {
                    let s = m.slot;
                    let rect = RECT { left: s.x, top: s.y, right: s.x + s.w, bottom: s.y + s.h };
                    (rect, m.advice.map(advice_color), mark_line(&cfg, &db, m))
                })
                .collect();
            ov.show_marks(marks);
        }
        stash_dirty = false;
        if essences.is_empty() || paused || !focus_ok {
            ov.hide_ess();
        } else if essences_changed {
            let db = shared.read().unwrap().clone();
            let (lines, x, y) = essence_lines(&cfg, &db, &essences);
            ov.show_ess(lines, x, y);
        }
        if rows.is_empty() {
            ov.hide_rows();
        } else if rows_changed || rows_drawn.elapsed() > Duration::from_secs(2) {
            let db = shared.read().unwrap().clone();
            let (lines, x, y) = row_lines(&cfg, &db, &rs.read().unwrap(), &rows);
            ov.show_rows(lines, x, y);
            rows_drawn = Instant::now();
        }

        // Dispara a busca no trade se o mouse continua no item
        if let Some(s) = shown.as_mut() {
            if ov.label_visible
                && !s.in_flight
                && !matches!(s.trade, Some(TradeOut::Prices { .. }) | Some(TradeOut::Error(_)))
                && Instant::now() >= s.next_try
            {
                if let Some(key) = s.key.clone() {
                    if trade_tx.send(TradeReq { key, queries: s.queries.clone() }).is_ok() {
                        s.in_flight = true;
                    }
                }
            }
        }

        // Resultados do trade
        while let Ok(tr) = tres_rx.try_recv() {
            let db = shared.read().unwrap().clone();
            let Some(s) = shown.as_mut() else { continue };
            if s.key.as_deref() != Some(tr.key.as_str()) {
                continue;
            }
            s.in_flight = false;
            if let TradeOut::Throttled(secs) = tr.out {
                s.next_try = Instant::now() + Duration::from_secs(secs);
            }
            if let Some(v) = tr.out.estimate() {
                if ritual_open {
                    pins.add(&s.item.history_name(), v, anchor.x, anchor.y, cell_size(anchor));
                    pins_dirty = true;
                }
                let total = if let TradeOut::Prices { total, .. } = &tr.out { *total } else { 0 };
                remember(
                    &mut history,
                    PriceEntry {
                        name: s.item.history_name(),
                        category: "trade".into(),
                        min: v,
                        max: v,
                        listings: Some(total),
                    },
                    1,
                );
                panel_dirty = true;
            }
            s.trade = Some(tr.out);
            s.used = tr.used;
            if ov.label_visible {
                let lines = s.item.lines(&cfg, &db, s.trade.as_ref(), s.used, Wait::Idle);
                ov.show_label(lines, anchor.x + cfg.label_offset_x, anchor.y + cfg.label_offset_y);
            } else {
                shown = None;
            }
        }

        if panel_dirty && ov.panel_visible {
            let db = shared.read().unwrap().clone();
            ov.set_panel(panel_lines(&cfg, &db, &history, paused), cfg.panel_x, cfg.panel_y);
            panel_dirty = false;
        }

        std::thread::sleep(Duration::from_millis(16));
    }
}

// ---------------- modos de teste ----------------

fn cli_lookup(cfg: &Config, text: &str) {
    let db = load_db_blocking(cfg);
    match matcher::lookup(&db, text) {
        Some((e, exact, d)) => println!(
            "'{text}' -> {} [{}] = {} ({}, distância {d})",
            e.name,
            e.category,
            price_text(&db, &e, 1.0, &cfg.display_currency),
            if exact { "exato" } else { "aproximado" }
        ),
        None => println!("'{text}' -> não encontrado ({} itens no banco)", db.items.len()),
    }
}

fn print_analysis(cfg: &Config, db: &PriceDb, a: &Analysis, ms: u128) {
    println!("{} linhas em {ms} ms:", a.lines.len());
    for l in &a.lines {
        println!("  [{:>4.0},{:>4.0}] {}", l.x, l.y, l.text);
    }
    match &a.det {
        Some(Detection::Priced(f)) => {
            let lines = label_lines(cfg, db, f);
            println!("=> {}", lines.iter().map(|l| l.text.as_str()).collect::<Vec<_>>().join(" | "));
        }
        Some(Detection::Item(it)) => {
            println!("=> {} {} (nome: {:?})", it.rarity.label(), it.base, it.name);
            for m in &it.mods {
                println!(
                    "   T{}/{} {} {}{}  [trade: {}]",
                    m.tier,
                    m.ntiers,
                    if m.prefix { "prefixo" } else { "sufixo " },
                    m.text,
                    if m.approx { " ~aprox" } else { "" },
                    m.trade_id.as_deref().unwrap_or("-")
                );
            }
            for f in trade::stat_filters(it, cfg.trade_margin) {
                println!("   filtro {} >= {:?}  ({})", f.id, f.min, f.label);
            }
            println!("   ilvl {:?} · qualidade {} · não identificado: {}", it.item_level, it.quality, it.unidentified);
            if it.rarity == Rarity::Unique {
                let lines = item_lines(cfg, db, it, None, 0, Wait::Idle);
                println!("   rótulo: {}", lines.iter().map(|l| l.text.as_str()).collect::<Vec<_>>().join(" | "));
            } else if cfg.trade_enabled {
                let queries = if uses_base_search(it) {
                    trade::build_base_queries(it, &cfg.trade_status)
                } else {
                    trade::build_queries(it, cfg.trade_margin, &cfg.trade_status)
                };
                if !queries.is_empty() {
                    let mut t = trade::Trade::new(cfg.trade_cache_minutes);
                    let (out, used) = run_queries(&mut t, db, &queries);
                    if let TradeOut::Prices { url, total, .. } = &out {
                        println!("   busca {used}: {total} anúncios · {url}");
                    }
                    let lines = item_lines(cfg, db, it, Some(&out), used, Wait::Idle);
                    println!("   rótulo: {}", lines.iter().map(|l| l.text.as_str()).collect::<Vec<_>>().join(" | "));
                }
            }
        }
        Some(Detection::Gem(g)) => {
            println!(
                "=> gema {} · nível {} · qualidade {}% · corrompida: {}{}",
                g.name,
                g.level,
                g.quality,
                if g.corrupted { "sim" } else { "não" },
                if g.exact { "" } else { " (nome aproximado)" }
            );
            if cfg.trade_enabled {
                let queries = trade::build_gem_queries(g, &cfg.trade_status);
                let mut t = trade::Trade::new(cfg.trade_cache_minutes);
                let (out, used) = run_queries(&mut t, db, &queries);
                if let TradeOut::Prices { url, total, .. } = &out {
                    let what = match used {
                        3 => "nível + qualidade",
                        2 => "nível",
                        _ => "só nome",
                    };
                    println!("   busca ({what}): {total} anúncios · {url}");
                }
                let lines = gem_lines(cfg, db, g, Some(&out), used, Wait::Idle);
                println!("   rótulo: {}", lines.iter().map(|l| l.text.as_str()).collect::<Vec<_>>().join(" | "));
            }
        }
        None => println!("=> nenhum item reconhecido perto do mouse"),
    }
    let p = config::app_dir().join("debug_capture.bmp");
    if win::save_bmp(&p, &a.img, a.w, a.h).is_ok() {
        println!("imagem enviada ao OCR salva em {}", p.display());
    }
}

fn init_ocr(cfg: &Config) -> Option<(PriceDb, Option<Arc<ModIndex>>, ocr::Ocr)> {
    unsafe {
        let _ = RoInitialize(RO_INIT_MULTITHREADED);
    }
    let db = load_db_blocking(cfg);
    let mods = load_mods();
    match ocr::Ocr::new(&cfg.ocr_language) {
        Ok(e) => {
            println!("OCR: {}", e.lang);
            Some((db, mods, e))
        }
        Err(e) => {
            eprintln!("[ocr] {e}");
            None
        }
    }
}

/// Testa a leitura da janela de runeshapes num print da tela inteira.
/// Teste do ritual num print: detecta a janela de favores e, com pinos "x,y,nome,valor",
/// desenha os preços presos por cima e salva em <saída.bmp>.
fn cli_ritual_file(cfg: &Config, args: &[String]) {
    let Some(path) = args.first() else {
        return eprintln!("uso: --ritual-file <print> [saída.bmp x,y,nome,valor ...]");
    };
    let Some((db, _, engine)) = init_ocr(cfg) else { return };
    let (mut img, w, h) = match ocr::load_image(path) {
        Ok(v) => v,
        Err(e) => return eprintln!("não consegui abrir {path}: {e}"),
    };
    let m = RECT { left: 0, top: 0, right: w, bottom: h };
    let (x, y, cw, ch) = ritual::title_rect(m);
    let mut crop = Vec::with_capacity((cw * ch * 4) as usize);
    for row in y..y + ch {
        let start = ((row * w + x) * 4) as usize;
        crop.extend_from_slice(&img[start..start + (cw * 4) as usize]);
    }
    let t = Instant::now();
    let anchor = scan_ritual(&engine, (x, y, cw, ch), crop);
    println!(
        "área {x},{y} {cw}x{ch} · janela de favores: {} ({} ms) · título em {:?}",
        if anchor.is_some() { "ABERTA" } else { "não achei" },
        t.elapsed().as_millis(),
        anchor
    );
    let mut pins = ritual::Pins::default();
    if let Some(a) = anchor {
        let shared_icons: icons::SharedIcons = Arc::new(RwLock::new(Arc::new(icons::IconDb::load())));
        let db_arc = Arc::new(db.clone());
        if shared_icons.read().unwrap().icons.len() < db_arc.icons.len() / 2 {
            println!("baixando os ícones do poe.ninja ({})...", db_arc.icons.len());
            let n = icons::update(&db_arc, &shared_icons, &mut Default::default());
            println!("{n} ícones baixados");
        }
        let ic = shared_icons.read().unwrap().clone();
        let rect = ritual::grid_capture_rect(a, m);
        let mut gimg = Vec::with_capacity((rect.2 * rect.3 * 4) as usize);
        for row in rect.1..rect.1 + rect.3 {
            let start = ((row * w + rect.0) * 4) as usize;
            gimg.extend_from_slice(&img[start..start + (rect.2 * 4) as usize]);
        }
        let t = Instant::now();
        match read_ritual_grid(&db, &ic, &gimg, rect, a, h as f32) {
            Some((g, occ, items)) => {
                println!(
                    "grade: canto {:.1},{:.1} · casa {:.1} px · {} casas ocupadas · {} ms",
                    g.x0,
                    g.y0,
                    g.cell,
                    occ.iter().filter(|o| **o).count(),
                    t.elapsed().as_millis()
                );
                for r in 0..ritual::ROWS {
                    println!("  {}", (0..ritual::COLS).map(|c| if occ[r * ritual::COLS + c] { '#' } else { '.' }).collect::<String>());
                }
                for (f, v) in &items {
                    println!(
                        "  {:>5.1}  {} ({},{}) {}x{} = {}",
                        f.score,
                        f.name,
                        f.c,
                        f.r,
                        f.w,
                        f.h,
                        prices::fmt_value(&db, *v, &cfg.display_currency)
                    );
                }
                pins.set_auto(&g, &occ, items);
            }
            None => println!("grade não encontrada"),
        }
    }
    let Some(out) = args.get(1) else { return };
    let cell = (h * 5 / 100).max(20);
    for spec in &args[2..] {
        let p: Vec<&str> = spec.splitn(4, ',').collect();
        if let [px, py, name, v] = p[..] {
            if let (Ok(px), Ok(py), Ok(v)) = (px.parse(), py.parse(), v.parse()) {
                pins.add(name, v, px, py, cell);
            }
        }
    }
    for (px, py, line) in pin_lines(cfg, &db, &pins) {
        let (col, pw, ph) = overlay::render(std::slice::from_ref(&line));
        let (ox, oy) = (px - pw / 2, py - ph / 2);
        for r in 0..ph {
            for c in 0..pw {
                let (dx, dy) = (ox + c, oy + r);
                if dx < 0 || dy < 0 || dx >= w || dy >= h {
                    continue;
                }
                let s = ((r * pw + c) * 4) as usize;
                let d = ((dy * w + dx) * 4) as usize;
                img[d..d + 3].copy_from_slice(&col[s..s + 3]);
                img[d + 3] = 255;
            }
        }
    }
    match win::save_bmp(std::path::Path::new(out), &img, w, h) {
        Ok(()) => println!("imagem com os preços: {out}"),
        Err(e) => eprintln!("erro salvando {out}: {e}"),
    }
}

/// Cor de cada conselho: vermelho = vender, azul = subir de nível, verde = fundir 3 por 1.
fn advice_color(a: stash::Advice) -> u32 {
    match a {
        stash::Advice::Sell => 0x004848FF,
        stash::Advice::Upgrade(_) => 0x00FFA050,
        stash::Advice::Fuse(_) => GREEN,
    }
}

/// Etiqueta de uma essência do stash: preço (e o que fazer, na cor).
fn mark_line(cfg: &Config, db: &PriceDb, m: &stash::Mark) -> Line {
    let fmt = |v: f64| prices::fmt_value(db, v, &cfg.display_currency);
    let price = m.value.map(fmt).unwrap_or_else(|| "?".into());
    // curto: a cor já diz o que fazer; "a→b" = vale a agora, b depois de fundir/subir
    let bare = |v: f64| {
        let t = fmt(v);
        t.rsplit_once(' ').map(|(n, _)| n.to_string()).unwrap_or(t)
    };
    let own = m.value.map(bare).unwrap_or_else(|| "?".into());
    match m.advice {
        Some(a @ stash::Advice::Sell) => Line::small(price, advice_color(a)),
        Some(a @ (stash::Advice::Upgrade(v) | stash::Advice::Fuse(v))) => Line::small(format!("{own}→{}", fmt(v)), advice_color(a)),
        None => Line::small(price, GRAY),
    }
}


/// Todas as caixas do HUD com exemplos, num print só (para ver o visual sem abrir o jogo).
fn cli_hud_gallery(cfg: &Config, args: &[String]) {
    let Some(out) = args.first() else {
        return eprintln!("uso: --hud-gallery <saida.bmp> [fundo.png]");
    };
    let db = load_db_blocking(cfg);
    let div = db.rate("exalted").map(|r| 1.0 / r).unwrap_or(0.003);
    let entry = |name: &str, cat: &str, ex: f64, ex_max: f64, listings: Option<u32>| PriceEntry {
        name: name.into(),
        category: cat.into(),
        min: ex * div,
        max: ex_max * div,
        listings,
    };
    let found = |e: PriceEntry, stack: Option<u32>, exact: bool| matcher::Found { entry: e, stack, exact, ocr_text: String::new(), dist: 0.0 };
    let hit = |text: &str, tier: u32, ntiers: u32, id: &str, v: f64| item::ModHit {
        text: text.into(),
        tier,
        ntiers,
        prefix: true,
        trade_id: Some(id.into()),
        approx: false,
        value: Some(v),
        negate: false,
    };
    let rare = ItemInfo {
        base: "Silk Robe".into(),
        class: "Body Armour".into(),
        rarity: Rarity::Rare,
        name: Some("Doom Shroud".into()),
        mods: vec![
            hit("+92 to maximum Energy Shield", 2, 10, "explicit.a", 92.0),
            hit("+38% to Fire Resistance", 3, 8, "explicit.b", 38.0),
            hit("+21% to Cold Resistance", 6, 8, "explicit.c", 21.0),
            hit("+11% to Chaos Resistance", 4, 6, "explicit.d", 11.0),
        ],
        unidentified: false,
        corrupted: false,
        item_level: Some(81),
        quality: 0,
        uses: None,
        dist: 0.0,
    };
    let prices_out = TradeOut::Prices { prices: vec![4.0 * div, 4.5 * div, 5.0 * div, 6.0 * div, 7.0 * div], total: 318, url: String::new() };
    let gem = GemInfo { name: "Spark".into(), level: 20, quality: 20, corrupted: false, exact: true, dist: 0.0 };
    let gem_out = TradeOut::Prices { prices: vec![40.0 * div, 42.0 * div, 45.0 * div], total: 12, url: String::new() };
    let hist = vec![
        Seen { entry: entry("Divine Orb", "Currency", 321.0, 321.0, None), stack: 1 },
        Seen { entry: entry("Exalted Orb", "Currency", 1.0, 1.0, None), stack: 37 },
        Seen { entry: entry("Greater Essence of Haste", "Essences", 15.0, 15.0, None), stack: 1 },
        Seen { entry: entry("Orb of Annulment", "Currency", 0.2, 0.2, None), stack: 4 },
    ];
    let gp = runeshape::GemPrices::load();
    let ess_rows = vec![
        essence::EssRow { name: "Perfect Essence of the Body".into(), value: Some(0.6 * div), y: 20.0, h: 22.0, right: 0.0 },
        essence::EssRow { name: "Greater Essence of Haste".into(), value: Some(15.0 * div), y: 50.0, h: 22.0, right: 0.0 },
    ];
    let (ess, _, _) = essence_lines(cfg, &db, &ess_rows);
    let boxes: Vec<(&str, Vec<Line>)> = vec![
        ("moeda (pilha)", label_lines(cfg, &db, &found(entry("Exalted Orb", "Currency", 1.0, 1.0, Some(900)), Some(20), true))),
        ("único", label_lines(cfg, &db, &found(entry("Astramentis", "Accessories", 640.0, 700.0, Some(3)), None, false))),
        ("raro, buscando", item_lines(cfg, &db, &rare, None, 0, Wait::Searching)),
        ("raro, com preço", item_lines(cfg, &db, &rare, Some(&prices_out), 22, Wait::Idle)),
        ("gema", gem_lines(cfg, &db, &gem, Some(&gem_out), 3, Wait::Idle)),
        ("histórico", panel_lines(cfg, &db, &hist, false)),
        ("runeshapes", runeshape::panel_lines(&db, &gp, &cfg.display_currency, 6, &cfg.hotkey_runeshape, |v| value_color(&db, v))),
        ("essências do monstro", ess),
        ("etiqueta ritual", vec![Line::small(format!("★ {}", prices::fmt_value(&db, 12.0 * div, &cfg.display_currency)), GOLD).hl()]),
    ];
    // fundo: print do jogo (ou cinza escuro), caixas em duas colunas
    let (bw, bh) = (1400i32, 1000i32);
    let mut img = vec![0u8; (bw * bh * 4) as usize];
    if let Some(Ok((bg, w, h))) = args.get(1).map(|p| ocr::load_image(p)) {
        for y in 0..bh {
            for x in 0..bw {
                let s = (((y % h) * w + (x % w)) * 4) as usize;
                let d = ((y * bw + x) * 4) as usize;
                img[d..d + 4].copy_from_slice(&bg[s..s + 4]);
            }
        }
    } else {
        for px in img.chunks_mut(4) {
            px.copy_from_slice(&[40, 38, 36, 255]);
        }
    }
    let (mut x, mut y, mut col_w) = (24, 24, 0);
    for (name, lines) in &boxes {
        let (pix, w, h) = overlay::render(lines);
        if y + h + 30 > bh {
            x += col_w + 40;
            y = 24;
            col_w = 0;
        }
        println!("{name}: {w}x{h}");
        // mistura a 92% (como a janela, que tem alfa 235)
        let a = 235u32;
        for r in 0..h {
            for c in 0..w {
                let (dx, dy) = (x + c, y + r);
                if dx >= bw || dy >= bh {
                    continue;
                }
                let s = ((r * w + c) * 4) as usize;
                let d = ((dy * bw + dx) * 4) as usize;
                // fora da forma arredondada: alfa 0 no render
                if pix[s + 3] == 0 {
                    continue;
                }
                for k in 0..3 {
                    img[d + k] = ((pix[s + k] as u32 * a + img[d + k] as u32 * (255 - a)) / 255) as u8;
                }
            }
        }
        col_w = col_w.max(w);
        y += h + 26;
    }
    match win::save_bmp(std::path::Path::new(out), &img, bw, bh) {
        Ok(()) => println!("galeria: {out}"),
        Err(e) => eprintln!("erro salvando {out}: {e}"),
    }
}

/// Teste com print do stash: acha as essências pelo ícone e salva o print com as marcas.
fn cli_stash_file(cfg: &Config, args: &[String]) {
    let Some(path) = args.first() else {
        return eprintln!("uso: --stash-file <print> [saida.bmp]");
    };
    let db = load_db_blocking(cfg);
    let (img, w, h) = match ocr::load_image(path) {
        Ok(v) => v,
        Err(e) => return eprintln!("não consegui abrir {path}: {e}"),
    };
    let shared_icons: icons::SharedIcons = Arc::new(RwLock::new(Arc::new(icons::IconDb::load())));
    let db_arc = Arc::new(db.clone());
    if shared_icons.read().unwrap().icons.len() < db_arc.icons.len() / 2 {
        println!("baixando os ícones do poe.ninja ({})...", db_arc.icons.len());
        let n = icons::update(&db_arc, &shared_icons, &mut Default::default());
        println!("{n} ícones baixados");
    }
    let ic = shared_icons.read().unwrap().clone();
    let screen_h = args.get(2).and_then(|v| v.parse::<f32>().ok()).unwrap_or(h as f32);
    let t = Instant::now();
    let slots = stash::grid_slots(&img, w as usize, h as usize, screen_h);
    let marks = stash::read(&img, w as usize, h as usize, 0, 0, screen_h, &db, &ic.icons);
    println!("{} casas com item, {} essências reconhecidas em {} ms", slots.len(), marks.len(), t.elapsed().as_millis());
    for m in &marks {
        println!("  ({:>4},{:>4}) {:<34} {:>10}  {:?}", m.slot.x, m.slot.y, m.name, m.value.map(|v| prices::fmt_value(&db, v, &cfg.display_currency)).unwrap_or_default(), m.advice);
    }
    for sl in &slots {
        if !marks.iter().any(|m| m.slot == *sl) {
            let c = stash::candidates(&img, w as usize, sl, &ic.icons);
            println!("  ({:>4},{:>4}) não reconhecida: {}", sl.x, sl.y, c.iter().map(|(d, n)| format!("{n} {d:.1}")).collect::<Vec<_>>().join(" | "));
        }
    }
    if let Some(out) = args.get(1) {
        let mut img = img;
        let put = |img: &mut Vec<u8>, x: i32, y: i32, c: u32| {
            if x >= 0 && y >= 0 && x < w && y < h {
                let d = ((y * w + x) * 4) as usize;
                img[d] = (c >> 16) as u8;
                img[d + 1] = (c >> 8) as u8;
                img[d + 2] = c as u8;
            }
        };
        for s in &slots {
            for x in s.x..s.x + s.w {
                put(&mut img, x, s.y, 0x00808080);
            }
        }
        for m in &marks {
            let line = mark_line(cfg, &db, m);
            if let Some(a) = m.advice {
                let c = advice_color(a);
                for k in 0..3 {
                    for x in m.slot.x..m.slot.x + m.slot.w {
                        put(&mut img, x, m.slot.y + k, c);
                        put(&mut img, x, m.slot.y + m.slot.h - 1 - k, c);
                    }
                    for y in m.slot.y..m.slot.y + m.slot.h {
                        put(&mut img, m.slot.x + k, y, c);
                        put(&mut img, m.slot.x + m.slot.w - 1 - k, y, c);
                    }
                }
            }
            let (col, lw, lh) = overlay::render(std::slice::from_ref(&line));
            let (lx, ly) = (m.slot.x + m.slot.w / 2 - lw / 2, m.slot.y + m.slot.h - lh / 2);
            for row in 0..lh {
                for c in 0..lw {
                    let s = ((row * lw + c) * 4) as usize;
                    let v = (col[s] as u32) << 16 | (col[s + 1] as u32) << 8 | col[s + 2] as u32;
                    put(&mut img, lx + c, ly + row, v);
                }
            }
        }
        match win::save_bmp(std::path::Path::new(out), &img, w, h) {
            Ok(()) => println!("imagem com as marcas: {out}"),
            Err(e) => eprintln!("erro salvando {out}: {e}"),
        }
    }
}

/// Teste com print: acha as essências do monstro preso e (opcional) salva o print com os preços.
fn cli_essence_file(cfg: &Config, args: &[String]) {
    let Some(path) = args.first() else {
        return eprintln!("uso: --essence-file <print da tela inteira> [saida.bmp]");
    };
    let Some((db, _, engine)) = init_ocr(cfg) else { return };
    let (img, w, h) = match ocr::load_image(path) {
        Ok(v) => v,
        Err(e) => return eprintln!("não consegui abrir {path}: {e}"),
    };
    let m = RECT { left: 0, top: 0, right: w, bottom: h };
    let (x, y, cw, ch) = essence::panel_rect(m);
    let mut crop = Vec::with_capacity((cw * ch * 4) as usize);
    for row in y..y + ch {
        let start = ((row * w + x) * 4) as usize;
        crop.extend_from_slice(&img[start..start + (cw * 4) as usize]);
    }
    let t = Instant::now();
    let rows = scan_essences(cfg, &engine, &db, (x, y, cw, ch), crop);
    println!("área {x},{y} {cw}x{ch} · {} essências em {} ms", rows.len(), t.elapsed().as_millis());
    let (lines, lx, ly) = essence_lines(cfg, &db, &rows);
    for r in &rows {
        println!("  y={:>4.0} fim x={:>4.0}  {}  ->  {:?}", r.y, r.right, r.name, r.value);
    }
    for l in &lines {
        println!("  rótulo: {}", l.text);
    }
    if let Some(out) = args.get(1) {
        let (col, cw2, ch2) = overlay::render(&lines);
        let mut img = img;
        let oy = ly - overlay::PAD;
        for row in 0..ch2 {
            for c in 0..cw2 {
                let (dx, dy) = (lx + c, oy + row);
                if dx < 0 || dy < 0 || dx >= w || dy >= h {
                    continue;
                }
                let s = ((row * cw2 + c) * 4) as usize;
                let d = ((dy * w + dx) * 4) as usize;
                img[d..d + 3].copy_from_slice(&col[s..s + 3]);
                img[d + 3] = 255;
            }
        }
        match win::save_bmp(std::path::Path::new(out), &img, w, h) {
            Ok(()) => println!("imagem com os preços: {out}"),
            Err(e) => eprintln!("erro salvando {out}: {e}"),
        }
    }
}

fn cli_runeshape_file(cfg: &Config, args: &[String]) {
    let Some(path) = args.first() else {
        return eprintln!("uso: --runeshape-file <print da tela inteira>");
    };
    let Some((db, _, engine)) = init_ocr(cfg) else { return };
    let (img, w, h) = match ocr::load_image(path) {
        Ok(v) => v,
        Err(e) => return eprintln!("não consegui abrir {path}: {e}"),
    };
    let m = RECT { left: 0, top: 0, right: w, bottom: h };
    let (x, y, cw, ch) = rows_rect(m);
    let mut crop = Vec::with_capacity((cw * ch * 4) as usize);
    for row in y..y + ch {
        let start = ((row * w + x) * 4) as usize;
        crop.extend_from_slice(&img[start..start + (cw * 4) as usize]);
    }
    let t = Instant::now();
    let rows = scan_rows(cfg, &engine, (x, y, cw, ch), crop);
    println!("área {x},{y} {cw}x{ch} · {} linhas de runeshape em {} ms", rows.len(), t.elapsed().as_millis());
    let gp = runeshape::GemPrices::load();
    let (lines, lx, ly) = row_lines(cfg, &db, &gp, &rows);
    for (r, l) in rows.iter().zip(&lines) {
        println!("  y={:>4.0} fim x={:>4.0}  {}x {}  ->  {}", r.y, r.right, r.qty, r.recipe.key(), l.text);
    }
    println!("coluna de preços em x={lx}, y={ly}");
    // terceiro argumento: salva o print com a coluna desenhada por cima
    if let Some(out) = args.get(1) {
        let (col, cw2, ch2) = overlay::render(&lines);
        let mut img = img;
        let oy = ly - overlay::PAD;
        for row in 0..ch2 {
            for c in 0..cw2 {
                let (dx, dy) = (lx + c, oy + row);
                if dx < 0 || dy < 0 || dx >= w || dy >= h {
                    continue;
                }
                let s = ((row * cw2 + c) * 4) as usize;
                let d = ((dy * w + dx) * 4) as usize;
                img[d..d + 3].copy_from_slice(&col[s..s + 3]);
                img[d + 3] = 255;
            }
        }
        match win::save_bmp(std::path::Path::new(out), &img, w, h) {
            Ok(()) => println!("imagem com a coluna: {out}"),
            Err(e) => eprintln!("erro salvando {out}: {e}"),
        }
    }
}

/// O que um aperto do atalho leria num print da tela inteira, com o mouse em x y.
fn cli_press_file(cfg: &Config, args: &[String]) {
    let num = |i: usize| args.get(i).and_then(|a| a.parse::<i32>().ok());
    let (Some(path), Some(x), Some(y)) = (args.first(), num(1), num(2)) else {
        return eprintln!("uso: --press-file <print da tela inteira> <x> <y>");
    };
    let Some((db, mods, engine)) = init_ocr(cfg) else { return };
    let (px, w, h) = match ocr::load_image(path) {
        Ok(v) => v,
        Err(e) => return eprintln!("não consegui abrir {path}: {e}"),
    };
    let shot = Shot { px, m: RECT { left: 0, top: 0, right: w, bottom: h } };
    let req = ScanReq { shot, cursor: POINT { x, y }, skip_grid: false, skip_stash: false };
    let icons = icons::IconDb::load();
    let t = Instant::now();
    let price = |v: f64| prices::fmt_value(&db, v, &cfg.display_currency);
    read_shot(cfg, &engine, &db, mods.as_deref(), &icons, &req, |s| {
        let what = match s {
            Scan::Ritual(o) => format!("ritual aberto: {o}"),
            Scan::Item(None, _) => "item: nenhum".into(),
            Scan::Item(Some(Detection::Priced(f)), _) => format!("item: {} = {}", f.entry.name, price(f.entry.min)),
            Scan::Item(Some(Detection::Item(i)), _) => format!("item: {} {} ({} mods)", i.rarity.label(), i.base, i.mods.len()),
            Scan::Item(Some(Detection::Gem(g)), _) => format!("gema: {}", g.name),
            Scan::RitualItems(_, _, v) => {
                format!("grade: {}", v.iter().map(|(f, v)| format!("{} {}", f.name, price(*v))).collect::<Vec<_>>().join(" | "))
            }
            Scan::Rows(r) => format!("runeshapes: {} linhas", r.len()),
            Scan::Stash(m) => format!("stash: {} essências", m.len()),
            Scan::Essences(e) => format!("monstro: {} essências", e.len()),
            Scan::Fail(e) => format!("erro: {e}"),
            Scan::Done => "fim".into(),
        };
        println!("{:>5} ms  {what}", t.elapsed().as_millis());
    });
    println!("{:>5} ms  fim", t.elapsed().as_millis());
}

fn cli_ocr_test(cfg: &Config, secs: u64) {
    let Some((db, mods, engine)) = init_ocr(cfg) else { return };
    println!("Coloque o mouse sobre o item; lendo em {secs} s...");
    std::thread::sleep(Duration::from_secs(secs));
    let mut pos = POINT::default();
    unsafe {
        let _ = GetCursorPos(&mut pos);
    }
    let shot = match Shot::take(pos) {
        Ok(s) => s,
        Err(e) => return eprintln!("erro: {e}"),
    };
    let rect = scan_rect(cfg, shot.m, pos);
    println!("área {:?}, mouse {},{}", rect, pos.x, pos.y);
    let t = Instant::now();
    let (cx, cy) = ((pos.x - rect.0) as f32, (pos.y - rect.1) as f32);
    match analyze(cfg, &engine, &db, mods.as_deref(), shot.crop(rect), rect.2, rect.3, cx, cy) {
        Ok(a) => print_analysis(cfg, &db, &a, t.elapsed().as_millis()),
        Err(e) => eprintln!("erro: {e}"),
    }
}

fn cli_ocr_file(cfg: &Config, args: &[String]) {
    let Some(path) = args.first() else {
        return eprintln!("uso: --ocr-file <imagem> [x y]");
    };
    let Some((db, mods, engine)) = init_ocr(cfg) else { return };
    let (img, w, h) = match ocr::load_image(path) {
        Ok(v) => v,
        Err(e) => return eprintln!("não consegui abrir {path}: {e}"),
    };
    let cx = args.get(1).and_then(|s| s.parse().ok()).unwrap_or(w as f32 / 2.0);
    let cy = args.get(2).and_then(|s| s.parse().ok()).unwrap_or(h as f32 / 2.0);
    println!("imagem {w}x{h}, mouse em {cx},{cy}");
    let t = Instant::now();
    match analyze(cfg, &engine, &db, mods.as_deref(), img, w, h, cx, cy) {
        Ok(a) => print_analysis(cfg, &db, &a, t.elapsed().as_millis()),
        Err(e) => eprintln!("erro: {e}"),
    }
}
