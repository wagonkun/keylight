//! Cargo runs this small program BEFORE it compiles the app.
//!
//! It puts `app.manifest`, the logo and the name inside the finished .exe.
//! Printing lines that start with `cargo:` is how a build script gives Cargo instructions.

fn main() {
    // `env!` reads a value while compiling: here, the project folder.
    let manifest = concat!(env!("CARGO_MANIFEST_DIR"), "\\app.manifest");

    // Only run this script again if one of these files changes.
    println!("cargo:rerun-if-changed=app.manifest");
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=assets/keylight.ico");

    // The logo, and the name that Windows shows in Task Manager.
    winresource::WindowsResource::new()
        .set_icon("assets/keylight.ico")
        .set("ProductName", "KeyLight")
        .set("FileDescription", "KeyLight")
        .compile()
        .expect("the logo could not be added");

    // Options for the linker, the tool that produces the .exe.
    println!("cargo:rustc-link-arg-bins=/MANIFEST:EMBED");
    println!("cargo:rustc-link-arg-bins=/MANIFESTUAC:NO"); // our file already covers admin rights
    println!("cargo:rustc-link-arg-bins=/MANIFESTINPUT:{manifest}");

    // A DLL is a file with functions that programs share. Normally Windows looks
    // for DLLs next to the .exe first, so a fake one in your Downloads folder
    // could run inside KeyLight. 0x800 = only look in System32.
    println!("cargo:rustc-link-arg-bins=/DEPENDENTLOADFLAG:0x800");
}
