// Repair a damaged recording, optionally specifying missing HEVC depth.
use bear_player::RepairDepth;
use std::path::PathBuf;

fn usage() -> ! {
    eprintln!("Usage: repair [--depth auto|8|10|both] BAD [HEALTHY] OUTPUT");
    std::process::exit(2)
}

fn depth(list: &[PathBuf]) -> (RepairDepth, &[PathBuf]) {
    if !list.first().is_some_and(|p| p.as_os_str() == "--depth") {
        return (RepairDepth::Auto, list);
    }
    let mode = match list.get(1).and_then(|p| p.to_str()) {
        Some("auto") => RepairDepth::Auto,
        Some("8") => RepairDepth::Eight,
        Some("10") => RepairDepth::Ten,
        Some("both") => RepairDepth::Both,
        _ => usage(),
    };
    (mode, &list[2..])
}

fn main() {
    let list: Vec<_> = std::env::args_os().skip(1).map(PathBuf::from).collect();
    let (mode, files) = depth(&list);
    let (damaged, healthy, out) = match files {
        [a, b] => (a, None, b),
        [a, b, c] => (a, Some(&**b), c),
        _ => usage(),
    };
    let verbose = std::env::var_os("BEAR_VERBOSE").is_some();
    let report = |text: String| {
        if verbose {
            eprintln!("{text}")
        }
    };
    let options = bear_player::RepairOptions {
        depth: mode,
        cancel: Default::default(),
        report: &report,
    };
    match bear_player::repair_with_depth(damaged, healthy, out, options) {
        Ok(r) if r.path != *out => println!("{}: {}", r.text, r.path.display()),
        Ok(r) => println!("{}", r.text),
        Err(e) => {
            println!("{e}");
            std::process::exit(1)
        }
    }
}
