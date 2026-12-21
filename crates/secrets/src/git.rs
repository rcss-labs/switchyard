use crate::{Broker, SecretsError};

impl Broker {
    /// Git credential helper protocol. `get` answers only for `protocol=https` and a
    /// host exactly equal to a granted host; anything else yields empty output so git
    /// falls through. `store` and `erase` do nothing.
    pub fn git_credential(&self, operation: &str, input: &str) -> Result<String, SecretsError> {
        match operation {
            "store" | "erase" => return Ok(String::new()),
            "get" => {}
            _ => return Err(SecretsError::InvalidInput("unknown git operation".into())),
        }
        let (mut protocol, mut host) = (None::<&str>, None::<&str>);
        for line in input.lines() {
            if line.is_empty() {
                break;
            }
            let Some((key, value)) = line.split_once('=') else {
                continue;
            };
            let slot = match key {
                "protocol" => &mut protocol,
                "host" => &mut host,
                _ => continue,
            };
            if slot.is_some() {
                return Ok(String::new()); // ambiguous input
            }
            *slot = Some(value);
        }
        let (Some("https"), Some(host)) = (protocol, host) else {
            return Ok(String::new());
        };
        let Some(grant) = self
            .git_hosts
            .iter()
            .find(|g| g.host.eq_ignore_ascii_case(host))
        else {
            return Ok(String::new());
        };
        let token = self.resolve(&grant.binding)?;
        Ok(format!(
            "username={}\npassword={}\n\n",
            grant.username,
            token.expose()
        ))
    }
}
