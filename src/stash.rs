//! Essências no stash (e onde mais aparecerem do lado esquerdo da tela): acha as casas com
//! item (fundo azul-marinho), reconhece a essência pelo ícone do poe.ninja e diz o que fazer:
//! vender, usar Vaal Orb ou vender se o preço estiver bom.

use crate::icons::{area_resize, Icon, S};
use crate::prices::{normalize, PriceDb};
use crate::ritual::{accept, diff};

/// Casa com item, em pixels da imagem (+ ox/oy = tela).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Slot {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}

/// O que fazer com a essência (valores na moeda principal do poe.ninja, por unidade).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Advice {
    /// vermelho: vender (vale bem e nada rende mais)
    Sell,
    /// azul: juntar 3 iguais no Forgemaster e subir de nível (Lesser → normal → Greater, mesmo
    /// tipo); quanto cada uma passa a valer
    Upgrade(f64),
    /// verde: juntar 3 no Forgemaster por uma aleatória do mesmo nível (Greater/Perfect);
    /// quanto cada uma vale em média depois
    Fuse(f64),
}

#[derive(Clone, Debug)]
pub struct Mark {
    /// casa na tela
    pub slot: Slot,
    pub name: String,
    pub value: Option<f64>,
    pub advice: Option<Advice>,
}

/// Parte da tela onde o stash abre (lado esquerdo).
pub fn stash_rect(m: windows::Win32::Foundation::RECT) -> (i32, i32, i32, i32) {
    let (mw, mh) = (m.right - m.left, m.bottom - m.top);
    (m.left, m.top + mh * 4 / 100, mw * 48 / 100, mh * 88 / 100)
}

fn navy(px: &[u8], i: usize) -> bool {
    let (b, g, r) = (px[i] as i32, px[i + 1] as i32, px[i + 2] as i32);
    b > r + 14 && r < 45 && b < 90 && g < 60
}

/// Casas com item: blocos de fundo azul-marinho do tamanho de uma casa (3,5% a 9% da tela).
pub fn find_slots(px: &[u8], w: usize, h: usize, screen_h: f32) -> Vec<Slot> {
    // máscara em blocos de 2x2 (rápido e junta pedaços do fundo cortados pelo ícone)
    let (bw, bh) = (w / 2, h / 2);
    let mut mask = vec![false; bw * bh];
    for by in 0..bh {
        for bx in 0..bw {
            let mut n = 0;
            for (dx, dy) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
                if navy(px, ((by * 2 + dy) * w + bx * 2 + dx) * 4) {
                    n += 1;
                }
            }
            mask[by * bw + bx] = n >= 2;
        }
    }
    let (lo, hi) = (screen_h * 0.035 / 2.0, screen_h * 0.09 / 2.0);
    let mut seen = vec![false; bw * bh];
    let mut out = Vec::new();
    let mut stack = Vec::new();
    for start in 0..bw * bh {
        if !mask[start] || seen[start] {
            continue;
        }
        let (mut x0, mut y0, mut x1, mut y1, mut count) = (usize::MAX, usize::MAX, 0, 0, 0usize);
        seen[start] = true;
        stack.push(start);
        while let Some(p) = stack.pop() {
            let (x, y) = (p % bw, p / bw);
            x0 = x0.min(x);
            y0 = y0.min(y);
            x1 = x1.max(x);
            y1 = y1.max(y);
            count += 1;
            let mut push = |q: usize| {
                if mask[q] && !seen[q] {
                    seen[q] = true;
                    stack.push(q);
                }
            };
            if x > 0 {
                push(p - 1);
            }
            if x + 1 < bw {
                push(p + 1);
            }
            if y > 0 {
                push(p - bw);
            }
            if y + 1 < bh {
                push(p + bw);
            }
        }
        let (cw, ch) = ((x1 - x0 + 1) as f32, (y1 - y0 + 1) as f32);
        // quadrado do tamanho de uma casa, com fundo suficiente (não um risco azul qualquer)
        if cw >= lo && cw <= hi && ch >= lo && ch <= hi && (cw - ch).abs() <= cw.max(ch) * 0.2 && count as f32 >= cw * ch * 0.15 {
            out.push(Slot { x: x0 as i32 * 2, y: y0 as i32 * 2, w: cw as i32 * 2, h: ch as i32 * 2 });
        }
    }
    out
}

