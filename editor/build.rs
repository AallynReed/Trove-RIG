fn main() {
    println!("cargo:rerun-if-changed=icons/icon.ico");
    #[cfg(windows)]
    winresource::WindowsResource::new()
        .set_icon("icons/icon.ico")
        .set("ProductName", "Trove-RIG")
        .set("FileDescription", "Trove-RIG")
        .compile()
        .expect("the icon");
}
