//! Acha, entre as linhas lidas pelo OCR, o nome de item conhecido mais perto do mouse.

use crate::prices::{normalize, PriceDb, PriceEntry};

#[derive(Clone, Debug)]
pub struct OcrLine {
    pub text: String,
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl OcrLine {
    fn center(&self) -> (f32, f32) {
        (self.x + self.w / 2.0, self.y + self.h / 2.0)
    }
}

#[derive(Clone, Debug)]
pub struct Found {
    pub entry: PriceEntry,
    pub stack: Option<u32>,
    pub exact: bool,
    pub ocr_text: String,
    pub dist: f32,
}

const MIN_LEN: usize = 5;

/// Busca um texto no banco: exato, depois trechos de palavras, depois aproximado.
pub fn lookup(db: &PriceDb, text: &str) -> Option<(PriceEntry, bool, usize)> {
    let norm = normalize(text);
    if norm.chars().count() < MIN_LEN {
        return None;
    }
    if let Some(e) = db.items.get(&norm) {
        return Some((e.clone(), true, 0));
    }
    // Linha juntou texto vizinho (ex.: dois tooltips lado a lado): tenta sub-sequências exatas.
    // Só de 2+ palavras: uma palavra solta casa demais ("Verisium" dentro da gema
    // "Powered by Verisium", o único "Opportunity" dentro de "Window of Opportunity").
    let words: Vec<&str> = norm.split(' ').collect();
    if words.len() > 2 {
        let mut best: Option<(&PriceEntry, usize)> = None;
        for i in 0..words.len() {
            for j in (i + 2)..=words.len().min(i + 7) {
                if j - i == words.len() {
                    continue;
                }
                let sub = words[i..j].join(" ");
                if sub.chars().count() < MIN_LEN {
                    continue;
                }
                if let Some(e) = db.items.get(&sub) {
                    if best.map_or(true, |(_, n)| j - i > n) {
                        best = Some((e, j - i));
                    }
                }
            }
        }
        if let Some((e, _)) = best {
            return Some((e.clone(), true, 0));
        }
    }
    // Aproximado (erros de OCR tipo "0rb", "Exa1ted")
    let a: Vec<char> = norm.chars().collect();
    let allowed = match a.len() {
        0..=7 => 1,
        8..=14 => 2,
        _ => 3,
    };
    let mut best: Option<(&PriceEntry, usize)> = None;
    for (key, e) in &db.items {
        let kl = key.chars().count();
        if kl.abs_diff(a.len()) > allowed {
            continue;
        }
        let b: Vec<char> = key.chars().collect();
        let d = levenshtein(&a, &b, allowed);
        if d <= allowed && best.map_or(true, |(_, bd)| d < bd) {
            best = Some((e, d));
        }
    }
    best.map(|(e, d)| (e.clone(), false, d))
}

/// Escolhe o item conhecido mais próximo de (cx, cy) entre as linhas do OCR.
pub fn find(db: &PriceDb, lines: &[OcrLine], cx: f32, cy: f32, max_dist: f32) -> Option<Found> {
    let mut best: Option<(f32, usize, PriceEntry, bool, f32)> = None;
    for (i, line) in lines.iter().enumerate() {
        let Some((entry, exact, d)) = uncut_gem(db, lines, line).or_else(|| lookup(db, &line.text)) else { continue };
        let (lx, ly) = line.center();
        let dist = ((lx - cx).powi(2) + (ly - cy).powi(2)).sqrt();
        if dist > max_dist {
            continue;
        }
        let score = dist + d as f32 * 60.0;
        if best.as_ref().map_or(true, |b| score < b.0) {
            best = Some((score, i, entry, exact, dist));
        }
    }
    let (_, idx, entry, exact, dist) = best?;
    let name_line = &lines[idx];
    Some(Found {
        stack: find_stack(lines, name_line),
        entry,
        exact,
        ocr_text: name_line.text.clone(),
        dist,
    })
}

/// "Uncut Skill Gem" + "Level: 13" logo abaixo -> "Uncut Skill Gem (Level 13)" do poe.ninja.
fn uncut_gem(db: &PriceDb, lines: &[OcrLine], name: &OcrLine) -> Option<(PriceEntry, bool, usize)> {
    let n = normalize(&name.text);
    if !(n.starts_with("uncut ") && n.ends_with(" gem")) {
        return None;
    }
    let (nx, _) = name.center();
    let level = lines
        .iter()
        .filter(|l| {
            let dy = l.y - name.y;
            dy > name.h * 0.5 && dy <= name.h.max(12.0) * 8.0 && (l.center().0 - nx).abs() < 400.0
        })
        .filter_map(|l| crate::gem::level_of(&l.text).map(|v| (l.y, v)))
        .min_by(|a, b| a.0.total_cmp(&b.0))?
        .1;
    lookup(db, &format!("{} (Level {level})", name.text))
}

/// "Stack Size: 12/40" logo abaixo do nome.
fn find_stack(lines: &[OcrLine], name: &OcrLine) -> Option<u32> {
    let (nx, _) = name.center();
    let mut best: Option<(f32, u32)> = None;
    for l in lines {
        let n = normalize(&l.text);
        let Some(rest) = n.strip_prefix("stack size") else { continue };
        let dy = l.y - name.y;
        let (lx, _) = l.center();
        if !(0.0..=450.0).contains(&dy) || (lx - nx).abs() > 350.0 {
            continue;
        }
        // após normalizar "12/40" vira "12 40"; "1,000/5,000" vira "1 000 5 000" — usa o texto original
        let qty = parse_stack(&l.text).or_else(|| rest.split(' ').find_map(|w| w.parse().ok()));
        if let Some(q) = qty {
            if best.map_or(true, |(bd, _)| dy < bd) {
                best = Some((dy, q));
            }
        }
    }
    best.map(|(_, q)| q).filter(|q| *q > 1)
}

fn parse_stack(text: &str) -> Option<u32> {
    let after = text.split(':').nth(1)?;
    let before_slash = after.split('/').next()?;
    let digits: String = before_slash
        .chars()
        .filter(|c| c.is_ascii_digit())
        .collect();
    digits.parse().ok()
}

/// Levenshtein com corte: para cedo se passar de `limit`.
pub fn levenshtein(a: &[char], b: &[char], limit: usize) -> usize {
    let mut prev: Vec<usize> = (0..=b.len()).collect();
    let mut cur = vec![0; b.len() + 1];
    for (i, ca) in a.iter().enumerate() {
        cur[0] = i + 1;
        let mut row_min = cur[0];
        for (j, cb) in b.iter().enumerate() {
            let cost = usize::from(ca != cb);
            cur[j + 1] = (prev[j] + cost).min(prev[j + 1] + 1).min(cur[j] + 1);
            row_min = row_min.min(cur[j + 1]);
        }
        if row_min > limit {
            return limit + 1;
        }
        std::mem::swap(&mut prev, &mut cur);
    }
    prev[b.len()]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::prices::PriceEntry;

    fn db() -> PriceDb {
        let mut db = PriceDb::default();
        for (n, v) in [
            ("Divine Orb", 1.0),
            ("Omen of Light", 11.7),
            ("Exalted Orb", 0.0035),
            ("Uncut Skill Gem (Level 19)", 0.5),
            ("Uncut Skill Gem (Level 20)", 2.0),
        ] {
            db.items.insert(
                normalize(n),
                PriceEntry { name: n.into(), category: "x".into(), min: v, max: v, listings: None },
            );
        }
        db
    }

    #[test]
    fn exact_fuzzy_and_sub() {
        let db = db();
        assert!(lookup(&db, "Divine Orb").unwrap().1);
        let (e, exact, _) = lookup(&db, "Divine 0rb").unwrap();
        assert_eq!(e.name, "Divine Orb");
        assert!(!exact);
        let (e, _, _) = lookup(&db, "Omen of Light Exalted").unwrap();
        assert_eq!(e.name, "Omen of Light");
        assert!(lookup(&db, "Item Level: 80").is_none());
        // palavra solta dentro de outro nome não conta
        let mut db = db;
        db.items.insert(
            normalize("Verisium"),
            PriceEntry { name: "Verisium".into(), category: "Verisium".into(), min: 0.0001, max: 0.0001, listings: None },
        );
        assert!(lookup(&db, "Powered by Verisium").is_none());
        assert!(lookup(&db, "Verisium Manifestations").is_none());
        assert_eq!(lookup(&db, "Verisium").unwrap().0.name, "Verisium");
    }

    #[test]
    fn nearest_and_stack() {
        let db = db();
        let lines = vec![
            OcrLine { text: "Divine Orb".into(), x: 900.0, y: 900.0, w: 100.0, h: 20.0 },
            OcrLine { text: "Exalted Orb".into(), x: 100.0, y: 100.0, w: 100.0, h: 20.0 },
            OcrLine { text: "Stack Size: 7/20".into(), x: 100.0, y: 130.0, w: 120.0, h: 18.0 },
        ];
        let f = find(&db, &lines, 150.0, 200.0, 900.0).unwrap();
        assert_eq!(f.entry.name, "Exalted Orb");
        assert_eq!(f.stack, Some(7));
    }

    #[test]
    fn uncut_gem_uses_level_line() {
        let db = db();
        let lines = vec![
            OcrLine { text: "Uncut Skill Gem".into(), x: 400.0, y: 300.0, w: 150.0, h: 20.0 },
            OcrLine { text: "Level: 20".into(), x: 430.0, y: 330.0, w: 80.0, h: 18.0 },
        ];
        let f = find(&db, &lines, 450.0, 400.0, 900.0).unwrap();
        assert_eq!(f.entry.name, "Uncut Skill Gem (Level 20)");
    }
}
