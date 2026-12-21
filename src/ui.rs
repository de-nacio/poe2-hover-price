//! Ícone na bandeja (menu) e janela de configurações. Tudo Win32 puro, na thread principal.
//! As janelas só enfileiram comandos (`Cmd`); o loop principal os executa com `take()`.

use crate::config::{self, Config};
use serde_json::{Map, Value};
use std::cell::RefCell;
use std::path::PathBuf;
use std::sync::{Mutex, Once, OnceLock};
use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::HiDpi::{AdjustWindowRectExForDpi, GetDpiForWindow};
use windows::Win32::UI::Input::KeyboardAndMouse::SetFocus;
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::*;

pub enum Cmd {
    OpenSettings,
    TogglePause,
    TogglePanel,
    ClearHistory,
    ToggleRuneshapes,
    RefreshPrices,
    OpenFolder,
    OpenLog,
    Quit,
    /// configuração salva pela janela
    Apply(Config),
    /// o Explorer reiniciou: recolocar o ícone
    ReaddTray,
    /// baixar e instalar a versão nova
    Update,
    /// procurar atualização agora
    CheckUpdate,
}

static CMDS: Mutex<Vec<Cmd>> = Mutex::new(Vec::new());
static MENU: Mutex<MenuState> = Mutex::new(MenuState {
    paused: false,
    panel: false,
    runes: false,
    key_toggle: String::new(),
    key_panel: String::new(),
    key_runes: String::new(),
});
pub static LOG_PATH: OnceLock<PathBuf> = OnceLock::new();
/// texto do item "Atualizar para X" no menu (None = sem atualização)
static UPDATE_MENU: Mutex<Option<String>> = Mutex::new(None);

pub fn set_update_menu(text: Option<String>) {
    if let Ok(mut m) = UPDATE_MENU.lock() {
        *m = text;
    }
}
static TASKBAR_CREATED: OnceLock<u32> = OnceLock::new();
static REGISTER: Once = Once::new();

struct MenuState {
    paused: bool,
    panel: bool,
    runes: bool,
    key_toggle: String,
    key_panel: String,
    key_runes: String,
}

fn push(c: Cmd) {
    if let Ok(mut v) = CMDS.lock() {
        v.push(c);
    }
}

/// Enfileira um comando (como se viesse do menu).
pub fn push_cmd(c: Cmd) {
    push(c);
}

/// Comandos pedidos pelo usuário desde a última chamada.
pub fn take() -> Vec<Cmd> {
    CMDS.lock().map(|mut v| std::mem::take(&mut *v)).unwrap_or_default()
}

/// Estado mostrado no menu da bandeja.
pub fn set_menu_state(paused: bool, panel: bool, runes: bool, cfg: &Config) {
    if let Ok(mut m) = MENU.lock() {
        m.paused = paused;
        m.panel = panel;
        m.runes = runes;
        m.key_toggle = cfg.hotkey_toggle.clone();
        m.key_panel = cfg.hotkey_panel.clone();
        m.key_runes = cfg.hotkey_runeshape.clone();
    }
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

const TRAY_CLASS: PCWSTR = w!("poe2_hover_price_tray");
const SETTINGS_CLASS: PCWSTR = w!("poe2_hover_price_settings");
const WM_TRAY: u32 = WM_APP + 1;

fn register_classes() {
    REGISTER.call_once(|| unsafe {
        let hinst: HINSTANCE = GetModuleHandleW(None).map(Into::into).unwrap_or_default();
        let cursor = LoadCursorW(None, IDC_ARROW).unwrap_or_default();
        let tray = WNDCLASSW {
            lpfnWndProc: Some(tray_proc),
            hInstance: hinst,
            lpszClassName: TRAY_CLASS,
            ..Default::default()
        };
        RegisterClassW(&tray);
        let settings = WNDCLASSW {
            lpfnWndProc: Some(settings_proc),
            hInstance: hinst,
            lpszClassName: SETTINGS_CLASS,
            hCursor: cursor,
            hbrBackground: GetSysColorBrush(COLOR_BTNFACE),
            ..Default::default()
        };
        RegisterClassW(&settings);
        let _ = TASKBAR_CREATED.set(RegisterWindowMessageW(w!("TaskbarCreated")));
    });
}

// ---------------- ícone ----------------

/// Moeda dourada (ativo) ou cinza (pausado), desenhada em código para não precisar de arquivo.
fn make_icon(size: i32, paused: bool) -> HICON {
    let (fill, ring, edge) = if paused {
        ([150u8, 150, 150], [110u8, 110, 110], [60u8, 60, 60])
    } else {
        ([60u8, 200, 255], [30u8, 140, 205], [15u8, 55, 95]) // BGR
    };
    let n = size as usize;
    let mut px = vec![0u8; n * n * 4];
    let c = size as f32 / 2.0;
    let r = size as f32 * 0.47;
    for y in 0..n {
        for x in 0..n {
            let (dx, dy) = (x as f32 + 0.5 - c, y as f32 + 0.5 - c);
            let d = (dx * dx + dy * dy).sqrt();
            let a = (r + 0.5 - d).clamp(0.0, 1.0);
            if a <= 0.0 {
                continue;
            }
            let col = if d > r - size as f32 * 0.09 {
                edge
            } else if (d - r * 0.62).abs() < size as f32 * 0.045 {
                ring
            } else {
                fill
            };
            let i = (y * n + x) * 4;
            px[i..i + 3].copy_from_slice(&col);
            px[i + 3] = (a * 255.0) as u8;
        }
    }
    unsafe {
        let bmi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: size,
                biHeight: -size,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut bits: *mut core::ffi::c_void = std::ptr::null_mut();
        let Ok(color) = CreateDIBSection(None, &bmi, DIB_RGB_COLORS, &mut bits, None, 0) else {
            return LoadIconW(None, IDI_APPLICATION).unwrap_or_default();
        };
        std::ptr::copy_nonoverlapping(px.as_ptr(), bits as *mut u8, px.len());
        let mask_bits = vec![0u8; (n.div_ceil(16) * 2) * n];
        let mask = CreateBitmap(size, size, 1, 1, Some(mask_bits.as_ptr() as _));
        let info = ICONINFO { fIcon: TRUE, xHotspot: 0, yHotspot: 0, hbmMask: mask, hbmColor: color };
        let icon = CreateIconIndirect(&info).unwrap_or_default();
        let _ = DeleteObject(color);
        let _ = DeleteObject(mask);
        icon
    }
}

// ---------------- bandeja ----------------

pub struct Tray {
    hwnd: HWND,
    on: HICON,
    off: HICON,
    paused: bool,
}

impl Tray {
    pub fn new() -> windows::core::Result<Self> {
        register_classes();
        unsafe {
            let hinst: HINSTANCE = GetModuleHandleW(None)?.into();
            // janela invisível só para receber os cliques do ícone
            let hwnd = CreateWindowExW(
                WS_EX_TOOLWINDOW,
                TRAY_CLASS,
                w!("poe2-hover-price"),
                WS_POPUP,
                0,
                0,
                0,
                0,
                None,
                None,
                hinst,
                None,
            )?;
            let size = GetSystemMetrics(SM_CXSMICON).max(16);
            let t = Self { hwnd, on: make_icon(size, false), off: make_icon(size, true), paused: false };
            t.add();
            Ok(t)
        }
    }

    pub fn icon(&self) -> HICON {
        self.on
    }

    fn data(&self) -> NOTIFYICONDATAW {
        let mut nid = NOTIFYICONDATAW {
            cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
            hWnd: self.hwnd,
            uID: 1,
            uFlags: NIF_MESSAGE | NIF_ICON | NIF_TIP,
            uCallbackMessage: WM_TRAY,
            hIcon: if self.paused { self.off } else { self.on },
            ..Default::default()
        };
        let tip = format!("poe2-hover-price — {}", if self.paused { "pausado" } else { "ativo" });
        let t: Vec<u16> = tip.encode_utf16().take(nid.szTip.len() - 1).collect();
        nid.szTip[..t.len()].copy_from_slice(&t);
        nid
    }

    pub fn add(&self) {
        unsafe {
            if Shell_NotifyIconW(NIM_ADD, &self.data()).as_bool() {
                println!("[bandeja] ícone adicionado");
            } else {
                eprintln!("[bandeja] o Windows recusou o ícone");
            }
        }
    }

    pub fn set_paused(&mut self, paused: bool) {
        if self.paused != paused {
            self.paused = paused;
            unsafe {
                let _ = Shell_NotifyIconW(NIM_MODIFY, &self.data());
            }
        }
    }

    pub fn remove(&self) {
        unsafe {
            let _ = Shell_NotifyIconW(NIM_DELETE, &self.data());
        }
    }

    /// Notificação do Windows saindo do ícone (clicar nela = Cmd::Update).
    pub fn notify(&self, title: &str, text: &str) {
        let mut nid = self.data();
        nid.uFlags |= NIF_INFO;
        nid.dwInfoFlags = NIIF_INFO;
        let t: Vec<u16> = title.encode_utf16().take(nid.szInfoTitle.len() - 1).collect();
        nid.szInfoTitle[..t.len()].copy_from_slice(&t);
        let b: Vec<u16> = text.encode_utf16().take(nid.szInfo.len() - 1).collect();
        nid.szInfo[..b.len()].copy_from_slice(&b);
        unsafe {
            let _ = Shell_NotifyIconW(NIM_MODIFY, &nid);
        }
    }
}

impl Drop for Tray {
    fn drop(&mut self) {
        self.remove();
    }
}

const M_SETTINGS: usize = 1;
const M_PAUSE: usize = 2;
const M_PANEL: usize = 3;
const M_CLEAR: usize = 4;
const M_REFRESH: usize = 5;
const M_FOLDER: usize = 6;
const M_LOG: usize = 7;
const M_RUNES: usize = 8;
const M_QUIT: usize = 9;
const M_UPDATE: usize = 10;
const M_CHECK_UPDATE: usize = 11;

unsafe fn show_menu(hwnd: HWND) {
    let Ok(menu) = CreatePopupMenu() else { return };
    let (paused, panel, runes, kt, kp, kr) = MENU
        .lock()
        .map(|m| (m.paused, m.panel, m.runes, m.key_toggle.clone(), m.key_panel.clone(), m.key_runes.clone()))
        .unwrap_or_default();
    let item = |id: usize, text: String, checked: bool| {
        let t = wide(&text);
        let flags = if checked { MF_STRING | MF_CHECKED } else { MF_STRING };
        let _ = AppendMenuW(menu, flags, id, PCWSTR(t.as_ptr()));
    };
    let sep = || {
        let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
    };
    item(M_SETTINGS, "Configurações…".into(), false);
    if let Some(u) = UPDATE_MENU.lock().ok().and_then(|m| m.clone()) {
        item(M_UPDATE, u, false);
    }
    sep();
    item(M_PAUSE, format!("Pausado\t{kt}"), paused);
    item(M_PANEL, format!("Painel de histórico\t{kp}"), panel);
    item(M_CLEAR, "Limpar histórico".into(), false);
    item(M_RUNES, format!("Valores dos runeshapes\t{kr}"), runes);
    sep();
    item(M_REFRESH, "Atualizar preços agora".into(), false);
    item(M_FOLDER, "Abrir pasta do programa".into(), false);
    if LOG_PATH.get().is_some() {
        item(M_LOG, "Ver log".into(), false);
    }
    item(M_CHECK_UPDATE, format!("Procurar atualizações (versão {})", env!("CARGO_PKG_VERSION")), false);
    sep();
    item(M_QUIT, "Sair".into(), false);
    let _ = SetMenuDefaultItem(menu, M_SETTINGS as u32, 0);

    let mut pt = POINT::default();
    let _ = GetCursorPos(&mut pt);
    // sem isso o menu não fecha ao clicar fora
    let _ = SetForegroundWindow(hwnd);
    let cmd = TrackPopupMenu(menu, TPM_RETURNCMD | TPM_RIGHTBUTTON | TPM_BOTTOMALIGN, pt.x, pt.y, 0, hwnd, None);
    let _ = PostMessageW(hwnd, WM_NULL, WPARAM(0), LPARAM(0));
    let _ = DestroyMenu(menu);
    match cmd.0 as usize {
        M_SETTINGS => push(Cmd::OpenSettings),
        M_PAUSE => push(Cmd::TogglePause),
        M_PANEL => push(Cmd::TogglePanel),
        M_CLEAR => push(Cmd::ClearHistory),
        M_RUNES => push(Cmd::ToggleRuneshapes),
        M_REFRESH => push(Cmd::RefreshPrices),
        M_FOLDER => push(Cmd::OpenFolder),
        M_LOG => push(Cmd::OpenLog),
        M_QUIT => push(Cmd::Quit),
        M_UPDATE => push(Cmd::Update),
        M_CHECK_UPDATE => push(Cmd::CheckUpdate),
        _ => {}
    }
}

unsafe extern "system" fn tray_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if msg == WM_TRAY {
        match lp.0 as u32 {
            WM_LBUTTONUP => push(Cmd::OpenSettings),
            WM_RBUTTONUP | WM_CONTEXTMENU => show_menu(hwnd),
            // clique na notificação de versão nova
            0x405 /* NIN_BALLOONUSERCLICK */ => push(Cmd::Update),
            _ => {}
        }
        return LRESULT(0);
    }
    if TASKBAR_CREATED.get() == Some(&msg) {
        push(Cmd::ReaddTray);
        return LRESULT(0);
    }
    DefWindowProcW(hwnd, msg, wp, lp)
}

