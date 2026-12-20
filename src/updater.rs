//! Atualização automática pelo GitHub Releases.
//!
//! De tempos em tempos consulta a última release do repositório. Se a versão for mais nova,
//! avisa (bandeja e launcher) ou, no modo "auto", instala sozinho fora do jogo. Instalar =
//! baixar o setup da release, conferir o SHA-256 publicado junto e rodá-lo em modo silencioso
//! (`--update --launch`): ele espera o programa fechar, troca o .exe e abre de novo.

use sha2::{Digest, Sha256};
use std::io::Read;
use std::path::PathBuf;
use std::sync::mpsc::{Receiver, RecvTimeoutError};
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// Repositório das releases ("dono/nome"), definido no build (release.ps1) por UPDATE_REPO.
pub const REPO: Option<&str> = option_env!("UPDATE_REPO");
pub const VERSION: &str = env!("CARGO_PKG_VERSION");
const UA: &str = concat!("poe2-hover-price/", env!("CARGO_PKG_VERSION"));
const CHECK_EVERY: Duration = Duration::from_secs(4 * 3600);
const FIRST_CHECK: Duration = Duration::from_secs(15);

#[derive(Clone, Debug, PartialEq)]
pub struct Release {
    pub version: String,
    pub setup_url: String,
    pub sha256: String,
    pub size: u64,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub enum State {
    #[default]
    Idle,
    Checking,
    UpToDate,
    Available(Release),
    /// baixando (0–100 %)
    Downloading(Release, u8),
    /// instalador iniciado, o programa vai fechar
    Installing(Release),
    Failed(String),
}

pub type Shared = Arc<Mutex<State>>;

pub fn get(s: &Shared) -> State {
    s.lock().map(|g| g.clone()).unwrap_or_default()
}

fn set(s: &Shared, st: State) {
    if let Ok(mut g) = s.lock() {
        *g = st;
    }
}

/// "v1.2.3" / "1.2.3" -> (1, 2, 3)
pub fn parse_version(s: &str) -> Option<(u32, u32, u32)> {
    let mut it = s.trim().trim_start_matches(['v', 'V']).split('.').map(|p| p.parse::<u32>().ok());
    Some((it.next()??, it.next().unwrap_or(Some(0))?, it.next().unwrap_or(Some(0))?))
}

pub fn is_newer(remote: &str, local: &str) -> bool {
    match (parse_version(remote), parse_version(local)) {
        (Some(r), Some(l)) => r > l,
        _ => false,
    }
}

fn http_get(url: &str, timeout: u64) -> Result<ureq::Response, String> {
    ureq::get(url)
        .set("User-Agent", UA)
        .set("Accept", "application/vnd.github+json")
        .timeout(Duration::from_secs(timeout))
        .call()
        .map_err(|e| match e {
            ureq::Error::Status(404, _) => "nenhuma release publicada ainda".to_string(),
            e => e.to_string(),
        })
}

/// Só baixa instaladores da página de releases do próprio repositório.
fn allowed_url(repo: &str, url: &str) -> bool {
    url.starts_with(&format!("https://github.com/{repo}/releases/download/"))
}

/// Última release do GitHub, se for mais nova que esta versão.
pub fn check() -> Result<Option<Release>, String> {
    let Some(repo) = REPO else { return Err("versão de desenvolvimento: sem repositório de atualização".into()) };
    let resp = http_get(&format!("https://api.github.com/repos/{repo}/releases/latest"), 20)?;
    let v: serde_json::Value = serde_json::from_reader(resp.into_reader()).map_err(|e| format!("resposta do GitHub: {e}"))?;
    let tag = v["tag_name"].as_str().unwrap_or_default();
    if !is_newer(tag, VERSION) {
        return Ok(None);
    }
    let assets = v["assets"].as_array().cloned().unwrap_or_default();
    let name_of = |a: &serde_json::Value| a["name"].as_str().unwrap_or_default().to_string();
    let setup = assets
        .iter()
        .find(|a| {
            let n = name_of(a);
            n.starts_with("poe2-hover-price-setup-") && n.ends_with(".exe")
        })
        .ok_or("a release não tem o instalador")?;
    let setup_name = name_of(setup);
    let sha_asset = assets.iter().find(|a| name_of(a) == format!("{setup_name}.sha256")).ok_or("a release não tem o .sha256")?;
    let setup_url = setup["browser_download_url"].as_str().unwrap_or_default().to_string();
    let sha_url = sha_asset["browser_download_url"].as_str().unwrap_or_default().to_string();
    if !allowed_url(repo, &setup_url) || !allowed_url(repo, &sha_url) {
        return Err("link de download fora do repositório".into());
    }
    let sha_text = http_get(&sha_url, 20)?.into_string().map_err(|e| e.to_string())?;
    let sha256 = sha_text.split_whitespace().next().unwrap_or_default().to_ascii_lowercase();
    if sha256.len() != 64 || !sha256.chars().all(|c| c.is_ascii_hexdigit()) {
        return Err("SHA-256 inválido na release".into());
    }
    Ok(Some(Release {
        version: tag.trim_start_matches(['v', 'V']).to_string(),
        setup_url,
        sha256,
        size: setup["size"].as_u64().unwrap_or(0),
    }))
}

/// Verificação em segundo plano: logo depois de abrir e a cada 4 horas, ou quando pedido
/// (mensagem no canal). `enabled` diz se a verificação automática está ligada.
pub fn spawn_checker(state: Shared, enabled: impl Fn() -> bool + Send + 'static, now: Receiver<()>) {
    std::thread::spawn(move || {
        let mut wait = FIRST_CHECK;
        let mut forced = false;
        loop {
            match now.recv_timeout(wait) {
                Ok(()) => forced = true,
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => return,
            }
            wait = CHECK_EVERY;
            if !forced && !enabled() {
                continue;
            }
            forced = false;
            // não atrapalha um download/instalação em andamento
            if matches!(get(&state), State::Downloading(..) | State::Installing(_)) {
                continue;
            }
            set(&state, State::Checking);
            let st = match check() {
                Ok(Some(r)) => {
                    println!("[atualização] versão {} disponível (esta é {VERSION})", r.version);
                    State::Available(r)
                }
                Ok(None) => State::UpToDate,
                Err(e) => {
                    eprintln!("[atualização] não consegui verificar: {e}");
                    State::Failed(e)
                }
            };
            set(&state, st);
        }
    });
}

fn download(rel: &Release, state: &Shared) -> Result<PathBuf, String> {
    let resp = http_get(&rel.setup_url, 300)?;
    let total = resp.header("Content-Length").and_then(|v| v.parse::<u64>().ok()).unwrap_or(rel.size).max(1);
    let mut reader = resp.into_reader().take(200 * 1024 * 1024);
    let mut data = Vec::with_capacity(total as usize);
    let mut buf = [0u8; 64 * 1024];
    let mut last = 255u8;
    loop {
        let n = reader.read(&mut buf).map_err(|e| format!("download: {e}"))?;
        if n == 0 {
            break;
        }
        data.extend_from_slice(&buf[..n]);
        let pct = ((data.len() as u64 * 100) / total).min(100) as u8;
        if pct != last {
            last = pct;
            set(state, State::Downloading(rel.clone(), pct));
        }
    }
    let got = format!("{:x}", Sha256::digest(&data));
    if got != rel.sha256 {
        return Err(format!("o arquivo baixado não confere (SHA-256 {got}, esperado {})", rel.sha256));
    }
    let dir = std::env::temp_dir().join("poe2-hover-price-update");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let path = dir.join(format!("poe2-hover-price-setup-{}.exe", rel.version));
    std::fs::write(&path, &data).map_err(|e| format!("gravar {}: {e}", path.display()))?;
    Ok(path)
}

/// Baixa, confere e roda o instalador; quando ele começa, pede para o programa fechar.
pub fn install(rel: Release, state: Shared) {
    std::thread::spawn(move || {
        set(&state, State::Downloading(rel.clone(), 0));
        let result = download(&rel, &state).and_then(|setup| {
            let dir = std::env::current_exe().ok().and_then(|p| p.parent().map(|d| d.to_path_buf())).ok_or("pasta do programa")?;
            spawn_detached(&setup, &["--update".as_ref(), "--launch".as_ref(), "--dir".as_ref(), dir.as_os_str()])
                .map_err(|e| format!("abrir o instalador: {e}"))?;
            Ok(())
        });
        match result {
            Ok(()) => {
                println!("[atualização] instalando a versão {}; o programa vai reiniciar", rel.version);
                set(&state, State::Installing(rel));
                crate::ui::push_cmd(crate::ui::Cmd::Quit);
            }
            Err(e) => {
                eprintln!("[atualização] falhou: {e}");
                set(&state, State::Failed(e));
            }
        }
    });
}

/// Abre outro programa sem herdar stdin/stdout/stderr. Depois do FreeConsole (programa aberto
/// pelo atalho) essas alças apontam para um console que não existe mais, e o CreateProcess
/// falha com "Não há suporte para o pedido" (erro 50).
pub fn spawn_detached(program: impl AsRef<std::ffi::OsStr>, args: &[&std::ffi::OsStr]) -> std::io::Result<()> {
    use std::process::Stdio;
    std::process::Command::new(program).args(args).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn().map(|_| ())
}

/// Texto curto do estado, para o launcher e o menu.
pub fn label(st: &State) -> Option<String> {
    match st {
        State::Available(r) => Some(format!("versão {} disponível", r.version)),
        State::Downloading(r, p) => Some(format!("baixando a versão {} ({p}%)", r.version)),
        State::Installing(r) => Some(format!("instalando a versão {}…", r.version)),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions() {
        assert_eq!(parse_version("v1.2.3"), Some((1, 2, 3)));
        assert_eq!(parse_version("1.10"), Some((1, 10, 0)));
        assert!(is_newer("v1.10.0", "1.9.9"));
        assert!(is_newer("v1.0.2", "1.0.1"));
        assert!(!is_newer("v1.0.1", "1.0.1"));
        assert!(!is_newer("lixo", "1.0.1"));
        assert!(allowed_url("a/b", "https://github.com/a/b/releases/download/v1/x.exe"));
        assert!(!allowed_url("a/b", "https://evil.example/a/b/releases/download/v1/x.exe"));
        assert!(!allowed_url("a/b", "https://github.com/a/bb/releases/download/v1/x.exe"));
    }
}
