fn main() {
    println!("cargo:rerun-if-env-changed=HAYATE_LICENSES_HTML");
    println!("cargo:rerun-if-env-changed=KAZE_LICENSES_HTML");
    let licenses = std::env::var_os("HAYATE_LICENSES_HTML")
        .or_else(|| std::env::var_os("KAZE_LICENSES_HTML"))
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| "OPEN_SOURCE_LICENSES.html".into());
    println!("cargo:rerun-if-changed={}", licenses.display());
    let output = std::path::PathBuf::from(std::env::var_os("OUT_DIR").expect("Cargo OUT_DIR"));
    std::fs::copy(licenses, output.join("open-source-licenses.html"))
        .expect("stage the browser license document");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        println!("cargo:rerun-if-changed=packaging/hayate-icon.rc");
        println!("cargo:rerun-if-changed=packaging/hayate-icon.ico");
        println!("cargo:rerun-if-changed=packaging/hayate-app.manifest");
        embed_resource::compile_for("packaging/hayate-icon.rc", ["hayate"], embed_resource::NONE)
            .manifest_required()
            .expect("compile the Hayate executable icon");
    }
}
