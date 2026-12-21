//! Busca no trade oficial do PoE2 (pathofexile.com/trade2) respeitando os limites de requisição.
//! O site bloqueia por até 30 min quem passa do limite, então aqui sempre sobra 1 de margem.

use crate::gem::GemInfo;
use crate::item::{ItemInfo, Rarity};
use crate::moddata::line_key;
use crate::prices::PriceDb;
use serde_json::{json, Value};
use std::collections::{HashMap, VecDeque};
use std::time::{Duration, Instant};

const UA: &str = "poe2-hover-price/0.1";
const API: &str = "https://www.pathofexile.com/api/trade2";
const SITE: &str = "https://www.pathofexile.com/trade2/search/poe2";

// ---------- limitador ----------

struct Limiter {
    rules: Vec<(usize, u64)>, // (requisições, janela em s)
    hist: VecDeque<Instant>,
    blocked_until: Option<Instant>,
}

impl Limiter {
    fn new(rules: &[(usize, u64)]) -> Self {
        Self { rules: rules.to_vec(), hist: VecDeque::new(), blocked_until: None }
    }

    /// Quanto falta para poder mandar mais uma.
    fn wait(&self) -> Duration {
        let now = Instant::now();
        let mut wait = self.blocked_until.map(|t| t.saturating_duration_since(now)).unwrap_or_default();
        for &(hits, period) in &self.rules {
            let win = Duration::from_secs(period);
            let recent: Vec<&Instant> = self.hist.iter().filter(|t| now.duration_since(**t) < win).collect();
            let allowed = hits.saturating_sub(1).max(1);
            if recent.len() >= allowed {
                let oldest = recent[recent.len() - allowed];
                wait = wait.max((*oldest + win).saturating_duration_since(now));
            }
        }
        wait
    }

    fn record(&mut self) {
        self.hist.push_back(Instant::now());
        let longest = self.rules.iter().map(|r| r.1).max().unwrap_or(60);
        while self.hist.front().is_some_and(|t| t.elapsed().as_secs() > longest) {
            self.hist.pop_front();
        }
    }

    /// Lê X-Rate-Limit-Ip ("5:10:60,15:60:300") e X-Rate-Limit-Ip-State ("1:10:0,...").
    fn update(&mut self, rules: Option<&str>, state: Option<&str>, retry_after: Option<&str>) {
        let parse = |s: &str| -> Vec<(u64, u64, u64)> {
            s.split(',')
                .filter_map(|r| {
                    let p: Vec<u64> = r.split(':').filter_map(|x| x.trim().parse().ok()).collect();
                    (p.len() == 3).then(|| (p[0], p[1], p[2]))
                })
                .collect()
        };
        if let Some(r) = rules {
            let parsed: Vec<(usize, u64)> = parse(r).into_iter().map(|(h, p, _)| (h as usize, p)).collect();
            if !parsed.is_empty() {
                self.rules = parsed;
            }
        }
        if let Some(s) = state {
            for (_, period, restricted) in parse(s) {
                if restricted > 0 {
                    self.block(restricted.max(period));
                }
            }
        }
        if let Some(secs) = retry_after.and_then(|s| s.trim().parse::<u64>().ok()) {
            self.block(secs);
        }
    }

    fn block(&mut self, secs: u64) {
        let until = Instant::now() + Duration::from_secs(secs + 1);
        if self.blocked_until.map_or(true, |t| until > t) {
            self.blocked_until = Some(until);
        }
    }
}

// ---------- resultado ----------

#[derive(Clone, Debug)]
pub enum TradeOut {
    /// preços em moeda primária (div), do mais barato para o mais caro
    Prices { prices: Vec<f64>, total: u32, url: String },
    Throttled(u64),
    Error(String),
}

impl TradeOut {
    /// Preço "justo": mediana dos 5 mais baratos (ignora 1 anúncio isca)
    pub fn estimate(&self) -> Option<f64> {
        if let TradeOut::Prices { prices, .. } = self {
            let first: Vec<f64> = prices.iter().take(5).copied().collect();
            if first.is_empty() {
                return None;
            }
            return Some(first[first.len() / 2]);
        }
        None
    }
}

