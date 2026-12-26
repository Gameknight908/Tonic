//! Load an arm64 shared object and print what the loader did, to compare with
//! `llvm-readelf -r`: `cargo run -p cordial-win --example elfinfo -- lib.so`.
//! Imports are answered with a dummy address; nothing is executed.

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let path = std::env::args().nth(1).ok_or("usage: elfinfo <arm64 .so>")?;
    let file = std::fs::read(path)?;
    let mut arena = cordial_win::mem::Arena::new(1 << 30).map_err(|e| format!("{e:?}"))?;
    let mut imports = std::collections::BTreeSet::new();
    let image = cordial_win::elf::load(&file, &mut arena, &mut |name| {
        imports.insert(name.to_string());
        Some(0x1000)
    })?;
    println!("mapped {} bytes; needs {}", image.len, image.needed.join(" "));
    println!("{:?}", image.counts);
    println!("imports {} exports {} constructors {}", imports.len(), image.exports.len(), image.init.len());
    Ok(())
}
