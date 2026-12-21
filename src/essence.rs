//! Monstros presos por essências. Com o mouse no monstro, o jogo mostra o painel dele no topo
//! da tela: nome, mods, as essências (em azul) e a frase "The monster is imprisoned by powerful
//! Essences." Aqui se acha essa frase, as linhas de essência logo acima dela e o preço de cada uma.

use crate::matcher::{levenshtein, OcrLine};
use crate::prices::{normalize, PriceDb};
use windows::Win32::Foundation::RECT;

/// Uma essência no painel do monstro (posições na tela).
#[derive(Clone, Debug)]
pub struct EssRow {
    pub name: String,
    /// preço no poe.ninja (moeda primária); None = não achou o nome
    pub value: Option<f64>,
    pub y: f32,
    pub h: f32,
    /// fim do texto (o ícone da essência vem logo depois)
    pub right: f32,
}

/// Parte da tela onde fica o painel do monstro: faixa central de cima.
pub fn panel_rect(m: RECT) -> (i32, i32, i32, i32) {
    let (mw, mh) = (m.right - m.left, m.bottom - m.top);
    (m.left + mw * 15 / 100, m.top, mw * 70 / 100, mh * 42 / 100)
}

/// Tem texto azul de essência na imagem (BGRA)? Filtro barato antes do OCR: o nome das
/// essências no painel do monstro é azul-lilás, como o dos itens mágicos.
pub fn has_essence_color(px: &[u8], w: usize, h: usize) -> bool {
    let mut n = 0usize;
    // de 2 em 2 pixels basta
    for y in (0..h).step_by(2) {
        for x in (0..w).step_by(2) {
            let i = (y * w + x) * 4;
            let (b, g, r) = (px[i] as i32, px[i + 1] as i32, px[i + 2] as i32);
            if b >= 190 && (90..=185).contains(&r) && (90..=185).contains(&g) && b > r + 50 && b > g + 50 {
                n += 1;
            }
        }
    }
    // ~uma palavra de texto (contando 1 a cada 4 pixels)
    n * 4 >= h * 2 / 5
}

/// Nome de essência com preço que melhor casa com a linha lida (já normalizada).
fn best_essence<'a>(db: &'a PriceDb, norm: &str) -> Option<&'a str> {
    let keys = db.items.keys().filter(|k| k.contains("essence of"));
    // 1) nome inteiro dentro da linha (o ícone no fim vira lixo no OCR); o mais longo ganha,
    //    para "perfect essence of the body" não virar "essence of the body"
    if let Some(k) = keys.clone().filter(|k| norm.contains(k.as_str())).max_by_key(|k| k.len()) {
        return Some(k.as_str());
    }
    // 2) erro pequeno de OCR: compara com o começo da linha do mesmo tamanho
    let a: Vec<char> = norm.chars().collect();
    keys.filter_map(|k| {
        let b: Vec<char> = k.chars().collect();
        let n = b.len().min(a.len());
        let limit = (b.len() / 8).clamp(1, 3);
        let d = levenshtein(&a[..n], &b, limit);
        (d <= limit && a.len() + 1 >= b.len()).then_some((k.as_str(), d))
    })
    .min_by_key(|&(k, d)| (d, std::cmp::Reverse(k.len())))
    .map(|(k, _)| k)
}

/// Essências do painel. Vazio = não há painel de monstro preso na imagem.
pub fn find(lines: &[OcrLine], db: &PriceDb) -> Vec<EssRow> {
    let Some(anchor) = lines.iter().find(|l| {
        let n = normalize(&l.text);
        n.contains("imprisoned") || n.contains("powerful essences")
    }) else {
        return Vec::new();
    };
    let lh = anchor.h.max(8.0);
    let (ax0, ax1) = (anchor.x - anchor.w * 0.3, anchor.x + anchor.w * 1.3);
    let mut rows: Vec<EssRow> = lines
        .iter()
        .filter(|l| {
            let cx = l.x + l.w / 2.0;
            l.y < anchor.y - lh * 0.5 && l.y > anchor.y - lh * 14.0 && cx > ax0 && cx < ax1
        })
        .filter_map(|l| {
            let n = normalize(&l.text);
            if !n.contains("essence") || n.contains("imprisoned") {
                return None;
            }
            let key = best_essence(db, &n);
            let (name, value) = match key.and_then(|k| db.items.get(k)) {
                Some(e) => (e.name.clone(), Some(e.min)),
                None => (l.text.trim().to_string(), None),
            };
            Some(EssRow { name, value, y: l.y, h: l.h, right: l.x + l.w })
        })
        .collect();
    rows.sort_by(|a, b| a.y.total_cmp(&b.y));
    rows
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::prices::PriceEntry;

    fn line(text: &str, x: f32, y: f32, w: f32) -> OcrLine {
        OcrLine { text: text.into(), x, y, w, h: 20.0 }
    }

    fn db() -> PriceDb {
        let mut db = PriceDb::default();
        for (n, v) in [("Essence of the Body", 0.01), ("Perfect Essence of the Body", 2.5), ("Greater Essence of Ice", 0.2)] {
            db.items.insert(
                normalize(n),
                PriceEntry { name: n.into(), category: "Essences".into(), min: v, max: v, listings: None },
            );
        }
        db
    }

    #[test]
    fn reads_essences_above_the_imprisoned_line() {
        let lines = vec![
            line("PRIMAL SPIRIT", 440.0, 70.0, 190.0),
            line("Cold Resistant", 470.0, 140.0, 125.0),
            line("PERFECT ESSENCE OF THE BODY ae", 355.0, 220.0, 330.0),
            line("Greater Essence of lce", 380.0, 246.0, 250.0),
            line("THE MONSTER IS IMPRISONED BY POWERFUL ESSENCES.", 255.0, 270.0, 565.0),
            // etiqueta de item no chão, longe do painel
            line("Essence of the Body", 40.0, 600.0, 200.0),
        ];
        let rows = find(&lines, &db());
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].name, "Perfect Essence of the Body");
        assert_eq!(rows[0].value, Some(2.5));
        assert_eq!(rows[1].name, "Greater Essence of Ice");
        assert_eq!(find(&lines[..4], &db()).len(), 0, "sem a frase não há painel");
    }
}
