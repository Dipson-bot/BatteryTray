fn main() {
    // the version is kept only in Cargo.toml
    let v = std::env::var("CARGO_PKG_VERSION").unwrap();
    let macros = [format!("VERSION_NUMBERS={},0", v.replace('.', ",")), format!("VERSION_TEXT=\"{v}\"")];
    embed_resource::compile("app.rc", &macros).manifest_required().unwrap();
}
