fn main() {
    println!("cargo:rerun-if-env-changed=HAYATE_LICENSES_HTML");
    println!("cargo:rerun-if-env-changed=KAZE_LICENSES_HTML");
    let licenses = std::env::var_os("HAYATE_LICENSES_HTML")
        .or_else(|| std::env::var_os("KAZE_LICENSES_HTML"))
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| "OPEN_SOURCE_LICENSES.html".into());
    println!("cargo:rerun-if-changed={}", licenses.display());
    let output = std::path::PathBuf::from(std::env::var_os("OUT_DIR").expect("Cargo OUT_DIR"));
    localize_assets(&output);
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

// Only translate bundled source at compile time, before any user data is added.
fn localize_assets(out: &std::path::Path) {
    let table = "src/browser/internal/ui-en.tsv";
    println!("cargo:rerun-if-changed={table}");
    let entries = std::fs::read_to_string(table).unwrap();
    let mut translations: Vec<_> = entries
        .lines()
        .map(|line| line.split_once('\t').unwrap())
        .collect();
    translations.sort_by_key(|(source, _)| std::cmp::Reverse(source.len()));
    for path in [
        "examples/setup/setup.js",
        "examples/setup/preferences.js",
        "examples/setup/water.js",
        "src/browser/internal/setup/bridge.js",
        "src/browser/internal/setup/page.html",
        "src/browser/internal/store.js",
        "src/browser/internal/font-picker.js",
    ] {
        println!("cargo:rerun-if-changed={path}");
        let mut source = std::fs::read_to_string(path).unwrap();
        for &(ja, en) in &translations {
            source = source.replace(ja, en);
        }
        let name = std::path::Path::new(path).file_name().unwrap();
        std::fs::write(out.join(name), source).unwrap();
    }
}
