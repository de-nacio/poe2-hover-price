//! Duas janelas Win32 mínimas: o rótulo de preço perto do mouse e o painel de histórico.
//! Transparentes ao clique, sempre no topo, nunca roubam foco e ficam fora da captura de tela
//! (assim o OCR não lê o próprio overlay).

use std::sync::{Mutex, Once, OnceLock};
use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::*;

#[derive(Clone)]
pub struct Line {
    pub text: String,
    pub color: u32, // 0x00BBGGRR
    pub big: bool,
    /// >= 0: desenha nessa altura (px a partir do topo do conteúdo) em vez de logo abaixo da anterior
    pub at: i32,
    /// destaque: faixa dourada atrás da linha (o item mais valioso)
    pub hl: bool,
}

impl Line {
    pub fn big(text: impl Into<String>, color: u32) -> Self {
        Self { text: text.into(), color, big: true, at: -1, hl: false }
    }
    pub fn small(text: impl Into<String>, color: u32) -> Self {
        Self { text: text.into(), color, big: false, at: -1, hl: false }
    }
    /// Destaca a linha (faixa dourada, texto escuro).
    pub fn hl(mut self) -> Self {
        self.hl = true;
        self
    }
    pub fn at(mut self, y: i32) -> Self {
        self.at = y.max(0);
        self
    }
}

/// Altura de uma linha de texto pequeno (para alinhar com coisas na tela).
pub fn small_line_height() -> i32 {
    measure(&[Line::small("Ag", 0)]).2.first().map(|(_, h)| *h).unwrap_or(20)
}

pub const GOLD: u32 = 0x003C_C8FF;
pub const GREEN: u32 = 0x0078_DC78;
pub const WHITE: u32 = 0x00EE_EEEE;
pub const GRAY: u32 = 0x00A0_A0A0;
const BG: u32 = 0x0016_1212;
/// faixa de destaque (dourado) e o texto escuro por cima
const HL_BG: u32 = 0x0038_A8E8;
const HL_TEXT: u32 = 0x0010_1010;
const BORDER: u32 = 0x0028_4B5A;
pub const PAD: i32 = 8;
const GAP: i32 = 2;

const LABEL: usize = 0;
const PANEL: usize = 1;
const RUNES: usize = 2;
const ROWS: usize = 3;
/// preços presos nos itens (ritual): janela transparente com várias etiquetas
const PINS: usize = 4;
static CONTENT: [Mutex<Vec<Line>>; 4] =
    [Mutex::new(Vec::new()), Mutex::new(Vec::new()), Mutex::new(Vec::new()), Mutex::new(Vec::new())];
/// etiquetas da janela PINS: retângulo (coordenadas da janela) e texto
static PIN_BOXES: Mutex<Vec<(RECT, Line)>> = Mutex::new(Vec::new());
/// cor que fica transparente na janela PINS
const KEY: u32 = 0x00FF_00FF;
static FONTS: OnceLock<(usize, usize)> = OnceLock::new();
static REGISTER: Once = Once::new();
const CLASS: PCWSTR = w!("poe2_hover_price_overlay");

fn fonts() -> (HFONT, HFONT) {
    let (a, b) = *FONTS.get_or_init(|| unsafe {
        (make_font(-22, 700).0 as usize, make_font(-15, 500).0 as usize)
    });
    (HFONT(a as _), HFONT(b as _))
}

unsafe fn make_font(height: i32, weight: i32) -> HFONT {
    let mut lf = LOGFONTW {
        lfHeight: height,
        lfWeight: weight,
        lfQuality: CLEARTYPE_QUALITY,
        ..Default::default()
    };
    let face: Vec<u16> = "Segoe UI".encode_utf16().collect();
    lf.lfFaceName[..face.len()].copy_from_slice(&face);
    CreateFontIndirectW(&lf)
}

fn utf16(s: &str) -> Vec<u16> {
    let v: Vec<u16> = s.encode_utf16().collect();
    if v.is_empty() {
        vec![b' ' as u16]
    } else {
        v
    }
}