pub struct Trade {
    search: Limiter,
    fetch: Limiter,
    cache: HashMap<String, (Instant, TradeOut)>,
    cache_ttl: Duration,
}

impl Trade {
    pub fn new(cache_minutes: u64) -> Self {
        Self {
            // valores conhecidos; são atualizados pelos cabeçalhos da 1ª resposta
            search: Limiter::new(&[(5, 10), (15, 60), (30, 300)]),
            fetch: Limiter::new(&[(12, 4), (16, 12), (50, 300)]),
            cache: HashMap::new(),
            cache_ttl: Duration::from_secs(cache_minutes.max(1) * 60),
        }
    }

    pub fn set_cache_minutes(&mut self, minutes: u64) {
        self.cache_ttl = Duration::from_secs(minutes.max(1) * 60);
    }

    pub fn cached(&self, key: &str) -> Option<TradeOut> {
        self.cache
            .get(key)
            .filter(|(t, _)| t.elapsed() < self.cache_ttl)
            .map(|(_, o)| o.clone())
    }

    /// Busca + fetch dos 10 mais baratos. Nunca espera: se estiver no limite, devolve Throttled.
    pub fn run(&mut self, league: &str, query: &Value, db: &PriceDb) -> TradeOut {
        let key = query.to_string();
        if let Some(o) = self.cached(&key) {
            return o;
        }
        let w = self.search.wait();
        if !w.is_zero() {
            return TradeOut::Throttled(w.as_secs() + 1);
        }
        let out = self.run_uncached(league, query, db);
        if matches!(out, TradeOut::Prices { .. }) {
            self.cache.insert(key, (Instant::now(), out.clone()));
        }
        out
    }

    fn run_uncached(&mut self, league: &str, query: &Value, db: &PriceDb) -> TradeOut {
        let lq = enc(league);
        self.search.record();
        let resp = ureq::post(&format!("{API}/search/poe2/{lq}"))
            .set("User-Agent", UA)
            .set("Content-Type", "application/json")
            .timeout(Duration::from_secs(15))
            .send_string(&query.to_string());
        let resp = match resp {
            Ok(r) => {
                self.search.update(r.header("X-Rate-Limit-Ip"), r.header("X-Rate-Limit-Ip-State"), None);
                r
            }
            Err(ureq::Error::Status(code, r)) => {
                self.search.update(r.header("X-Rate-Limit-Ip"), r.header("X-Rate-Limit-Ip-State"), r.header("Retry-After"));
                if code == 429 {
                    return TradeOut::Throttled(self.search.wait().as_secs() + 1);
                }
                let body = r.into_string().unwrap_or_default();
                return TradeOut::Error(format!("busca HTTP {code}: {}", body.chars().take(200).collect::<String>()));
            }
            Err(e) => return TradeOut::Error(format!("busca: {e}")),
        };
        let v: Value = match serde_json::from_reader::<_, Value>(resp.into_reader()) {
            Ok(v) => v,
            Err(e) => return TradeOut::Error(format!("busca json: {e}")),
        };
        let id = v["id"].as_str().unwrap_or_default().to_string();
        let total = v["total"].as_u64().unwrap_or(0) as u32;
        let url = format!("{SITE}/{lq}/{id}");
        let ids: Vec<&str> = v["result"].as_array().map(|a| a.iter().filter_map(|x| x.as_str()).take(10).collect()).unwrap_or_default();
        if ids.is_empty() {
            return TradeOut::Prices { prices: vec![], total, url };
        }

        let w = self.fetch.wait();
        if !w.is_zero() {
            std::thread::sleep(w.min(Duration::from_secs(5)));
        }
        self.fetch.record();
        let resp = ureq::get(&format!("{API}/fetch/{}?query={id}", ids.join(",")))
            .set("User-Agent", UA)
            .timeout(Duration::from_secs(15))
            .call();
        let resp = match resp {
            Ok(r) => {
                self.fetch.update(r.header("X-Rate-Limit-Ip"), r.header("X-Rate-Limit-Ip-State"), None);
                r
            }
            Err(ureq::Error::Status(code, r)) => {
                self.fetch.update(r.header("X-Rate-Limit-Ip"), r.header("X-Rate-Limit-Ip-State"), r.header("Retry-After"));
                return TradeOut::Error(format!("fetch HTTP {code}"));
            }
            Err(e) => return TradeOut::Error(format!("fetch: {e}")),
        };
        let v: Value = match serde_json::from_reader::<_, Value>(resp.into_reader()) {
            Ok(v) => v,
            Err(e) => return TradeOut::Error(format!("fetch json: {e}")),
        };
        let mut prices: Vec<f64> = v["result"]
            .as_array()
            .map(|a| {
                a.iter()
                    .filter_map(|r| {
                        let p = &r["listing"]["price"];
                        to_primary(db, p["amount"].as_f64()?, p["currency"].as_str()?)
                    })
                    .collect()
            })
            .unwrap_or_default();
        prices.sort_by(|a, b| a.total_cmp(b));
        TradeOut::Prices { prices, total, url }
    }
}