// ---------------- launcher (janela principal / configurações) ----------------
//
// Tema escuro no clima do PoE: fundo quase preto, cartões, detalhes dourados.
// Rótulos, cartões e cabeçalho são desenhados no WM_PAINT; interruptores e botões são
// owner-draw; caixas de texto e listas usam o tema escuro do Windows (DarkMode_CFD).

use std::cell::Cell;
use windows::Win32::Graphics::Dwm::{DwmSetWindowAttribute, DWMWA_CAPTION_COLOR, DWMWA_USE_IMMERSIVE_DARK_MODE};
use windows::Win32::UI::Controls::{SetScrollInfo, SetWindowTheme, DRAWITEMSTRUCT, ODS_FOCUS, ODS_SELECTED};

const fn rgb(r: u8, g: u8, b: u8) -> u32 {
    r as u32 | (g as u32) << 8 | (b as u32) << 16
}
const C_BG: u32 = rgb(14, 14, 18);
const C_CARD: u32 = rgb(23, 23, 30);
const C_CARD_EDGE: u32 = rgb(42, 42, 52);
const C_INPUT: u32 = rgb(10, 10, 13);
const C_INPUT_EDGE: u32 = rgb(58, 58, 70);
const C_TEXT: u32 = rgb(228, 223, 212);
const C_MUTED: u32 = rgb(140, 134, 122);
const C_GOLD: u32 = rgb(214, 172, 92);
const C_GOLD_DARK: u32 = rgb(150, 116, 56);
const C_GREEN: u32 = rgb(102, 196, 112);
const C_OFF: u32 = rgb(58, 58, 68);
const C_BTN: u32 = rgb(32, 32, 41);
const C_BTN_DOWN: u32 = rgb(44, 44, 56);

/// Estado mostrado no topo do launcher e nos botões de ação.
#[derive(Clone, Debug, Default)]
pub struct Status {
    pub paused: bool,
    pub league: String,
    pub items: usize,
    pub age_secs: u64,
    pub gems_done: usize,
    pub gems_total: usize,
    pub panel: bool,
    pub runes: bool,
    /// procurando versão nova agora
    pub checking: bool,
    /// "versão 1.2.0 disponível", "baixando… 40%", "não consegui atualizar: …"
    pub update_label: Option<String>,
    /// texto do botão de atualizar (None = escondido)
    pub update_button: Option<String>,
}

enum Kind {
    Header,
    /// caixa editável com sugestões
    Text(Vec<String>),
    Num(i64, i64),
    /// interruptor liga/desliga
    Check,
    /// lista fechada: (valor no config, texto mostrado)
    Pick(Vec<(Value, String)>),
}

struct Row {
    col: i32,
    key: &'static str,
    label: &'static str,
    kind: Kind,
    /// só aparece em "Mais opções"
    adv: bool,
}

struct Field {
    key: &'static str,
    label: &'static str,
    kind: Kind,
    hwnd: HWND,
    checked: Cell<bool>,
    adv: bool,
}

/// "Mais opções" aberto (lembra enquanto o programa roda)
static ADVANCED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Para o teste do launcher: abre já com "Mais opções".
pub fn set_advanced(on: bool) {
    ADVANCED.store(on, std::sync::atomic::Ordering::Relaxed);
}

fn advanced() -> bool {
    ADVANCED.load(std::sync::atomic::Ordering::Relaxed)
}

enum Paint {
    Card(RECT),
    /// caixa arredondada atrás de um campo de texto
    InputBox(RECT),
    Text { rc: RECT, text: String, font: usize, color: u32 },
}

const F_BODY: usize = 0;
const F_HEAD: usize = 1;
const F_TITLE: usize = 2;
const F_SMALL: usize = 3;
const F_BTN: usize = 4;