/// Mede (largura, altura) do conteúdo e (topo, altura) de cada linha.
fn measure(lines: &[Line]) -> (i32, i32, Vec<(i32, i32)>) {
    unsafe {
        let hdc = CreateCompatibleDC(None);
        let (big, small) = fonts();
        let mut w = 0;
        let mut hs = Vec::with_capacity(lines.len());
        for l in lines {
            SelectObject(hdc, if l.big { big } else { small });
            let mut r = RECT::default();
            let mut t = utf16(&l.text);
            DrawTextW(hdc, &mut t, &mut r, DT_CALCRECT | DT_SINGLELINE | DT_NOPREFIX);
            w = w.max(r.right - r.left);
            hs.push(r.bottom - r.top);
        }
        let _ = DeleteDC(hdc);
        let mut next = 0;
        let mut bottom = 0;
        let mut out = Vec::with_capacity(hs.len());
        for (l, h) in lines.iter().zip(hs) {
            let top = if l.at >= 0 { l.at } else { next };
            out.push((top, h));
            next = top + h + GAP;
            bottom = bottom.max(top + h);
        }
        (w + PAD * 2, bottom + PAD * 2, out)
    }
}

unsafe fn paint(hwnd: HWND, hdc: HDC, idx: usize) {
    let lines = CONTENT[idx].lock().map(|g| g.clone()).unwrap_or_default();
    let mut rc = RECT::default();
    let _ = GetClientRect(hwnd, &mut rc);
    draw(hdc, &rc, &lines);
}

/// Desenha as linhas numa imagem BGRA (para testes: o overlay não aparece em prints).
pub fn render(lines: &[Line]) -> (Vec<u8>, i32, i32) {
    let (w, h, _) = measure(lines);
    unsafe {
        let dc = CreateCompatibleDC(None);
        let bi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: w,
                biHeight: -h,
                biPlanes: 1,
                biBitCount: 32,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut bits: *mut std::ffi::c_void = std::ptr::null_mut();
        let bmp = CreateDIBSection(dc, &bi, DIB_RGB_COLORS, &mut bits, None, 0).unwrap_or_default();
        let old = SelectObject(dc, bmp);
        draw(dc, &RECT { left: 0, top: 0, right: w, bottom: h }, lines);
        let _ = GdiFlush();
        let out = if bits.is_null() { vec![0; (w * h * 4) as usize] } else { std::slice::from_raw_parts(bits as *const u8, (w * h * 4) as usize).to_vec() };
        SelectObject(dc, old);
        let _ = DeleteObject(bmp);
        let _ = DeleteDC(dc);
        (out, w, h)
    }
}

/// Janela PINS: fundo transparente (cor-chave) e uma etiqueta por item.
unsafe fn paint_pins(hwnd: HWND, hdc: HDC) {
    let mut rc = RECT::default();
    let _ = GetClientRect(hwnd, &mut rc);
    let key = CreateSolidBrush(COLORREF(KEY));
    FillRect(hdc, &rc, key);
    let _ = DeleteObject(key);
    let boxes = PIN_BOXES.lock().map(|g| g.clone()).unwrap_or_default();
    for (r, line) in &boxes {
        let _ = SetViewportOrgEx(hdc, r.left, r.top, None);
        draw(hdc, &RECT { left: 0, top: 0, right: r.right - r.left, bottom: r.bottom - r.top }, std::slice::from_ref(line));
    }
    let _ = SetViewportOrgEx(hdc, 0, 0, None);
}

/// Tamanho de uma etiqueta de uma linha só.
pub fn pin_size(line: &Line) -> (i32, i32) {
    let (w, h, _) = measure(std::slice::from_ref(line));
    (w, h)
}

