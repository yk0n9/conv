fn main() {
    // The bundled Whisper archives are Windows libraries; the converter does not use them.
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }

    let current = std::env::current_dir().unwrap();
    println!(
        "cargo:rustc-link-search=native={}",
        current.join("whisper").display()
    );
    println!("cargo:rustc-link-lib=static=whisper");
    println!("cargo:rustc-link-lib=static=ggml");
}