/// Casa acesa (tem item): um pouco de fundo azul-marinho e o centro claro. As vazias do stash
/// de essências são escuras (ícone apagado), às vezes com fundo azul também.
fn lit(px: &[u8], w: usize, h: usize, s: &Slot) -> bool {
    if s.x < 0 || s.y < 0 || (s.x + s.w) as usize > w || (s.y + s.h) as usize > h {
        return false;
    }
    let (mut navy_n, mut n) = (0usize, 0usize);
    let (mut bright, mut bn) = (0u64, 0u64);
    let m = s.w / 5;
    for y in s.y..s.y + s.h {
        for x in s.x..s.x + s.w {
            let i = (y as usize * w + x as usize) * 4;
            n += 1;
            if navy(px, i) {
                navy_n += 1;
            }
            if x >= s.x + m && x < s.x + s.w - m && y >= s.y + m && y < s.y + s.h - m {
                bright += px[i].max(px[i + 1]).max(px[i + 2]) as u64;
                bn += 1;
            }
        }
    }
    navy_n * 100 >= n * 3 && bn > 0 && bright / bn >= 70
}

/// Agrupa valores próximos (até `tol`) e devolve a média de cada grupo.
fn clusters(mut v: Vec<i32>, tol: i32) -> Vec<i32> {
    v.sort_unstable();
    let mut out: Vec<(i64, i64)> = Vec::new();
    for x in v {
        match out.last_mut() {
            Some((sum, n)) if (x as i64 - *sum / *n).abs() <= tol as i64 => {
                *sum += x as i64;
                *n += 1;
            }
            _ => out.push((x as i64, 1)),
        }
    }
    out.into_iter().map(|(s, n)| (s / n) as i32).collect()
}

/// Completa a grade: as casas achadas pelo fundo dão o tamanho e o passo; testa as posições
/// vizinhas (o ícone grande das Perfect cobre quase todo o fundo, e casas acesas lado a lado
/// às vezes se juntam numa mancha só).
pub fn grid_slots(px: &[u8], w: usize, h: usize, screen_h: f32) -> Vec<Slot> {
    let found = find_slots(px, w, h, screen_h);
    if found.len() < 2 {
        return found;
    }
    let mut sizes: Vec<i32> = found.iter().map(|s| s.w.max(s.h)).collect();
    sizes.sort_unstable();
    let size = sizes[sizes.len() / 2];
    // passo: menor distância entre casas vizinhas na mesma linha/coluna
    let near = |d: i32| d > size * 9 / 10 && d < size * 16 / 10;
    let mut steps: Vec<i32> = Vec::new();
    for a in &found {
        for b in &found {
            let (dx, dy) = ((b.x - a.x).abs(), (b.y - a.y).abs());
            if dy < size / 3 && near(dx) {
                steps.push(dx);
            }
            if dx < size / 3 && near(dy) {
                steps.push(dy);
            }
        }
    }
    steps.sort_unstable();
    let step = steps.get(steps.len() / 2).copied().unwrap_or(size * 115 / 100);
    let mut xs = clusters(found.iter().map(|s| s.x).collect(), size / 3);
    let mut ys = clusters(found.iter().map(|s| s.y).collect(), size / 3);
    for v in [&mut xs, &mut ys] {
        let base = v.clone();
        for c in base {
            for k in 1..=3 {
                v.push(c - k * step);
                v.push(c + k * step);
            }
        }
        *v = clusters(std::mem::take(v), size / 3);
    }
    let mut out = found.clone();
    for &y in &ys {
        for &x in &xs {
            let s = Slot { x, y, w: size, h: size };
            let taken = out.iter().any(|o| (o.x - x).abs() < size / 2 && (o.y - y).abs() < size / 2);
            if !taken && lit(px, w, h, &s) {
                out.push(s);
            }
        }
    }
    out
}

/// Diferença de cada ícone para a casa, tentando pequenos deslocamentos e escalas (a casa
/// achada pode estar uns pixels fora, e o desenho das Perfect é maior). Menor = mais parecido.
fn scores<'a>(px: &[u8], w: usize, s: &Slot, icons: &[&'a Icon]) -> Vec<(f32, &'a str)> {
    let (cx, cy, size) = (s.x as f32 + s.w as f32 / 2.0, s.y as f32 + s.h as f32 / 2.0, s.w.max(s.h) as f32);
    let mut best: Vec<f32> = vec![f32::MAX; icons.len()];
    for scale in [0.92f32, 1.0, 1.08] {
        let half = size * scale / 2.0;
        for (dx, dy) in [(0.0, 0.0), (-1.0, 0.0), (1.0, 0.0), (0.0, -1.0), (0.0, 1.0)] {
            let (ox, oy) = (dx * size * 0.04, dy * size * 0.04);
            let rect = (cx + ox - half, cy + oy - half, cx + ox + half, cy + oy + half);
            let region = area_resize(px, w, rect, S, S, true);
            for (i, ic) in icons.iter().enumerate() {
                if let Some(d) = diff(&region, ic) {
                    best[i] = best[i].min(d);
                }
            }
        }
    }
    let mut v: Vec<(f32, &str)> =
        icons.iter().zip(best).filter(|(_, d)| *d < f32::MAX).map(|(ic, d)| (d, ic.name.as_str())).collect();
    v.sort_by(|a, b| a.0.total_cmp(&b.0));
    v
}