unsafe fn draw(hdc: HDC, rc: &RECT, lines: &[Line]) {
    let rc = *rc;
    let bg = CreateSolidBrush(COLORREF(BG));
    let border = CreateSolidBrush(COLORREF(BORDER));
    FillRect(hdc, &rc, bg);
    FrameRect(hdc, &rc, border);
    let _ = DeleteObject(bg);
    let _ = DeleteObject(border);

    SetBkMode(hdc, TRANSPARENT);
    let (big, small) = fonts();
    let (_, _, pos) = measure(lines);
    for (l, (top, h)) in lines.iter().zip(pos) {
        SelectObject(hdc, if l.big { big } else { small });
        if l.hl {
            let band = RECT { left: 2, top: PAD + top - 1, right: rc.right - 2, bottom: PAD + top + h + 1 };
            let b = CreateSolidBrush(COLORREF(HL_BG));
            FillRect(hdc, &band, b);
            let _ = DeleteObject(b);
        }
        SetTextColor(hdc, COLORREF(if l.hl { HL_TEXT } else { l.color }));
        let mut r = RECT { left: PAD, top: PAD + top, right: rc.right - PAD, bottom: PAD + top + h };
        let mut t = utf16(&l.text);
        DrawTextW(hdc, &mut t, &mut r, DT_SINGLELINE | DT_NOPREFIX | DT_LEFT);
    }
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_PAINT => {
            let idx = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as usize;
            let mut ps = PAINTSTRUCT::default();
            let hdc = BeginPaint(hwnd, &mut ps);
            if idx == PINS {
                paint_pins(hwnd, hdc);
            } else {
                paint(hwnd, hdc, idx.min(ROWS));
            }
            let _ = EndPaint(hwnd, &ps);
            LRESULT(0)
        }
        WM_MOUSEACTIVATE => LRESULT(MA_NOACTIVATE as isize),
        _ => DefWindowProcW(hwnd, msg, wp, lp),
    }
}

pub struct Overlay {
    label: HWND,
    panel: HWND,
    runes: HWND,
    rows: HWND,
    pins: HWND,
    pub label_visible: bool,
    pub panel_visible: bool,
    pub runes_visible: bool,
    pub rows_visible: bool,
    pub pins_visible: bool,
}

impl Overlay {
    pub fn new() -> windows::core::Result<Self> {
        unsafe {
            let hinst: HINSTANCE = GetModuleHandleW(None)?.into();
            REGISTER.call_once(|| {
                let wc = WNDCLASSW {
                    lpfnWndProc: Some(wndproc),
                    hInstance: hinst,
                    lpszClassName: CLASS,
                    ..Default::default()
                };
                RegisterClassW(&wc);
            });
            let label = Self::create(hinst, LABEL)?;
            let panel = Self::create(hinst, PANEL)?;
            let runes = Self::create(hinst, RUNES)?;
            let rows = Self::create(hinst, ROWS)?;
            let pins = Self::create(hinst, PINS)?;
            SetLayeredWindowAttributes(pins, COLORREF(KEY), 235, LWA_COLORKEY | LWA_ALPHA)?;
            Ok(Self {
                label,
                panel,
                runes,
                rows,
                pins,
                pins_visible: false,
                label_visible: false,
                panel_visible: false,
                runes_visible: false,
                rows_visible: false,
            })
        }
    }

