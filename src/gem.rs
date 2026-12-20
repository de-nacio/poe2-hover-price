//! Gemas lapidadas (habilidade, espírito, suporte): o poe.ninja não tem preço delas no PoE2,
//! então lemos nome + nível + qualidade + corrompida do tooltip e buscamos no trade.
//! Gemas brutas ("Uncut ... Gem") e suportes de linhagem têm preço no poe.ninja (matcher.rs).

use crate::matcher::{levenshtein, OcrLine};
use crate::moddata::ModIndex;
use crate::prices::normalize;

#[derive(Clone, Debug)]
pub struct GemInfo {
    pub name: String,
    /// 0 = sem nível (gema de suporte)
    pub level: u32,
    pub quality: u32,
    pub corrupted: bool,
    /// nome lido sem erro de OCR
    pub exact: bool,
    pub dist: f32,
}

/// Primeiro número de um texto já normalizado, tolerando "2O" e "l9" do OCR.
pub fn first_number(s: &str) -> Option<u32> {
    s.split(' ')
        .filter(|w| w.chars().any(|c| c.is_ascii_digit()))
        .find_map(|w| {
            let fixed: String = w
                .chars()
                .map(|c| match c {
                    'o' => '0',
                    'l' | 'i' => '1',
                    c => c,
                })
                .collect();
            fixed.parse().ok()
        })
}

/// "Level: 20 (Max)" -> 20. "Requires: Level 45" não conta.
pub fn level_of(text: &str) -> Option<u32> {
    let n = normalize(text);
    let rest = n.strip_prefix("level ")?;
    first_number(rest).filter(|l| (1..=40).contains(l))
}

fn quality_of(text: &str) -> Option<u32> {
    let n = normalize(text);
    let rest = n.strip_prefix("quality ")?;
    first_number(rest).filter(|q| *q <= 40)
}

fn center(l: &OcrLine) -> (f32, f32) {
    (l.x + l.w / 2.0, l.y + l.h / 2.0)
}

/// "Powered by Verisium (Level 20)" -> ("powered by verisium", Some(20))
fn split_level(norm: &str) -> (String, Option<u32>) {
    let w: Vec<&str> = norm.split(' ').collect();
    if w.len() > 2 && w[w.len() - 2] == "level" {
        if let Ok(l) = w[w.len() - 1].parse::<u32>() {
            return (w[..w.len() - 2].join(" "), Some(l));
        }
    }
    (norm.to_string(), None)
}

fn gem_name(md: &ModIndex, norm: &str) -> Option<(usize, bool)> {
    if norm.len() < 4 {
        return None;
    }
    if let Some(&i) = md.gem_by_norm.get(norm) {
        return Some((i, true));
    }
    let a: Vec<char> = norm.chars().collect();
    let allowed = match a.len() {
        0..=6 => return None,
        7..=13 => 1,
        _ => 2,
    };
    let mut best: Option<(usize, usize)> = None;
    for (key, &i) in &md.gem_by_norm {
        if key.chars().count().abs_diff(a.len()) > allowed {
            continue;
        }
        let b: Vec<char> = key.chars().collect();
        let d = levenshtein(&a, &b, allowed);
        if d <= allowed && best.map_or(true, |(_, bd)| d < bd) {
            best = Some((i, d));
        }
    }
    best.map(|(i, _)| (i, false))
}

/// Gema mais perto do mouse. Gemas de habilidade têm "Level: N" logo abaixo do nome.
/// Gemas de suporte não têm nível: nesse caso o nome precisa ser lido sem erro.
pub fn analyze(md: &ModIndex, lines: &[OcrLine], cx: f32, cy: f32, max_dist: f32) -> Option<GemInfo> {
    let mut best: Option<GemInfo> = None;
    for name_line in lines {
        let (norm, level_in_name) = split_level(&normalize(&name_line.text));
        let Some((gi, exact)) = gem_name(md, &norm) else { continue };
        let (nx, ny) = center(name_line);
        let dist = ((nx - cx).powi(2) + (ny - cy).powi(2)).sqrt();
        if dist > max_dist || best.as_ref().is_some_and(|b| b.dist <= dist) {
            continue;
        }
        let lh = name_line.h.max(12.0);
        let below = |l: &OcrLine, max_dy: f32| {
            let dy = l.y - name_line.y;
            dy > lh * 0.5 && dy <= max_dy && (center(l).0 - nx).abs() < 500.0
        };
        // o mais perto abaixo do nome (outro tooltip mais embaixo não conta)
        let nearest = |f: &dyn Fn(&str) -> Option<u32>| {
            lines
                .iter()
                .filter(|l| below(l, lh * 10.0))
                .filter_map(|l| f(&l.text).map(|v| (l.y, v)))
                .min_by(|a, b| a.0.total_cmp(&b.0))
                .map(|(_, v)| v)
        };
        let level = match level_in_name.or_else(|| nearest(&level_of)) {
            Some(l) => l,
            None if exact => 0,
            None => continue,
        };
        let quality = nearest(&quality_of).unwrap_or(0);
        let corrupted = lines.iter().any(|l| below(l, lh * 70.0) && normalize(&l.text) == "corrupted");
        best = Some(GemInfo { name: md.data.gems[gi].clone(), level, quality, corrupted, exact, dist });
    }
    best
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::moddata::ModData;

    fn line(text: &str, y: f32) -> OcrLine {
        OcrLine { text: text.into(), x: 500.0, y, w: 160.0, h: 20.0 }
    }

    #[test]
    fn reads_gem_tooltip() {
        let md = ModIndex::new(ModData { gems: vec!["Fireball".into(), "Lightning Arrow".into()], ..Default::default() });
        let lines = vec![
            line("Lightning Arrovv", 100.0),
            line("Attack, Projectile, Lightning", 125.0),
            line("Level: 2O (Max)", 150.0),
            line("Quality: +17%", 175.0),
            line("Requires: Level 65", 200.0),
            line("Corrupted", 600.0),
        ];
        let g = analyze(&md, &lines, 580.0, 300.0, 900.0).unwrap();
        assert_eq!(g.name, "Lightning Arrow");
        assert!(!g.exact);
        assert_eq!((g.level, g.quality, g.corrupted), (20, 17, true));
        // sem "Level:" embaixo não é tooltip de gema
        assert!(analyze(&md, &lines[..2], 580.0, 300.0, 900.0).is_none());
        assert_eq!(level_of("Requires: Level 65"), None);
    }

    #[test]
    fn support_gem_without_level() {
        let md = ModIndex::new(ModData { gems: vec!["Powered by Verisium".into()], ..Default::default() });
        let g = analyze(&md, &[line("Powered by Verisium", 100.0)], 580.0, 150.0, 900.0).unwrap();
        assert_eq!((g.name.as_str(), g.level), ("Powered by Verisium", 0));
        let g = analyze(&md, &[line("Powered by Verisium (Level 20)", 100.0)], 580.0, 150.0, 900.0).unwrap();
        assert_eq!(g.level, 20);
        // nome com erro de OCR e sem nível: arriscado demais
        assert!(analyze(&md, &[line("Powered by Verisiun", 100.0)], 580.0, 150.0, 900.0).is_none());
    }
}
