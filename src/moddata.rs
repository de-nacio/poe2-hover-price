//! Dados de bases e mods (RePoE, extraídos do jogo) + ids de stats do trade oficial.
//! Baixado uma vez, reduzido para um cache compacto (mods_cache.json) e indexado em memória.

use regex::Regex;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::sync::OnceLock;
use std::time::Duration;

const UA: &str = "poe2-hover-price/0.1";
const REPOE: &str = "https://repoe-fork.github.io/poe2";
const TRADE_STATS: &str = "https://www.pathofexile.com/api/trade2/data/stats";
const TRADE_ITEMS: &str = "https://www.pathofexile.com/api/trade2/data/items";
const MAX_AGE_SECS: u64 = 7 * 24 * 3600;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Base {
    pub name: String,
    pub class: String,
    pub domain: String,
    pub tags: Vec<String>,
    /// chaves das linhas de implícito (para não confundir com mods)
    pub implicit_keys: Vec<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ModLine {
    pub key: String,
    pub ranges: Vec<(f64, f64)>,
    pub text: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Mod {
    pub mtype: String,
    pub prefix: bool,
    pub domain: String,
    pub level: u32,
    pub local: bool,
    pub lines: Vec<ModLine>,
    pub spawn: Vec<(String, i64)>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct TradeStat {
    pub key: String,
    pub id: String,
    pub local: bool,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct ModData {
    pub fetched_at: u64,
    pub bases: Vec<Base>,
    pub mods: Vec<Mod>,
    pub trade: Vec<TradeStat>,
    /// nomes de gemas de habilidade/suporte do trade (sem as "Uncut", que têm preço no poe.ninja)
    #[serde(default)]
    pub gems: Vec<String>,
    /// versão do formato: cache de outra versão é baixado de novo
    #[serde(default)]
    pub schema: u32,
}

/// 2: tablets (bases e mods) e textos do trade sem a nota final "(Gold Piles)"
const SCHEMA: u32 = 2;

/// ModData + índices de busca.
pub struct ModIndex {
    pub data: ModData,
    pub base_by_norm: HashMap<String, usize>,
    pub line_index: HashMap<String, Vec<(usize, usize)>>,
    pub trade_by_key: HashMap<String, Vec<usize>>,
    /// nome normalizado -> índice em data.gems
    pub gem_by_norm: HashMap<String, usize>,
}

impl ModIndex {
    pub fn new(data: ModData) -> Self {
        let mut base_by_norm = HashMap::new();
        for (i, b) in data.bases.iter().enumerate() {
            base_by_norm.entry(crate::prices::normalize(&b.name)).or_insert(i);
        }
        let mut line_index: HashMap<String, Vec<(usize, usize)>> = HashMap::new();
        for (mi, m) in data.mods.iter().enumerate() {
            for (li, l) in m.lines.iter().enumerate() {
                line_index.entry(l.key.clone()).or_default().push((mi, li));
            }
        }
        let mut trade_by_key: HashMap<String, Vec<usize>> = HashMap::new();
        for (i, t) in data.trade.iter().enumerate() {
            trade_by_key.entry(t.key.clone()).or_default().push(i);
        }
        let gem_by_norm = data.gems.iter().enumerate().map(|(i, g)| (crate::prices::normalize(g), i)).collect();
        Self { data, base_by_norm, line_index, trade_by_key, gem_by_norm }
    }

    /// Id de stat do trade para uma linha; prefere a variante "(Local)" quando o mod é local.
    pub fn trade_id(&self, key: &str, local: bool) -> Option<String> {
        let ids = self.trade_by_key.get(key)?;
        let pick = ids
            .iter()
            .find(|&&i| self.data.trade[i].local == local)
            .or_else(|| ids.first())?;
        Some(self.data.trade[*pick].id.clone())
    }

    /// Id do trade para a linha. Se o trade só tem a versão "increased" de um mod "reduced"
    /// (ou o contrário), usa ela com o valor negativo: devolve (id, negado).
    pub fn trade_lookup(&self, key: &str, local: bool) -> Option<(String, bool)> {
        if let Some(id) = self.trade_id(key, local) {
            return Some((id, false));
        }
        for (a, b) in [("reduced", "increased"), ("increased", "reduced")] {
            if key.contains(a) {
                if let Some(id) = self.trade_id(&key.replacen(a, b, 1), local) {
                    return Some((id, true));
                }
            }
        }
        None
    }

    /// O mod pode aparecer nessa base? (primeira tag da lista de spawn que a base tem decide)
    pub fn spawnable(&self, m: &Mod, base: &Base) -> bool {
        for (tag, w) in &m.spawn {
            if base.tags.iter().any(|t| t == tag) {
                return *w > 0;
            }
        }
        false
    }

    pub fn domain_ok(m: &Mod, base: &Base) -> bool {
        match base.domain.as_str() {
            "item" => m.domain == "item" || m.domain == "desecrated",
            d => m.domain == d,
        }
    }

    /// (tier, total de tiers) do mod `mi` nessa base: T1 = maior nível exigido.
    pub fn tier(&self, mi: usize, base: &Base) -> (u32, u32) {
        let m = &self.data.mods[mi];
        let mut levels: Vec<u32> = self
            .data
            .mods
            .iter()
            .filter(|o| {
                o.mtype == m.mtype && o.prefix == m.prefix && o.domain == m.domain && self.spawnable(o, base)
            })
            .map(|o| o.level)
            .collect();
        if levels.is_empty() || !levels.contains(&m.level) {
            levels = self
                .data
                .mods
                .iter()
                .filter(|o| o.mtype == m.mtype && o.prefix == m.prefix && o.domain == m.domain)
                .map(|o| o.level)
                .collect();
        }
        levels.sort_unstable_by(|a, b| b.cmp(a));
        levels.dedup();
        let pos = levels.iter().position(|l| *l == m.level).unwrap_or(levels.len().saturating_sub(1));
        (pos as u32 + 1, levels.len().max(1) as u32)
    }
}

// ---------- texto -> chave ----------

fn re_markup2() -> &'static Regex {
    static R: OnceLock<Regex> = OnceLock::new();
    R.get_or_init(|| Regex::new(r"\[[^\]|]*\|([^\]]*)\]").unwrap())
}
fn re_markup1() -> &'static Regex {
    static R: OnceLock<Regex> = OnceLock::new();
    R.get_or_init(|| Regex::new(r"\[([^\]|]*)\]").unwrap())
}
fn re_value() -> &'static Regex {
    static R: OnceLock<Regex> = OnceLock::new();
    R.get_or_init(|| {
        Regex::new(r"\(\s*(-?\d+(?:\.\d+)?)\s*-\s*(-?\d+(?:\.\d+)?)\s*\)|(\d+(?:\.\d+)?)").unwrap()
    })
}

pub fn strip_markup(s: &str) -> String {
    let s = re_markup2().replace_all(s, "$1");
    re_markup1().replace_all(&s, "$1").into_owned()
}

/// Texto de um stat do trade como aparece no jogo: sem "(Local)" nem nota final como "(Gold Piles)".
fn trade_text(s: &str) -> String {
    let s = s.replace("(Local)", "");
    let t = s.trim_end();
    if t.ends_with(')') {
        if let Some(i) = t.rfind(" (") {
            if !t[i..].contains('#') {
                return t[..i].to_string();
            }
        }
    }
    s
}

/// "+(10-19) to [Life|maximum Life]" e "+85 to maximum Life" -> "# to maximum life"
pub fn line_key(s: &str) -> String {
    let s = strip_markup(s);
    let s = re_value().replace_all(&s, "#");
    let mut out = String::with_capacity(s.len());
    let mut space = true;
    for c in s.chars() {
        if c.is_alphanumeric() || c == '#' || c == '%' {
            if c == '%' && out.ends_with(' ') {
                out.pop();
            }
            for lc in c.to_lowercase() {
                out.push(lc);
            }
            space = false;
        } else if c == '\'' || c == '’' {
            continue;
        } else if !space {
            out.push(' ');
            space = true;
        }
    }
    out.trim().to_string()
}

/// Faixas de cada valor na linha do RePoE: "(10-19)" -> (10,19); "8" -> (8,8)
pub fn ranges_of(s: &str) -> Vec<(f64, f64)> {
    re_value()
        .captures_iter(&strip_markup(s))
        .filter_map(|c| {
            if let (Some(a), Some(b)) = (c.get(1), c.get(2)) {
                let (a, b): (f64, f64) = (a.as_str().parse().ok()?, b.as_str().parse().ok()?);
                Some((a.min(b), a.max(b)))
            } else {
                let v: f64 = c.get(3)?.as_str().parse().ok()?;
                Some((v, v))
            }
        })
        .collect()
}

/// Números lidos numa linha do tooltip.
pub fn numbers_of(s: &str) -> Vec<f64> {
    re_value()
        .captures_iter(s)
        .filter_map(|c| c.get(3).and_then(|m| m.as_str().parse().ok()))
        .collect()
}

// ---------- download e redução ----------

#[derive(Deserialize)]
struct RW {
    tag: String,
    weight: i64,
}
#[derive(Deserialize)]
struct RStat {
    id: String,
}
#[derive(Deserialize)]
struct RMod {
    #[serde(default)]
    domain: String,
    #[serde(default)]
    generation_type: String,
    #[serde(default)]
    required_level: u32,
    #[serde(default)]
    spawn_weights: Vec<RW>,
    #[serde(default)]
    stats: Vec<RStat>,
    #[serde(default)]
    text: Option<String>,
    #[serde(default, rename = "type")]
    mtype: Option<String>,
}
#[derive(Deserialize)]
struct RBase {
    #[serde(default)]
    domain: String,
    #[serde(default)]
    item_class: String,
    #[serde(default)]
    name: String,
    #[serde(default)]
    release_state: String,
    #[serde(default)]
    tags: Vec<String>,
    #[serde(default)]
    implicits: Vec<String>,
}
#[derive(Deserialize)]
struct TItems {
    result: Vec<TItemGroup>,
}
#[derive(Deserialize)]
struct TItemGroup {
    id: String,
    entries: Vec<TItemEntry>,
}
#[derive(Deserialize)]
struct TItemEntry {
    #[serde(rename = "type", default)]
    typ: String,
}

/// Nomes de gemas aceitos pelo trade (o "type" da busca).
fn download_gems() -> Result<Vec<String>, String> {
    let items: TItems = get(TRADE_ITEMS)?;
    let mut gems: Vec<String> = items
        .result
        .into_iter()
        .filter(|g| g.id == "gem")
        .flat_map(|g| g.entries)
        .map(|e| e.typ)
        .filter(|t| !t.is_empty() && !t.starts_with("Uncut "))
        .collect();
    gems.sort();
    gems.dedup();
    if gems.is_empty() {
        return Err("lista de gemas vazia".into());
    }
    Ok(gems)
}

#[derive(Deserialize)]
struct TStats {
    result: Vec<TGroup>,
}
#[derive(Deserialize)]
struct TGroup {
    id: String,
    entries: Vec<TEntry>,
}
#[derive(Deserialize)]
struct TEntry {
    id: String,
    text: String,
}

fn get<T: serde::de::DeserializeOwned>(url: &str) -> Result<T, String> {
    let resp = ureq::get(url)
        .set("User-Agent", UA)
        .timeout(Duration::from_secs(90))
        .call()
        .map_err(|e| format!("{url}: {e}"))?;
    serde_json::from_reader(resp.into_reader()).map_err(|e| format!("{url}: json: {e}"))
}

const MOD_DOMAINS: &[&str] = &["item", "misc", "flask", "desecrated", "tablet"];
const BASE_DOMAINS: &[&str] = &["item", "misc", "flask", "tablet"];

pub fn download() -> Result<ModData, String> {
    let mods: HashMap<String, RMod> = get(&format!("{REPOE}/mods.min.json"))?;
    let bases: HashMap<String, RBase> = get(&format!("{REPOE}/base_items.min.json"))?;
    let stats: TStats = get(TRADE_STATS)?;

    let mut out = ModData { fetched_at: crate::prices::now_secs(), schema: SCHEMA, ..Default::default() };

    for b in bases.values() {
        if b.release_state != "released"
            || b.name.is_empty()
            || !BASE_DOMAINS.contains(&b.domain.as_str())
            || matches!(b.item_class.as_str(), "HiddenItem" | "FishingRod")
        {
            continue;
        }
        let implicit_keys = b
            .implicits
            .iter()
            .filter_map(|id| mods.get(id)?.text.clone())
            .flat_map(|t| t.lines().map(line_key).collect::<Vec<_>>())
            .collect();
        out.bases.push(Base {
            name: b.name.clone(),
            class: b.item_class.clone(),
            domain: b.domain.clone(),
            tags: b.tags.clone(),
            implicit_keys,
        });
    }

    for m in mods.values() {
        let prefix = match m.generation_type.as_str() {
            "prefix" => true,
            "suffix" => false,
            _ => continue,
        };
        if !MOD_DOMAINS.contains(&m.domain.as_str()) {
            continue;
        }
        let Some(text) = &m.text else { continue };
        let lines: Vec<ModLine> = text
            .lines()
            .filter(|l| !l.trim().is_empty())
            .map(|l| ModLine { key: line_key(l), ranges: ranges_of(l), text: strip_markup(l) })
            .collect();
        if lines.is_empty() {
            continue;
        }
        out.mods.push(Mod {
            mtype: m.mtype.clone().unwrap_or_default(),
            prefix,
            domain: m.domain.clone(),
            level: m.required_level,
            local: m.stats.iter().any(|s| s.id.starts_with("local_")),
            lines,
            spawn: m.spawn_weights.iter().map(|w| (w.tag.clone(), w.weight)).collect(),
        });
    }

    for g in stats.result.iter().filter(|g| g.id == "explicit") {
        for e in &g.entries {
            if e.text.contains('\n') {
                continue;
            }
            let local = e.text.contains("(Local)");
            let text = trade_text(&e.text);
            out.trade.push(TradeStat { key: line_key(&text), id: e.id.clone(), local });
        }
    }

    out.gems = download_gems().unwrap_or_else(|e| {
        eprintln!("[mods] gemas: {e}");
        Vec::new()
    });

    if out.bases.is_empty() || out.mods.is_empty() || out.trade.is_empty() {
        return Err("dados de mods vazios".into());
    }
    Ok(out)
}

fn cache_path() -> std::path::PathBuf {
    crate::config::app_dir().join("mods_cache.json")
}

/// Cache se tiver menos de 7 dias; senão baixa (uns 25 MB, só na 1ª vez por semana).
pub fn load_or_download() -> Result<ModData, String> {
    let cached: Option<ModData> = std::fs::read_to_string(cache_path())
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok());
    if let Some(mut c) = cached.clone() {
        if c.schema == SCHEMA && crate::prices::now_secs().saturating_sub(c.fetched_at) < MAX_AGE_SECS {
            // cache antigo, de antes das gemas: completa só a lista de gemas
            if c.gems.is_empty() {
                match download_gems() {
                    Ok(g) => {
                        println!("[mods] {} gemas", g.len());
                        c.gems = g;
                        if let Ok(t) = serde_json::to_string(&c) {
                            let _ = std::fs::write(cache_path(), t);
                        }
                    }
                    Err(e) => eprintln!("[mods] gemas: {e}"),
                }
            }
            return Ok(c);
        }
    }
    println!("[mods] baixando dados de mods/bases (RePoE + trade)...");
    match download() {
        Ok(d) => {
            if let Ok(t) = serde_json::to_string(&d) {
                let _ = std::fs::write(cache_path(), t);
            }
            println!(
                "[mods] {} bases, {} mods, {} stats do trade, {} gemas",
                d.bases.len(),
                d.mods.len(),
                d.trade.len(),
                d.gems.len()
            );
            Ok(d)
        }
        Err(e) => cached.ok_or(e),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn trade_notes_are_dropped() {
        assert_eq!(trade_text("#% increased Gold found in Map (Gold Piles)"), "#% increased Gold found in Map");
        assert_eq!(trade_text("+# to Armour (Local)").trim(), "+# to Armour");
        assert_eq!(trade_text("Adds # to # Fire Damage"), "Adds # to # Fire Damage");
    }

    #[test]
    fn keys_match_between_sources() {
        let repoe = "+(10-19) to [Life|maximum Life]";
        assert_eq!(line_key(repoe), "# to maximum life");
        assert_eq!(line_key("+85 to maximum Life"), "# to maximum life");
        assert_eq!(line_key("# to maximum Life"), "# to maximum life");
        assert_eq!(line_key("(6-13)% increased [Armour|Armour]"), line_key("45 % increased Armour"));
        assert_eq!(ranges_of("Adds (3-5) to (7-9) Fire Damage"), vec![(3.0, 5.0), (7.0, 9.0)]);
        assert_eq!(numbers_of("+12% to Cold Resistance"), vec![12.0]);
    }
}
