fn main() {
    println!("cargo:rerun-if-changed=yap.manifest");
    println!("cargo:rerun-if-changed=yap.rc");
    println!("cargo:rerun-if-changed=../../favicon.ico");

    let target_os = std::env::var("CARGO_CFG_TARGET_OS").unwrap_or_default();
    if target_os != "windows" {
        return;
    }

    // Delay-load non-startup subsystems so idle yap.exe skips mapping TLS, audio, and DWM DLLs
    // until a recording, dictation, HUD notice, or HTTPS request actually needs them.
    let target_env = std::env::var("CARGO_CFG_TARGET_ENV").unwrap_or_default();
    if target_env == "msvc" {
        println!("cargo:rustc-link-lib=delayimp");
        for dll in [
            "secur32.dll",
            "crypt32.dll",
            "winmm.dll",
            "propsys.dll",
            "dwmapi.dll",
            "oleaut32.dll",
        ] {
            println!("cargo:rustc-link-arg-bins=/DELAYLOAD:{dll}");
        }
    }

    if cfg!(windows) {
        let mut res = winresource::WindowsResource::new();
        res.set_manifest_file("yap.manifest");
        if std::path::Path::new("../../favicon.ico").exists() {
            res.set_icon("../../favicon.ico");
        }
        res.set("ProductName", "Yap");
        res.set("FileDescription", "Lightweight native dictation app");
        res.set("CompanyName", "Yap");
        res.set("LegalCopyright", "MIT License");
        if let Err(err) = res.compile() {
            println!("cargo:warning=winresource failed: {err}");
        }
    } else if let Ok(out_dir) = std::env::var("OUT_DIR") {
        // When cross-compiling from Linux with lld-link (e.g. cargo-xwin), compile yap.rc via llvm-rc
        // so favicon.ico and Common Controls v6 / PerMonitorV2 manifest are embedded into yap.exe.
        let res_path = std::path::PathBuf::from(out_dir).join("yap.res");
        let status = std::process::Command::new("llvm-rc")
            .arg("-no-preprocess")
            .arg("/FO")
            .arg(&res_path)
            .arg("yap.rc")
            .status();
        if let Ok(st) = status {
            if st.success() {
                println!("cargo:rustc-link-arg-bins={}", res_path.display());
            }
        }
    }
}
