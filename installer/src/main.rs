//! Instalador do poe2-hover-price: um único .exe com o programa dentro.
//!
//! - Instala só para o usuário atual, sem administrador:
//!   %LOCALAPPDATA%\Programs\poe2-hover-price
//! - Atalhos no Menu Iniciar e na Área de Trabalho.
//! - Aparece em Configurações > Aplicativos, com desinstalador.
//! - Reinstalar por cima atualiza o programa e mantém config.toml e caches.
//!
//! Opções: --uninstall, --silent (sem perguntas), --test (sem registro; atalhos vão para
//! <pasta>\atalhos), --dir <pasta>, --update (usado pela atualização automática: silencioso,
//! espera o programa fechar sozinho) e --launch (abre o programa no fim).

#![windows_subsystem = "windows"]

use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use windows::core::{w, Interface, HSTRING, PCWSTR};
use windows::Win32::Foundation::*;
use windows::Win32::System::Com::*;
use windows::Win32::System::Registry::*;
use windows::Win32::System::Threading::{OpenMutexW, SYNCHRONIZATION_SYNCHRONIZE};
use windows::Win32::UI::HiDpi::{SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2};
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::*;

static PAYLOAD: &[u8] = include_bytes!(env!("PAYLOAD_EXE"));
const VERSION: &str = env!("CARGO_PKG_VERSION");
const APP: &str = "poe2-hover-price";
const EXE: &str = "poe2-hover-price.exe";
const UNINSTALLER: &str = "desinstalar.exe";
const UNINSTALL_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Uninstall\poe2-hover-price";
const NO_WINDOW: u32 = 0x0800_0000;

#[derive(Clone)]
struct Opts {
    uninstall: bool,
    silent: bool,
    test: bool,
    update: bool,
    launch: bool,
    dir: PathBuf,
}

fn opts() -> Opts {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let has = |f: &str| args.iter().any(|a| a.eq_ignore_ascii_case(f));
    let dir = args
        .iter()
        .position(|a| a.eq_ignore_ascii_case("--dir"))
        .and_then(|i| args.get(i + 1))
        .map(PathBuf::from)
        .unwrap_or_else(default_dir);
    let update = has("--update");
    Opts { uninstall: has("--uninstall"), silent: has("--silent") || update, test: has("--test"), update, launch: has("--launch"), dir }
}

