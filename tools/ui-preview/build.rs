fn main() {
    // Compiled as in `firmware/build.rs`, from a root that also embeds the
    // clock's 280 px digits (`ui/preview.slint`).
    slint_build::compile_with_config(
        "ui/preview.slint",
        slint_build::CompilerConfiguration::new()
            .with_style("fluent-dark".into())
            .embed_resources(slint_build::EmbedResourcesKind::EmbedForSoftwareRenderer),
    )
    .expect("Slint build failed");
}
