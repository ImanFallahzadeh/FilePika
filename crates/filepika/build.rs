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

fn bundle_llm() {
    use std::{env, fs, io::Write, path::PathBuf};
    println!("cargo:rustc-check-cfg=cfg(bundled_llm)");
    println!("cargo:rerun-if-env-changed=FILEPIKA_LLM_DIR");
    let Some(dir) = env::var_os("FILEPIKA_LLM_DIR") else {
        assert!(
            env::var_os("FILEPIKA_RELEASE").is_none(),
            "Official releases require FILEPIKA_LLM_DIR"
        );
        return;
    };
    let dir = std::path::absolute(dir).unwrap();
    let exe = if env::var("CARGO_CFG_TARGET_OS").unwrap() == "windows" {
        "filepika-llm.exe"
    } else {
        "filepika-llm"
    };
    for (key, name) in [("MODEL", "model.gguf"), ("RUNNER", exe)] {
        let source = dir.join(name);
        println!("cargo:rerun-if-changed={}", source.display());
        let bytes = fs::read(&source).expect("Missing local inference bundle");
        assert!(!bytes.is_empty());
        if key == "MODEL" {
            assert_eq!(
                Sha256::digest(&bytes)
                    .iter()
                    .map(|b| format!("{b:02x}"))
                    .collect::<String>(),
                "bcc3af2849ad6095af57e9b5cd43775256efdc66e306acb529172f92d0c04b03",
                "Unexpected SmolLM2 model"
            );
        }
        let dest = PathBuf::from(env::var_os("OUT_DIR").unwrap()).join(format!("{key}.gz"));
        let mut compressed = flate2::write::GzEncoder::new(
            fs::File::create(&dest).unwrap(),
            flate2::Compression::fast(),
        );
        compressed.write_all(&bytes).unwrap();
        compressed.finish().unwrap();
        println!("cargo:rustc-env=FILEPIKA_LLM_{key}={}", dest.display());
    }
    println!("cargo:rustc-cfg=bundled_llm");
}

fn verify_vision_models() {
    for (name, expected) in [
        (
            "nanodet",
            "4b82da9944b88577175ee23a459dce2e26e6e4be573def65b1055dc2d9720186",
        ),
        (
            "yunet",
            "8f2383e4dd3cfbb4553ea8718107fc0423210dc964f9f4280604804ed2552fa4",
        ),
    ] {
        let path = format!("assets/lens/{name}.onnx");
        println!("cargo:rerun-if-changed={path}");
        let data = std::fs::read(&path).expect("Missing bundled vision model");
        let actual: String = Sha256::digest(&data)
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect();
        assert_eq!(actual, expected, "Unexpected contents of {path}");
    }
}

fn main() {
    verify_vision_models();
    bundle_llm();
    #[cfg(target_os = "macos")]
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("macos") {
        println!("cargo:rerun-if-changed=src/touch_id.m");
        cc::Build::new()
            .file("src/touch_id.m")
            .flag("-fobjc-arc")
            .flag("-fblocks")
            .compile("filepika_touch_id");
        println!("cargo:rustc-link-lib=framework=LocalAuthentication");
        println!("cargo:rustc-link-lib=framework=Foundation");
    }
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
