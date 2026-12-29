fn main() {
    #[cfg(windows)]
    {
        let mut res = winresource::WindowsResource::new();
        res.set("ProductName", "Anchor");
        res.set("FileDescription", "Anchor — Forge Account Manager");
        res.set("LegalCopyright", "Copyright (c) 2026 sh1neiNouzen86");
        if let Err(e) = res.compile() {
            println!("cargo:warning=winresource skipped: {}", e);
        }
    }
}