/// Converte um preço do trade para a moeda primária (div).
fn to_primary(db: &PriceDb, amount: f64, currency: &str) -> Option<f64> {
    if currency == db.primary {
        return Some(amount);
    }
    if let Some(v) = db.by_id.get(currency).filter(|v| **v > 0.0) {
        return Some(amount * v);
    }
    db.rate(currency).map(|r| amount / r)
}

fn enc(s: &str) -> String {
    s.bytes()
        .map(|b| {
            if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) {
                (b as char).to_string()
            } else {
                format!("%{b:02X}")
            }
        })
        .collect()
}

/// Um filtro de stat da busca por mods: um mod do item ou um total (pseudo) de vários.
#[derive(Clone, Debug)]
pub struct StatFilter {
    pub id: String,
    /// valor do item menos a margem (None = só exige o mod)
    pub min: Option<f64>,
    /// mod lido como "reduced" e buscado como "increased" negativo: valor máximo
    pub max: Option<f64>,
    /// texto para o rótulo
    pub label: String,
    /// melhor tier entre os mods que entraram (para a cor)
    pub tier: u32,
}

/// Mods que viram um total no trade: resistências somam (fogo = frio para o preço), vida e mana.
/// (texto do mod, id pseudo, multiplicador, rótulo)
const PSEUDO: &[(&str, &str, f64, &str)] = &[
    ("+#% to Fire Resistance", "pseudo.pseudo_total_elemental_resistance", 1.0, "resistência elemental total"),
    ("+#% to Cold Resistance", "pseudo.pseudo_total_elemental_resistance", 1.0, "resistência elemental total"),
    ("+#% to Lightning Resistance", "pseudo.pseudo_total_elemental_resistance", 1.0, "resistência elemental total"),
    ("+#% to all Elemental Resistances", "pseudo.pseudo_total_elemental_resistance", 3.0, "resistência elemental total"),
    ("+#% to Chaos Resistance", "pseudo.pseudo_total_chaos_resistance", 1.0, "resistência ao caos total"),
    ("+# to maximum Life", "pseudo.pseudo_total_life", 1.0, "vida máxima total"),
    ("+# to maximum Mana", "pseudo.pseudo_total_mana", 1.0, "mana máxima total"),
];

/// Valor mínimo da busca: o do item menos `margin` %. Valores negativos ou zero: só exige o mod.
pub fn margin_min(value: f64, margin: u32) -> Option<f64> {
    if value <= 0.0 {
        return None;
    }
    let m = value * (1.0 - margin.min(90) as f64 / 100.0);
    Some(if value >= 3.0 { m.floor() } else { (m * 10.0).floor() / 10.0 })
}

