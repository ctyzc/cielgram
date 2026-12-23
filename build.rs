fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    // ntgcalls-sys 4.0.0-rc02 не называет эти две системные библиотеки, и без них не слинковать.
    println!("cargo:rustc-link-lib=dylib=shell32");
    println!("cargo:rustc-link-lib=dylib=shlwapi");
}