    unsafe fn create(hinst: HINSTANCE, idx: usize) -> windows::core::Result<HWND> {
        let ex = WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE;
        let hwnd = CreateWindowExW(
            ex,
            CLASS,
            w!("poe2-hover-price"),
            WS_POPUP,
            0,
            0,
            10,
            10,
            None,
            None,
            hinst,
            None,
        )?;
        SetLayeredWindowAttributes(hwnd, COLORREF(0), 235, LWA_ALPHA)?;
        // Win10 2004+: a janela não aparece em BitBlt/capturas -> o OCR nunca lê o overlay
        let _ = SetWindowDisplayAffinity(hwnd, WDA_EXCLUDEFROMCAPTURE);
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, idx as isize);
        Ok(hwnd)
    }

    fn place(hwnd: HWND, idx: usize, lines: Vec<Line>, x: i32, y: i32, clamp: bool) {
        let (w, h, _) = measure(&lines);
        if let Ok(mut g) = CONTENT[idx].lock() {
            *g = lines;
        }
        let (mut x, mut y) = (x, y);
        if x < 0 {
            // x negativo = distância da borda direita do monitor principal
            let m = crate::win::monitor_rect(POINT { x: 0, y: 0 });
            x = (m.right + x - w).max(m.left);
        }
        if clamp {
            let m = crate::win::monitor_rect(POINT { x, y });
            if x + w > m.right {
                x = (x - w - 48).max(m.left);
            }
            if y + h > m.bottom {
                y = (m.bottom - h).max(m.top);
            }
        }
        unsafe {
            let _ = SetWindowPos(hwnd, HWND_TOPMOST, x, y, w, h, SWP_NOACTIVATE | SWP_SHOWWINDOW);
            let _ = InvalidateRect(hwnd, None, true);
        }
    }

    pub fn show_label(&mut self, lines: Vec<Line>, x: i32, y: i32) {
        Self::place(self.label, LABEL, lines, x, y, true);
        self.label_visible = true;
    }

    pub fn hide_label(&mut self) {
        if self.label_visible {
            unsafe {
                let _ = ShowWindow(self.label, SW_HIDE);
            }
            self.label_visible = false;
        }
    }

    pub fn set_panel(&mut self, lines: Vec<Line>, x: i32, y: i32) {
        if self.panel_visible {
            Self::place(self.panel, PANEL, lines, x, y, false);
        } else if let Ok(mut g) = CONTENT[PANEL].lock() {
            *g = lines;
        }
    }

    pub fn show_panel(&mut self, x: i32, y: i32) {
        let lines = CONTENT[PANEL].lock().map(|g| g.clone()).unwrap_or_default();
        self.panel_visible = true;
        Self::place(self.panel, PANEL, lines, x, y, false);
    }

    pub fn hide_panel(&mut self) {
        unsafe {
            let _ = ShowWindow(self.panel, SW_HIDE);
        }
        self.panel_visible = false;
    }

    /// Painel de runeshapes: mostra/atualiza.
    pub fn show_runes(&mut self, lines: Vec<Line>, x: i32, y: i32) {
        Self::place(self.runes, RUNES, lines, x, y, false);
        self.runes_visible = true;
    }

    pub fn hide_runes(&mut self) {
        unsafe {
            let _ = ShowWindow(self.runes, SW_HIDE);
        }
        self.runes_visible = false;
    }

    /// Coluna de preços ao lado da janela de runeshapes do jogo. Use `Line::at` para alinhar.
    /// (x, y) = canto do conteúdo; a janela começa PAD px antes.
    pub fn show_rows(&mut self, lines: Vec<Line>, x: i32, y: i32) {
        Self::place(self.rows, ROWS, lines, x, y - PAD, false);
        self.rows_visible = true;
    }

    pub fn hide_rows(&mut self) {
        if self.rows_visible {
            unsafe {
                let _ = ShowWindow(self.rows, SW_HIDE);
            }
            self.rows_visible = false;
        }
    }

    /// Etiquetas presas na tela: (x, y) é o centro de cada uma, em pixels da tela.
    pub fn show_pins(&mut self, pins: Vec<(i32, i32, Line)>) {
        if pins.is_empty() {
            return self.hide_pins();
        }
        let rects: Vec<(RECT, Line)> = pins
            .into_iter()
            .map(|(x, y, l)| {
                let (w, h) = pin_size(&l);
                (RECT { left: x - w / 2, top: y - h / 2, right: x - w / 2 + w, bottom: y - h / 2 + h }, l)
            })
            .collect();
        let left = rects.iter().map(|(r, _)| r.left).min().unwrap_or(0);
        let top = rects.iter().map(|(r, _)| r.top).min().unwrap_or(0);
        let right = rects.iter().map(|(r, _)| r.right).max().unwrap_or(0);
        let bottom = rects.iter().map(|(r, _)| r.bottom).max().unwrap_or(0);
        if let Ok(mut g) = PIN_BOXES.lock() {
            *g = rects
                .into_iter()
                .map(|(r, l)| (RECT { left: r.left - left, top: r.top - top, right: r.right - left, bottom: r.bottom - top }, l))
                .collect();
        }
        unsafe {
            let _ = SetWindowPos(
                self.pins,
                HWND_TOPMOST,
                left,
                top,
                right - left,
                bottom - top,
                SWP_NOACTIVATE | SWP_SHOWWINDOW,
            );
            let _ = InvalidateRect(self.pins, None, true);
        }
        self.pins_visible = true;
    }

    pub fn hide_pins(&mut self) {
        if self.pins_visible {
            unsafe {
                let _ = ShowWindow(self.pins, SW_HIDE);
            }
            self.pins_visible = false;
        }
    }

    /// Processa mensagens pendentes sem bloquear.
    pub fn pump() {
        unsafe {
            let mut msg = MSG::default();
            while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                if crate::ui::dialog_message(&msg) {
                    continue;
                }
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
    }
}
