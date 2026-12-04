fn main() {
    println!("{} {}", fixture_dep::greeting(), env!("CARGO_PKG_VERSION"));
}
