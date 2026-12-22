fn main() {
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
