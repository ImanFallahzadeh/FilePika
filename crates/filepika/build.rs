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

fn bundle_git() {
    println!("cargo:rustc-check-cfg=cfg(bundled_git)");
    println!("cargo:rerun-if-env-changed=FILEPIKA_GIT_DIR");
    let Some(dir) = std::env::var_os("FILEPIKA_GIT_DIR") else {
        return;
    };
    let (platform, hash) = match std::env::var("TARGET").unwrap().as_str() {
        "x86_64-pc-windows-msvc" => (
            "windows-x64",
            "1f5d4b9bea63233fdf76edd66b5b9555da12e5ca6769fc5bed2937a7d9bd4725",
        ),
        "x86_64-unknown-linux-gnu" => (
            "ubuntu-x64",
            "ec5d29407d0cf0a0cbd00bbd89b79a91a8213c03581893fcc5e3709387c9ca19",
        ),
        "x86_64-apple-darwin" => (
            "macOS-x64",
            "4522e2bdcc52c8f205f5fe561d337a24fa0a16d190ac47eb85fcc09a5fdb9da4",
        ),
        "aarch64-apple-darwin" => (
            "macOS-arm64",
            "50d3cc0c2370304a137f52083912607b458fd05b2e1fed323379a8d264b5582a",
        ),
        other => panic!("Unsupported Git target {other}"),
    };
    let file = std::path::absolute(dir)
        .unwrap()
        .join(format!("dugite-native-v2.56.1-43cd244-{platform}.tar.gz"));
    println!("cargo:rerun-if-changed={}", file.display());
    let data = std::fs::read(&file).expect("read pinned Git archive");
    assert_eq!(
        Sha256::digest(&data)
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect::<String>(),
        hash,
        "Unexpected Git archive"
    );
    println!("cargo:rustc-env=FILEPIKA_GIT_ARCHIVE={}", file.display());
    println!("cargo:rustc-cfg=bundled_git");
}

fn main() {
    println!("cargo:rustc-check-cfg=cfg(bundled_ocr)");
    println!("cargo:rerun-if-env-changed=FILEPIKA_OCR_DIR");
    if let Some(dir) = std::env::var_os("FILEPIKA_OCR_DIR") {
        let dir = std::path::absolute(dir).expect("absolute OCR directory");
        let exe = if std::env::var("CARGO_CFG_TARGET_OS").unwrap() == "windows" {
            "tesseract.exe"
        } else {
            "tesseract"
        };
        for (key, name) in [
            ("TESSERACT", exe),
            ("ENG", "eng.traineddata"),
            ("FAS", "fas.traineddata"),
            ("OCR_LICENSES", "OCR-licenses.tar.gz"),
        ] {
            let path = dir.join(name);
            assert!(
                path.is_file() && path.metadata().unwrap().len() > 0,
                "Missing {}",
                path.display()
            );
            println!("cargo:rerun-if-changed={}", path.display());
            println!("cargo:rustc-env=FILEPIKA_{key}={}", path.display());
        }
        println!("cargo:rustc-cfg=bundled_ocr");
    } else if std::env::var_os("FILEPIKA_RELEASE").is_some() {
        panic!("Release builds require FILEPIKA_OCR_DIR");
    }
    println!("cargo:rustc-check-cfg=cfg(bundled_smartctl)");
    println!("cargo:rerun-if-env-changed=FILEPIKA_SMARTCTL_DIR");
    println!("cargo:rerun-if-env-changed=FILEPIKA_RELEASE");
    if let Some(dir) = std::env::var_os("FILEPIKA_SMARTCTL_DIR") {
        let dir = std::path::absolute(dir).expect("absolute smartctl path");
        let exe = if std::env::var("CARGO_CFG_TARGET_OS").unwrap() == "windows" {
            "smartctl.exe"
        } else {
            "smartctl"
        };
        for (key, name) in [
            ("SMARTCTL", exe),
            ("SMARTCTL_LICENSE", "smartmontools-COPYING"),
        ] {
            let file = dir.join(name);
            assert!(
                file.is_file() && file.metadata().unwrap().len() > 0,
                "Missing {}",
                file.display()
            );
            println!("cargo:rerun-if-changed={}", file.display());
            println!("cargo:rustc-env=FILEPIKA_{key}={}", file.display());
        }
        println!("cargo:rustc-cfg=bundled_smartctl");
    } else if std::env::var_os("FILEPIKA_RELEASE").is_some() {
        panic!("Release builds require FILEPIKA_SMARTCTL_DIR");
    }
    bundle_git();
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
