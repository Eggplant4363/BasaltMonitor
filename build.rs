fn main() {
    println!("cargo:rerun-if-changed=icon.ico");
    #[cfg(windows)]
    {
        let mut res = winres::WindowsResource::new();
        res.set_icon("icon.ico");
        if let Err(e) = res.compile() {
            eprintln!("winres failed: {e}");
            std::process::exit(1);
        }
        // winres emits `-l static=resource`, but the archive member defines no
        // symbols, so ld skips it and the icon never reaches the binary.
        // Pass the object file directly so it is linked unconditionally.
        let obj = std::path::Path::new(&std::env::var("OUT_DIR").expect("OUT_DIR"))
            .join("resource.o");
        println!("cargo:rustc-link-arg={}", obj.display());
    }
}