fn default_dir() -> PathBuf {
    let base = std::env::var_os("LOCALAPPDATA").map(PathBuf::from).unwrap_or_else(|| PathBuf::from(r"C:\"));
    base.join("Programs").join(APP)
}

fn ask(o: &Opts, text: &str, icon: MESSAGEBOX_STYLE) -> bool {
    if o.silent {
        return true;
    }
    unsafe {
        MessageBoxW(None, &HSTRING::from(text), &HSTRING::from(format!("{APP} {VERSION}")), MB_YESNO | icon | MB_SETFOREGROUND)
            == IDYES
    }
}

fn say(o: &Opts, text: &str, icon: MESSAGEBOX_STYLE) {
    if o.silent {
        eprintln!("{text}");
        return;
    }
    unsafe {
        MessageBoxW(None, &HSTRING::from(text), &HSTRING::from(format!("{APP} {VERSION}")), MB_OK | icon | MB_SETFOREGROUND);
    }
}

fn main() {
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
    }
    let o = opts();
    let result = if o.uninstall { uninstall(&o) } else { install(&o) };
    if let Err(e) = result {
        say(&o, &format!("Algo deu errado:\n\n{e}"), MB_ICONERROR);
        std::process::exit(1);
    }
}

// ---------------- instalar ----------------

fn install(o: &Opts) -> Result<(), String> {
    let exe = o.dir.join(EXE);
    let update = exe.exists();
    let what = if update { "Atualizar" } else { "Instalar" };
    let text = format!(
        "{what} o {APP} {VERSION}?\n\n\
         Overlay de preços do Path of Exile 2: aponte para um item e aperte Alt+F para ver o preço \
         (poe.ninja e trade oficial). Também mostra o valor dos runeshapes da expedição.\n\n\
         Pasta:\n{}\n\n\
         Cria atalhos no Menu Iniciar e na Área de Trabalho. Não precisa de administrador.{}",
        o.dir.display(),
        if update { "\n\nSuas configurações e preços já baixados são mantidos." } else { "" }
    );
    if !ask(o, &text, MB_ICONQUESTION) {
        return Ok(());
    }
    close_running(o)?;

    std::fs::create_dir_all(&o.dir).map_err(|e| format!("criar {}: {e}", o.dir.display()))?;
    write_retry(&exe, PAYLOAD)?;
    // o próprio instalador vira o desinstalador
    let me = std::env::current_exe().map_err(|e| e.to_string())?;
    let uninst = o.dir.join(UNINSTALLER);
    if me != uninst {
        std::fs::copy(&me, &uninst).map_err(|e| format!("copiar desinstalador: {e}"))?;
    }

    // atualizando uma cópia fora da pasta padrão: só troca os arquivos
    let side_copy = o.update && o.dir != default_dir();
    for lnk in if side_copy { Vec::new() } else { shortcut_paths(o) } {
        if let Some(parent) = lnk.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        create_shortcut(&lnk, &exe, &o.dir).map_err(|e| format!("atalho {}: {e}", lnk.display()))?;
    }
    if !o.test && !side_copy {
        register_uninstall(&o.dir, &exe, &uninst).map_err(|e| format!("registro: {e}"))?;
    }

    let done = format!(
        "{APP} {VERSION} {}!\n\n\
         • Abra pelo atalho \"{APP}\" (Menu Iniciar ou Área de Trabalho).\n\
         • Ele fica como uma moeda dourada na bandeja, perto do relógio.\n\
         • Jogo em modo janela ou janela sem bordas, com o cliente em inglês.\n\
         • Aponte para um item e aperte Alt+F: o preço aparece ao lado.\n\n\
         Abrir agora?",
        if update { "atualizado" } else { "instalado" }
    );
    if o.launch || (!o.silent && ask(o, &done, MB_ICONINFORMATION)) {
        let _ = std::process::Command::new(&exe).current_dir(&o.dir).spawn();
    }
    Ok(())
}

/// O Windows às vezes segura o .exe por um instante depois de fechar o programa.
fn write_retry(path: &Path, bytes: &[u8]) -> Result<(), String> {
    let mut last = String::new();
    for _ in 0..20 {
        match std::fs::write(path, bytes) {
            Ok(()) => return Ok(()),
            Err(e) => last = e.to_string(),
        }
        std::thread::sleep(std::time::Duration::from_millis(250));
    }
    Err(format!("gravar {}: {last}", path.display()))
}

fn is_running() -> bool {
    unsafe { OpenMutexW(SYNCHRONIZATION_SYNCHRONIZE, false, w!("Local\\poe2-hover-price")).map(|h| CloseHandle(h)).is_ok() }
}

fn close_running(o: &Opts) -> Result<(), String> {
    if o.test || !is_running() {
        return Ok(());
    }
    if o.update {
        // a atualização automática fecha o programa logo depois de abrir o instalador
        for _ in 0..60 {
            std::thread::sleep(std::time::Duration::from_millis(250));
            if !is_running() {
                return Ok(());
            }
        }
    }
    if !ask(o, &format!("O {APP} está aberto. Fechar agora para continuar?"), MB_ICONWARNING) {
        return Err("o programa continua aberto; feche pela bandeja (Sair) e tente de novo".into());
    }
    let _ = std::process::Command::new("taskkill").args(["/IM", EXE, "/F"]).creation_flags(NO_WINDOW).status();
    for _ in 0..20 {
        if !is_running() {
            return Ok(());
        }
        std::thread::sleep(std::time::Duration::from_millis(200));
    }
    Ok(())
}

fn known_folder(id: &windows::core::GUID) -> Option<PathBuf> {
    unsafe {
        let p = SHGetKnownFolderPath(id, KNOWN_FOLDER_FLAG(0), None).ok()?;
        let s = p.to_string().ok();
        CoTaskMemFree(Some(p.0 as _));
        s.map(PathBuf::from)
    }
}

fn shortcut_paths(o: &Opts) -> Vec<PathBuf> {
    let name = format!("{APP}.lnk");
    if o.test {
        let d = o.dir.join("atalhos");
        return vec![d.join("menu").join(&name), d.join("desktop").join(&name)];
    }
    let mut v = Vec::new();
    if let Some(p) = known_folder(&FOLDERID_Programs) {
        v.push(p.join(&name));
    }
    if let Some(p) = known_folder(&FOLDERID_Desktop) {
        v.push(p.join(&name));
    }
    v
}

fn create_shortcut(lnk: &Path, target: &Path, workdir: &Path) -> windows::core::Result<()> {
    unsafe {
        let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)?;
        link.SetPath(&HSTRING::from(target.as_os_str()))?;
        link.SetWorkingDirectory(&HSTRING::from(workdir.as_os_str()))?;
        link.SetDescription(&HSTRING::from("Preço de itens do Path of Exile 2 com um atalho"))?;
        link.SetIconLocation(&HSTRING::from(target.as_os_str()), 0)?;
        let file: IPersistFile = link.cast()?;
        file.Save(&HSTRING::from(lnk.as_os_str()), true)
    }
}

