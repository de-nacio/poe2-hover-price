//! Runeshapes da expedição: a lista de receitas (runas -> recompensa) vem embutida no programa
//! (extraída de pathofexile2.th.gl). Moedas, runas e ligas têm preço no poe.ninja; as gemas são
//! buscadas aos poucos no trade, em segundo plano, e guardadas em runeshape_trade.json.

use crate::gem::GemInfo;
use crate::matcher::{levenshtein, OcrLine};
use crate::overlay::{Line, GRAY};
use crate::prices::{normalize, PriceDb};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::sync::OnceLock;

/// Preço de gema vale por 6 horas; erro tenta de novo depois de 30 min.
const GEM_MAX_AGE: u64 = 6 * 3600;
const ERROR_RETRY: u64 = 30 * 60;

#[derive(Clone, Debug, Deserialize)]
pub struct Recipe {
    pub group: String,
    pub name: String,
    pub level: Option<u32>,
    pub runes: Vec<String>,
}

impl Recipe {
    pub fn is_gem(&self) -> bool {
        self.group == "Gems"
    }

    /// Gema bruta ("Uncut Skill Gem"): o preço vem do poe.ninja, não do trade.
    pub fn is_uncut(&self) -> bool {
        self.is_gem() && self.name.starts_with("Uncut ")
    }

    /// Gema cujo preço é buscado no trade em segundo plano.
    pub fn needs_trade(&self) -> bool {
        self.is_gem() && !self.is_uncut()
    }

    pub fn key(&self) -> String {
        match self.level {
            Some(l) => format!("{} (Level {l})", self.name),
            None => self.name.clone(),
        }
    }

    pub fn gem(&self) -> GemInfo {
        GemInfo {
            name: self.name.clone(),
            level: self.level.unwrap_or(0),
            quality: 0,
            corrupted: false,
            exact: true,
            dist: 0.0,
        }
    }
}

pub fn recipes() -> &'static [Recipe] {
    static R: OnceLock<Vec<Recipe>> = OnceLock::new();
    R.get_or_init(|| serde_json::from_str(include_str!("runeshapes.json")).unwrap_or_default())
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct GemPrice {
    /// estimativa em moeda principal (divine); None = sem anúncios ou erro
    pub value: Option<f64>,
    pub listings: u32,
    pub at: u64,
    #[serde(default)]
    pub error: bool,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct GemPrices {
    pub league: String,
    pub gems: HashMap<String, GemPrice>,
    /// gemas que estão na tela agora: passam na frente da fila
    #[serde(skip)]
    pub wanted: Vec<String>,
}

fn cache_path() -> std::path::PathBuf {
    crate::config::app_dir().join("runeshape_trade.json")
}

impl GemPrices {
    pub fn load() -> Self {
        std::fs::read_to_string(cache_path()).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default()
    }

    pub fn save(&self) {
        if let Ok(t) = serde_json::to_string(self) {
            let _ = std::fs::write(cache_path(), t);
        }
    }

    fn fresh(&self, key: &str, now: u64) -> bool {
        self.gems.get(key).is_some_and(|p| {
            let age = now.saturating_sub(p.at);
            age < if p.error { ERROR_RETRY } else { GEM_MAX_AGE }
        })
    }

    /// Próxima gema a buscar (nível 20 primeiro: costumam valer mais).
    pub fn next_job(&self, league: &str, now: u64) -> Option<&'static Recipe> {
        let same_league = self.league == league;
        let mut todo: Vec<&Recipe> =
            recipes().iter().filter(|r| r.needs_trade() && !(same_league && self.fresh(&r.key(), now))).collect();
        todo.sort_by_key(|r| (!self.wanted.contains(&r.key()), std::cmp::Reverse(r.level.unwrap_or(0))));
        todo.first().copied()
    }

    pub fn set(&mut self, league: &str, key: String, p: GemPrice) {
        if self.league != league {
            self.league = league.to_string();
            self.gems.clear();
        }
        self.gems.insert(key, p);
    }

    /// Há gema na tela esperando preço?
    pub fn has_wanted(&self, league: &str, now: u64) -> bool {
        self.wanted.iter().any(|k| !(self.league == league && self.fresh(k, now)))
    }

    /// (gemas com preço buscado, total de gemas)
    pub fn progress(&self, league: &str) -> (usize, usize) {
        let total = recipes().iter().filter(|r| r.needs_trade()).count();
        if self.league != league {
            return (0, total);
        }
        let done = recipes().iter().filter(|r| r.needs_trade() && self.gems.contains_key(&r.key())).count();
        (done, total)
    }
}

