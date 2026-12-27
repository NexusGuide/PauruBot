fn main() {
    let path = "../../pyproject.toml";
    println!("cargo:rerun-if-changed={path}");
    let config = std::fs::read_to_string(path).expect("pyproject.toml");
    let version = config
        .lines()
        .find_map(|line| {
            line.strip_prefix("version = \"")
                .and_then(|s| s.strip_suffix('"'))
        })
        .expect("project version");
    println!("cargo:rustc-env=PAURU_VERSION={version}");
}
