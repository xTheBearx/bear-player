// Usage: repair DAMAGED HEALTHY OUTPUT
fn main() {
    let a: Vec<_> = std::env::args()
        .skip(1)
        .map(std::path::PathBuf::from)
        .collect();
    match bear_player::repair(&a[0], &a[1], &a[2], Default::default()) {
        Ok(s) => println!("{s}"),
        Err(e) => {
            println!("{e}");
            std::process::exit(1)
        }
    }
}
