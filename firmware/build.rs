fn main() {
    // One Slint file per program, so each embeds only its own pre-rendered
    // glyphs (Slint renders every imported font face at every pixel size a
    // file uses; the clock's 280 px digits are megabytes). The generated
    // code lands in `$OUT_DIR/<stem>.rs` and is `include!`d by its user
    // (`slint::include_modules!()` only knows the last compiled file).
    // `ui/wakey.slint` imports its pages from `ui/wakey/`.
    for ui in ["ui/wakey.slint", "ui/ui_bench.slint"] {
        slint_build::compile_with_config(
            ui,
            slint_build::CompilerConfiguration::new()
                .with_style("fluent-dark".into())
                .embed_resources(slint_build::EmbedResourcesKind::EmbedForSoftwareRenderer),
        )
        .expect("Slint build failed");
    }

    // Fallback for the clock when the RTC has no valid time.
    let build_time = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    println!("cargo:rustc-env=BUILD_UNIX_TIME={build_time}");
    // Feature `photo-demo`: the JPEGs it puts on the card, by default the
    // small test photo of `wakey-core` (so the feature builds without them).
    for var in ["WAKEY_PHOTO_DEMO_A", "WAKEY_PHOTO_DEMO_B"] {
        println!("cargo:rerun-if-env-changed={var}");
        let path = std::env::var(var).unwrap_or_else(|_| {
            let dir = std::env::var("CARGO_MANIFEST_DIR").expect("manifest dir");
            format!("{dir}/../wakey-core/testdata/photo-96x64.jpg")
        });
        // Put on the card as "demo <file name>".
        let name = std::path::Path::new(&path)
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("photo.jpg")
            .to_owned();
        println!("cargo:rustc-env={var}={path}");
        println!("cargo:rustc-env={var}_NAME=demo {name}");
    }

    embuild::espidf::sysenv::output();
}