/// Filtros do item completo: todos os mods reconhecidos, com os totais (pseudo) no lugar das partes.
pub fn stat_filters(item: &ItemInfo, margin: u32) -> Vec<StatFilter> {
    let mut out: Vec<StatFilter> = Vec::new();
    // (id pseudo, rótulo, soma, melhor tier)
    let mut pseudo: Vec<(&str, &str, f64, u32)> = Vec::new();
    for m in item.trade_mods() {
        let key = line_key(&m.text);
        if let (Some(&(_, id, mult, label)), Some(v)) = (PSEUDO.iter().find(|p| line_key(p.0) == key), m.value) {
            match pseudo.iter_mut().find(|p| p.0 == id) {
                Some(p) => {
                    p.2 += v * mult;
                    p.3 = p.3.min(m.tier);
                }
                None => pseudo.push((id, label, v * mult, m.tier)),
            }
            continue;
        }
        let lim = m.value.and_then(|v| margin_min(v, margin));
        let (min, max) = if m.negate { (None, lim.map(|v| -v)) } else { (lim, None) };
        out.push(StatFilter {
            id: m.trade_id.clone().unwrap_or_default(),
            min,
            max,
            label: format!("{}{}{}", if m.ntiers > 1 { format!("T{}/{}  ", m.tier, m.ntiers) } else { String::new() }, m.text, if m.approx { " ~" } else { "" }),
            tier: m.tier,
        });
    }
    for (id, label, sum, tier) in pseudo {
        let shown = if sum.fract().abs() < 0.01 { format!("{sum:.0}") } else { format!("{sum:.1}") };
        let pct = if id.contains("resistance") { "%" } else { "" };
        out.push(StatFilter { id: id.to_string(), min: margin_min(sum, margin), max: None, label: format!("+{shown}{pct} {label}"), tier });
    }
    out
}

/// Categoria do trade para a classe da base.
pub fn category(class: &str) -> Option<&'static str> {
    Some(match class {
        "Body Armour" => "armour.chest",
        "Helmet" => "armour.helmet",
        "Gloves" => "armour.gloves",
        "Boots" => "armour.boots",
        "Quiver" => "armour.quiver",
        "TowerShield" => "armour.towershield",
        "Targe" => "armour.targe",
        "CrestShield" => "armour.crestshield",
        "Buckler" => "armour.buckler",
        "Focus" => "armour.focus",
        "Ring" => "accessory.ring",
        "Amulet" => "accessory.amulet",
        "Belt" => "accessory.belt",
        "Claw" => "weapon.claw",
        "Dagger" => "weapon.dagger",
        "One Hand Sword" => "weapon.onesword",
        "One Hand Axe" => "weapon.oneaxe",
        "One Hand Mace" => "weapon.onemace",
        "Spear" => "weapon.spear",
        "Flail" => "weapon.flail",
        "Two Hand Sword" => "weapon.twosword",
        "Two Hand Axe" => "weapon.twoaxe",
        "Two Hand Mace" => "weapon.twomace",
        "Warstaff" => "weapon.warstaff",
        "Talisman" => "weapon.talisman",
        "Bow" => "weapon.bow",
        "Crossbow" => "weapon.crossbow",
        "Wand" => "weapon.wand",
        "Sceptre" => "weapon.sceptre",
        "Staff" => "weapon.staff",
        "TrapTool" => "weapon.trap",
        "LifeFlask" => "flask.life",
        "ManaFlask" => "flask.mana",
        "UtilityFlask" => "flask.charm",
        "Jewel" => "jewel",
        "TowerAugmentation" => "map.tablet",
        _ => return None,
    })
}

/// Onde a busca por mods procurou (último dígito de `used`).
pub const SCOPE_BASE: usize = 1;
pub const SCOPE_CATEGORY: usize = 2;

