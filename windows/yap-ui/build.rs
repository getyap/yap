fn main() {
    println!("cargo:rerun-if-changed=../yap-win/yap.manifest");
    println!("cargo:rerun-if-changed=../yap-win/yap.rc");
    println!("cargo:rerun-if-changed=../../favicon.ico");

    let target_os = std::env::var("CARGO_CFG_TARGET_OS").unwrap_or_default();
    if target_os != "windows" {
        return;
    }

    if cfg!(windows) {
        let mut res = winresource::WindowsResource::new();
        res.set_manifest_file("../yap-win/yap.manifest");
        if std::path::Path::new("../../favicon.ico").exists() {
            res.set_icon("../../favicon.ico");
        }
        res.set("ProductName", "Yap");
        res.set("FileDescription", "Yap settings and history window");
        res.set("CompanyName", "Yap");
        res.set("LegalCopyright", "MIT License");
        if let Err(err) = res.compile() {
            println!("cargo:warning=winresource failed: {err}");
        }
    } else if let Ok(out_dir) = std::env::var("OUT_DIR") {
        let res_path = std::path::PathBuf::from(out_dir).join("yap-ui.res");
        let status = std::process::Command::new("llvm-rc")
            .arg("-no-preprocess")
            .arg("/I")
            .arg("../yap-win")
            .arg("/FO")
            .arg(&res_path)
            .arg("../yap-win/yap.rc")
            .status();
        if let Ok(st) = status {
            if st.success() {
                println!("cargo:rustc-link-arg-bins={}", res_path.display());
            }
        }
    }
}
