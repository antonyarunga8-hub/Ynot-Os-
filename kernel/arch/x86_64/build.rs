//! Selects the linker script. The path is relative to the workspace root, which
//! is where Cargo runs the linker.

fn main() {
    println!("cargo::rerun-if-changed=linker.ld");
    println!("cargo::rustc-link-arg-bins=-Tkernel/arch/x86_64/linker.ld");
}
