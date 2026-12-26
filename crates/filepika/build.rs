use sha2::{Digest, Sha256};

// Official rclone v1.76.1 archives. The build must never accept a different
// architecture or an unverified download, even when building outside CI.
fn bundle_rclone() {
    println!("cargo:rustc-check-cfg=cfg(bundled_rclone)");
    println!("cargo:rerun-if-env-changed=FILEPIKA_RCLONE_DIR");
    let Some(dir) = std::env::var_os("FILEPIKA_RCLONE_DIR") else {
        return;
    };
    let (platform, digest) = match std::env::var("TARGET").unwrap().as_str() {
        "x86_64-pc-windows-msvc" => (
            "windows-amd64",
            "dd427474e0cdb8bf1461c742340c893f153ec7bede92e5c1c80659248ec1dfa8",
        ),
        "x86_64-unknown-linux-gnu" => (
            "linux-amd64",
            "76e009a1d5d9325eeec3f9e0f6140c48f7b06a8cc66cec4d8ce8f1024ffa6c31",
        ),
        "x86_64-apple-darwin" => (
            "osx-amd64",
            "e87e6578a46f1f4fc6c47f06cc998b738c6ef4499ead8409f1a85fef63386213",
        ),
        "aarch64-apple-darwin" => (
            "osx-arm64",
            "f8a11796fca19cf93e8f2ea9975c63ce976b48975af3f3ccf734441479eac292",
        ),
        other => panic!("Unsupported rclone target {other}"),
    };
    let name = format!("rclone-v1.76.1-{platform}");
    let file = std::path::absolute(dir)
        .unwrap()
        .join(format!("{name}.zip"));
    println!("cargo:rerun-if-changed={}", file.display());
    let data = std::fs::read(&file).expect("read pinned rclone archive");
    assert_eq!(
        Sha256::digest(&data)
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect::<String>(),
        digest,
        "Unexpected rclone archive"
    );
    println!("cargo:rustc-env=FILEPIKA_RCLONE_ARCHIVE={}", file.display());
    println!("cargo:rustc-env=FILEPIKA_RCLONE_ROOT={name}");
    println!("cargo:rustc-cfg=bundled_rclone");
}

fn main() {
    bundle_rclone();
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