/// Qual essência está na casa (só ícones de essência 1x1). (nome, diferença)
fn recognize(px: &[u8], w: usize, s: &Slot, icons: &[&Icon]) -> Option<(String, f32)> {
    let scored = scores(px, w, s, icons);
    let (best, name) = *scored.first()?;
    let second = scored.iter().find(|(_, n)| *n != name).map(|s| s.0).unwrap_or(99.0);
    accept(best, second).then(|| (name.to_string(), best))
}

/// Para depurar: as 3 essências mais parecidas com a casa (diferença, nome).
pub fn candidates(px: &[u8], w: usize, s: &Slot, icons: &[Icon]) -> Vec<(f32, String)> {
    let ess: Vec<&Icon> = icons.iter().filter(|i| i.w == 1 && i.h == 1 && i.name.contains("Essence")).collect();
    scores(px, w, s, &ess).into_iter().take(3).map(|(d, n)| (d, n.to_string())).collect()
}

/// Só vale a pena fundir/subir se render pelo menos 25% a mais que vender (tempo, taxa, preço
/// que oscila).
const GAIN: f64 = 1.25;
/// Abaixo disso (em exalted) não compensa listar: sem cor.
const SELL_MIN_EX: f64 = 2.0;

/// Nível e tipo: "greater essence of the body" -> ("greater", "the body").
fn split(n: &str) -> Option<(&str, &str)> {
    let (tier, kind) = n.split_once("essence of ")?;
    Some((tier.trim(), kind.trim()))
}

/// Preço médio de uma essência aleatória do nível (todas as famílias que têm esse nível).
fn tier_mean(tier: &str, price: &dyn Fn(&str) -> Option<f64>, kinds: &[String]) -> Option<f64> {
    let v: Vec<f64> = kinds.iter().filter_map(|k| price(&format!("{tier} essence of {k}"))).collect();
    (v.len() >= 5).then(|| v.iter().sum::<f64>() / v.len() as f64)
}

/// O que fazer, pela conta com os preços atuais:
/// - Forgemaster: 3 Lesser = 1 normal do mesmo tipo; 3 normais = 1 Greater do mesmo tipo;
///   3 Greater = 1 Greater aleatória; 3 Perfect = 1 Perfect aleatória.
/// - escolhe o que deixa cada essência valendo mais; fundir/subir só se render 25% a mais;
/// - senão vende se valer >= 2 ex (corrompidas e especiais só vendem).
pub fn decide(name: &str, price: &dyn Fn(&str) -> Option<f64>, kinds: &[String], ex_rate: f64) -> Option<Advice> {
    let n = normalize(name);
    let own = price(&n)?;
    let sell = (own * ex_rate >= SELL_MIN_EX).then_some(Advice::Sell);
    let Some((tier, kind)) = split(&n) else { return sell };
    if !kinds.iter().any(|k| k == kind) {
        return sell; // corrompida, Abyss, Breach...
    }
    let alt = match tier {
        "lesser" => price(&format!("essence of {kind}")).map(|v| Advice::Upgrade(v / 3.0)),
        "" => price(&format!("greater essence of {kind}")).map(|v| Advice::Upgrade(v / 3.0)),
        "greater" | "perfect" => tier_mean(tier, price, kinds).map(|v| Advice::Fuse(v / 3.0)),
        _ => None,
    };
    match alt {
        Some(a @ (Advice::Upgrade(v) | Advice::Fuse(v))) if v >= own * GAIN && v * ex_rate >= 0.3 => Some(a),
        _ => sell,
    }
}

