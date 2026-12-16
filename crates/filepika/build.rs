fn main() {
    #[cfg(windows)]
    {
        println!("cargo:rerun-if-changed=assets/filepika.ico");
        println!("cargo:rerun-if-changed=assets/icon.rc");
        embed_resource::compile("assets/icon.rc", embed_resource::NONE)
            .manifest_required()
            .expect("embed the FilePika executable icon");
    }
}
