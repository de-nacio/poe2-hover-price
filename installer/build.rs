// O .exe do overlay entra dentro do instalador (include_bytes! com PAYLOAD_EXE).
include!("../res/winres.rs");

fn main() {
    let payload = std::env::var("PAYLOAD_EXE").expect("defina PAYLOAD_EXE com o caminho do poe2-hover-price.exe (use build-installer.ps1)");
    println!("cargo:rerun-if-env-changed=PAYLOAD_EXE");
    println!("cargo:rerun-if-changed={payload}");
    embed_resources(std::path::Path::new("../res/app.ico"), "Instalador do poe2-hover-price", "poe2-hover-price-setup.exe");
    println!("cargo:rerun-if-changed=build.rs");
}