/// Valor de uma recompensa: poe.ninja para itens com nome fixo, trade para gemas.
pub fn value(db: &PriceDb, gp: &GemPrices, r: &Recipe) -> Option<f64> {
    if r.is_uncut() {
        return db.items.get(&normalize(&r.key())).map(|e| e.min);
    }
    if r.is_gem() {
        if gp.league != db.league {
            return None;
        }
        return gp.gems.get(&r.key()).and_then(|p| p.value);
    }
    db.items.get(&normalize(&r.name)).map(|e| e.min)
}

/// Uma linha da janela "Runeshape Combinations" do jogo, ex.: "1x Warding Rune of Hollowing".
#[derive(Clone, Debug)]
pub struct Row {
    pub qty: u32,
    pub recipe: &'static Recipe,
    /// posição na tela (pixels físicos)
    pub y: f32,
    pub h: f32,
    pub right: f32,
}

fn recipe_index() -> &'static HashMap<String, usize> {
    static I: OnceLock<HashMap<String, usize>> = OnceLock::new();
    I.get_or_init(|| recipes().iter().enumerate().map(|(i, r)| (normalize(&r.key()), i)).collect())
}

/// Nome de recompensa (exato ou com até 2 erros de OCR).
pub fn match_recipe(text: &str) -> Option<&'static Recipe> {
    let norm = normalize(text);
    if norm.len() < 5 {
        return None;
    }
    if let Some(&i) = recipe_index().get(&norm) {
        return Some(&recipes()[i]);
    }
    let a: Vec<char> = norm.chars().collect();
    let allowed = if a.len() >= 14 { 2 } else { 1 };
    let mut best: Option<(usize, usize)> = None;
    for (key, &i) in recipe_index() {
        if key.chars().count().abs_diff(a.len()) > allowed {
            continue;
        }
        let b: Vec<char> = key.chars().collect();
        let d = levenshtein(&a, &b, allowed);
        if d <= allowed && best.map_or(true, |(_, bd)| d < bd) {
            best = Some((i, d));
        }
    }
    best.map(|(i, _)| &recipes()[i])
}

/// Recompensa com o nível escrito de qualquer jeito: "Hollow Shell (Level 20)",
/// "Level 20 Hollow Shell", "Hollow Shell Lv. 20", "Nível 20 Hollow Shell"...
pub fn match_reward(text: &str) -> Option<&'static Recipe> {
    if let Some(r) = match_recipe(text) {
        return Some(r);
    }
    let norm = normalize(text);
    let w: Vec<&str> = norm.split(' ').filter(|w| !w.is_empty()).collect();
    for i in 0..w.len().saturating_sub(1) {
        if !matches!(w[i], "level" | "lv" | "lvl" | "nivel" | "nível" | "nv") {
            continue;
        }
        let digits: String = w[i + 1]
            .chars()
            .map(|c| match c {
                'o' => '0',
                'i' | 'l' => '1',
                c => c,
            })
            .collect();
        let Ok(level) = digits.parse::<u32>() else { continue };
        if !(1..=40).contains(&level) {
            continue;
        }
        let name = w[..i].iter().chain(&w[i + 2..]).copied().collect::<Vec<_>>().join(" ");
        if let Some(r) = match_recipe(&format!("{name} (Level {level})")) {
            return Some(r);
        }
        // nível sem receita própria: a versão sem nível da mesma gema
        return match_recipe(&name).filter(|r| r.is_gem());
    }
    None
}

