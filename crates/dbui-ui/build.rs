fn main() {
    println!("cargo:rustc-check-cfg=cfg(amberbeak_sparkle)");
    println!("cargo:rerun-if-env-changed=AMBERBEAK_SPARKLE_DIR");
    println!("cargo:rerun-if-changed=src/sparkle.m");
    // Only the signed distribution bundles Sparkle. Source builds and
    // tests never fetch a framework or start a network update check.
    #[cfg(target_os = "macos")]
    if let Some(dir) = std::env::var_os("AMBERBEAK_SPARKLE_DIR") {
        assert_eq!(std::env::var("TARGET").unwrap(), "aarch64-apple-darwin");
        let dir = std::path::Path::new(&dir).canonicalize().unwrap();
        assert!(dir.join("Sparkle.framework/Sparkle").is_file());
        println!("cargo:rerun-if-changed={}/Sparkle.framework", dir.display());
        cc::Build::new()
            .file("src/sparkle.m")
            .flag("-fobjc-arc")
            .flag("-fblocks")
            .flag(format!("-F{}", dir.display()))
            .compile("amberbeak_sparkle");
        println!("cargo:rustc-link-search=framework={}", dir.display());
        println!("cargo:rustc-link-lib=framework=Sparkle");
        println!("cargo:rustc-cfg=amberbeak_sparkle");
    }
}
