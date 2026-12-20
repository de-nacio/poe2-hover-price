//! Preços do poe.ninja (API pública documentada em https://poe.ninja/docs/api).
//! Tudo é baixado de uma vez e mantido em memória: o hover nunca faz requisição.

use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

const UA: &str = "poe2-hover-price/0.1";
const BASE: &str = "https://poe.ninja/poe2/api/economy";

/// Categorias do "exchange" (itens trocados por moeda, preço por unidade).
/// Ritual = Omens, Expedition = Flux/Logbooks/Artifacts etc.
pub const EXCHANGE_TYPES: &[&str] = &[
    "Currency",
    "Fragments",
    "Abyss",
    "UncutGems",
    "LineageSupportGems",
    "Essences",
    "SoulCores",
    "Idols",
    "Runes",
    "Ritual",
    "Expedition",
    "Delirium",
    "Breach",
    "Verisium",
    "Forgemarks",
];

/// Categorias de itens de stash (únicos e tablets).
pub const STASH_TYPES: &[&str] = &[
    "UniqueWeapons",
    "UniqueArmours",
    "UniqueAccessories",
    "UniqueFlasks",
    "UniqueCharms",
    "UniqueJewels",
    "UniqueSanctumRelics",
    "UniqueTablets",
    "PrecursorTablets",
];

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct PriceEntry {
    pub name: String,
    pub category: String,
    /// Valores na moeda primária da liga (normalmente Divine Orb)
    pub min: f64,
    pub max: f64,
    /// Número de anúncios (só para itens de stash)
    pub listings: Option<u32>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct PriceDb {
    pub league: String,
    pub primary: String,
    /// moeda -> quantidade por 1 unidade da moeda primária (ex.: exalted -> 285)
    pub rates: HashMap<String, f64>,
    /// chave = nome normalizado
    pub items: HashMap<String, PriceEntry>,
    /// id do exchange (ex.: "exalted", "annul") -> valor em moeda primária; usado no trade
    #[serde(default)]
    pub by_id: HashMap<String, f64>,
    /// base normalizada -> únicos possíveis (nome, valor mínimo), do mais caro ao mais barato;
    /// usado nos únicos não identificados
    #[serde(default)]
    pub uniques_by_base: HashMap<String, Vec<(String, f64)>>,
    /// nome do item -> URL do ícone (para reconhecer itens pela arte no ritual)
    #[serde(default)]
    pub icons: HashMap<String, String>,
    pub fetched_at: u64,
}

impl PriceDb {
    pub fn age_secs(&self) -> u64 {
        now_secs().saturating_sub(self.fetched_at)
    }
    pub fn rate(&self, currency: &str) -> Option<f64> {
        if currency == self.primary {
            return Some(1.0);
        }
        self.rates.get(currency).copied().filter(|r| *r > 0.0)
    }
}

// ---------- formato das respostas ----------

#[derive(Deserialize, Default)]
#[serde(default)]
struct Core {
    rates: HashMap<String, f64>,
    primary: String,
}

#[derive(Deserialize)]
struct ExItem {
    id: String,
    #[serde(default)]
    image: Option<String>,
    #[serde(default)]
    name: String,
    #[serde(default)]
    category: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ExLine {
    id: String,
    #[serde(default)]
    primary_value: f64,
}

#[derive(Deserialize)]
struct ExResp {
    #[serde(default)]
    core: Core,
    #[serde(default)]
    lines: Vec<ExLine>,
    #[serde(default)]
    items: Vec<ExItem>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct StashLine {
    #[serde(default)]
    name: String,
    #[serde(default)]
    primary_value: f64,
    #[serde(default)]
    listing_count: Option<u32>,
    #[serde(default)]
    corrupted: Option<bool>,
    #[serde(default)]
    category: Option<String>,
    #[serde(default)]
    base_type: Option<String>,
    #[serde(default)]
    icon: Option<String>,
}

#[derive(Deserialize)]
struct StashResp {
    #[serde(default)]
    core: Core,
    #[serde(default)]
    lines: Vec<StashLine>,
}

#[derive(Deserialize)]
struct League {
    id: String,
}

// ---------- rede ----------

fn get_json<T: DeserializeOwned>(url: &str) -> Result<T, String> {
    let resp = ureq::get(url)
        .set("User-Agent", UA)
        .timeout(Duration::from_secs(30))
        .call()
        .map_err(|e| format!("{url}: {e}"))?;
    serde_json::from_reader(resp.into_reader()).map_err(|e| format!("{url}: json: {e}"))
}

fn enc(s: &str) -> String {
    let mut out = String::new();
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

pub fn resolve_league(cfg_league: &str) -> Result<String, String> {
    if !cfg_league.eq_ignore_ascii_case("auto") && !cfg_league.is_empty() {
        return Ok(cfg_league.to_string());
    }
    let leagues: Vec<League> = get_json(&format!("{BASE}/leagues"))?;
    leagues
        .into_iter()
        .next()
        .map(|l| l.id)
        .ok_or_else(|| "lista de ligas vazia".into())
}

pub fn fetch_all(cfg_league: &str) -> Result<PriceDb, String> {
    let league = resolve_league(cfg_league)?;
    let lq = enc(&league);
    let mut db = PriceDb {
        league: league.clone(),
        ..Default::default()
    };
    let mut ok = 0;

    for t in EXCHANGE_TYPES {
        let url = format!("{BASE}/exchange/current/overview?league={lq}&type={t}");
        match get_json::<ExResp>(&url) {
            Ok(r) => {
                ok += 1;
                merge_core(&mut db, &r.core);
                let names: HashMap<&str, &ExItem> =
                    r.items.iter().map(|i| (i.id.as_str(), i)).collect();
                for line in &r.lines {
                    let Some(item) = names.get(line.id.as_str()) else { continue };
                    if item.name.is_empty() || line.primary_value <= 0.0 {
                        continue;
                    }
                    db.by_id.insert(line.id.clone(), line.primary_value);
                    if let Some(icon) = item.image.as_deref().filter(|u| u.starts_with("https://")) {
                        db.icons.insert(item.name.clone(), icon.to_string());
                    }
                    let cat = item.category.clone().unwrap_or_else(|| t.to_string());
                    insert(&mut db, &item.name, &cat, line.primary_value, None);
                }
            }
            Err(e) => eprintln!("[preços] {t}: {e}"),
        }
        std::thread::sleep(Duration::from_millis(250));
    }

    for t in STASH_TYPES {
        let url = format!("{BASE}/stash/current/item/overview?league={lq}&type={t}");
        match get_json::<StashResp>(&url) {
            Ok(r) => {
                ok += 1;
                merge_core(&mut db, &r.core);
                // Variantes/corrompidos: guarda faixa min..max dos não corrompidos
                let mut groups: HashMap<String, Vec<&StashLine>> = HashMap::new();
                for l in &r.lines {
                    if !l.name.is_empty() && l.primary_value > 0.0 {
                        groups.entry(l.name.clone()).or_default().push(l);
                    }
                }
                for (name, ls) in groups {
                    let clean: Vec<&&StashLine> =
                        ls.iter().filter(|l| !l.corrupted.unwrap_or(false)).collect();
                    let pick: Vec<&StashLine> = if clean.is_empty() {
                        ls.clone()
                    } else {
                        clean.into_iter().copied().collect()
                    };
                    let min = pick.iter().map(|l| l.primary_value).fold(f64::MAX, f64::min);
                    let max = pick.iter().map(|l| l.primary_value).fold(0.0, f64::max);
                    let listings = pick.iter().filter_map(|l| l.listing_count).sum::<u32>();
                    let cat = pick[0].category.clone().unwrap_or_else(|| t.to_string());
                    let key = normalize(&name);
                    if let Some(icon) = pick[0].icon.as_deref().filter(|u| u.starts_with("https://")) {
                        db.icons.insert(name.clone(), icon.to_string());
                    }
                    if let Some(base) = pick[0].base_type.as_deref().filter(|b| !b.is_empty()) {
                        db.uniques_by_base.entry(normalize(base)).or_default().push((name.clone(), min));
                    }
                    db.items.insert(
                        key,
                        PriceEntry { name, category: cat, min, max, listings: Some(listings) },
                    );
                }
            }
            Err(e) => eprintln!("[preços] {t}: {e}"),
        }
        std::thread::sleep(Duration::from_millis(250));
    }

    if ok == 0 {
        return Err("nenhuma categoria baixada (sem internet ou liga inválida?)".into());
    }
    for v in db.uniques_by_base.values_mut() {
        v.sort_by(|a, b| b.1.total_cmp(&a.1));
    }
    db.fetched_at = now_secs();
    Ok(db)
}

fn merge_core(db: &mut PriceDb, core: &Core) {
    if db.primary.is_empty() && !core.primary.is_empty() {
        db.primary = core.primary.clone();
    }
    if core.primary == db.primary {
        for (k, v) in &core.rates {
            db.rates.entry(k.clone()).or_insert(*v);
        }
    }
}

fn insert(db: &mut PriceDb, name: &str, cat: &str, v: f64, listings: Option<u32>) {
    let key = normalize(name);
    if key.is_empty() {
        return;
    }
    db.items.insert(
        key,
        PriceEntry { name: name.to_string(), category: cat.to_string(), min: v, max: v, listings },
    );
}

// ---------- cache em disco ----------

fn cache_path() -> std::path::PathBuf {
    crate::config::app_dir().join("prices_cache.json")
}

pub fn load_cache() -> Option<PriceDb> {
    let text = std::fs::read_to_string(cache_path()).ok()?;
    let mut db: PriceDb = serde_json::from_str(&text).ok()?;
    // cache de versão antiga, sem as bases dos únicos: baixa de novo logo
    if db.uniques_by_base.is_empty() || db.icons.is_empty() {
        db.fetched_at = 0;
    }
    Some(db)
}

pub fn save_cache(db: &PriceDb) {
    if let Ok(text) = serde_json::to_string(db) {
        let _ = std::fs::write(cache_path(), text);
    }
}

pub fn now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// Minúsculas, sem apóstrofos, pontuação vira espaço, espaços colapsados.
pub fn normalize(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut space = true;
    for c in s.chars() {
        if c == '\'' || c == '’' || c == '`' {
            continue;
        }
        if c.is_alphanumeric() {
            for lc in c.to_lowercase() {
                out.push(lc);
            }
            space = false;
        } else if !space {
            out.push(' ');
            space = true;
        }
    }
    while out.ends_with(' ') {
        out.pop();
    }
    out
}

// ---------- exibição ----------

fn num(x: f64) -> String {
    let s = if x >= 100.0 {
        format!("{x:.0}")
    } else if x >= 10.0 {
        format!("{x:.1}")
    } else {
        format!("{x:.2}")
    };
    if s.contains('.') {
        s.trim_end_matches('0').trim_end_matches('.').to_string()
    } else {
        s
    }
}

/// Formata um valor (em moeda primária) conforme `mode`.
pub fn fmt_value(db: &PriceDb, v: f64, mode: &str) -> String {
    let in_cur = |cur: &str, short: &str| -> Option<String> {
        let r = db.rate(cur)?;
        Some(format!("{} {short}", num(v * r)))
    };
    let div = || in_cur("divine", "div").unwrap_or_else(|| format!("{} {}", num(v), db.primary));
    let ex = || in_cur("exalted", "ex").unwrap_or_else(div);
    match mode {
        "divine" => div(),
        "exalted" => ex(),
        "chaos" => in_cur("chaos", "c").unwrap_or_else(div),
        _ => {
            let in_div = db.rate("divine").map(|r| v * r).unwrap_or(v);
            if in_div >= 1.0 {
                div()
            } else {
                ex()
            }
        }
    }
}