/// "IX Warding Rune of Hollowing" -> (1, "Warding Rune of Hollowing"). O OCR lê "1x" como "IX", "lx"...
fn split_qty(text: &str) -> Option<(u32, String)> {
    static RE: OnceLock<regex::Regex> = OnceLock::new();
    let re = RE.get_or_init(|| regex::Regex::new(r"(?:^|\s)([0-9iIlL|]{1,3})\s*[xX×]\s+(\S.*)$").unwrap());
    let c = re.captures(text)?;
    let digits: String = c[1]
        .chars()
        .map(|ch| match ch {
            'i' | 'I' | 'l' | 'L' | '|' => '1',
            d => d,
        })
        .collect();
    Some((digits.parse().ok()?, c[2].trim().to_string()))
}

/// Linhas de runeshape entre as linhas do OCR. Vazio = a janela não está aberta.
///
/// Runas e moedas vêm como "1x Nome". Gemas podem vir sem a quantidade: essas só valem quando
/// a janela está claramente aberta (há linhas "1x", o título aparece ou várias gemas alinhadas),
/// e alinhadas com as outras linhas, para não pegar nomes de gema de outras partes da tela.
pub fn find_rows(lines: &[OcrLine]) -> Vec<Row> {
    let mut rows: Vec<Row> = Vec::new();
    let mut loose: Vec<(Row, f32)> = Vec::new();
    for l in lines {
        if let Some((qty, name)) = split_qty(&l.text) {
            if let Some(recipe) = match_reward(&name) {
                rows.push(Row { qty: qty.clamp(1, 999), recipe, y: l.y, h: l.h, right: l.x + l.w });
                continue;
            }
        }
        let text = l.text.trim();
        // lixo curto do OCR antes do nome (ícone, marcador): tenta sem a primeira palavra
        let recipe = match_reward(text).or_else(|| {
            let (first, rest) = text.split_once(' ')?;
            if first.chars().count() <= 2 {
                match_reward(rest)
            } else {
                None
            }
        });
        if let Some(recipe) = recipe.filter(|r| r.is_gem()) {
            loose.push((Row { qty: 1, recipe, y: l.y, h: l.h, right: l.x + l.w }, l.x));
        }
    }
    let title = lines.iter().any(|l| {
        let n = normalize(&l.text);
        n.split(' ').any(|w| levenshtein(&w.chars().collect::<Vec<_>>(), &"runeshape".chars().collect::<Vec<_>>(), 2) <= 2)
    });
    if !loose.is_empty() {
        let lefts: Vec<f32> = lines
            .iter()
            .filter(|l| split_qty(&l.text).and_then(|(_, n)| match_reward(&n)).is_some())
            .map(|l| l.x)
            .collect();
        let anchor = if !lefts.is_empty() {
            lefts.iter().copied().fold(f32::MAX, f32::min)
        } else {
            loose.iter().map(|(_, x)| *x).fold(f32::MAX, f32::min)
        };
        let aligned: Vec<Row> = loose
            .into_iter()
            .filter(|(r, x)| (x - anchor).abs() <= r.h * 4.0)
            .map(|(r, _)| r)
            .collect();
        if !rows.is_empty() || title || aligned.len() >= 3 {
            rows.extend(aligned);
        }
    }
    rows.sort_by(|a, b| a.y.total_cmp(&b.y));
    rows
}

/// Texto e valor (moeda principal) ao lado de uma linha. None no valor = sem preço.
pub fn row_value(db: &PriceDb, gp: &GemPrices, r: &Row) -> Option<f64> {
    value(db, gp, r.recipe).map(|v| v * r.qty as f64)
}

