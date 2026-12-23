//! What the owner's Codex configuration says, where Switchyard's command line would go over it.

use std::path::Path;

/// Whether a `config.toml` that Codex reads for this folder names `tools.update_plan`, on or off:
/// the owner's, the system's, or one of the repository.
pub fn names_plan_tool(codex_home: &Path, cwd: &Path) -> bool {
    let mut files = vec![
        codex_home.join("config.toml"),
        Path::new("/etc/codex/config.toml").to_path_buf(),
    ];
    files.extend(cwd.ancestors().map(|dir| dir.join(".codex/config.toml")));
    files.iter().any(|file| {
        std::fs::read_to_string(file).is_ok_and(|text| {
            // One that cannot be read as TOML is not overruled either.
            toml::from_str::<toml::Table>(&text).map_or(true, |config| names_it(&config))
        })
    })
}

fn names_it(config: &toml::Table) -> bool {
    let named = |table: &toml::Table| {
        table
            .get("tools")
            .and_then(|tools| tools.get("update_plan"))
            .is_some()
    };
    let profile = config
        .get("profile")
        .and_then(toml::Value::as_str)
        .and_then(|name| config.get("profiles")?.get(name)?.as_table());
    named(config) || profile.is_some_and(named)
}
