//! OCR nativo do Windows (Windows.Media.Ocr): sem Tesseract, sem dependências extras.

use crate::matcher::OcrLine;
use windows::core::HSTRING;
use windows::Globalization::Language;
use windows::Graphics::Imaging::{BitmapAlphaMode, BitmapPixelFormat, SoftwareBitmap};
use windows::Media::Ocr::OcrEngine;
use windows::Graphics::Imaging::BitmapDecoder;
use windows::Storage::Streams::{Buffer, DataReader, DataWriter};
use windows::Storage::{FileAccessMode, StorageFile};

pub struct Ocr {
    engine: OcrEngine,
    pub lang: String,
}

impl Ocr {
    pub fn new(preferred: &str) -> Result<Self, String> {
        if let Ok(lang) = Language::CreateLanguage(&HSTRING::from(preferred)) {
            if OcrEngine::IsLanguageSupported(&lang).unwrap_or(false) {
                if let Ok(engine) = OcrEngine::TryCreateFromLanguage(&lang) {
                    return Ok(Self { engine, lang: preferred.to_string() });
                }
            }
        }
        let engine = OcrEngine::TryCreateFromUserProfileLanguages()
            .map_err(|e| format!("nenhum idioma de OCR instalado no Windows: {e}"))?;
        let lang = engine
            .RecognizerLanguage()
            .and_then(|l| l.LanguageTag())
            .map(|s| s.to_string())
            .unwrap_or_else(|_| "?".into());
        eprintln!(
            "[ocr] pacote OCR '{preferred}' não instalado; usando '{lang}'. \
             Para melhor leitura instale o OCR em inglês (veja README)."
        );
        Ok(Self { engine, lang })
    }

    /// `bgra` em linhas de cima para baixo. Coordenadas devolvidas no espaço da imagem.
    pub fn recognize(&self, bgra: &[u8], w: i32, h: i32) -> windows::core::Result<Vec<OcrLine>> {
        let writer = DataWriter::new()?;
        writer.WriteBytes(bgra)?;
        let buffer = writer.DetachBuffer()?;
        let bitmap = SoftwareBitmap::CreateCopyWithAlphaFromBuffer(
            &buffer,
            BitmapPixelFormat::Bgra8,
            w,
            h,
            BitmapAlphaMode::Premultiplied,
        )?;
        let result = self.engine.RecognizeAsync(&bitmap)?.get()?;
        let mut out = Vec::new();
        for line in result.Lines()? {
            let text = line.Text()?.to_string();
            let (mut x0, mut y0, mut x1, mut y1) = (f32::MAX, f32::MAX, f32::MIN, f32::MIN);
            for word in line.Words()? {
                let r = word.BoundingRect()?;
                x0 = x0.min(r.X);
                y0 = y0.min(r.Y);
                x1 = x1.max(r.X + r.Width);
                y1 = y1.max(r.Y + r.Height);
            }
            if x0 <= x1 {
                out.push(OcrLine { text, x: x0, y: y0, w: x1 - x0, h: y1 - y0 });
            }
        }
        Ok(out)
    }

    pub fn max_dimension() -> u32 {
        OcrEngine::MaxImageDimension().unwrap_or(2600)
    }
}

/// Texto claro em fundo escuro -> texto escuro em fundo claro, em cinza.
/// Usa o maior canal para não perder nomes coloridos (únicos laranja, mágicos azuis).
pub fn preprocess(buf: &mut [u8]) {
    for px in buf.chunks_exact_mut(4) {
        let m = px[0].max(px[1]).max(px[2]);
        let v = 255 - m;
        px[0] = v;
        px[1] = v;
        px[2] = v;
        px[3] = 255;
    }
}

/// Ampliação bilinear simples (ajuda o OCR em resoluções baixas).
pub fn upscale(src: &[u8], w: i32, h: i32, s: f32) -> (Vec<u8>, i32, i32) {
    let nw = ((w as f32) * s).round() as i32;
    let nh = ((h as f32) * s).round() as i32;
    let mut out = vec![0u8; (nw * nh * 4) as usize];
    for y in 0..nh {
        let fy = ((y as f32 + 0.5) / s - 0.5).clamp(0.0, (h - 1) as f32);
        let y0 = fy.floor() as i32;
        let y1 = (y0 + 1).min(h - 1);
        let ty = fy - y0 as f32;
        for x in 0..nw {
            let fx = ((x as f32 + 0.5) / s - 0.5).clamp(0.0, (w - 1) as f32);
            let x0 = fx.floor() as i32;
            let x1 = (x0 + 1).min(w - 1);
            let tx = fx - x0 as f32;
            let o = ((y * nw + x) * 4) as usize;
            for c in 0..4 {
                let p = |xx: i32, yy: i32| src[((yy * w + xx) * 4) as usize + c] as f32;
                let top = p(x0, y0) * (1.0 - tx) + p(x1, y0) * tx;
                let bot = p(x0, y1) * (1.0 - tx) + p(x1, y1) * tx;
                out[o + c] = (top * (1.0 - ty) + bot * ty).round() as u8;
            }
        }
    }
    (out, nw, nh)
}

/// Abre PNG/JPG/BMP como BGRA (linhas de cima para baixo).
pub fn load_image(path: &str) -> windows::core::Result<(Vec<u8>, i32, i32)> {
    let abs = std::fs::canonicalize(path)
        .map(|p| p.to_string_lossy().trim_start_matches(r"\\?\").to_string())
        .unwrap_or_else(|_| path.to_string());
    let file = StorageFile::GetFileFromPathAsync(&HSTRING::from(abs))?.get()?;
    let stream = file.OpenAsync(FileAccessMode::Read)?.get()?;
    let decoder = BitmapDecoder::CreateAsync(&stream)?.get()?;
    let bitmap = decoder.GetSoftwareBitmapAsync()?.get()?;
    let bitmap =
        SoftwareBitmap::ConvertWithAlpha(&bitmap, BitmapPixelFormat::Bgra8, BitmapAlphaMode::Premultiplied)?;
    let (w, h) = (bitmap.PixelWidth()?, bitmap.PixelHeight()?);
    let buffer = Buffer::Create((w * h * 4) as u32)?;
    bitmap.CopyToBuffer(&buffer)?;
    let reader = DataReader::FromBuffer(&buffer)?;
    let mut out = vec![0u8; buffer.Length()? as usize];
    reader.ReadBytes(&mut out)?;
    Ok((out, w, h))
}
