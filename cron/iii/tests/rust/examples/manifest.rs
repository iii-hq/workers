//! What the Rust worker says of each of its functions: its id, its title and its description.
fn main() {
    for f in real::manifest::build_manifest().functions {
        let title = real::titles::metadata(f.id)["title"]
            .as_str()
            .unwrap_or("")
            .to_string();
        println!("{}\t{title}\t{}", f.id, f.description);
    }
}
