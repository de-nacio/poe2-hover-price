// Ícone, versão e manifesto embutidos no .exe (ver res/winres.rs).
include!("res/winres.rs");

fn main() {
    embed_resources(std::path::Path::new("res/app.ico"), "poe2-hover-price - preço de itens do PoE2 ao passar o mouse", "poe2-hover-price.exe");
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=res/winres.rs");
}
