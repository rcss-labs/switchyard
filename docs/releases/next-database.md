You can now give an agent a Postgres or MongoDB database, by name. The agent reads it with `yard query NAME` and is not shown the password.

## New

- **Databases beside the servers.** Press "Add database" in the agent's Servers panel. Postgres can sign in with a password or with an AWS login (SSO profile); MongoDB with a password.
- **Reads only.** Switchyard checks the login. A query is refused when the login can write, and a query only reads.
- **Certificates.** Public authority, a CA file, or one certificate that you accept. A database can also be reached through an SSH server of the agent.
- **Limits.** 30 seconds and 500 rows by default, and 1 MB for an answer. Columns that you hide are printed as `[hidden]`.
- **The guide.** [Databases](https://github.com/rcss-labs/switchyard/blob/main/docs/servers.md#databases) says what holds and what does not.

## Good to know

- **Not tested against a real AWS account.** RDS, Aurora and DocumentDB were not tried against a real AWS account.
- **The TLS library is new.** It needs a processor from about 2015 or later, or a 64-bit ARM one with crypto instructions (not a Raspberry Pi 4). The guide has the list.
- **Hiding is no barrier.** A query can rename a column, and then the value is shown.
- **This is access, not a lock.** The agent runs as you. Only a login on the database that can only read holds against an agent that goes around `yard`.
- **The root certificates' list** comes from Mozilla's roots as data, under the licence CDLA-Permissive-2.0.
- **Agents on hosts:** update Switchyard on your hosts before an agent there reads a database.
- **Before you update back:** remove the databases with the servers. An older version shows a database as a server of an unknown protocol.
