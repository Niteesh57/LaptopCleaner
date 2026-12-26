fn main() {
    println!("cargo:rerun-if-changed=assets/icon.ico");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    let mut r = winresource::WindowsResource::new();
    r.set_icon("assets/icon.ico");
    r.set("ProductName", "Laptop Cleaner");
    r.set("FileDescription", "Laptop Cleaner");
    if let Err(e) = r.compile() {
        println!("cargo:warning=The program will have no icon: {e}");
    }
}
