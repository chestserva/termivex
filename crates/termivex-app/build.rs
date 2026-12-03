fn main() {
    #[cfg(windows)]
    {
        println!("cargo:rerun-if-changed=../../assets/icons/icon.ico");
        let mut res = winresource::WindowsResource::new();
        res.set_icon("../../assets/icons/icon.ico");
        res.set("ProductName", "Termivex");
        res.set(
            "FileDescription",
            "Termivex — Native GPU-Accelerated SSH & Terminal Manager",
        );
        res.set("CompanyName", "Termivex");
        if let Err(err) = res.compile() {
            println!("cargo:warning=Failed to embed Windows icon resource: {err}");
        }
    }
}
