use std::{collections::BTreeSet, env, fs, path::PathBuf};

fn main() {
    const INDEX: &str = "assets/device-photos.tsv";
    println!("cargo:rerun-if-changed={INDEX}");
    let root = PathBuf::from(env::var_os("CARGO_MANIFEST_DIR").unwrap());
    let index = fs::read_to_string(root.join(INDEX)).expect("read device photo index");
    let names: BTreeSet<_> = index
        .lines()
        .filter(|line| !line.is_empty() && !line.starts_with('#'))
        .map(|line| line.split('\t').nth(4).expect("photo index file column"))
        .collect();
    let mut code = String::from(
        "fn embedded_photo(name: &str) -> Option<&'static [u8]> {\n    match name {\n",
    );
    for name in names {
        let stem = name.strip_suffix(".webp").expect("WebP photo filename");
        assert!(!stem.is_empty() && stem.bytes().all(|byte| byte.is_ascii_hexdigit()));
        let path = format!("assets/photos/{name}");
        println!("cargo:rerun-if-changed={path}");
        code.push_str(&format!(
            "        {name:?} => Some(include_bytes!(concat!(env!(\"CARGO_MANIFEST_DIR\"), \"/{path}\"))),\n",
        ));
    }
    code.push_str("        _ => None,\n    }\n}\n");
    let out = PathBuf::from(env::var_os("OUT_DIR").unwrap());
    fs::write(out.join("device_photos.rs"), code).expect("write embedded photo index");
}