struct Settings {
    hwnd: HWND,
    fields: Vec<Field>,
    /// configuração atual (campos que não estão na janela são mantidos)
    base: RefCell<Config>,
    fonts: [HFONT; 5],
    /// desenhos em px reais, sem a rolagem (refeitos a cada `place`)
    paint: RefCell<Vec<Paint>>,
    /// cartões: (coluna no layout de 3 colunas, título, índices em `fields`)
    groups: Vec<(i32, &'static str, Vec<usize>)>,
    brush_bg: HBRUSH,
    brush_input: HBRUSH,
    icon_big: HICON,
    dpi: i32,
    status: RefCell<Status>,
    /// aviso no rodapé ("Salvo e aplicado")
    note: RefCell<String>,
    /// y da linha dourada sob a barra de ações (px reais, sem rolagem)
    sep_y: Cell<i32>,
    /// rolagem vertical em px reais
    scroll: Cell<i32>,
    /// `relayout` em andamento / pediram outro no meio (a barra de rolagem muda a largura)
    busy: Cell<bool>,
    pending: Cell<bool>,
    /// guarda o tamanho da janela ao fechar (não no snapshot de teste)
    remember: bool,
}

thread_local! {
    static SETTINGS: RefCell<Option<Settings>> = const { RefCell::new(None) };
}

fn pick(items: &[(&str, &str)]) -> Kind {
    Kind::Pick(items.iter().map(|(v, t)| (Value::from(*v), t.to_string())).collect())
}

fn rows(leagues: &[String]) -> Vec<Row> {
    let mut lg = vec!["auto".to_string()];
    for l in leagues.iter().chain(["Standard".to_string(), "Hardcore".to_string()].iter()) {
        if !l.is_empty() && !lg.contains(l) {
            lg.push(l.clone());
        }
    }
    let fkeys: Vec<(Value, String)> = (1..=12).map(|i| (Value::from(format!("F{i}")), format!("F{i}"))).collect();
    // r = sempre à vista; a = só em "Mais opções"
    let r = |col, key, label, kind| Row { col, key, label, kind, adv: false };
    let a = |col, key, label, kind| Row { col, key, label, kind, adv: true };
    vec![
        r(0, "", "Geral", Kind::Header),
        r(0, "league", "Liga", Kind::Text(lg)),
        r(
            0,
            "display_currency",
            "Moeda dos preços",
            pick(&[("auto", "automática"), ("divine", "Divine"), ("exalted", "Exalted"), ("chaos", "Chaos")]),
        ),
        r(
            0,
            "update_mode",
            "Atualizações",
            pick(&[("ask", "avisar"), ("auto", "instalar sozinho"), ("off", "desligado")]),
        ),
        r(0, "open_launcher", "Abrir esta janela ao iniciar", Kind::Check),
        a(0, "dwell_ms", "Mouse parado antes de ler (ms)", Kind::Num(0, 3000)),
        a(0, "refresh_minutes", "Atualizar preços a cada (min)", Kind::Num(5, 1440)),
        a(0, "require_game_focus", "Só ler com o jogo em foco", Kind::Check),
        a(0, "", "Leitura da tela (OCR)", Kind::Header),
        a(
            0,
            "ocr_scale",
            "Ampliação da imagem",
            Kind::Pick(vec![
                (Value::from(1.0), "1x (rápido)".into()),
                (Value::from(1.25), "1,25x".into()),
                (Value::from(1.5), "1,5x".into()),
                (Value::from(2.0), "2x (1080p)".into()),
            ]),
        ),
        a(0, "capture_width", "Largura da área lida (px)", Kind::Num(300, 8000)),
        a(0, "max_match_distance", "Distância nome ↔ mouse (px)", Kind::Num(100, 8000)),
        a(0, "ocr_preprocess", "Tratar a imagem antes do OCR", Kind::Check),
        a(0, "debug", "Log detalhado (debug)", Kind::Check),
        r(1, "", "Preços automáticos", Kind::Header),
        r(1, "runeshape_auto", "Runeshapes da expedição", Kind::Check),
        r(1, "ritual_pins", "Favores do ritual", Kind::Check),
        r(1, "essence_prices", "Essências nos monstros presos", Kind::Check),
        r(1, "stash_essences", "Essências no stash (cores)", Kind::Check),
        a(1, "runeshape_max_items", "Itens na lista de runeshapes", Kind::Num(5, 80)),
        r(1, "", "Trade (mágicos, raros e gemas)", Kind::Header),
        r(1, "trade_enabled", "Buscar preço no trade oficial", Kind::Check),
        r(1, "trade_on_hotkey", "Só buscar ao apertar o atalho", Kind::Check),
        r(1, "hud_details", "Mostrar detalhes da busca", Kind::Check),
        a(1, "trade_margin", "Margem nos mods (%)", Kind::Num(0, 50)),
        a(
            1,
            "trade_status",
            "Vendedores",
            pick(&[("online", "online"), ("securable", "compra instantânea"), ("any", "qualquer um")]),
        ),
        a(1, "trade_dwell_ms", "Espera antes do trade (ms)", Kind::Num(0, 10000)),
        a(1, "trade_cache_minutes", "Guardar resultado (min)", Kind::Num(1, 240)),
        r(2, "", "Atalhos", Kind::Header),
        r(
            2,
            "hotkey_trade",
            "Buscar preço (trade)",
            Kind::Text(["Alt+F", "Ctrl+D", "Alt+D", "Ctrl+F", "Alt+Q", "Alt+W", "F4", "F5"].map(String::from).to_vec()),
        ),
        r(2, "hotkey_toggle", "Pausar o overlay", Kind::Pick(fkeys.clone())),
        r(2, "hotkey_panel", "Histórico", Kind::Pick(fkeys.clone())),
        r(2, "hotkey_runeshape", "Lista de runeshapes", Kind::Pick(fkeys.clone())),
        a(2, "hotkey_clear", "Limpar o histórico", Kind::Pick(fkeys)),
        a(2, "", "Painel de histórico", Kind::Header),
        a(2, "panel_x", "Posição X (px)", Kind::Num(-20000, 20000)),
        a(2, "panel_y", "Posição Y (px)", Kind::Num(-20000, 20000)),
        a(2, "panel_max_items", "Itens no painel", Kind::Num(1, 60)),
        a(2, "panel_start_visible", "Mostrar ao iniciar", Kind::Check),
    ]
}

const ID_SAVE: usize = 1; // IDOK: Enter
const ID_CANCEL: usize = 2; // IDCANCEL: Esc
const ID_DEFAULTS: usize = 3;
/// abre/fecha "Mais opções"
const ID_ADV: usize = 4;
const A_PAUSE: usize = 10;
const A_PANEL: usize = 11;
const A_RUNES: usize = 12;
const A_REFRESH: usize = 13;
/// procura versão nova agora (o mesmo do menu da bandeja)
const A_CHECK: usize = 14;
const A_QUIT: usize = 16;
const A_UPDATE: usize = 17;
const ID_FIRST_FIELD: usize = 100;

/// O launcher está aberto? (o loop principal só monta o Status quando precisa)
pub fn settings_open() -> bool {
    SETTINGS.with(|s| s.try_borrow().map(|s| s.is_some()).unwrap_or(true))
}

/// Atualiza o topo e os botões de ação do launcher.
pub fn set_status(status: Status) {
    let hwnd = SETTINGS.with(|s| {
        let s = s.try_borrow().ok()?;
        let st = s.as_ref()?;
        *st.status.borrow_mut() = status;
        Some(st.hwnd)
    });
    if let Some(h) = hwnd {
        unsafe {
            let _ = InvalidateRect(h, None, false);
            // os botões de ação mostram estado (Pausar/Retomar, painel aberto)
            for id in A_PAUSE..=A_UPDATE {
                if let Ok(b) = GetDlgItem(h, id as i32) {
                    let _ = InvalidateRect(b, None, false);
                }
            }
            sync_update_button(h);
        }
    }
}

/// Mostra o botão de atualizar só quando há versão nova.
unsafe fn sync_update_button(h: HWND) {
    let show = SETTINGS.with(|s| {
        s.try_borrow().ok().and_then(|s| s.as_ref().map(|st| st.status.borrow().update_button.is_some())).unwrap_or(false)
    });
    if let Ok(b) = GetDlgItem(h, A_UPDATE as i32) {
        if IsWindowVisible(b).as_bool() != show {
            let _ = ShowWindow(b, if show { SW_SHOWNA } else { SW_HIDE });
            // o botão Sair pode mudar de linha
            relayout();
        }
    }
}

/// Abre a janela (ou traz para a frente se já estiver aberta).
pub fn open_settings(cfg: &Config, leagues: &[String], icon: HICON, status: Status) {
    register_classes();
    let existing = SETTINGS.with(|s| s.borrow().as_ref().map(|s| s.hwnd));
    if let Some(h) = existing {
        unsafe {
            let _ = ShowWindow(h, SW_RESTORE);
            let _ = SetForegroundWindow(h);
        }
        return;
    }
    unsafe {
        if let Err(e) = build_settings(cfg, leagues, icon, status, true) {
            eprintln!("[config] não consegui abrir a janela: {e}");
        }
    }
}

unsafe fn make_font(dpi: i32, pt10: i32, weight: i32, face: &str) -> HFONT {
    let mut lf = LOGFONTW {
        lfHeight: -(pt10 * dpi / 720),
        lfWeight: weight,
        lfQuality: CLEARTYPE_QUALITY,
        ..Default::default()
    };
    let f: Vec<u16> = face.encode_utf16().collect();
    lf.lfFaceName[..f.len()].copy_from_slice(&f);
    CreateFontIndirectW(&lf)
}

const WIN_STYLE: WINDOW_STYLE =
    WINDOW_STYLE(WS_OVERLAPPED.0 | WS_CAPTION.0 | WS_SYSMENU.0 | WS_MINIMIZEBOX.0 | WS_MAXIMIZEBOX.0 | WS_THICKFRAME.0 | WS_CLIPCHILDREN.0);
const WIN_EX: WINDOW_EX_STYLE = WINDOW_EX_STYLE(WS_EX_CONTROLPARENT.0 | WS_EX_APPWINDOW.0);

// ---- grade (em pixels de 96 dpi; `s()` converte) ----
const MARGIN: i32 = 22;
const COL_GAP: i32 = 16;
const COL_MIN: i32 = 330;
const ROW_H: i32 = 32;
const PAD: i32 = 16;
const HEADER_H: i32 = 84;
/// largura da área interna que cabe as 3 colunas como era antes (tamanho inicial)
const WIDE_W: i32 = 2 * MARGIN + 3 * 366 + 2 * COL_GAP;
/// menor área interna permitida ao redimensionar
const MIN_W: i32 = 470;
const MIN_H: i32 = 320;
const ACTIONS: [(usize, i32); 4] = [(A_PAUSE, 132), (A_PANEL, 140), (A_RUNES, 150), (A_CHECK, 196)];

/// Onde fica cada coisa para uma área interna de `width` px (96 dpi). Tudo em px reais, sem rolagem.
struct Plan {
    moves: Vec<(HWND, RECT)>,
    paint: Vec<Paint>,
    sep_y: i32,
    height: i32,
}

/// Colunas que cabem numa área interna de `width` px (96 dpi).
fn columns_for(width: i32) -> usize {
    ((width - 2 * MARGIN + COL_GAP) / (COL_MIN + COL_GAP)).clamp(1, 3) as usize
}

/// Coluna de cada cartão: com 3 colunas, a de sempre; com menos, o cartão vai para a coluna mais curta.
fn assign_columns(heights: &[(i32, i32)], ncols: usize) -> Vec<usize> {
    let mut col_y = vec![0; ncols];
    heights
        .iter()
        .map(|&(col, h)| {
            let c = if ncols == 3 {
                col.clamp(0, 2) as usize
            } else {
                (0..ncols).min_by_key(|&c| col_y[c]).unwrap_or(0)
            };
            col_y[c] += h;
            c
        })
        .collect()
}

unsafe fn plan(st: &Settings, width: i32) -> Plan {
    let s = |v: i32| v * st.dpi / 96;
    let rect = |x: i32, y: i32, w: i32, h: i32| RECT { left: s(x), top: s(y), right: s(x + w), bottom: s(y + h) };
    let mut moves: Vec<(HWND, RECT)> = Vec::new();
    let mut paint: Vec<Paint> = Vec::new();
    let mut put = |id: usize, r: RECT| {
        if let Ok(h) = GetDlgItem(st.hwnd, id as i32) {
            moves.push((h, r));
        }
    };

    // ---- barra de ações: quebra a linha quando não cabe ----
    let (mut ax, mut ay) = (MARGIN, HEADER_H + 4);
    for (id, w) in ACTIONS {
        if ax > MARGIN && ax + w > width - MARGIN {
            ax = MARGIN;
            ay += 34 + 8;
        }
        put(id, rect(ax, ay, w, 34));
        ax += w + 8;
    }
    // Sair (e Atualizar, quando há versão nova) à direita
    let right_w = 90 + if st.status.borrow().update_button.is_some() { 208 } else { 0 };
    if ax + right_w > width - MARGIN {
        ay += 34 + 8;
    }
    put(A_QUIT, rect(width - MARGIN - 90, ay, 90, 34));
    put(A_UPDATE, rect(width - MARGIN - 90 - 8 - 200, ay, 200, 34));
    let sep_y = s(ay + 34 + 11);
    let cards_y = ay + 34 + 22;

    // ---- cartões com os campos ----
    let ncols = columns_for(width);
    let col_w = (width - 2 * MARGIN - (ncols as i32 - 1) * COL_GAP) / ncols as i32;
    let ctrl_w = ((col_w - 2 * PAD) * 2 / 5).clamp(150, 210);
    let adv = advanced();
    let groups: Vec<(i32, &str, Vec<usize>)> = st
        .groups
        .iter()
        .map(|(c, t, f)| (*c, *t, f.iter().copied().filter(|&i| adv || !st.fields[i].adv).collect::<Vec<_>>()))
        .filter(|(_, _, f)| !f.is_empty())
        .collect();
    let heights: Vec<(i32, i32)> = groups.iter().map(|(c, _, f)| (*c, 46 + f.len() as i32 * ROW_H + 8 + 14)).collect();
    let cols = assign_columns(&heights, ncols);
    let mut col_y = vec![cards_y; ncols];
    for ((_, title, idx), c) in groups.iter().zip(cols) {
        let x = MARGIN + c as i32 * (col_w + COL_GAP);
        let y = col_y[c];
        let card_h = 46 + idx.len() as i32 * ROW_H + 8;
        paint.push(Paint::Card(rect(x, y, col_w, card_h)));
        paint.push(Paint::Text { rc: rect(x + PAD, y + 12, col_w - PAD * 2, 24), text: title.to_string(), font: F_HEAD, color: C_GOLD });
        col_y[c] = y + card_h + 14;
        for (k, &i) in idx.iter().enumerate() {
            let f = &st.fields[i];
            let ry = y + 46 + k as i32 * ROW_H;
            let cx = x + col_w - PAD - ctrl_w;
            if matches!(f.kind, Kind::Check) {
                moves.push((f.hwnd, rect(x + PAD - 4, ry, col_w - PAD * 2 + 8, 28)));
                continue;
            }
            paint.push(Paint::Text {
                rc: rect(x + PAD, ry + 5, col_w - PAD * 2 - ctrl_w - 8, 22),
                text: f.label.to_string(),
                font: F_BODY,
                color: C_TEXT,
            });
            if matches!(f.kind, Kind::Num(..)) {
                paint.push(Paint::InputBox(rect(cx, ry + 1, ctrl_w, 27)));
                moves.push((f.hwnd, rect(cx + 9, ry + 6, ctrl_w - 18, 18)));
            } else {
                // a altura de um combobox é a da lista aberta
                moves.push((f.hwnd, rect(cx, ry + 1, ctrl_w, 260)));
            }
        }
    }

    // ---- rodapé: "Mais opções" à esquerda (com o aviso de salvo ao lado), botões à direita ----
    let fy = col_y.iter().copied().max().unwrap_or(cards_y) + 4;
    let inner = width - 2 * MARGIN;
    let btns_w = 120 + 110 + if adv { 168 } else { 0 };
    let adv_w = 150;
    let by = if inner >= btns_w + 16 + adv_w { fy } else { fy + 44 };
    if let Ok(h) = GetDlgItem(st.hwnd, ID_ADV as i32) {
        moves.push((h, rect(MARGIN, fy, adv_w, 36)));
    }
    // onde aparece "✓ Salvo e aplicado"
    let note_w = (inner - adv_w - 12 - if by == fy { btns_w + 12 } else { 0 }).max(0);
    paint.push(Paint::Text { rc: rect(MARGIN + adv_w + 12, fy + 8, note_w, 20), text: String::new(), font: F_SMALL, color: C_MUTED });
    let bx = width - MARGIN - 120;
    for (id, x, w) in [(ID_SAVE, bx, 120), (ID_CANCEL, bx - 110, 102), (ID_DEFAULTS, bx - 110 - 168, 160)] {
        if let Ok(h) = GetDlgItem(st.hwnd, id as i32) {
            moves.push((h, rect(x, by, w, 36)));
        }
    }
    Plan { moves, paint, sep_y, height: s(by + 36 + MARGIN) }
}


/// Reposiciona tudo para o tamanho atual da janela e a rolagem. Devolve (altura do conteúdo, altura visível, rolagem).
unsafe fn place(st: &Settings) -> (i32, i32, i32) {
    let mut rc = RECT::default();
    let _ = GetClientRect(st.hwnd, &mut rc);
    let width = (rc.right * 96 / st.dpi).max(MIN_W);
    let p = plan(st, width);
    let max_scroll = (p.height - rc.bottom).max(0);
    let sc = st.scroll.get().clamp(0, max_scroll);
    st.scroll.set(sc);
    *st.paint.borrow_mut() = p.paint;
    st.sep_y.set(p.sep_y);
    if let Ok(mut dwp) = BeginDeferWindowPos(p.moves.len() as i32) {
        for (h, r) in &p.moves {
            dwp = match DeferWindowPos(dwp, *h, None, r.left, r.top - sc, r.right - r.left, r.bottom - r.top, SWP_NOZORDER | SWP_NOACTIVATE) {
                Ok(d) => d,
                Err(_) => break,
            };
        }
        let _ = EndDeferWindowPos(dwp);
    }
    let _ = InvalidateRect(st.hwnd, None, false);
    (p.height, rc.bottom, sc)
}

/// Refaz o layout e a barra de rolagem. Mostrar/esconder a barra muda a largura e chama de novo (WM_SIZE).
fn relayout() {
    let hwnd = SETTINGS.with(|s| {
        let s = s.try_borrow().ok()?;
        let st = s.as_ref()?;
        if st.busy.get() {
            st.pending.set(true);
            return None;
        }
        st.busy.set(true);
        Some(st.hwnd)
    });
    let Some(hwnd) = hwnd else { return };
    for _ in 0..4 {
        let r = SETTINGS.with(|s| {
            let s = s.try_borrow().ok()?;
            let st = s.as_ref()?;
            st.pending.set(false);
            Some(unsafe { place(st) })
        });
        let Some((content, page, pos)) = r else { break };
        let si = SCROLLINFO {
            cbSize: std::mem::size_of::<SCROLLINFO>() as u32,
            fMask: SIF_RANGE | SIF_PAGE | SIF_POS,
            nMin: 0,
            nMax: (content - 1).max(0),
            nPage: page.max(0) as u32,
            nPos: pos,
            nTrackPos: 0,
        };
        unsafe { SetScrollInfo(hwnd, SB_VERT, &si, true) };
        let again = SETTINGS.with(|s| s.try_borrow().ok().and_then(|s| s.as_ref().map(|st| st.pending.get())).unwrap_or(false));
        if !again {
            break;
        }
    }
    SETTINGS.with(|s| {
        if let Ok(s) = s.try_borrow() {
            if let Some(st) = s.as_ref() {
                st.busy.set(false);
            }
        }
    });
}

/// Rola até `pos` (px reais).
/// Ajusta a altura da janela ao conteúdo (sem passar da tela). `only_shrink`: só diminui.
unsafe fn fit_height(hwnd: HWND, only_shrink: bool) {
    if IsZoomed(hwnd).as_bool() {
        return;
    }
    let need = SETTINGS.with(|s| {
        let s = s.try_borrow().ok()?;
        let st = s.as_ref()?;
        let mut rc = RECT::default();
        let _ = GetClientRect(st.hwnd, &mut rc);
        Some((plan(st, (rc.right * 96 / st.dpi).max(MIN_W)).height, st.dpi, rc.bottom))
    });
    let Some((content, dpi, cur)) = need else { return };
    if only_shrink && content >= cur {
        return;
    }
    let mut wr = RECT::default();
    let _ = GetWindowRect(hwnd, &mut wr);
    let (_, fh) = frame_size(dpi);
    let m = crate::win::monitor_rect(POINT { x: wr.left + 10, y: wr.top + 10 });
    let max_h = (m.bottom - wr.top.max(m.top) - 48 * dpi / 96).max(MIN_H * dpi / 96 + fh);
    let h = (content + fh).clamp(MIN_H * dpi / 96 + fh, max_h);
    let _ = SetWindowPos(hwnd, None, 0, 0, wr.right - wr.left, h, SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE);
}

fn scroll_to(pos: i32) {
    let changed = SETTINGS.with(|s| {
        s.try_borrow().ok().and_then(|s| {
            s.as_ref().map(|st| {
                let old = st.scroll.get();
                st.scroll.set(pos.max(0));
                old != pos.max(0)
            })
        })
    });
    if changed == Some(true) {
        relayout();
    }
}

/// Rola o mínimo para o controle `child` ficar visível (Tab num campo escondido).
unsafe fn ensure_visible(hwnd: HWND, child: HWND) {
    let (Some(sc), Some(gap)) = (
        SETTINGS.with(|s| s.try_borrow().ok().and_then(|s| s.as_ref().map(|st| st.scroll.get()))),
        SETTINGS.with(|s| s.try_borrow().ok().and_then(|s| s.as_ref().map(|st| 12 * st.dpi / 96))),
    ) else {
        return;
    };
    let mut cr = RECT::default();
    let mut wr = RECT::default();
    let _ = GetClientRect(hwnd, &mut cr);
    let _ = GetWindowRect(child, &mut wr);
    let mut pts = [POINT { x: wr.left, y: wr.top }, POINT { x: wr.right, y: wr.bottom }];
    MapWindowPoints(None, hwnd, &mut pts);
    let (top, bottom) = (pts[0].y, pts[0].y + (wr.bottom - wr.top).min(40 * gap / 12));
    if top < 0 {
        scroll_to(sc + top - gap);
    } else if bottom > cr.bottom {
        scroll_to(sc + bottom - cr.bottom + gap);
    }
}

fn size_file() -> PathBuf {
    config::app_dir().join("launcher_size.txt")
}

/// Tamanho guardado da janela: (largura, altura em px de 96 dpi, maximizada).
fn load_size() -> Option<(i32, i32, bool)> {
    let t = std::fs::read_to_string(size_file()).ok()?;
    let mut it = t.split_whitespace();
    let w = it.next()?.parse().ok()?;
    let h = it.next()?.parse().ok()?;
    let max = it.next() == Some("max");
    Some((w, h, max))
}

unsafe fn save_size(hwnd: HWND, dpi: i32) {
    let mut wp = WINDOWPLACEMENT { length: std::mem::size_of::<WINDOWPLACEMENT>() as u32, ..Default::default() };
    if GetWindowPlacement(hwnd, &mut wp).is_err() {
        return;
    }
    let r = wp.rcNormalPosition;
    let (w, h) = ((r.right - r.left) * 96 / dpi, (r.bottom - r.top) * 96 / dpi);
    let max = wp.showCmd == SW_SHOWMAXIMIZED.0 as u32 || IsZoomed(hwnd).as_bool();
    let _ = std::fs::write(size_file(), format!("{w} {h}{}\n", if max { " max" } else { "" }));
}

/// Moldura da janela (diferença entre o tamanho externo e a área interna) em px reais.
unsafe fn frame_size(dpi: i32) -> (i32, i32) {
    let mut rc = RECT::default();
    let _ = AdjustWindowRectExForDpi(&mut rc, WIN_STYLE, false, WIN_EX, dpi as u32);
    (rc.right - rc.left, rc.bottom - rc.top)
}

unsafe fn build_settings(
    cfg: &Config,
    leagues: &[String],
    icon: HICON,
    status: Status,
    visible: bool,
) -> windows::core::Result<()> {
    let hinst: HINSTANCE = GetModuleHandleW(None)?.into();
    let hwnd = CreateWindowExW(
        WIN_EX,
        SETTINGS_CLASS,
        w!("poe2-hover-price"),
        WIN_STYLE,
        CW_USEDEFAULT,
        CW_USEDEFAULT,
        400,
        300,
        None,
        None,
        hinst,
        None,
    )?;
    // barra de título escura (Windows 10 20H1+ / 11)
    let dark: i32 = 1;
    let _ = DwmSetWindowAttribute(hwnd, DWMWA_USE_IMMERSIVE_DARK_MODE, &dark as *const i32 as _, 4);
    let caption: u32 = C_BG;
    let _ = DwmSetWindowAttribute(hwnd, DWMWA_CAPTION_COLOR, &caption as *const u32 as _, 4);
    // barra de rolagem escura
    let _ = SetWindowTheme(hwnd, w!("DarkMode_Explorer"), PCWSTR::null());

    let dpi = GetDpiForWindow(hwnd).max(96) as i32;
    let s = |v: i32| v * dpi / 96;
    let fonts = [
        make_font(dpi, 95, 400, "Segoe UI"),
        make_font(dpi, 105, 600, "Segoe UI Semibold"),
        make_font(dpi, 190, 600, "Segoe UI Semibold"),
        make_font(dpi, 85, 400, "Segoe UI"),
        make_font(dpi, 95, 600, "Segoe UI Semibold"),
    ];

    // os controles nascem em (0,0); `place` os posiciona conforme o tamanho da janela
    let child = |class: PCWSTR, text: &str, style: WINDOW_STYLE, h: i32, id: usize, font: usize| {
        let t = wide(text);
        let c = CreateWindowExW(
            WINDOW_EX_STYLE(0),
            class,
            PCWSTR(t.as_ptr()),
            WS_CHILD | WS_VISIBLE | style,
            0,
            0,
            s(100),
            s(h),
            hwnd,
            HMENU(id as _),
            hinst,
            None,
        )
        .unwrap_or_default();
        SendMessageW(c, WM_SETFONT, WPARAM(fonts[font].0 as usize), LPARAM(1));
        c
    };
    let owner_btn = |text: &str, id| child(w!("BUTTON"), text, WINDOW_STYLE(BS_OWNERDRAW as u32) | WS_TABSTOP, 34, id, F_BTN);

    // ---- barra de ações ----
    for (id, _) in ACTIONS {
        owner_btn("", id);
    }
    owner_btn("Sair", A_QUIT);
    let upd = owner_btn("", A_UPDATE);
    let _ = ShowWindow(upd, SW_HIDE);

    // ---- campos ----
    let mut groups: Vec<(i32, &'static str, Vec<usize>)> = Vec::new();
    let mut fields = Vec::new();
    let mut next_id = ID_FIRST_FIELD;
    for r in rows(leagues) {
        if matches!(r.kind, Kind::Header) {
            groups.push((r.col, r.label, Vec::new()));
            continue;
        }
        let Some(g) = groups.last_mut() else { continue };
        let id = next_id;
        next_id += 1;
        let h = match &r.kind {
            Kind::Check => owner_btn(r.label, id),
            Kind::Num(..) => child(w!("EDIT"), "", WINDOW_STYLE(ES_AUTOHSCROLL as u32) | WS_TABSTOP, 18, id, F_BODY),
            kind => {
                let style = if matches!(kind, Kind::Text(_)) { CBS_DROPDOWN | CBS_AUTOHSCROLL } else { CBS_DROPDOWNLIST };
                let c = child(w!("COMBOBOX"), "", WINDOW_STYLE(style as u32) | WS_TABSTOP | WS_VSCROLL, 260, id, F_BODY);
                let _ = SetWindowTheme(c, w!("DarkMode_CFD"), PCWSTR::null());
                let opts: Vec<String> = match kind {
                    Kind::Text(o) => o.clone(),
                    Kind::Pick(o) => o.iter().map(|(_, l)| l.clone()).collect(),
                    _ => Vec::new(),
                };
                for o in opts {
                    let t = wide(&o);
                    SendMessageW(c, CB_ADDSTRING, WPARAM(0), LPARAM(t.as_ptr() as isize));
                }
                c
            }
        };
        g.2.push(fields.len());
        if r.adv && !advanced() {
            let _ = ShowWindow(h, SW_HIDE);
        }
        fields.push(Field { key: r.key, label: r.label, kind: r.kind, hwnd: h, checked: Cell::new(false), adv: r.adv });
    }

    // ---- rodapé ----
    owner_btn("Salvar", ID_SAVE);
    owner_btn("Fechar", ID_CANCEL);
    let def = owner_btn("Restaurar padrões", ID_DEFAULTS);
    if !advanced() {
        let _ = ShowWindow(def, SW_HIDE);
    }
    owner_btn("", ID_ADV);

    if !icon.is_invalid() {
        SendMessageW(hwnd, WM_SETICON, WPARAM(ICON_SMALL as usize), LPARAM(icon.0 as isize));
        SendMessageW(hwnd, WM_SETICON, WPARAM(ICON_BIG as usize), LPARAM(icon.0 as isize));
    }

    let st = Settings {
        hwnd,
        fields,
        base: RefCell::new(cfg.clone()),
        fonts,
        paint: RefCell::new(Vec::new()),
        groups,
        brush_bg: CreateSolidBrush(COLORREF(C_BG)),
        brush_input: CreateSolidBrush(COLORREF(C_INPUT)),
        icon_big: make_icon(s(46), false),
        dpi,
        status: RefCell::new(status),
        note: RefCell::new(String::new()),
        sep_y: Cell::new(0),
        scroll: Cell::new(0),
        busy: Cell::new(false),
        pending: Cell::new(false),
        remember: visible,
    };
    fill(&st, cfg);
    // tamanho inicial: o guardado da última vez, ou o que cabe as 3 colunas (limitado ao monitor)
    let natural_h = plan(&st, WIDE_W).height;
    SETTINGS.with(|s| *s.borrow_mut() = Some(st));
    sync_update_button(hwnd);

    let (fw, fh) = frame_size(dpi);
    let mut pt = POINT::default();
    let _ = GetCursorPos(&mut pt);
    let m = crate::win::monitor_rect(pt);
    let (mw, mh) = (m.right - m.left, m.bottom - m.top);
    let saved = if visible { load_size() } else { None };
    let (ww, wh, maximized) = match saved {
        Some((w, h, max)) => (s(w), s(h), max),
        None => (s(WIDE_W) + fw, natural_h + fh, false),
    };
    let ww = ww.clamp(s(MIN_W) + fw, mw.max(s(MIN_W) + fw));
    // fora do teste, deixa espaço para a barra de tarefas
    let wh = if visible { wh.clamp(s(MIN_H) + fh, (mh - s(48)).max(s(MIN_H) + fh)) } else { wh };
    let (x, y) = if visible { (m.left + (mw - ww) / 2, (m.top + (mh - s(48) - wh) / 2).max(m.top)) } else { (-20000, -20000) };
    let _ = SetWindowPos(hwnd, None, x, y, ww, wh, SWP_NOZORDER | SWP_NOACTIVATE);
    relayout();
    // tamanho guardado maior que o conteúdo (ex.: antes de esconder as opções avançadas)
    if visible && !maximized {
        fit_height(hwnd, true);
        relayout();
    }
    if visible {
        let _ = ShowWindow(hwnd, if maximized { SW_SHOWMAXIMIZED } else { SW_SHOW });
        let _ = SetForegroundWindow(hwnd);
    } else {
        let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
    }
    Ok(())
}

// ---------------- desenho ----------------

unsafe fn round_rect(hdc: HDC, rc: &RECT, fill: u32, edge: u32, radius: i32) {
    let brush = CreateSolidBrush(COLORREF(fill));
    let pen = CreatePen(PS_SOLID, 1, COLORREF(edge));
    let ob = SelectObject(hdc, brush);
    let op = SelectObject(hdc, pen);
    let _ = RoundRect(hdc, rc.left, rc.top, rc.right, rc.bottom, radius, radius);
    SelectObject(hdc, ob);
    SelectObject(hdc, op);
    let _ = DeleteObject(brush);
    let _ = DeleteObject(pen);
}

unsafe fn text(hdc: HDC, font: HFONT, s: &str, rc: &RECT, color: u32, flags: DRAW_TEXT_FORMAT) {
    // texto vazio: DrawTextW recebe um ponteiro inválido e derruba o programa
    if s.is_empty() {
        return;
    }
    SelectObject(hdc, font);
    SetTextColor(hdc, COLORREF(color));
    let mut t: Vec<u16> = s.encode_utf16().collect();
    let mut r = *rc;
    DrawTextW(hdc, &mut t, &mut r, flags | DT_NOPREFIX | DT_SINGLELINE);
}

fn text_width(hdc: HDC, font: HFONT, s: &str) -> i32 {
    unsafe {
        SelectObject(hdc, font);
        let mut t: Vec<u16> = s.encode_utf16().collect();
        let mut r = RECT::default();
        DrawTextW(hdc, &mut t, &mut r, DT_CALCRECT | DT_SINGLELINE | DT_NOPREFIX);
        r.right - r.left
    }
}

fn age_text(secs: u64) -> String {
    match secs {
        0..=89 => "agora".into(),
        90..=5399 => format!("há {} min", (secs + 30) / 60),
        _ => format!("há {} h", (secs + 1800) / 3600),
    }
}

unsafe fn paint_window(st: &Settings, hdc: HDC, rc: &RECT) {
    FillRect(hdc, rc, st.brush_bg);
    SetBkMode(hdc, TRANSPARENT);
    let s = |v: i32| v * st.dpi / 96;
    // tudo rola junto: o cabeçalho também
    let oy = -st.scroll.get();
    let off = |r: &RECT| RECT { top: r.top + oy, bottom: r.bottom + oy, ..*r };

    // cabeçalho: moeda, nome e status
    let _ = DrawIconEx(hdc, s(22), s(18) + oy, st.icon_big, s(46), s(46), 0, None, DI_NORMAL);
    let title = RECT { left: s(80), top: s(14) + oy, right: rc.right - s(22), bottom: s(48) + oy };
    text(hdc, st.fonts[F_TITLE], "poe2-hover-price", &title, C_GOLD, DT_LEFT | DT_VCENTER);
    let ver = RECT { left: title.left + text_width(hdc, st.fonts[F_TITLE], "poe2-hover-price") + s(10), top: title.top + s(10), ..title };
    text(hdc, st.fonts[F_SMALL], concat!("v", env!("CARGO_PKG_VERSION")), &ver, C_MUTED, DT_LEFT | DT_VCENTER);
    let stt = st.status.borrow();
    let (dot, state) = if stt.paused { (C_MUTED, "Pausado") } else { (C_GREEN, "Ativo") };
    let mut line = RECT { left: s(80), top: s(50) + oy, right: rc.right - s(22), bottom: s(72) + oy };
    text(hdc, st.fonts[F_BODY], "●", &line, dot, DT_LEFT | DT_VCENTER);
    line.left += s(16);
    text(hdc, st.fonts[F_HEAD], state, &line, C_TEXT, DT_LEFT | DT_VCENTER);
    line.left += text_width(hdc, st.fonts[F_HEAD], state) + s(10);
    let mut info = Vec::new();
    if !stt.league.is_empty() {
        info.push(stt.league.clone());
    }
    info.push(if stt.items > 0 { format!("preços {}", age_text(stt.age_secs)) } else { "baixando preços…".into() });
    if stt.gems_total > 0 && stt.gems_done < stt.gems_total {
        info.push(format!("buscando gemas {}/{}", stt.gems_done, stt.gems_total));
    }
    let rest = format!("·  {}", info.join("  ·  "));
    text(hdc, st.fonts[F_BODY], &rest, &line, C_MUTED, DT_LEFT | DT_VCENTER | DT_END_ELLIPSIS);
    if let Some(u) = &stt.update_label {
        line.left += text_width(hdc, st.fonts[F_BODY], &rest) + s(10);
        text(hdc, st.fonts[F_HEAD], &format!("·  {u}"), &line, C_GOLD, DT_LEFT | DT_VCENTER | DT_END_ELLIPSIS);
    }
    drop(stt);

    // linha dourada fina sob a barra de ações
    let y = st.sep_y.get() + oy;
    let sep = RECT { left: s(22), top: y, right: rc.right - s(22), bottom: y + 1 };
    let b = CreateSolidBrush(COLORREF(C_CARD_EDGE));
    FillRect(hdc, &sep, b);
    let _ = DeleteObject(b);

    let paint = st.paint.borrow();
    for p in paint.iter() {
        match p {
            Paint::Card(r) => round_rect(hdc, &off(r), C_CARD, C_CARD_EDGE, s(12)),
            Paint::InputBox(r) => round_rect(hdc, &off(r), C_INPUT, C_INPUT_EDGE, s(8)),
            Paint::Text { rc, text: t, font, color } => text(hdc, st.fonts[*font], t, &off(rc), *color, DT_LEFT | DT_VCENTER | DT_END_ELLIPSIS),
        }
    }
    let note = st.note.borrow();
    if !note.is_empty() {
        if let Some(Paint::Text { rc: r, .. }) = paint.iter().rev().find(|p| matches!(p, Paint::Text { font: F_SMALL, .. })) {
            text(hdc, st.fonts[F_HEAD], &note, &off(r), C_GREEN, DT_LEFT | DT_VCENTER | DT_END_ELLIPSIS);
        }
    }
}

/// Botões e interruptores (owner-draw).
unsafe fn draw_item(st: &Settings, d: &DRAWITEMSTRUCT) {
    let hdc = d.hDC;
    let rc = d.rcItem;
    let s = |v: i32| v * st.dpi / 96;
    let down = d.itemState.0 & ODS_SELECTED.0 != 0;
    let focus = d.itemState.0 & ODS_FOCUS.0 != 0;
    SetBkMode(hdc, TRANSPARENT);
    let id = d.CtlID as usize;

    // fundo do pai (cartão ou janela) atrás do controle
    let parent_bg = if id >= ID_FIRST_FIELD { C_CARD } else { C_BG };
    let b = CreateSolidBrush(COLORREF(parent_bg));
    FillRect(hdc, &rc, b);
    let _ = DeleteObject(b);

    if let Some(f) = st.fields.iter().find(|f| f.hwnd == d.hwndItem) {
        // interruptor: rótulo à esquerda, pílula à direita
        let on = f.checked.get();
        let lr = RECT { left: rc.left + s(4), right: rc.right - s(56), ..rc };
        text(hdc, st.fonts[F_BODY], f.label, &lr, C_TEXT, DT_LEFT | DT_VCENTER | DT_END_ELLIPSIS);
        let (pw, ph) = (s(38), s(20));
        let px = rc.right - s(4) - pw;
        let py = rc.top + (rc.bottom - rc.top - ph) / 2;
        let pill = RECT { left: px, top: py, right: px + pw, bottom: py + ph };
        round_rect(hdc, &pill, if on { C_GOLD } else { C_OFF }, if focus { C_TEXT } else if on { C_GOLD } else { C_OFF }, ph);
        let k = ph - s(6);
        let kx = if on { pill.right - s(3) - k } else { pill.left + s(3) };
        let knob = RECT { left: kx, top: py + s(3), right: kx + k, bottom: py + s(3) + k };
        round_rect(hdc, &knob, if on { C_BG } else { C_MUTED }, if on { C_BG } else { C_MUTED }, k);
        return;
    }

    let stt = st.status.borrow();
    let base = st.base.borrow();
    let (label, active) = match id {
        A_PAUSE => (
            if stt.paused { format!("▶  Retomar  {}", base.hotkey_toggle) } else { format!("❚❚  Pausar  {}", base.hotkey_toggle) },
            stt.paused,
        ),
        A_PANEL => (format!("Histórico  {}", base.hotkey_panel), stt.panel),
        A_RUNES => (format!("Runeshapes  {}", base.hotkey_runeshape), stt.runes),
        A_REFRESH => ("⟳  Atualizar preços".to_string(), false),
        A_CHECK => (
            if stt.checking { "Procurando…".to_string() } else { "Procurar atualizações".to_string() },
            stt.checking,
        ),
        A_QUIT => ("Sair".to_string(), false),
        A_UPDATE => (stt.update_button.clone().unwrap_or_default(), false),
        ID_SAVE => ("Salvar".to_string(), false),
        ID_CANCEL => ("Fechar".to_string(), false),
        ID_DEFAULTS => ("Restaurar padrões".to_string(), false),
        ID_ADV => ((if advanced() { "Menos opções  ▴" } else { "Mais opções  ▾" }).to_string(), false),
        _ => (String::new(), false),
    };
    let primary = id == ID_SAVE || id == A_UPDATE;
    let (fill, edge, fg) = if primary {
        (if down { C_GOLD_DARK } else { C_GOLD }, C_GOLD, C_BG)
    } else if active {
        (if down { C_BTN } else { C_BTN_DOWN }, C_GOLD, C_GOLD)
    } else {
        (if down { C_BTN_DOWN } else { C_BTN }, if focus { C_GOLD_DARK } else { C_CARD_EDGE }, C_TEXT)
    };
    let fg = if id == A_QUIT && !down { rgb(224, 120, 110) } else { fg };
    round_rect(hdc, &rc, fill, edge, s(10));
    text(hdc, st.fonts[F_BTN], &label, &rc, fg, DT_CENTER | DT_VCENTER);
}

fn cfg_map(cfg: &Config) -> Map<String, Value> {
    match serde_json::to_value(cfg) {
        Ok(Value::Object(m)) => m,
        _ => Map::new(),
    }
}

fn same(a: &Value, b: &Value) -> bool {
    match (a.as_f64(), b.as_f64()) {
        (Some(x), Some(y)) => (x - y).abs() < 1e-6,
        _ => a == b || a.as_str().zip(b.as_str()).is_some_and(|(x, y)| x.eq_ignore_ascii_case(y)),
    }
}

fn value_text(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        other => other.to_string(),
    }
}

/// Preenche os controles com os valores de `cfg`.
fn fill(st: &Settings, cfg: &Config) {
    let map = cfg_map(cfg);
    for f in &st.fields {
        let v = map.get(f.key).cloned().unwrap_or(Value::Null);
        unsafe {
            match &f.kind {
                Kind::Check => {
                    f.checked.set(v.as_bool().unwrap_or(false));
                    let _ = InvalidateRect(f.hwnd, None, false);
                }
                Kind::Pick(opts) => {
                    let idx = match opts.iter().position(|(o, _)| same(o, &v)) {
                        Some(i) => i,
                        None => {
                            // valor do arquivo que não está na lista: mostra mesmo assim
                            let t = wide(&value_text(&v));
                            SendMessageW(f.hwnd, CB_ADDSTRING, WPARAM(0), LPARAM(t.as_ptr() as isize)).0 as usize
                        }
                    };
                    SendMessageW(f.hwnd, CB_SETCURSEL, WPARAM(idx), LPARAM(0));
                }
                Kind::Text(_) | Kind::Num(..) => {
                    let t = wide(&value_text(&v));
                    let _ = SetWindowTextW(f.hwnd, PCWSTR(t.as_ptr()));
                }
                Kind::Header => {}
            }
        }
    }
}

fn window_text(h: HWND) -> String {
    unsafe {
        let n = GetWindowTextLengthW(h).max(0) as usize;
        let mut buf = vec![0u16; n + 1];
        let got = GetWindowTextW(h, &mut buf).max(0) as usize;
        String::from_utf16_lossy(&buf[..got]).trim().to_string()
    }
}

/// Lê os controles. Erro = (controle, mensagem) para o usuário corrigir.
fn read(st: &Settings) -> Result<Config, (HWND, String)> {
    let mut map = cfg_map(&st.base.borrow());
    for f in &st.fields {
        let v = unsafe {
            match &f.kind {
                Kind::Check => Value::from(f.checked.get()),
                Kind::Pick(opts) => {
                    let i = SendMessageW(f.hwnd, CB_GETCURSEL, WPARAM(0), LPARAM(0)).0;
                    match opts.get(i.max(0) as usize) {
                        Some((v, _)) => v.clone(),
                        None => continue, // valor estranho vindo do arquivo: mantém
                    }
                }
                Kind::Text(_) if f.key.starts_with("hotkey") => {
                    let t = window_text(f.hwnd).replace(' ', "");
                    if crate::config::parse_combo(&t).is_none() {
                        return Err((
                            f.hwnd,
                            format!("\"{}\": use uma tecla como Alt+F, Ctrl+D, Ctrl+Shift+Q ou F5.", f.label),
                        ));
                    }
                    // "alt+f" -> "Alt+F"
                    let pretty: Vec<String> = t
                        .split('+')
                        .map(|p| match p.to_ascii_uppercase().as_str() {
                            "CTRL" | "CONTROL" => "Ctrl".into(),
                            "ALT" => "Alt".into(),
                            "SHIFT" => "Shift".into(),
                            k => k.to_string(),
                        })
                        .collect();
                    Value::from(pretty.join("+"))
                }
                Kind::Text(_) => {
                    let t = window_text(f.hwnd);
                    Value::from(if t.is_empty() { "auto".to_string() } else { t })
                }
                Kind::Num(lo, hi) => {
                    let t = window_text(f.hwnd);
                    match t.parse::<i64>() {
                        Ok(n) if (*lo..=*hi).contains(&n) => Value::from(n),
                        _ => return Err((f.hwnd, format!("\"{}\": use um número inteiro entre {lo} e {hi}.", f.label))),
                    }
                }
                Kind::Header => continue,
            }
        };
        map.insert(f.key.to_string(), v);
    }
    serde_json::from_value::<Config>(Value::Object(map)).map_err(|e| (st.hwnd, format!("valor inválido: {e}")))
}

enum Action {
    None,
    Close,
    /// mudou o que aparece: refaz o layout e ajusta a altura da janela ao conteúdo
    Fit,
    Repaint,
    Error(HWND, HWND, String),
}

unsafe extern "system" fn settings_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_ERASEBKGND => LRESULT(1),
        WM_PAINT => {
            let mut ps = PAINTSTRUCT::default();
            let hdc = BeginPaint(hwnd, &mut ps);
            let mut rc = RECT::default();
            let _ = GetClientRect(hwnd, &mut rc);
            // desenha num bitmap e copia de uma vez (sem piscar)
            let mem = CreateCompatibleDC(hdc);
            let bmp = CreateCompatibleBitmap(hdc, rc.right, rc.bottom);
            let old = SelectObject(mem, bmp);
            SETTINGS.with(|s| {
                if let Ok(s) = s.try_borrow() {
                    if let Some(st) = s.as_ref() {
                        paint_window(st, mem, &rc);
                    }
                }
            });
            let _ = BitBlt(hdc, 0, 0, rc.right, rc.bottom, mem, 0, 0, SRCCOPY);
            SelectObject(mem, old);
            let _ = DeleteObject(bmp);
            let _ = DeleteDC(mem);
            let _ = EndPaint(hwnd, &ps);
            LRESULT(0)
        }
        WM_DRAWITEM => {
            let d = &*(lp.0 as *const DRAWITEMSTRUCT);
            SETTINGS.with(|s| {
                if let Ok(s) = s.try_borrow() {
                    if let Some(st) = s.as_ref() {
                        draw_item(st, d);
                    }
                }
            });
            LRESULT(1)
        }
        WM_CTLCOLOREDIT | WM_CTLCOLORLISTBOX => {
            let hdc = HDC(wp.0 as _);
            let brush = SETTINGS.with(|s| s.try_borrow().ok().and_then(|s| s.as_ref().map(|st| st.brush_input)));
            match brush {
                Some(b) => {
                    SetTextColor(hdc, COLORREF(C_TEXT));
                    SetBkColor(hdc, COLORREF(C_INPUT));
                    LRESULT(b.0 as isize)
                }
                None => DefWindowProcW(hwnd, msg, wp, lp),
            }
        }
        WM_SIZE => {
            relayout();
            LRESULT(0)
        }
        WM_GETMINMAXINFO => {
            let mmi = &mut *(lp.0 as *mut MINMAXINFO);
            let dpi = GetDpiForWindow(hwnd).max(96) as i32;
            let (fw, fh) = frame_size(dpi);
            // + a barra de rolagem
            mmi.ptMinTrackSize = POINT { x: (MIN_W + 18) * dpi / 96 + fw, y: MIN_H * dpi / 96 + fh };
            LRESULT(0)
        }
        WM_VSCROLL => {
            let mut si = SCROLLINFO { cbSize: std::mem::size_of::<SCROLLINFO>() as u32, fMask: SIF_ALL, ..Default::default() };
            let _ = GetScrollInfo(hwnd, SB_VERT, &mut si);
            let dpi = GetDpiForWindow(hwnd).max(96) as i32;
            let line = 40 * dpi / 96;
            let page = (si.nPage as i32 * 9 / 10).max(line);
            let pos = match SCROLLBAR_COMMAND((wp.0 & 0xFFFF) as i32) {
                SB_LINEUP => si.nPos - line,
                SB_LINEDOWN => si.nPos + line,
                SB_PAGEUP => si.nPos - page,
                SB_PAGEDOWN => si.nPos + page,
                SB_THUMBTRACK | SB_THUMBPOSITION => si.nTrackPos,
                SB_TOP => 0,
                SB_BOTTOM => si.nMax,
                _ => si.nPos,
            };
            scroll_to(pos);
            LRESULT(0)
        }
        WM_MOUSEWHEEL => {
            let delta = ((wp.0 >> 16) & 0xFFFF) as u16 as i16 as i32;
            let dpi = GetDpiForWindow(hwnd).max(96) as i32;
            let cur = SETTINGS.with(|s| s.try_borrow().ok().and_then(|s| s.as_ref().map(|st| st.scroll.get()))).unwrap_or(0);
            scroll_to(cur - delta * (100 * dpi / 96) / 120);
            LRESULT(0)
        }
        WM_COMMAND => {
            let id = wp.0 & 0xFFFF;
            let code = (wp.0 >> 16) & 0xFFFF;
            // Tab num campo que está fora da vista: rola até ele
            if (code == EN_SETFOCUS as usize || code == CBN_SETFOCUS as usize) && lp.0 != 0 {
                ensure_visible(hwnd, HWND(lp.0 as _));
                return LRESULT(0);
            }
            // nada de DestroyWindow/MessageBox com o RefCell emprestado: decide e age depois
            let action = SETTINGS.with(|s| {
                let s = s.borrow();
                let Some(st) = s.as_ref() else { return Action::None };
                if let Some(f) = st.fields.iter().find(|f| f.hwnd.0 as isize == lp.0) {
                    if matches!(f.kind, Kind::Check) {
                        f.checked.set(!f.checked.get());
                        let _ = InvalidateRect(f.hwnd, None, false);
                    }
                    return Action::None;
                }
                match id {
                    ID_SAVE => match read(st) {
                        Ok(cfg) => match config::save(&cfg) {
                            Ok(()) => {
                                *st.base.borrow_mut() = cfg.clone();
                                push(Cmd::Apply(cfg));
                                *st.note.borrow_mut() = "✓ Salvo e aplicado".into();
                                Action::Repaint
                            }
                            Err(e) => Action::Error(hwnd, hwnd, format!("Não consegui salvar config.toml: {e}")),
                        },
                        Err((ctrl, m)) => Action::Error(hwnd, ctrl, m),
                    },
                    ID_CANCEL => Action::Close,
                    ID_ADV => {
                        let on = !advanced();
                        ADVANCED.store(on, std::sync::atomic::Ordering::Relaxed);
                        for f in st.fields.iter().filter(|f| f.adv) {
                            let _ = ShowWindow(f.hwnd, if on { SW_SHOWNA } else { SW_HIDE });
                        }
                        if let Ok(b) = GetDlgItem(hwnd, ID_DEFAULTS as i32) {
                            let _ = ShowWindow(b, if on { SW_SHOWNA } else { SW_HIDE });
                        }
                        if let Ok(b) = GetDlgItem(hwnd, ID_ADV as i32) {
                            let _ = InvalidateRect(b, None, false);
                        }
                        Action::Fit
                    }
                    ID_DEFAULTS => {
                        fill(st, &Config::default());
                        *st.note.borrow_mut() = "Padrões carregados: clique em Salvar para aplicar".into();
                        Action::Repaint
                    }
                    A_PAUSE => {
                        push(Cmd::TogglePause);
                        Action::None
                    }
                    A_PANEL => {
                        push(Cmd::TogglePanel);
                        Action::None
                    }
                    A_RUNES => {
                        push(Cmd::ToggleRuneshapes);
                        Action::None
                    }
                    A_REFRESH => {
                        push(Cmd::RefreshPrices);
                        *st.note.borrow_mut() = "Baixando preços do poe.ninja…".into();
                        Action::Repaint
                    }
                    A_CHECK => {
                        if !st.status.borrow().checking {
                            push(Cmd::CheckUpdate);
                        }
                        Action::None
                    }
                    A_QUIT => {
                        push(Cmd::Quit);
                        Action::None
                    }
                    A_UPDATE => {
                        push(Cmd::Update);
                        Action::None
                    }
                    _ => Action::None,
                }
            });
            match action {
                Action::Close => {
                    let _ = DestroyWindow(hwnd);
                }
                Action::Repaint => {
                    let _ = InvalidateRect(hwnd, None, false);
                }
                Action::Fit => {
                    fit_height(hwnd, false);
                    relayout();
                }
                Action::Error(owner, ctrl, m) => {
                    let t = wide(&m);
                    MessageBoxW(owner, PCWSTR(t.as_ptr()), w!("Configurações"), MB_OK | MB_ICONWARNING);
                    let _ = SetFocus(ctrl);
                }
                Action::None => {}
            }
            LRESULT(0)
        }
        WM_CLOSE => {
            let _ = DestroyWindow(hwnd);
            LRESULT(0)
        }
        WM_DESTROY => {
            let remember = SETTINGS.with(|s| s.try_borrow().ok().and_then(|s| s.as_ref().map(|st| (st.remember, st.dpi))));
            if let Some((true, dpi)) = remember {
                save_size(hwnd, dpi);
            }
            let st = SETTINGS.with(|s| s.borrow_mut().take());
            if let Some(st) = st {
                for f in st.fonts {
                    let _ = DeleteObject(f);
                }
                let _ = DeleteObject(st.brush_bg);
                let _ = DeleteObject(st.brush_input);
                let _ = DestroyIcon(st.icon_big);
            }
            LRESULT(0)
        }
        _ => DefWindowProcW(hwnd, msg, wp, lp),
    }
}

