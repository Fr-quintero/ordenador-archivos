fn main() {
    println!("cargo:rerun-if-changed=assets/ordenar.ico");
    #[cfg(windows)]
    {
        let mut res = winresource::WindowsResource::new();
        if std::path::Path::new("assets/ordenar.ico").exists() {
            res.set_icon("assets/ordenar.ico");
        }
        let _ = res.compile();
    }
}
