//! Windows: put MOHAN's icon and name into the program file (Explorer, taskbar, Task Manager).
//! On every other system this does nothing.
fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    #[cfg(windows)]
    {
        println!("cargo:rerun-if-changed=../../packaging/windows/mohan.ico");
        if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
            let mut res = winresource::WindowsResource::new();
            res.set_icon("../../packaging/windows/mohan.ico");
            res.set("ProductName", "MOHAN");
            res.set("FileDescription", "MOHAN");
            if let Err(e) = res.compile() {
                println!("cargo:warning=the icon was not added to the program file: {e}");
            }
        }
    }
}
