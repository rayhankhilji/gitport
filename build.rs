// Embeds every file under clients/ and overlays/ so adding an agent client or an overlay is a
// data-only change (no Rust edits).
use std::{env, fs, path::Path};

fn walk(dir: &Path, base: &Path, out: &mut Vec<(String, String)>) {
    let Ok(rd) = fs::read_dir(dir) else { return };
    let mut entries: Vec<_> = rd.flatten().collect();
    entries.sort_by_key(|e| e.path());
    for e in entries {
        let p = e.path();
        if p.is_dir() {
            walk(&p, base, out);
        } else if p.extension().and_then(|x| x.to_str()) == Some("toml") {
            let rel = p.strip_prefix(base).unwrap().with_extension("");
            let key = rel.to_string_lossy().replace('\\', "/");
            out.push((
                key,
                p.canonicalize()
                    .unwrap()
                    .to_string_lossy()
                    .replace('\\', "/"),
            ));
        }
    }
}

fn main() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let mut code = String::new();
    for (name, dir) in [("CLIENTS", "clients"), ("OVERLAYS", "overlays")] {
        let d = root.join(dir);
        println!("cargo:rerun-if-changed={}", d.display());
        let mut files = vec![];
        walk(&d, &d, &mut files);
        code.push_str(&format!("pub static {name}: &[(&str, &str)] = &[\n"));
        for (k, path) in files {
            println!("cargo:rerun-if-changed={path}");
            code.push_str(&format!("    ({k:?}, include_str!({path:?})),\n"));
        }
        code.push_str("];\n");
    }
    fs::write(
        Path::new(&env::var("OUT_DIR").unwrap()).join("embedded.rs"),
        code,
    )
    .unwrap();
}
