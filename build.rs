//! Gives the Windows exe its icon. Other platforms need nothing here.

fn main() {
    println!("cargo:rerun-if-changed=packaging/windows/cratedig.ico");
    // `cfg(windows)` is the machine building; the resource compiler only
    // runs there, for a Windows target.
    #[cfg(windows)]
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        let mut res = winresource::WindowsResource::new();
        res.set_icon("packaging/windows/cratedig.ico");
        res.set("ProductName", "Pro Elite Sample Browser");
        res.set("FileDescription", "Pro Elite Sample Browser");
        res.compile().expect("couldn't add the icon to the exe");
    }
}