/// Buscas em ordem, parando na primeira com anúncios (estilo dos overlays de trade):
/// 1. o item completo: todos os mods (valor − margem) na mesma base;
/// 2. todos os mods em qualquer base da mesma categoria;
/// 3. N−1 dos mods (quaisquer) na categoria; 4. N−2.
/// O número de cada busca é `mods exigidos * 10 + onde` (SCOPE_BASE / SCOPE_CATEGORY).
pub fn build_queries(item: &ItemInfo, margin: u32, status: &str) -> Vec<(usize, Value)> {
    let filters = stat_filters(item, margin);
    let n = filters.len();
    if n == 0 {
        return Vec::new();
    }
    let json_filters: Vec<Value> = filters
        .iter()
        .map(|f| match (f.min, f.max) {
            (Some(min), _) => json!({ "id": f.id, "value": { "min": min } }),
            (None, Some(max)) => json!({ "id": f.id, "value": { "max": max } }),
            (None, None) => json!({ "id": f.id }),
        })
        .collect();
    let query = |need: usize, category: Option<&str>| {
        let mut stats = if need >= n {
            json!([{ "type": "and", "filters": json_filters }])
        } else {
            json!([{ "type": "count", "value": { "min": need }, "filters": json_filters }])
        };
        // tablet: pelo menos os mesmos usos restantes, sempre
        if let (Some(u), Some(arr)) = (item.uses, stats.as_array_mut()) {
            arr.push(json!({ "type": "and", "filters": [{ "id": "pseudo.pseudo_number_of_uses_remaining", "value": { "min": u } }] }));
        }
        let mut type_filters = json!({ "rarity": { "option": "nonunique" } });
        if let Some(c) = category {
            type_filters["category"] = json!({ "option": c });
        }
        let mut q = json!({
            "query": {
                "status": { "option": status },
                "stats": stats,
                "filters": { "type_filters": { "filters": type_filters } }
            },
            "sort": { "price": "asc" }
        });
        if category.is_none() {
            q["query"]["type"] = json!(item.base);
        }
        q
    };
    let mut out = vec![(n * 10 + SCOPE_BASE, query(n, None))];
    if let Some(c) = category(&item.class) {
        out.push((n * 10 + SCOPE_CATEGORY, query(n, Some(c))));
        for need in [n.saturating_sub(1), n.saturating_sub(2)] {
            if need >= 2 && need < n {
                out.push((need * 10 + SCOPE_CATEGORY, query(need, Some(c))));
            }
        }
    }
    out
}

/// "busca: todos os 5 mods, mesma base" / "busca: 4 de 5 mods, qualquer base"
#[allow(dead_code)]
pub fn mod_search_label(used: usize, n: usize) -> String {
    let (need, scope) = (used / 10, used % 10);
    let what = if need >= n { format!("todos os {n} mods") } else { format!("{need} de {n} mods") };
    let place = if scope == SCOPE_BASE { "mesma base" } else { "qualquer base" };
    format!("busca: {what}, {place}")
}

/// Base: para itens brancos, não identificados e mágicos/raros sem mods reconhecidos.
/// Mesma base, mesma raridade (ou não-único), nível do item >= o dele, qualidade >= a dele,
/// corrompido igual. Sem anúncios, afrouxa. O número diz o que entrou:
/// 3 = base + ilvl + qualidade, 2 = base + ilvl (ou só qualidade), 1 = só a base.
pub fn build_base_queries(item: &ItemInfo, status: &str) -> Vec<(usize, Value)> {
    let rarity = match item.rarity {
        Rarity::Normal => "normal",
        Rarity::Magic if item.unidentified => "magic",
        Rarity::Rare if item.unidentified => "rare",
        _ => "nonunique",
    };
    let query = |ilvl: bool, quality: bool| {
        let mut type_filters = json!({ "rarity": { "option": rarity } });
        if quality && item.quality > 0 {
            type_filters["quality"] = json!({ "min": item.quality });
        }
        let mut misc = json!({ "corrupted": { "option": if item.corrupted { "true" } else { "false" } } });
        if item.unidentified {
            misc["identified"] = json!({ "option": "false" });
        }
        if ilvl {
            if let Some(l) = item.item_level {
                misc["ilvl"] = json!({ "min": l });
            }
        }
        json!({
            "query": {
                "status": { "option": status },
                "type": item.base,
                "filters": {
                    "type_filters": { "filters": type_filters },
                    "misc_filters": { "filters": misc }
                }
            },
            "sort": { "price": "asc" }
        })
    };
    let (lv, q) = (item.item_level.is_some(), item.quality > 0);
    let mut out = Vec::new();
    if lv && q {
        out.push((3, query(true, true)));
    }
    if lv || q {
        out.push((2, query(lv, !lv)));
    }
    out.push((1, query(false, false)));
    out
}

