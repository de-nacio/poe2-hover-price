//! Ícones do poe.ninja, reduzidos a 16 px por casa da grade, para reconhecer itens só pela arte
//! (a janela de favores do ritual mostra os itens sem nome).
//!
//! Os ícones são baixados uma vez, em segundo plano, e guardados em `icons_cache.bin`.

use crate::prices::PriceDb;
use std::collections::HashSet;
use std::io::{Read, Write};
use std::sync::{Arc, RwLock};
use std::time::Duration;

/// Pixels por casa da grade nas miniaturas.
pub const S: usize = 16;
const MAGIC: &[u8; 4] = b"PIC1";

#[derive(Clone)]
pub struct Icon {
    pub url: String,
    pub name: String,
    /// tamanho em casas
    pub w: u8,
    pub h: u8,
    /// RGBA, (w*S) x (h*S), cor sem pré-multiplicar
    pub px: Vec<u8>,
}

#[derive(Default)]
pub struct IconDb {
    pub icons: Vec<Icon>,
}

pub type SharedIcons = Arc<RwLock<Arc<IconDb>>>;

fn cache_path() -> std::path::PathBuf {
    crate::config::app_dir().join("icons_cache.bin")
}

impl IconDb {
    pub fn load() -> IconDb {
        Self::read(&cache_path()).unwrap_or_default()
    }

    fn read(path: &std::path::Path) -> Option<IconDb> {
        let mut data = Vec::new();
        std::fs::File::open(path).ok()?.read_to_end(&mut data).ok()?;
        if data.get(..4)? != MAGIC {
            return None;
        }
        let mut i = 4;
        let mut take = |n: usize| -> Option<&[u8]> {
            let s = data.get(i..i + n)?;
            i += n;
            Some(s)
        };
        let count = u32::from_le_bytes(take(4)?.try_into().ok()?) as usize;
        let mut icons = Vec::with_capacity(count);
        for _ in 0..count {
            let ul = u16::from_le_bytes(take(2)?.try_into().ok()?) as usize;
            let url = String::from_utf8(take(ul)?.to_vec()).ok()?;
            let nl = u16::from_le_bytes(take(2)?.try_into().ok()?) as usize;
            let name = String::from_utf8(take(nl)?.to_vec()).ok()?;
            let wh = take(2)?;
            let (w, h) = (wh[0], wh[1]);
            let px = take(w as usize * h as usize * S * S * 4)?.to_vec();
            icons.push(Icon { url, name, w, h, px });
        }
        Some(IconDb { icons })
    }

    fn save(&self) {
        let mut out = Vec::new();
        out.extend_from_slice(MAGIC);
        out.extend_from_slice(&(self.icons.len() as u32).to_le_bytes());
        for ic in &self.icons {
            out.extend_from_slice(&(ic.url.len() as u16).to_le_bytes());
            out.extend_from_slice(ic.url.as_bytes());
            out.extend_from_slice(&(ic.name.len() as u16).to_le_bytes());
            out.extend_from_slice(ic.name.as_bytes());
            out.extend_from_slice(&[ic.w, ic.h]);
            out.extend_from_slice(&ic.px);
        }
        let tmp = cache_path().with_extension("tmp");
        if std::fs::File::create(&tmp).and_then(|mut f| f.write_all(&out)).is_ok() {
            let _ = std::fs::rename(&tmp, cache_path());
        }
    }
}

