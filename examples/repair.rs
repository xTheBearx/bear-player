// Usage: repair DAMAGED [HEALTHY] OUTPUT
fn main() {
    let list = std::env::args_os().skip(1);
    let list: Vec<_> = list.map(std::path::PathBuf::from).collect();
    let (damaged, healthy, out) = match &list[..] {
        [a, b] => (a, None, b),
        [a, b, c] => (a, Some(&**b), c),
        _ => {
            println!("Usage: repair DAMAGED [HEALTHY] OUTPUT");
            std::process::exit(2)
        }
    };
    let verbose = std::env::var_os("BEAR_VERBOSE").is_some();
    let report = |text: String| {
        if verbose {
            eprintln!("{text}")
        }
    };
    match bear_player::repair(damaged, healthy, out, Default::default(), &report) {
        Ok((path, text)) if path != *out => println!("{text}: {}", path.display()),
        Ok((_, text)) => println!("{text}"),
        Err(e) => {
            println!("{e}");
            std::process::exit(1)
        }
    }
}