fn reg_err(e: WIN32_ERROR) -> windows::core::Result<()> {
    if e == ERROR_SUCCESS {
        Ok(())
    } else {
        Err(e.into())
    }
}

/// Entrada em Configurações > Aplicativos (só do usuário atual).
fn register_uninstall(dir: &Path, exe: &Path, uninst: &Path) -> windows::core::Result<()> {
    unsafe {
        let mut key = HKEY::default();
        reg_err(RegCreateKeyExW(
            HKEY_CURRENT_USER,
            &HSTRING::from(UNINSTALL_KEY),
            0,
            PCWSTR::null(),
            REG_OPTION_NON_VOLATILE,
            KEY_WRITE,
            None,
            &mut key,
            None,
        ))?;
        let set_str = |name: &str, value: &str| {
            let v: Vec<u16> = value.encode_utf16().chain(std::iter::once(0)).collect();
            let bytes = std::slice::from_raw_parts(v.as_ptr() as *const u8, v.len() * 2);
            reg_err(RegSetValueExW(key, &HSTRING::from(name), 0, REG_SZ, Some(bytes)))
        };
        let set_dword = |name: &str, value: u32| reg_err(RegSetValueExW(key, &HSTRING::from(name), 0, REG_DWORD, Some(&value.to_le_bytes())));
        let r = (|| {
            set_str("DisplayName", APP)?;
            set_str("DisplayVersion", VERSION)?;
            set_str("Publisher", APP)?;
            set_str("DisplayIcon", &exe.display().to_string())?;
            set_str("InstallLocation", &dir.display().to_string())?;
            set_str("UninstallString", &format!("\"{}\" --uninstall", uninst.display()))?;
            set_dword("NoModify", 1)?;
            set_dword("NoRepair", 1)?;
            set_dword("EstimatedSize", (PAYLOAD.len() as u32 / 1024) * 2)
        })();
        let _ = RegCloseKey(key);
        r
    }
}

// ---------------- desinstalar ----------------

fn uninstall(o: &Opts) -> Result<(), String> {
    // rodando de dentro da pasta instalada: a pasta é a do próprio .exe
    let dir = if std::env::args().any(|a| a.eq_ignore_ascii_case("--dir")) {
        o.dir.clone()
    } else {
        std::env::current_exe().ok().and_then(|p| p.parent().map(Path::to_path_buf)).unwrap_or_else(|| o.dir.clone())
    };
    if !dir.join(EXE).exists() && !dir.join(UNINSTALLER).exists() {
        return Err(format!("não achei o {APP} em {}", dir.display()));
    }
    if !ask(o, &format!("Desinstalar o {APP}?\n\nApaga a pasta {} (programa, configurações e preços baixados) e os atalhos.", dir.display()), MB_ICONQUESTION) {
        return Ok(());
    }
    close_running(o)?;
    for lnk in shortcut_paths(&Opts { dir: dir.clone(), ..*o }) {
        let _ = std::fs::remove_file(&lnk);
    }
    if !o.test {
        unsafe {
            let _ = RegDeleteTreeW(HKEY_CURRENT_USER, &HSTRING::from(UNINSTALL_KEY));
        }
    }
    // apaga tudo menos o desinstalador, que está rodando
    let me = std::env::current_exe().ok();
    if let Ok(entries) = std::fs::read_dir(&dir) {
        for e in entries.flatten() {
            let p = e.path();
            if Some(&p) == me.as_ref() {
                continue;
            }
            let _ = if p.is_dir() { std::fs::remove_dir_all(&p) } else { std::fs::remove_file(&p) };
        }
    }
    say(o, &format!("{APP} desinstalado."), MB_ICONINFORMATION);
    // o desinstalador se apaga junto com a pasta logo depois de fechar
    if me.as_ref().is_some_and(|m| m.starts_with(&dir)) {
        // raw_arg: o cmd não entende as aspas escapadas (\") que o Rust usaria
        let script = format!("/c ping -n 3 127.0.0.1 >nul & rmdir /s /q \"{}\"", dir.display());
        let _ = std::process::Command::new("cmd")
            .raw_arg(script)
            .current_dir(std::env::temp_dir())
            .creation_flags(NO_WINDOW)
            .spawn();
    } else {
        let _ = std::fs::remove_dir_all(&dir);
    }
    Ok(())
}
