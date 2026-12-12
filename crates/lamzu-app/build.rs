//! Embeds the application icon (assets/lamzuctl.ico) on Windows.

fn main() {
    println!("cargo:rerun-if-changed=../../assets/lamzuctl.rc");
    println!("cargo:rerun-if-changed=../../assets/lamzuctl.ico");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        let assets = std::path::Path::new("../../assets");
        embed_resource::compile(
            assets.join("lamzuctl.rc"),
            embed_resource::ParamsIncludeDirs([assets]),
        )
        .manifest_optional()
        .unwrap();
    }
}