/// Gema: mesmo nome, nível >= o dela, qualidade >= a dela, corrompida igual.
/// Sem anúncios, afrouxa: primeiro tira a qualidade, depois o nível.
/// O número diz o que entrou na busca: 3 = nível + qualidade, 2 = só nível, 1 = só o nome.
pub fn build_gem_queries(g: &GemInfo, status: &str) -> Vec<(usize, Value)> {
    let query = |level: bool, quality: bool| {
        let mut type_filters = json!({});
        if quality {
            type_filters["quality"] = json!({ "min": g.quality });
        }
        let mut misc = json!({ "corrupted": { "option": if g.corrupted { "true" } else { "false" } } });
        if level {
            misc["gem_level"] = json!({ "min": g.level });
        }
        json!({
            "query": {
                "status": { "option": status },
                "type": g.name,
                "filters": {
                    "type_filters": { "filters": type_filters },
                    "misc_filters": { "filters": misc }
                }
            },
            "sort": { "price": "asc" }
        })
    };
    let (lv, q) = (g.level > 0, g.quality > 0);
    let mut out = Vec::new();
    if q {
        out.push((3, query(lv, true)));
    }
    if lv {
        out.push((2, query(true, false)));
    }
    out.push((1, query(false, false)));
    out
}

#[cfg(test)]
mod tests {
    fn base_item(rarity: Rarity, unid: bool, ilvl: Option<u32>, quality: u32) -> ItemInfo {
        ItemInfo {
            base: "Silk Robe".into(),
            class: "Body Armour".into(),
            rarity,
            name: None,
            mods: Vec::new(),
            unidentified: unid,
            corrupted: false,
            item_level: ilvl,
            quality,
            uses: None,
            dist: 0.0,
        }
    }

    fn hit(text: &str, id: &str, tier: u32, value: f64) -> crate::item::ModHit {
        crate::item::ModHit {
            text: text.into(),
            tier,
            ntiers: 8,
            prefix: false,
            trade_id: Some(id.into()),
            approx: false,
            value: Some(value),
            negate: false,
        }
    }

    #[test]
    fn full_item_search_with_margin_and_pseudo() {
        let mut it = base_item(Rarity::Rare, false, Some(80), 0);
        it.mods = vec![
            hit("+30% to Fire Resistance", "explicit.fire", 3, 30.0),
            hit("+20% to Cold Resistance", "explicit.cold", 5, 20.0),
            hit("+10% to all Elemental Resistances", "explicit.allres", 2, 10.0),
            hit("+85 to maximum Life", "explicit.life", 1, 85.0),
            hit("+124 to maximum Energy Shield", "explicit.es", 2, 124.0),
            hit("12% increased Cast Speed", "explicit.cast", 4, 12.0),
        ];
        let f = stat_filters(&it, 10);
        let get = |id: &str| f.iter().find(|x| x.id == id).unwrap_or_else(|| panic!("falta {id}"));
        // 30 + 20 + 3*10 = 80 de resistência elemental, 10% de margem = 72
        assert_eq!(get("pseudo.pseudo_total_elemental_resistance").min, Some(72.0));
        assert_eq!(get("pseudo.pseudo_total_life").min, Some(76.0));
        assert_eq!(get("explicit.es").min, Some(111.0));
        assert_eq!(get("explicit.cast").min, Some(10.0));
        assert!(f.iter().all(|x| !x.id.contains("fire") && !x.id.contains("cold")));
        assert_eq!(f.len(), 4);

        let q = build_queries(&it, 10, "online");
        let used: Vec<usize> = q.iter().map(|(u, _)| *u).collect();
        assert_eq!(used, vec![41, 42, 32, 22]);
        assert_eq!(q[0].1["query"]["type"], "Silk Robe");
        assert_eq!(q[0].1["query"]["stats"][0]["type"], "and");
        assert!(q[1].1["query"].get("type").is_none());
        assert_eq!(q[1].1["query"]["filters"]["type_filters"]["filters"]["category"]["option"], "armour.chest");
        assert_eq!(q[2].1["query"]["stats"][0]["type"], "count");
        assert_eq!(q[2].1["query"]["stats"][0]["value"]["min"], 3);
        assert_eq!(mod_search_label(32, 4), "busca: 3 de 4 mods, qualquer base");
        assert_eq!(margin_min(1.6, 10), Some(1.4));
        assert_eq!(margin_min(-5.0, 10), None);
    }

