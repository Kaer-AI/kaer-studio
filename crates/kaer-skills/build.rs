//! Rebuild the crate whenever the embedded built-in skills change.
//! `include_dir!` cannot tell cargo about the files it reads on stable Rust.

fn main() {
    println!("cargo:rerun-if-changed=../../skills");
    println!("cargo:rerun-if-changed=build.rs");
}
