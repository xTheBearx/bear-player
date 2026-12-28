fn main() {
    for p in std::env::args().skip(1) {
        println!("{}", bear_player::dump(std::path::Path::new(&p)))
    }
}
