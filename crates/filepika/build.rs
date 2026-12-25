fn main() {
    println!("cargo:rustc-check-cfg=cfg(bundled_media)");
    println!("cargo:rerun-if-env-changed=FILEPIKA_MEDIA_DIR");
    if let Some(dir) = std::env::var_os("FILEPIKA_MEDIA_DIR") {
        let dir = std::path::absolute(dir).expect("absolute media path");
        let suffix = if std::env::var("CARGO_CFG_TARGET_OS").unwrap() == "windows" {
            ".exe"
        } else {
            ""
        };
        for name in ["ffmpeg", "ffprobe"] {
            let file = dir.join(format!("{name}{suffix}"));
            assert!(file.is_file(), "Missing {}", file.display());
            println!("cargo:rerun-if-changed={}", file.display());
            println!(
                "cargo:rustc-env=FILEPIKA_{}={}",
                name.to_uppercase(),
                file.display()
            );
        }
        println!("cargo:rustc-cfg=bundled_media");
    }
    #[cfg(windows)]
    {
        println!("cargo:rerun-if-changed=assets/filepika.ico");
        println!("cargo:rerun-if-changed=assets/icon.rc");
        // Release CI stamps the crate version before compiling. Keep both
        // VERSIONINFO representations in sync with the updater's version.
        let version = env!("CARGO_PKG_VERSION");
        let numeric = [
            env!("CARGO_PKG_VERSION_MAJOR"),
            env!("CARGO_PKG_VERSION_MINOR"),
            env!("CARGO_PKG_VERSION_PATCH"),
        ]
        .map(|part| {
            part.parse::<u16>()
                .expect("Windows version component exceeds 65535")
                .to_string()
        })
        .join(",");
        let resource = include_str!("assets/icon.rc")
            .replace("@NUMERIC_VERSION@", &numeric)
            .replace("@VERSION@", version);
        let path =
            std::path::PathBuf::from(std::env::var_os("OUT_DIR").unwrap()).join("filepika.rc");
        std::fs::write(&path, resource).expect("write Windows resources");
        embed_resource::compile(path, embed_resource::NONE)
            .manifest_required()
            .expect("embed FilePika icon and version information");
    }
}