/// `decide` com os preços do poe.ninja.
pub fn advice(db: &PriceDb, name: &str) -> Option<Advice> {
    let ex = db.rate("exalted")?;
    let price = |k: &str| db.items.get(k).map(|e| e.min).filter(|v| *v > 0.0);
    let kinds: Vec<String> = db
        .items
        .keys()
        .filter_map(|k| k.strip_prefix("greater essence of ").map(str::to_string))
        .collect();
    decide(name, &price, &kinds, ex)
}

/// Lê as essências da imagem (BGRA da tela, canto em ox/oy).
pub fn read(px: &[u8], w: usize, h: usize, ox: i32, oy: i32, screen_h: f32, db: &PriceDb, icons: &[Icon]) -> Vec<Mark> {
    let ess: Vec<&Icon> = icons.iter().filter(|i| i.w == 1 && i.h == 1 && i.name.contains("Essence")).collect();
    if ess.is_empty() {
        return Vec::new();
    }
    grid_slots(px, w, h, screen_h)
        .into_iter()
        .filter_map(|s| {
            let (name, _) = recognize(px, w, &s, &ess)?;
            let value = db.items.get(&normalize(&name)).map(|e| e.min);
            let advice = advice(db, &name);
            Some(Mark { slot: Slot { x: s.x + ox, y: s.y + oy, ..s }, name, value, advice })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn advice_uses_prices_and_forge_rules() {
        // preços em exalted (ex_rate = 1)
        let table: std::collections::HashMap<&str, f64> = [
            ("lesser essence of the body", 1.5),
            ("essence of the body", 11.0),
            ("greater essence of the body", 0.7),
            ("lesser essence of abrasion", 12.0),
            ("essence of abrasion", 27.0),
            ("greater essence of abrasion", 3.4),
            ("greater essence of haste", 15.0),
            ("greater essence of ice", 0.4),
            ("greater essence of ruin", 7.5),
            ("greater essence of opulence", 55.0),
            ("essence of horror", 300.0),
            ("perfect essence of battle", 53.0),
        ]
        .into_iter()
        .collect();
        let price = |k: &str| table.get(k).copied();
        let kinds: Vec<String> = ["the body", "abrasion", "haste", "ice", "ruin", "opulence"].map(String::from).to_vec();
        let d = |n: &str| decide(n, &price, &kinds, 1.0);
        // 3 Lesser Body (4.5) viram 1 Essence of the Body (11): subir
        assert!(matches!(d("Lesser Essence of the Body"), Some(Advice::Upgrade(v)) if (v - 11.0 / 3.0).abs() < 1e-9));
        // Lesser Abrasion vale mais vendida (12 > 27/3)
        assert_eq!(d("Lesser Essence of Abrasion"), Some(Advice::Sell));
        // normal: 3 viram 1 Greater, que vale menos: vender
        assert_eq!(d("Essence of the Body"), Some(Advice::Sell));
        // Greater baratas: fundir 3 por uma aleatória (média 13.6 / 3 = 4.5 cada)
        assert!(matches!(d("Greater Essence of Ice"), Some(Advice::Fuse(_))));
        assert!(matches!(d("Greater Essence of Abrasion"), Some(Advice::Fuse(_))));
        // Greater caras: vender
        assert_eq!(d("Greater Essence of Haste"), Some(Advice::Sell));
        assert_eq!(d("Greater Essence of Ruin"), Some(Advice::Sell));
        // corrompida: vender; sem nível suficiente de dados (Perfect): só o preço manda
        assert_eq!(d("Essence of Horror"), Some(Advice::Sell));
        assert_eq!(d("Perfect Essence of Battle"), Some(Advice::Sell));
        assert_eq!(d("Essence of Nothing"), None);
    }

    #[test]
    fn finds_navy_squares() {
        let (w, h) = (300usize, 200usize);
        let mut px = vec![0u8; w * h * 4];
        // duas casas de 40 px com fundo azul-marinho e um "ícone" claro no meio
        for (sx, sy) in [(20usize, 30usize), (70, 30)] {
            for y in sy..sy + 40 {
                for x in sx..sx + 40 {
                    let i = (y * w + x) * 4;
                    let icon = (sx + 10..sx + 30).contains(&x) && (sy + 8..sy + 32).contains(&y);
                    px[i..i + 3].copy_from_slice(if icon { &[200, 180, 160] } else { &[30, 8, 9] });
                }
            }
        }
        let slots = find_slots(&px, w, h, 700.0);
        assert_eq!(slots.len(), 2, "{slots:?}");
        assert!(slots.iter().all(|s| (38..=42).contains(&s.w)));
    }
}
