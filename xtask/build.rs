fn main() {
    // Select the same native target explicitly for the nested Cargo build.
    println!(
        "cargo:rustc-env=HOST_TARGET={}",
        std::env::var("TARGET").unwrap()
    );
}
