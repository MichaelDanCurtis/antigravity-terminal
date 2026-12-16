use std::path::Path;

fn main() {
    println!("cargo:rerun-if-changed=ui/dist/index.html");
    let ui_path = Path::new("ui/dist/index.html");
    if !ui_path.exists() {
        panic!(
            "ui/dist/index.html is missing. Run `cd ui && npm install && npm run build` before building the Rust binary."
        );
    }
}