    #[test]
    fn tablet_search_keeps_uses_and_negated_mods() {
        let mut it = base_item(Rarity::Rare, false, None, 0);
        it.base = "Ritual Tablet".into();
        it.class = "TowerAugmentation".into();
        it.uses = Some(10);
        let mut reroll = hit("Rerolling Favours at Ritual Altars in Map costs 20% reduced Tribute", "explicit.reroll", 1, 20.0);
        reroll.negate = true;
        it.mods = vec![reroll, hit("12% increased Quantity of Items found in Map", "explicit.iiq", 2, 12.0)];
        let f = stat_filters(&it, 10);
        let r = f.iter().find(|x| x.id == "explicit.reroll").unwrap();
        assert_eq!((r.min, r.max), (None, Some(-18.0)));
        let q = build_queries(&it, 10, "online");
        assert_eq!(q[1].1["query"]["filters"]["type_filters"]["filters"]["category"]["option"], "map.tablet");
        let stats = q[0].1["query"]["stats"].as_array().unwrap();
        assert_eq!(stats.len(), 2);
        assert_eq!(stats[1]["filters"][0]["id"], "pseudo.pseudo_number_of_uses_remaining");
        assert_eq!(stats[1]["filters"][0]["value"]["min"], 10);
        assert_eq!(stats[0]["filters"][0]["value"]["max"], -18.0);
    }

    #[test]
    fn base_queries_relax_step_by_step() {
        let q = build_base_queries(&base_item(Rarity::Normal, false, Some(82), 20), "online");
        assert_eq!(q.iter().map(|(n, _)| *n).collect::<Vec<_>>(), [3, 2, 1]);
        let f = &q[0].1["query"]["filters"];
        assert_eq!(f["type_filters"]["filters"]["rarity"]["option"], "normal");
        assert_eq!(f["type_filters"]["filters"]["quality"]["min"], 20);
        assert_eq!(f["misc_filters"]["filters"]["ilvl"]["min"], 82);
        // passo 2: ilvl sem qualidade; passo 1: só a base
        assert!(q[1].1["query"]["filters"]["type_filters"]["filters"]["quality"].is_null());
        assert_eq!(q[1].1["query"]["filters"]["misc_filters"]["filters"]["ilvl"]["min"], 82);
        assert!(q[2].1["query"]["filters"]["misc_filters"]["filters"]["ilvl"].is_null());
        // raro não identificado: mesma raridade e "identified: false"
        let q = build_base_queries(&base_item(Rarity::Rare, true, Some(79), 0), "online");
        assert_eq!(q.len(), 2);
        let f = &q[0].1["query"]["filters"];
        assert_eq!(f["type_filters"]["filters"]["rarity"]["option"], "rare");
        assert_eq!(f["misc_filters"]["filters"]["identified"]["option"], "false");
        // mágico identificado sem mods reconhecidos: qualquer não-único
        let q = build_base_queries(&base_item(Rarity::Magic, false, None, 0), "online");
        assert_eq!(q.len(), 1);
        assert_eq!(q[0].1["query"]["filters"]["type_filters"]["filters"]["rarity"]["option"], "nonunique");
    }

    use super::*;

    #[test]
    fn limiter_keeps_margin() {
        let mut l = Limiter::new(&[(5, 10)]);
        for _ in 0..3 {
            assert!(l.wait().is_zero());
            l.record();
        }
        l.record(); // 4 de 5 -> já não pode (margem de 1)
        assert!(!l.wait().is_zero());
        l.update(None, Some("1:10:30"), None);
        assert!(l.wait().as_secs() >= 29);
    }
}
