// Usado pelos build.rs (via include!): embute ícone, informações de versão e o manifesto
// (controles modernos + "asInvoker") no .exe. Precisa do rc.exe do Windows SDK, que vem
// com o Visual Studio Build Tools; sem ele o .exe sai sem ícone, mas funciona.

fn find_rc() -> Option<std::path::PathBuf> {
    let base = std::path::Path::new(r"C:\Program Files (x86)\Windows Kits\10\bin");
    let mut vers: Vec<_> = std::fs::read_dir(base).ok()?.flatten().map(|e| e.path()).filter(|p| p.join(r"x64\rc.exe").exists()).collect();
    vers.sort();
    vers.pop().map(|p| p.join(r"x64\rc.exe"))
}

fn embed_resources(ico: &std::path::Path, description: &str, original_name: &str) {
    if std::env::var("CARGO_CFG_TARGET_ENV").as_deref() != Ok("msvc") {
        return;
    }
    println!("cargo:rustc-link-arg-bins=/MANIFEST:EMBED");
    println!(
        "cargo:rustc-link-arg-bins=/MANIFESTDEPENDENCY:type='win32' name='Microsoft.Windows.Common-Controls' version='6.0.0.0' processorArchitecture='*' publicKeyToken='6595b64144ccf1df' language='*'"
    );
    println!("cargo:rerun-if-changed={}", ico.display());
    let Some(rc) = find_rc() else {
        println!("cargo:warning=rc.exe não encontrado: o .exe vai sair sem ícone");
        return;
    };
    let out = std::path::PathBuf::from(std::env::var("OUT_DIR").unwrap());
    let ver = std::env::var("CARGO_PKG_VERSION").unwrap();
    let mut nums: Vec<u32> = ver.split('.').map(|n| n.parse().unwrap_or(0)).collect();
    nums.resize(4, 0);
    let commas = nums.iter().map(|n| n.to_string()).collect::<Vec<_>>().join(",");
    let ico_abs = std::fs::canonicalize(ico).unwrap().display().to_string().replace(r"\\?\", "").replace('\\', "\\\\");
    let script = format!(
        r#"#pragma code_page(65001)
1 ICON "{ico_abs}"
1 VERSIONINFO
FILEVERSION {commas}
PRODUCTVERSION {commas}
FILEOS 0x40004
FILETYPE 0x1
BEGIN
  BLOCK "StringFileInfo"
  BEGIN
    BLOCK "041604B0"
    BEGIN
      VALUE "CompanyName", "poe2-hover-price"
      VALUE "FileDescription", "{description}"
      VALUE "FileVersion", "{ver}"
      VALUE "InternalName", "{original_name}"
      VALUE "OriginalFilename", "{original_name}"
      VALUE "ProductName", "poe2-hover-price"
      VALUE "ProductVersion", "{ver}"
    END
  END
  BLOCK "VarFileInfo"
  BEGIN
    VALUE "Translation", 0x416, 1200
  END
END
"#
    );
    let rc_file = out.join("app.rc");
    let res_file = out.join("app.res");
    std::fs::write(&rc_file, script).unwrap();
    let ok = std::process::Command::new(rc)
        .args(["/nologo", "/fo"])
        .arg(&res_file)
        .arg(&rc_file)
        .status()
        .map(|s| s.success())
        .unwrap_or(false);
    if ok {
        println!("cargo:rustc-link-arg-bins={}", res_file.display());
    } else {
        println!("cargo:warning=rc.exe falhou: o .exe vai sair sem ícone");
    }
}
