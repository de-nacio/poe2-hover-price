//! Ritual: na janela "Favours" os itens aparecem só como ícones, sem nome. Quando a janela está
//! aberta, a grade é lida e cada ícone é comparado com os do poe.ninja (únicos, omens, moedas…):
//! os reconhecidos ganham o preço preso em cima, sem passar o mouse. Os outros (raros, bases)
//! ganham preço ao passar o mouse. O mais valioso ganha destaque; ao fechar a janela, somem.

use crate::icons::{area_resize, Icon, S};
use crate::matcher::{levenshtein, OcrLine};
use crate::prices::normalize;
use windows::Win32::Foundation::RECT;

/// Faixa da tela onde fica o título "FAVOURS" e o "1.470 TRIBUTE" (centro, em cima).
pub fn title_rect(m: RECT) -> (i32, i32, i32, i32) {
    let (mw, mh) = (m.right - m.left, m.bottom - m.top);
    (m.left + mw * 22 / 100, m.top + mh * 4 / 100, mw * 56 / 100, mh * 28 / 100)
}

fn near(word: &str, target: &str, max: usize) -> bool {
    let a: Vec<char> = word.chars().collect();
    let b: Vec<char> = target.chars().collect();
    a.len().abs_diff(b.len()) <= max && levenshtein(&a, &b, max) <= max
}

/// A janela de favores está aberta? Procura "Favours" (o título) ou "Tribute" junto de um número.
#[cfg(test)]
pub fn favours_open(lines: &[OcrLine]) -> bool {
    lines.iter().any(|l| {
        let n = normalize(&l.text);
        let words: Vec<&str> = n.split(' ').filter(|w| !w.is_empty()).collect();
        let title = words.iter().any(|w| near(w, "favours", 2) || near(w, "favors", 1));
        let tribute = words.iter().any(|w| near(w, "tribute", 2)) && words.iter().any(|w| w.chars().any(|c| c.is_ascii_digit()));
        title || tribute
    })
}

/// Onde está o texto do topo da janela (coordenadas da tela): centro x, centro y e se é o
/// título "FAVOURS" (true) ou a linha "1.470 TRIBUTE" (false).
pub fn anchor(lines: &[OcrLine], ox: f32, oy: f32) -> Option<(f32, f32, bool)> {
    let mut tribute = None;
    for l in lines {
        let n = normalize(&l.text);
        let words: Vec<&str> = n.split(' ').filter(|w| !w.is_empty()).collect();
        let (cx, cy) = (ox + l.x + l.w / 2.0, oy + l.y + l.h / 2.0);
        if words.iter().any(|w| near(w, "favours", 2) || near(w, "favors", 1)) {
            return Some((cx, cy, true));
        }
        if words.iter().any(|w| near(w, "tribute", 2)) && words.iter().any(|w| w.chars().any(|c| c.is_ascii_digit())) {
            tribute = Some((cx, cy, false));
        }
    }
    tribute
}

/// A grade de favores tem sempre 12 x 10 casas.
pub const COLS: usize = 12;
pub const ROWS: usize = 10;
/// Do centro do título até o topo da grade, em casas (medido num print 1440p).
const TITLE_TO_GRID: f32 = 2.14;
const TRIBUTE_TO_GRID: f32 = 0.72;

/// Pedaço da tela capturado (BGRA), com a posição dele na tela.
pub struct Img<'a> {
    pub px: &'a [u8],
    pub w: usize,
    pub h: usize,
    pub ox: i32,
    pub oy: i32,
}

