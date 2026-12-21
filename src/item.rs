//! Reconhece itens mágicos/raros no tooltip: raridade (cor do nome), base, mods e tier de cada mod.

use crate::matcher::OcrLine;
use crate::moddata::{line_key, numbers_of, ModIndex};
use crate::prices::normalize;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Rarity {
    Normal,
    Magic,
    Rare,
    Unique,
}

impl Rarity {
    pub fn label(self) -> &'static str {
        match self {
            Rarity::Normal => "Normal",
            Rarity::Magic => "Mágico",
            Rarity::Rare => "Raro",
            Rarity::Unique => "Único",
        }
    }
}

#[derive(Clone, Debug)]
pub struct ModHit {
    pub text: String,
    pub tier: u32,
    pub ntiers: u32,
    pub prefix: bool,
    pub trade_id: Option<String>,
    /// valor lido fora da faixa (ex.: dois mods somados na mesma linha)
    pub approx: bool,
    /// valor rolado (média quando a linha tem dois números, como "Adds 10 to 20")
    pub value: Option<f64>,
    /// o trade só tem a versão oposta do mod ("reduced" lido, "increased" no trade): valor negativo
    pub negate: bool,
}

#[derive(Clone, Debug)]
pub struct ItemInfo {
    pub base: String,
    /// classe da base nos dados do jogo ("Body Armour", "Ring"...)
    pub class: String,
    pub rarity: Rarity,
    pub name: Option<String>,
    pub mods: Vec<ModHit>,
    pub unidentified: bool,
    pub corrupted: bool,
    /// "Item Level: 82"
    pub item_level: Option<u32>,
    /// "Quality: +20%"
    pub quality: u32,
    /// tablets: "10 uses remaining"
    pub uses: Option<u32>,
    /// distância do cabeçalho ao mouse (para competir com o reconhecimento por nome)
    pub dist: f32,
}

impl ItemInfo {
    /// Todos os mods que podem virar filtro no trade, do melhor tier ao pior, sem repetir stat.
    pub fn trade_mods(&self) -> Vec<&ModHit> {
        let mut v: Vec<&ModHit> = self.mods.iter().filter(|m| m.trade_id.is_some()).collect();
        v.sort_by(|a, b| {
            a.tier.cmp(&b.tier).then(
                (a.tier as f32 / a.ntiers as f32).total_cmp(&(b.tier as f32 / b.ntiers as f32)),
            )
        });
        let mut seen = Vec::new();
        v.retain(|m| {
            let id = m.trade_id.clone().unwrap();
            if seen.contains(&id) {
                false
            } else {
                seen.push(id);
                true
            }
        });
        v
    }
}

// ---------- cor do texto ----------

/// Cor média dos pixels claros (texto) dentro do retângulo, na captura original.
fn text_color(raw: &[u8], w: i32, h: i32, l: &OcrLine) -> Option<(f32, f32, f32)> {
    let x0 = (l.x.floor() as i32).clamp(0, w - 1);
    let y0 = (l.y.floor() as i32).clamp(0, h - 1);
    let x1 = ((l.x + l.w).ceil() as i32).clamp(0, w);
    let y1 = ((l.y + l.h).ceil() as i32).clamp(0, h);
    let (mut r, mut g, mut b, mut n) = (0f32, 0f32, 0f32, 0f32);
    for y in y0..y1 {
        for x in x0..x1 {
            let i = ((y * w + x) * 4) as usize;
            let (pb, pg, pr) = (raw[i] as f32, raw[i + 1] as f32, raw[i + 2] as f32);
            if pr.max(pg).max(pb) >= 110.0 {
                r += pr;
                g += pg;
                b += pb;
                n += 1.0;
            }
        }
    }
    (n >= 8.0).then(|| (r / n, g / n, b / n))
}

/// Cores do PoE: raro (255,255,119) amarelo, mágico (136,136,255) azul,
/// único (175,96,37) laranja, normal (200,200,200) branco.
fn classify(c: (f32, f32, f32)) -> Option<Rarity> {
    let (r, g, b) = c;
    if b > r + 30.0 && b > g + 30.0 {
        Some(Rarity::Magic)
    } else if r > 150.0 && g > 150.0 && b < r - 40.0 && (r - g).abs() < 45.0 {
        Some(Rarity::Rare)
    } else if r > g + 35.0 && g > b + 10.0 {
        Some(Rarity::Unique)
    } else if (r - g).abs() < 25.0 && (g - b).abs() < 25.0 {
        Some(Rarity::Normal)
    } else {
        None
    }
}

// ---------- base ----------