/// Teste: monta a janela fora da tela (sem roubar o foco) e salva uma imagem dela.
/// `size`: área interna em px de 96 dpi (testa o redimensionamento); `scroll`: rolagem em px reais.
pub fn snapshot(cfg: &Config, leagues: &[String], status: Status, path: &std::path::Path, size: Option<(i32, i32)>, scroll: i32) -> Result<(), String> {
    use windows::Win32::Storage::Xps::{PrintWindow, PRINT_WINDOW_FLAGS};
    register_classes();
    let icon_px = unsafe { GetSystemMetrics(SM_CXSMICON).max(16) };
    let icon = make_icon(icon_px, false);
    unsafe {
        build_settings(cfg, leagues, icon, status, false).map_err(|e| e.to_string())?;
        let hwnd = SETTINGS.with(|s| s.borrow().as_ref().map(|s| s.hwnd)).ok_or("sem janela")?;
        if let Some((w, h)) = size {
            let dpi = GetDpiForWindow(hwnd).max(96) as i32;
            let (fw, fh) = frame_size(dpi);
            let _ = SetWindowPos(hwnd, None, 0, 0, w * dpi / 96 + fw, h * dpi / 96 + fh, SWP_NOZORDER | SWP_NOACTIVATE | SWP_NOMOVE);
        }
        scroll_to(scroll);
        let mut rc = RECT::default();
        let _ = GetWindowRect(hwnd, &mut rc);
        let (w, h) = (rc.right - rc.left, rc.bottom - rc.top);
        let t = std::time::Instant::now();
        while t.elapsed() < std::time::Duration::from_millis(1500) {
            crate::overlay::Overlay::pump();
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        let screen = GetDC(None);
        let mem = CreateCompatibleDC(screen);
        let bmp = CreateCompatibleBitmap(screen, w, h);
        let old = SelectObject(mem, bmp);
        let ok = PrintWindow(hwnd, mem, PRINT_WINDOW_FLAGS(2)).as_bool(); // PW_RENDERFULLCONTENT
        let mut bmi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: w,
                biHeight: -h,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut px = vec![0u8; (w * h * 4) as usize];
        GetDIBits(mem, bmp, 0, h as u32, Some(px.as_mut_ptr() as _), &mut bmi, DIB_RGB_COLORS);
        SelectObject(mem, old);
        let _ = DeleteObject(bmp);
        let _ = DeleteDC(mem);
        ReleaseDC(None, screen);
        let _ = DestroyWindow(hwnd);
        if !ok {
            return Err("PrintWindow falhou".into());
        }
        crate::win::save_bmp(path, &px, w, h).map_err(|e| e.to_string())
    }
}

/// Tab/Enter/Esc na janela de configurações. true = mensagem já tratada.
pub fn dialog_message(msg: &MSG) -> bool {
    let h = SETTINGS.with(|s| s.try_borrow().ok().and_then(|s| s.as_ref().map(|s| s.hwnd)));
    match h {
        Some(h) => unsafe {
            // a roda do mouse rola a janela, em vez de trocar o valor do combobox com foco
            // (a lista aberta de um combobox não é filha da janela: essa continua rolando a lista)
            if msg.message == WM_MOUSEWHEEL && (msg.hwnd == h || IsChild(h, msg.hwnd).as_bool()) {
                SendMessageW(h, WM_MOUSEWHEEL, msg.wParam, msg.lParam);
                return true;
            }
            IsDialogMessageW(h, msg).as_bool()
        },
        None => false,
    }
}

/// Aviso simples (ex.: programa já aberto).
pub fn message(text: &str) {
    let t = wide(text);
    unsafe {
        MessageBoxW(None, PCWSTR(t.as_ptr()), w!("poe2-hover-price"), MB_OK | MB_ICONINFORMATION);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_row_key_exists_in_config() {
        let map = cfg_map(&Config::default());
        for r in rows(&["Liga Teste".into()]) {
            if !matches!(r.kind, Kind::Header) {
                assert!(map.contains_key(r.key), "campo {} não existe no Config", r.key);
            }
        }
    }

    #[test]
    fn rendered_config_round_trips() {
        let mut c = Config::default();
        c.league = "Standard \"x\"".into();
        c.ocr_scale = 1.5;
        c.trade_margin = 15;
        let back: Config = toml::from_str(&config::render(&c)).unwrap();
        assert_eq!(back.league, c.league);
        assert_eq!(back.ocr_scale, 1.5);
        assert_eq!(back.trade_margin, 15);
        let d: Config = toml::from_str(&config::render(&Config::default())).unwrap();
        assert_eq!(d.dwell_ms, Config::default().dwell_ms);
    }
}