/// Linhas do painel: recompensas com preço, da mais cara para a mais barata.
pub fn panel_lines(
    db: &PriceDb,
    gp: &GemPrices,
    mode: &str,
    max_items: usize,
    hotkey: &str,
    color: impl Fn(f64) -> u32,
) -> Vec<Line> {
    let mut priced: Vec<(&Recipe, f64)> = recipes().iter().filter_map(|r| value(db, gp, r).map(|v| (r, v))).collect();
    priced.sort_by(|a, b| b.1.total_cmp(&a.1));
    let (done, total) = gp.progress(&db.league);
    let gems = if done < total { format!(" · gemas no trade {done}/{total}") } else { String::new() };
    let mut lines = vec![Line::small(format!("Runeshapes{gems} · {hotkey} fecha"), GRAY)];
    for (i, (r, v)) in priced.iter().take(max_items).enumerate() {
        let lvl = r.level.map(|l| format!(" (nível {l})")).unwrap_or_default();
        let star = if i == 0 { "★ " } else { "" };
        let line = Line::small(
            format!("{star}{}   {}{lvl}   ← {}", crate::prices::fmt_value(db, *v, mode), r.name, r.runes.join(" + ")),
            color(*v),
        );
        lines.push(if i == 0 { line.hl() } else { line });
    }
    let unpriced = recipes().len() - priced.len();
    if unpriced > 0 {
        lines.push(Line::small(format!("+ {unpriced} sem preço (únicos aleatórios, gemas ainda na fila…)"), GRAY));
    }
    lines
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rows_from_ocr() {
        let l = |t: &str, y: f32| OcrLine { text: t.into(), x: 100.0, y, w: 300.0, h: 22.0 };
        let lines = vec![
            l("Ruwes Combinü0L6", 120.0),
            l("IX Warding Rune of Hollowing", 171.0),
            l("-é IX Warding Rune of Armature", 363.0),
            l("2x Divine Orb", 400.0),
            l("Item Level: 80", 450.0),
            l("1x Animus Exchange (Level 20)", 500.0),
        ];
        let rows = find_rows(&lines);
        let names: Vec<String> = rows.iter().map(|r| format!("{}x {}", r.qty, r.recipe.key())).collect();
        assert_eq!(
            names,
            ["1x Warding Rune of Hollowing", "1x Warding Rune of Armature", "2x Divine Orb", "1x Animus Exchange (Level 20)"]
        );
    }

    #[test]
    fn gem_rows_without_quantity() {
        let l = |t: &str, x: f32, y: f32| OcrLine { text: t.into(), x, y, w: 300.0, h: 22.0 };
        // janela aberta (há uma linha "1x"): gemas sem quantidade e com o nível em formatos variados
        let lines = vec![
            l("1x Warding Rune of Hollowing", 100.0, 171.0),
            l("Level 20 Hollow Shell", 104.0, 210.0),
            l("Repulsion Lv. 2O", 100.0, 250.0),
            l("• Skyfall", 98.0, 290.0),
            l("Uncut Skill Gem (Level 19)", 100.0, 330.0),
            // nome de gema longe da coluna: outra parte da tela
            l("Leylines", 900.0, 300.0),
        ];
        let rows = find_rows(&lines);
        let names: Vec<String> = rows.iter().map(|r| r.recipe.key()).collect();
        assert_eq!(
            names,
            [
                "Warding Rune of Hollowing",
                "Hollow Shell (Level 20)",
                "Repulsion (Level 20)",
                "Skyfall",
                "Uncut Skill Gem (Level 19)"
            ]
        );
        // sem a janela aberta, um nome de gema solto não vira linha
        assert!(find_rows(&[l("Skyfall", 100.0, 100.0)]).is_empty());
        assert!(recipes().iter().filter(|r| r.is_uncut()).all(|r| !r.needs_trade()));
    }

    #[test]
    fn embedded_recipes_load() {
        let r = recipes();
        assert!(r.len() > 250);
        assert!(r.iter().any(|x| x.is_gem() && x.level == Some(20)));
        assert!(r.iter().all(|x| !x.runes.is_empty() && !x.name.is_empty()));
        let gp = GemPrices::default();
        let job = gp.next_job("Liga", 1000).unwrap();
        assert_eq!(job.level, Some(20));
    }
}
