//! What the owner's Codex configuration says, where Switchyard's command line would go over it.

use std::path::Path;

/// Whether a `config.toml` that Codex reads for this folder names `tools.update_plan`, on or off:
/// the owner's, the system's, or one of the repository.
pub fn names_plan_tool(codex_home: &Path, cwd: &Path) -> bool {
    any_config(codex_home, cwd, |config| {
        let tool = |table: &toml::Table| {
            table
                .get("tools")
                .and_then(|tools| tools.get("update_plan"))
                .is_some()
        };
        names(config, tool)
    })
}

/// Whether one of them sets `developer_instructions`: `-c` would replace the owner's.
pub fn names_instructions(codex_home: &Path, cwd: &Path) -> bool {
    any_config(codex_home, cwd, |config| {
        names(config, |table| table.contains_key("developer_instructions"))
    })
}

fn any_config(codex_home: &Path, cwd: &Path, look: impl Fn(&toml::Table) -> bool) -> bool {
    let mut files = vec![
        codex_home.join("config.toml"),
        Path::new("/etc/codex/config.toml").to_path_buf(),
    ];
    files.extend(cwd.ancestors().map(|dir| dir.join(".codex/config.toml")));
    files.iter().any(|file| {
        std::fs::read_to_string(file).is_ok_and(|text| {
            // One that cannot be read as TOML is not overruled either.
            toml::from_str::<toml::Table>(&text).map_or(true, |config| look(&config))
        })
    })
}

/// In the file itself or in the profile it chooses.
fn names(config: &toml::Table, named: impl Fn(&toml::Table) -> bool) -> bool {
    let profile = config
        .get("profile")
        .and_then(toml::Value::as_str)
        .and_then(|name| config.get("profiles")?.get(name)?.as_table());
    named(config) || profile.is_some_and(named)
}