/// (índice da base, linha é só a base?)
fn base_in_line(md: &ModIndex, text: &str) -> Option<(usize, bool)> {
    let norm = normalize(text);
    if norm.len() < 3 {
        return None;
    }
    if let Some(&i) = md.base_by_norm.get(&norm) {
        return Some((i, true));
    }
    // nome mágico: "Healthy Silk Robe of the Brute" -> sem números e a base ocupa boa parte
    if !norm.chars().any(|c| c.is_ascii_digit()) && !text.contains('%') {
        let words: Vec<&str> = norm.split(' ').collect();
        for len in (1..=words.len().min(5)).rev() {
            for i in 0..=words.len() - len {
                let sub = words[i..i + len].join(" ");
                if let Some(&bi) = md.base_by_norm.get(&sub) {
                    if len * 4 >= words.len() && len < words.len() {
                        return Some((bi, false));
                    }
                }
            }
        }
    }
    // erro pequeno de OCR na linha da base
    let a: Vec<char> = norm.chars().collect();
    if a.len() >= 7 {
        let mut best: Option<(usize, usize)> = None;
        for (key, &bi) in &md.base_by_norm {
            if key.len().abs_diff(norm.len()) > 1 {
                continue;
            }
            let b: Vec<char> = key.chars().collect();
            let d = crate::matcher::levenshtein(&a, &b, 1);
            if d <= 1 && best.map_or(true, |(_, bd)| d < bd) {
                best = Some((bi, d));
            }
        }
        if let Some((bi, _)) = best {
            return Some((bi, true));
        }
    }
    None
}

// ---------- mods ----------

fn match_mod(md: &ModIndex, base_idx: usize, text: &str) -> Option<ModHit> {
    let base = &md.data.bases[base_idx];
    let key = line_key(text);
    if key.len() < 6 || !key.contains('#') {
        return None;
    }
    let nums = numbers_of(text);
    let mut cands: Vec<(usize, usize)> = md.line_index.get(&key).cloned().unwrap_or_default();
    if cands.is_empty() {
        // tolerância a erros de OCR na parte de texto
        let a: Vec<char> = key.chars().collect();
        let limit = if a.len() >= 20 { 2 } else { 1 };
        let hashes = key.matches('#').count();
        let mut best: Option<(&String, usize)> = None;
        for k in md.line_index.keys() {
            if k.len().abs_diff(key.len()) > limit || k.matches('#').count() != hashes {
                continue;
            }
            let b: Vec<char> = k.chars().collect();
            let d = crate::matcher::levenshtein(&a, &b, limit);
            if d <= limit && best.map_or(true, |(_, bd)| d < bd) {
                best = Some((k, d));
            }
        }
        cands = best.map(|(k, _)| md.line_index[k].clone()).unwrap_or_default();
    }
    cands.retain(|&(mi, _)| ModIndex::domain_ok(&md.data.mods[mi], base));
    if cands.is_empty() {
        return None;
    }
    let spawnable: Vec<(usize, usize)> = cands
        .iter()
        .copied()
        .filter(|&(mi, _)| md.spawnable(&md.data.mods[mi], base))
        .collect();
    let pool = if spawnable.is_empty() { cands } else { spawnable };

    let in_range = |mi: usize, li: usize| -> bool {
        let r = &md.data.mods[mi].lines[li].ranges;
        !nums.is_empty()
            && nums.len() == r.len()
            && nums.iter().zip(r).all(|(v, (lo, hi))| *v >= lo - 0.01 && *v <= hi + 0.01)
    };
    let mut hits: Vec<(usize, usize)> = pool.iter().copied().filter(|&(mi, li)| in_range(mi, li)).collect();
    let approx = hits.is_empty();
    if approx {
        // valor somado de dois mods: assume o melhor tier que o valor alcança
        let v = nums.first().copied().unwrap_or(0.0);
        let mut reach: Vec<(usize, usize)> = pool
            .iter()
            .copied()
            .filter(|&(mi, li)| md.data.mods[mi].lines[li].ranges.first().is_some_and(|r| r.0 <= v))
            .collect();
        if reach.is_empty() {
            reach = pool.clone();
        }
        hits = reach;
    }
    // prefere mod de uma linha só (não híbrido) e, entre esses, o de maior nível
    hits.sort_by_key(|&(mi, _)| {
        let m = &md.data.mods[mi];
        (m.lines.len() != 1, std::cmp::Reverse(m.level))
    });
    let (mi, _) = hits[0];
    let m = &md.data.mods[mi];
    let (tier, ntiers) = md.tier(mi, base);
    let (trade_id, negate) = match md.trade_lookup(&key, m.local) {
        Some((id, neg)) => (Some(id), neg),
        None => (None, false),
    };
    Some(ModHit {
        text: text.trim().to_string(),
        tier,
        ntiers,
        prefix: m.prefix,
        trade_id,
        approx,
        value: (!nums.is_empty()).then(|| nums.iter().sum::<f64>() / nums.len() as f64),
        negate,
    })
}