/// Média por área de um retângulo (em coordenadas fracionárias) de uma imagem de 4 canais,
/// reduzido para `nw` x `nh`. `bgra` diz a ordem dos canais da origem. Os pixels são pesados
/// pelo alfa; a saída é RGBA sem pré-multiplicar.
pub fn area_resize(
    src: &[u8],
    stride_px: usize,
    rect: (f32, f32, f32, f32),
    nw: usize,
    nh: usize,
    bgra: bool,
) -> Vec<u8> {
    let (x0, y0, x1, y1) = rect;
    let (sx, sy) = ((x1 - x0) / nw as f32, (y1 - y0) / nh as f32);
    let rows = src.len() / 4 / stride_px.max(1);
    let mut out = vec![0u8; nw * nh * 4];
    for oy in 0..nh {
        let ya = (y0 + oy as f32 * sy).floor().max(0.0) as usize;
        let yb = ((y0 + (oy + 1) as f32 * sy).ceil() as usize).clamp(ya + 1, rows.max(ya + 1));
        for ox in 0..nw {
            let xa = (x0 + ox as f32 * sx).floor().max(0.0) as usize;
            let xb = ((x0 + (ox + 1) as f32 * sx).ceil() as usize).clamp(xa + 1, stride_px.max(xa + 1));
            let (mut r, mut g, mut b, mut a, mut n) = (0f32, 0f32, 0f32, 0f32, 0f32);
            for y in ya..yb.min(rows) {
                for x in xa..xb.min(stride_px) {
                    let i = (y * stride_px + x) * 4;
                    // captura de tela: o alfa do GDI não vale nada
                    let al = if bgra { 255.0 } else { src[i + 3] as f32 };
                    let (pr, pb) = if bgra { (src[i + 2], src[i]) } else { (src[i], src[i + 2]) };
                    r += pr as f32 * al;
                    g += src[i + 1] as f32 * al;
                    b += pb as f32 * al;
                    a += al;
                    n += 1.0;
                }
            }
            let o = (oy * nw + ox) * 4;
            if a > 0.0 {
                out[o] = (r / a) as u8;
                out[o + 1] = (g / a) as u8;
                out[o + 2] = (b / a) as u8;
                out[o + 3] = (a / n.max(1.0)) as u8;
            }
        }
    }
    out
}

/// Baixa e reduz um ícone. Ícones do CDN do jogo têm 47 px por casa; os do poe.ninja (moedas,
/// omens etc.) são de 1 casa.
fn build_icon(name: &str, url: &str) -> Result<Icon, String> {
    let resp = ureq::get(url)
        .set("User-Agent", "poe2-hover-price")
        .timeout(Duration::from_secs(20))
        .call()
        .map_err(|e| e.to_string())?;
    let mut bytes = Vec::new();
    resp.into_reader().take(4 << 20).read_to_end(&mut bytes).map_err(|e| e.to_string())?;
    let img = image::load_from_memory(&bytes).map_err(|e| e.to_string())?.to_rgba8();
    let (iw, ih) = (img.width() as usize, img.height() as usize);
    let (w, h) = if url.contains("poecdn.com") {
        (((iw as f32 / 47.0).round() as usize).clamp(1, 2), ((ih as f32 / 47.0).round() as usize).clamp(1, 4))
    } else {
        (1, 1)
    };
    let px = area_resize(img.as_raw(), iw, (0.0, 0.0, iw as f32, ih as f32), w * S, h * S, false);
    Ok(Icon { url: url.to_string(), name: name.to_string(), w: w as u8, h: h as u8, px })
}

/// Baixa os ícones que faltam (em segundo plano). Devolve quantos novos entraram.
pub fn update(db: &PriceDb, icons: &SharedIcons, failed: &mut HashSet<String>) -> usize {
    let have: HashSet<String> = icons.read().unwrap().icons.iter().map(|i| i.url.clone()).collect();
    let mut todo: Vec<(&String, &String)> =
        db.icons.iter().filter(|(_, u)| !have.contains(*u) && !failed.contains(*u)).collect();
    todo.sort();
    if todo.is_empty() {
        return 0;
    }
    let mut new = Vec::new();
    for (i, (name, url)) in todo.iter().enumerate() {
        match build_icon(name, url) {
            Ok(ic) => new.push(ic),
            Err(e) => {
                eprintln!("[ícones] {name}: {e}");
                failed.insert((*url).clone());
            }
        }
        // publica aos poucos, para o ritual já poder usar
        if (i + 1) % 100 == 0 || i + 1 == todo.len() {
            let mut all: Vec<Icon> = icons.read().unwrap().icons.clone();
            all.append(&mut new);
            let db2 = IconDb { icons: all };
            db2.save();
            *icons.write().unwrap() = Arc::new(db2);
        }
    }
    todo.len()
}

pub fn spawn_builder(shared: Arc<RwLock<Arc<PriceDb>>>, icons: SharedIcons) {
    std::thread::spawn(move || {
        let mut failed = HashSet::new();
        let mut seen_at = 0;
        loop {
            let db = shared.read().unwrap().clone();
            if db.fetched_at != seen_at && !db.icons.is_empty() {
                seen_at = db.fetched_at;
                let n = update(&db, &icons, &mut failed);
                if n > 0 {
                    println!("[ícones] {} ícones prontos", icons.read().unwrap().icons.len());
                }
            }
            std::thread::sleep(Duration::from_secs(30));
        }
    });
}