impl Img<'_> {
    fn gray(&self, x: usize, y: usize) -> f32 {
        let i = (y * self.w + x) * 4;
        self.px[i] as f32 + self.px[i + 1] as f32 + self.px[i + 2] as f32
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Grid {
    /// canto de cima à esquerda, na tela
    pub x0: f32,
    pub y0: f32,
    pub cell: f32,
}

impl Grid {
    pub fn cell_at(&self, x: i32, y: i32) -> Option<(usize, usize)> {
        let c = ((x as f32 - self.x0) / self.cell).floor();
        let r = ((y as f32 - self.y0) / self.cell).floor();
        (c >= 0.0 && r >= 0.0 && (c as usize) < COLS && (r as usize) < ROWS).then(|| (c as usize, r as usize))
    }
    pub fn center(&self, c: usize, r: usize, w: usize, h: usize) -> (i32, i32) {
        (
            (self.x0 + (c as f32 + w as f32 / 2.0) * self.cell) as i32,
            (self.y0 + (r as f32 + h as f32 / 2.0) * self.cell) as i32,
        )
    }
    /// retângulo de casas, em coordenadas da imagem
    fn rect(&self, img: &Img, c: usize, r: usize, w: usize, h: usize) -> (f32, f32, f32, f32) {
        let x = self.x0 - img.ox as f32 + c as f32 * self.cell;
        let y = self.y0 - img.oy as f32 + r as f32 * self.cell;
        (x, y, x + w as f32 * self.cell, y + h as f32 * self.cell)
    }
}

/// Área da tela a capturar para ler a grade, a partir do texto do topo.
pub fn grid_capture_rect(anchor: (f32, f32, bool), m: RECT) -> (i32, i32, i32, i32) {
    let mh = (m.bottom - m.top) as f32;
    let x0 = ((anchor.0 - mh * 0.42) as i32).max(m.left);
    let x1 = ((anchor.0 + mh * 0.42) as i32).min(m.right);
    let y0 = (anchor.1 as i32).max(m.top);
    let y1 = ((anchor.1 + mh * 0.75) as i32).min(m.bottom);
    (x0, y0, (x1 - x0).max(0), (y1 - y0).max(0))
}

fn autocorr(p: &[f32], lag: usize) -> f32 {
    let mean = p.iter().sum::<f32>() / p.len().max(1) as f32;
    let n = p.len().saturating_sub(lag);
    if n == 0 {
        return 0.0;
    }
    (0..n).map(|i| (p[i] - mean) * (p[i + lag] - mean)).sum::<f32>() / n as f32
}

/// Valor do perfil perto de uma posição fracionária (o maior em ±1 px).
fn peak(p: &[f32], x: f32) -> f32 {
    let i = x.round() as i64;
    (i - 1..=i + 1).filter(|&j| j >= 0 && (j as usize) < p.len()).map(|j| p[j as usize]).fold(0.0, f32::max)
}

/// Acha a grade: o tamanho da casa vem da repetição das linhas da grade; a posição, do texto do
/// topo (a grade fica centrada embaixo dele), ajustada nas linhas.
pub fn find_grid(img: &Img, anchor: (f32, f32, bool), screen_h: f32) -> Option<Grid> {
    if img.w < 50 || img.h < 50 {
        return None;
    }
    // perfis de borda: diferença entre pixels vizinhos, média por coluna e por linha
    let (ya, yb) = (img.h / 6, img.h * 9 / 10);
    let (xa, xb) = (img.w / 8, img.w * 7 / 8);
    let mut colp = vec![0f32; img.w];
    for y in (ya..yb).step_by(2) {
        for x in 0..img.w - 1 {
            colp[x] += (img.gray(x + 1, y) - img.gray(x, y)).abs();
        }
    }
    let mut rowp = vec![0f32; img.h];
    for y in 0..img.h - 1 {
        for x in (xa..xb).step_by(2) {
            rowp[y] += (img.gray(x, y + 1) - img.gray(x, y)).abs();
        }
    }
    let lo = (screen_h * 0.025) as usize;
    let hi = ((screen_h * 0.09) as usize).min(img.w / 4).min(img.h / 4);
    if lo < 8 || hi <= lo {
        return None;
    }
    let ac = |l: usize| autocorr(&colp[xa..xb], l) + autocorr(&rowp[ya..yb], l);
    let mut best = (lo..=hi).max_by(|&a, &b| ac(a).total_cmp(&ac(b)))?;
    // um múltiplo da casa às vezes ganha: prefere a metade se ela também repete bem
    let half = best / 2;
    if half >= lo && (half.saturating_sub(1)..=half + 1).any(|l| l >= lo && ac(l) >= 0.7 * ac(best)) {
        best = (half.saturating_sub(1).max(lo)..=half + 1).max_by(|&a, &b| ac(a).total_cmp(&ac(b)))?;
    }
    // ajuste fino: tamanho com décimos de pixel e posição das linhas
    let (ax, ay) = (anchor.0 - img.ox as f32, anchor.1 - img.oy as f32);
    let to_grid = if anchor.2 { TITLE_TO_GRID } else { TRIBUTE_TO_GRID };
    let mut top = (f32::MIN, 0.0, 0.0, 0.0);
    let mut p = best as f32 - 1.5;
    while p <= best as f32 + 1.5 {
        let (hx, hy) = (ax - p * COLS as f32 / 2.0, ay + p * to_grid);
        let comb = |prof: &[f32], start: f32, n: usize| (0..=n).map(|k| peak(prof, start + k as f32 * p)).sum::<f32>();
        let fit = |prof: &[f32], hint: f32, n: usize| {
            let mut b = (f32::MIN, hint);
            let mut s = hint - p / 2.0;
            while s <= hint + p / 2.0 {
                let v = comb(prof, s, n);
                if v > b.0 {
                    b = (v, s);
                }
                s += 0.5;
            }
            b
        };
        let (sx, x0) = fit(&colp, hx, COLS);
        let (sy, y0) = fit(&rowp, hy, ROWS);
        let score = sx / (COLS + 1) as f32 + sy / (ROWS + 1) as f32;
        if score > top.0 {
            top = (score, x0, y0, p);
        }
        p += 0.1;
    }
    let (_, x0, y0, cell) = top;
    let base = Grid { x0: x0 + 0.5 + img.ox as f32, y0: y0 + 0.5 + img.oy as f32, cell };
    // o texto do topo nem sempre está no centro (o "TRIBUTE" tem um ícone do lado): a grade
    // certa pode estar uma casa para o lado. Fica com a que tem menos casas fora do padrão.
    let mut pick: Option<(usize, Grid)> = None;
    for dy in [0.0, -1.0, 1.0] {
        for dx in [0.0, -1.0, 1.0] {
            let g = Grid { x0: base.x0 + dx * cell, y0: base.y0 + dy * cell, ..base };
            let (rx0, ry0, _, _) = g.rect(img, 0, 0, 1, 1);
            let (_, _, rx1, ry1) = g.rect(img, COLS - 1, ROWS - 1, 1, 1);
            if rx0 < 0.0 || ry0 < 0.0 || rx1 > img.w as f32 || ry1 > img.h as f32 {
                continue;
            }
            let (_, weird) = cells(img, &g);
            if pick.map_or(true, |(w, _)| weird < w) {
                pick = Some((weird, g));
            }
        }
    }
    pick.filter(|(w, _)| *w <= COLS * ROWS / 8).map(|(_, g)| g)
}

/// Estado de cada casa: true = tem item (fundo azul-escuro). None se não parece a grade.
pub fn occupancy(img: &Img, g: &Grid) -> Option<Vec<bool>> {
    let (occ, weird) = cells(img, g);
    (weird <= COLS * ROWS / 8).then_some(occ)
}

/// (casas com item, quantas casas não parecem nem vazias nem com item)
fn cells(img: &Img, g: &Grid) -> (Vec<bool>, usize) {
    let mut occ = Vec::with_capacity(COLS * ROWS);
    let mut weird = 0;
    for r in 0..ROWS {
        for c in 0..COLS {
            let (x0, y0, x1, y1) = g.rect(img, c, r, 1, 1);
            let m = 3.0;
            let (mut navy, mut dark, mut n) = (0, 0, 0);
            for y in (y0 + m) as usize..(y1 - m) as usize {
                for x in (x0 + m) as usize..(x1 - m) as usize {
                    let i = (y * img.w + x) * 4;
                    let (b, gg, rr) = (img.px[i] as i32, img.px[i + 1] as i32, img.px[i + 2] as i32);
                    if b > rr + 14 && rr < 45 && b < 90 {
                        navy += 1;
                    }
                    if rr + gg + b < 120 {
                        dark += 1;
                    }
                    n += 1;
                }
            }
            let n = n.max(1) as f32;
            let full = navy as f32 / n > 0.08;
            // casa vazia é escura; casa com item tem azul nas bordas
            if !full && (dark as f32 / n) < 0.6 {
                weird += 1;
            }
            occ.push(full);
        }
    }
    (occ, weird)
}

#[derive(Clone, Debug)]
pub struct Found {
    pub name: String,
    pub c: usize,
    pub r: usize,
    pub w: usize,
    pub h: usize,
    /// diferença média de cor (0 = idêntico)
    pub score: f32,
}

/// Aceita o melhor ícone quando ele é bem parecido e ganha do segundo colocado com folga; quanto
/// menos parecido, mais folga precisa (pedaços de itens sem preço, como raros, ficam de fora).
pub fn accept(diff: f32, second: f32) -> bool {
    let margin = second - diff;
    (diff <= 12.0 && margin >= 1.5) || (diff <= 16.0 && margin >= 2.5) || (diff <= 19.0 && margin >= 4.0)
}

/// Igual a `accept`, mas itens de 2+ casas (equipamentos únicos) precisam bater quase
/// perfeito: um pedaço de 1x3 cortando dois itens raros diferentes pode parecer a arte de um
/// único caro (ex.: capacete + armadura lidos como Belmund's Bane a 5 div). Únicos de verdade
/// ficam abaixo de ~9; os falsos ficam acima de 16.
pub fn accept_item(diff: f32, second: f32, w: usize, h: usize) -> bool {
    if w * h > 1 {
        diff <= 12.0 && second - diff >= 1.5
    } else {
        accept(diff, second)
    }
}

pub fn diff(region: &[u8], icon: &Icon) -> Option<f32> {
    let (w, h) = (icon.w as usize * S, icon.h as usize * S);
    let small = icon.w == 1 && icon.h == 1;
    let (mut sum, mut n) = (0u32, 0u32);
    for y in 0..h {
        for x in 0..w {
            // número da pilha no canto de cima à esquerda
            if small && y < S * 4 / 10 && x < S * 3 / 10 {
                continue;
            }
            let i = (y * w + x) * 4;
            if icon.px[i + 3] < 128 {
                continue;
            }
            for k in 0..3 {
                sum += (region[i + k] as i32 - icon.px[i + k] as i32).unsigned_abs();
            }
            n += 3;
        }
    }
    (n as usize >= w * h * 3 / 10).then(|| sum as f32 / n as f32)
}

/// Reconhece os itens da grade pelos ícones.
pub fn match_items(img: &Img, g: &Grid, occ: &[bool], icons: &[Icon]) -> Vec<Found> {
    use std::collections::HashMap;
    let all_occ = |c: usize, r: usize, w: usize, h: usize| (r..r + h).all(|y| (c..c + w).all(|x| occ[y * COLS + x]));
    // por posição+tamanho: (melhor diferença, ícone, segunda melhor de outro nome)
    let mut best: HashMap<(usize, usize, usize, usize), (f32, usize, f32)> = HashMap::new();
    let mut regions: HashMap<(usize, usize, usize, usize), Vec<u8>> = HashMap::new();
    for (idx, ic) in icons.iter().enumerate() {
        let (w, h) = (ic.w as usize, ic.h as usize);
        if w > COLS || h > ROWS {
            continue;
        }
        for r in 0..=ROWS - h {
            for c in 0..=COLS - w {
                if !all_occ(c, r, w, h) {
                    continue;
                }
                let key = (c, r, w, h);
                let region = regions
                    .entry(key)
                    .or_insert_with(|| area_resize(img.px, img.w, g.rect(img, c, r, w, h), w * S, h * S, true));
                let Some(d) = diff(region, ic) else { continue };
                let e = best.entry(key).or_insert((f32::MAX, usize::MAX, f32::MAX));
                if d < e.0 {
                    if e.1 != usize::MAX && icons[e.1].name != ic.name {
                        e.2 = e.0;
                    }
                    *e = (d, idx, e.2);
                } else if d < e.2 && icons[e.1].name != ic.name {
                    e.2 = d;
                }
            }
        }
    }
    let mut cands: Vec<_> = best.into_iter().collect();
    cands.sort_by(|a, b| a.1 .0.total_cmp(&b.1 .0));
    let mut used = vec![false; COLS * ROWS];
    let mut out = Vec::new();
    for ((c, r, w, h), (d, idx, second)) in cands {
        if !accept_item(d, second, w, h) {
            if std::env::var_os("POE2_RITUAL_DEBUG").is_some() && d <= 30.0 {
                eprintln!("  recusado ({c},{r}) {w}x{h}: {} {d:.1}, 2º {second:.1}", icons[idx].name);
            }
            continue;
        }
        if (r..r + h).any(|y| (c..c + w).any(|x| used[y * COLS + x])) {
            continue;
        }
        for y in r..r + h {
            for x in c..c + w {
                used[y * COLS + x] = true;
            }
        }
        out.push(Found { name: icons[idx].name.clone(), c, r, w, h, score: d });
    }
    out
}

#[derive(Clone, Debug)]
pub struct Pin {
    pub name: String,
    /// valor total (moeda primária da liga)
    pub value: f64,
    pub x: i32,
    pub y: i32,
    /// veio do reconhecimento de ícones (e não do mouse)
    pub auto: bool,
}

#[derive(Default)]
pub struct Pins {
    pub items: Vec<Pin>,
}

impl Pins {
    /// Prende o preço de um item no ponto onde o mouse estava. `cell` = tamanho aproximado de
    /// uma casa da grade em pixels (para saber se é o mesmo lugar).
    ///
    /// - mesmo nome perto (outra parte do mesmo item grande): só atualiza o valor;
    /// - outro nome na mesma casa (depois de um reroll): substitui.
    pub fn add(&mut self, name: &str, value: f64, x: i32, y: i32, cell: i32) {
        let d = |p: &Pin| ((p.x - x).pow(2) + (p.y - y).pow(2)) as f64;
        let same_item = (cell * 4) as f64;
        if let Some(p) = self.items.iter_mut().find(|p| p.name == name && d(p) <= same_item * same_item) {
            p.value = value;
            return;
        }
        let same_cell = (cell * 6 / 10) as f64;
        self.items.retain(|p| d(p) > same_cell * same_cell);
        self.items.push(Pin { name: name.to_string(), value, x, y, auto: false });
    }

    /// Resultado de uma leitura da grade: troca os preços reconhecidos pelos ícones e tira os do
    /// mouse que ficaram em casas vazias (item pego) ou em cima de um item reconhecido.
    pub fn set_auto(&mut self, g: &Grid, occ: &[bool], found: Vec<(Found, f64)>) {
        let covered = |c: usize, r: usize| found.iter().any(|(f, _)| (f.c..f.c + f.w).contains(&c) && (f.r..f.r + f.h).contains(&r));
        self.items.retain(|p| {
            !p.auto
                && match g.cell_at(p.x, p.y) {
                    Some((c, r)) => occ[r * COLS + c] && !covered(c, r),
                    None => true,
                }
        });
        for (f, value) in found {
            let (x, y) = g.center(f.c, f.r, f.w, f.h);
            self.items.push(Pin { name: f.name, value, x, y, auto: true });
        }
    }

    pub fn clear(&mut self) {
        self.items.clear();
    }

    /// Índice do mais valioso (só faz sentido com 2 ou mais).
    pub fn best(&self) -> Option<usize> {
        if self.items.len() < 2 {
            return None;
        }
        self.items.iter().enumerate().max_by(|a, b| a.1.value.total_cmp(&b.1.value)).map(|(i, _)| i)
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn accept_needs_margin() {
        assert!(accept(5.7, 21.0));
        assert!(accept(15.2, 17.8));
        assert!(!accept(16.8, 17.6)); // pedaço de um cajado parecido com dois únicos
        assert!(!accept(17.8, 20.5));
        assert!(!accept(25.0, 40.0));
    }

    #[test]
    fn big_items_need_close_match() {
        // únicos de verdade num print real
        assert!(accept_item(5.7, 30.0, 2, 2));
        assert!(accept_item(8.5, 20.0, 2, 4));
        // pedaços de raros lidos como únicos caros (Belmund's Bane, Byrnabas)
        assert!(!accept_item(17.3, 21.5, 1, 3));
        assert!(!accept_item(17.4, 22.0, 2, 1));
        // omens e moedas (1 casa) seguem a regra de antes
        assert!(accept_item(15.2, 17.8, 1, 1));
    }

    #[test]
    fn auto_pins_replace_and_clean() {
        let g = Grid { x0: 100.0, y0: 100.0, cell: 50.0 };
        let mut occ = vec![false; COLS * ROWS];
        for (c, r) in [(0, 0), (1, 0), (0, 1), (1, 1), (5, 5)] {
            occ[r * COLS + c] = true;
        }
        let mut pins = Pins::default();
        pins.add("Raro", 1.0, 5 * 50 + 125, 5 * 50 + 125, 50); // item do mouse em (5,5)
        pins.add("Velho", 1.0, 3 * 50 + 125, 125, 50); // casa (3,0), agora vazia
        let f = Found { name: "Legionstride".into(), c: 0, r: 0, w: 2, h: 2, score: 5.0 };
        pins.set_auto(&g, &occ, vec![(f.clone(), 2.0)]);
        let names: Vec<&str> = pins.items.iter().map(|p| p.name.as_str()).collect();
        assert_eq!(names, ["Raro", "Legionstride"]);
        assert_eq!((pins.items[1].x, pins.items[1].y), (150, 150));
        // nova leitura: o automático é trocado, não duplicado
        pins.set_auto(&g, &occ, vec![(f, 2.5)]);
        assert_eq!(pins.items.len(), 2);
        assert_eq!(pins.items[1].value, 2.5);
    }

    use super::*;

    fn l(t: &str) -> OcrLine {
        OcrLine { text: t.into(), x: 0.0, y: 0.0, w: 100.0, h: 20.0 }
    }

    #[test]
    fn detects_window() {
        assert!(favours_open(&[l("FAVOURS")]));
        assert!(favours_open(&[l("Fav0urs")]));
        assert!(favours_open(&[l("1.470 TRIBUTE")]));
        assert!(!favours_open(&[l("Tribute to the King")]));
        assert!(!favours_open(&[l("Runeshape Combinations"), l("1x Divine Orb")]));
    }

    #[test]
    fn pins_merge_and_replace() {
        let mut p = Pins::default();
        p.add("Staff", 1.0, 100, 100, 70);
        // mesmo item grande, outra parte dele
        p.add("Staff", 1.2, 100, 300, 70);
        assert_eq!(p.items.len(), 1);
        assert_eq!(p.items[0].value, 1.2);
        p.add("Boots", 5.0, 400, 100, 70);
        p.add("Orb", 0.5, 600, 100, 70);
        assert_eq!(p.best(), Some(1));
        // reroll: outro item na mesma casa substitui
        p.add("Omen", 9.0, 405, 102, 70);
        assert_eq!(p.items.len(), 3);
        assert!(p.items.iter().all(|i| i.name != "Boots"));
        assert_eq!(p.items[p.best().unwrap()].name, "Omen");
        // dois itens iguais em casas distantes continuam separados
        p.add("Orb", 0.5, 1200, 900, 70);
        assert_eq!(p.items.iter().filter(|i| i.name == "Orb").count(), 2);
    }
}