// ---------- tooltip inteiro ----------

pub fn analyze(
    md: &ModIndex,
    lines: &[OcrLine],
    raw: &[u8],
    w: i32,
    h: i32,
    cx: f32,
    cy: f32,
    max_dist: f32,
) -> Option<ItemInfo> {
    // 1) cabeçalho = linha com nome de base mais perto do mouse
    let mut header: Option<(f32, usize, usize, bool)> = None;
    for (i, l) in lines.iter().enumerate() {
        let Some((bi, exact)) = base_in_line(md, &l.text) else { continue };
        let d = ((l.x + l.w / 2.0 - cx).powi(2) + (l.y + l.h / 2.0 - cy).powi(2)).sqrt();
        if d <= max_dist && header.map_or(true, |hd| d < hd.0) {
            header = Some((d, i, bi, exact));
        }
    }
    let (dist, hi, bi, exact) = header?;
    let hl = &lines[hi];
    let hcx = hl.x + hl.w / 2.0;
    let lh = hl.h.max(8.0);

    // 2) raridade: cor do texto; estrutura como apoio
    let name_above = lines.iter().find(|l| {
        let gap = hl.y - (l.y + l.h);
        gap >= -2.0 && gap <= lh * 1.6 && ((l.x + l.w / 2.0) - hcx).abs() < hl.w.max(l.w) * 0.6
    });
    let color = text_color(raw, w, h, hl).and_then(classify);
    let rarity = match color {
        Some(r @ (Rarity::Unique | Rarity::Magic | Rarity::Rare)) => r,
        _ if !exact => Rarity::Magic,
        Some(Rarity::Normal) => Rarity::Normal,
        _ if name_above.is_some() => Rarity::Rare,
        _ => Rarity::Normal,
    };

    // 3) linhas de mod: abaixo do cabeçalho, na mesma coluna
    let mut body: Vec<&OcrLine> = lines
        .iter()
        .filter(|l| {
            l.y > hl.y + hl.h * 0.8
                && l.y < hl.y + lh * 45.0
                && ((l.x + l.w / 2.0) - hcx).abs() < lh * 18.0
        })
        .collect();
    body.sort_by(|a, b| a.y.total_cmp(&b.y));

    let base = &md.data.bases[bi];
    let mut implicits = base.implicit_keys.clone();
    let mut mods = Vec::new();
    let mut unidentified = false;
    let mut corrupted = false;
    let mut item_level = None;
    let mut quality = 0;
    let mut uses = None;
    for l in body {
        let n = normalize(&l.text);
        if let Some(v) = uses_remaining(&n) {
            uses = Some(v);
            continue;
        }
        if let Some(v) = property_number(&n, &["item level", "ltem level", "item levei"]) {
            item_level = Some(v).filter(|v| (1..=100).contains(v));
            continue;
        }
        if let Some(v) = property_number(&n, &["quality"]) {
            quality = v.min(30);
            continue;
        }
        if n == "unidentified" {
            unidentified = true;
            continue;
        }
        if n == "corrupted" {
            corrupted = true;
            continue;
        }
        let key = line_key(&l.text);
        if let Some(p) = implicits.iter().position(|k| *k == key) {
            implicits.remove(p);
            continue;
        }
        if let Some(hit) = match_mod(md, bi, &l.text) {
            mods.push(hit);
        }
    }

    Some(ItemInfo {
        base: base.name.clone(),
        class: base.class.clone(),
        rarity,
        name: if rarity == Rarity::Rare { name_above.map(|l| l.text.clone()) } else { None },
        mods,
        unidentified,
        corrupted,
        item_level,
        quality,
        uses,
        dist,
    })
}

/// "10 uses remaining" / "1 use remaining" (texto normalizado)
fn uses_remaining(norm: &str) -> Option<u32> {
    let rest = norm.strip_suffix("uses remaining").or_else(|| norm.strip_suffix("use remaining"))?;
    let digits: String = rest
        .trim()
        .chars()
        .map(|c| match c {
            'o' => '0',
            'l' | 'i' => '1',
            c => c,
        })
        .collect();
    digits.parse().ok().filter(|v| (1..=100).contains(v))
}

/// "item level 82" -> 82 (texto já normalizado; o OCR troca o por 0 e l/i por 1 nos números)
fn property_number(norm: &str, prefixes: &[&str]) -> Option<u32> {
    let rest = prefixes.iter().find_map(|p| norm.strip_prefix(p))?;
    let word = rest.split_whitespace().next()?;
    let digits: String = word
        .chars()
        .map(|c| match c {
            'o' => '0',
            'l' | 'i' => '1',
            c => c,
        })
        .collect();
    digits.parse().ok()
}
