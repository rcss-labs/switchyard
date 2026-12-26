# Read-only database login for an agent

**Status.** For the owner to approve, 2026-12-26. Nothing is built. It builds on "Servers of an agent"
(`2026-12-26-agent-servers-design.md`) and uses its words.

**What the owner gets, and why.** An agent that looks for a bug needs to look at data. Today that means a
connection string with its password in a chat, and a full client. Instead: a database beside the
servers in the agent's "Servers" panel, Postgres or MongoDB, with a name. The agent runs
`yard query NAME 'SELECT …'` and gets rows. Switchyard logs in, runs that one statement so that it cannot write,
cuts the answer, and says whether the login itself can write.

**Goals**
- Postgres and MongoDB; also RDS, Aurora and DocumentDB.
- The agent asks by name and is never shown the password.
- Read only twice over: a login that can only read, checked by Switchyard, and a query that Switchyard runs itself.
- Limits on time, rows and size; verified TLS; a database behind an SSH server the agent has; agents on other computers.

**Not goals**
- A session: no `psql`, no `mongosh`, no transaction over several calls.
- Writing. Creating a login or a grant: the owner does that.
- MySQL, SQLite, Redis; `mongodb+srv` names; Kerberos, client certificates; recognising personal data.

**Must not happen.** A password, token or AWS key in a command line, variable, file, log or answer to the agent. A login
sent before the certificate is verified. A result or statement kept by Core or an app. Two statements in one call.

## Approaches

| | Cost |
|---|---|
| **A. `yard` speaks to the database itself, in Rust, where the agent runs (chosen)** | The only way in which Switchyard adds a barrier of its own and can cut the answer. Two small clients to keep (on `postgres-protocol` and `bson`), and TLS without a C compiler: the open risk. |
| B. `yard` starts `psql` and `mongosh` | Little code. The agent's text is a program for those clients (`\!`, `COMMIT; DROP`, JavaScript): read only rests on the login alone. |
| C. Core runs the query with the full drivers | The password never leaves Core, and Core may use C. Results pass through Core, and hosts and private networks need a new byte stream through the Runner. |

A is chosen. C stays possible behind the same command.

**A third protocol, not a thing of its own.** A database has what a server has: a name for one agent, address,
port, user, a secret in the key store, a certificate to accept, a state, a life that ends with the agent. The stored `protocol` was left open for this. So: the same list, methods and panel, two new protocols
(`postgres`, `mongodb`) and one new command. A second panel would copy much of Core's servers code and three forms.

## What the owner sees

```
 Servers                                         [Add server] [Add database]
 db1      SSH       deploy@db1.internal                      Ready · 14:02
 orders   Postgres  agent_ro@orders.internal / shop     Reads only · 14:05
          through db1 · 30 s, 500 rows                 [Try] [Edit] [Remove]
 events   MongoDB   reader@10.0.4.9 / events           This login can write
   It may insert and remove in "events".
```

```
 Add database
 Name         [orders         ]  The agent uses this name: yard query orders
 Kind         [Postgres v]   Address [orders.internal]   Port [    ]
 Database     [shop           ]  User name [agent_ro    ]
 Sign in with (o) Password  ( ) AWS login (SSO profile)
 Password     [********       ]  Kept in KWallet. The agent is not shown it.
 Reach it     [through db1 v]    Directly, or through an SSH server of this agent
 Certificate  [A CA file v]      Public authority · A CA file · This certificate only · None (only through a server)
 Limits       [30] seconds  [500] rows
 Hide columns [email, phone, *name*]
 How to make a login that can only read             [Cancel] [Save and try]
```

- "How to make…" shows a text to copy (`GRANT pg_read_all_data`, or `SELECT` on chosen tables; the role `read`). Switchyard never runs it.
- "AWS login": a profile and a region; SSO profiles only, as in the AWS Inbox.
- "Try" logs in and checks the login. The row never shows data.

## How an agent asks

```
yard servers                         lists databases too
yard query NAME 'SELECT …'           one statement; from stdin when left out
yard query NAME '{"find":"orders","filter":{"state":"stuck"}}'    MongoDB: one command, as JSON
   --rows N  --timeout S   up to the owner's limits      --json   one object per row
```

Output: a header line and rows, separated by tabs; stderr says how it ended. Exit code 0, or 255 with `yard query:`
and a sentence. `yard connect orders` answers "orders is a database. Use `yard query orders`."

Agents are told: "A database is read with `yard query NAME 'STATEMENT'`: one statement, read only, answers
are cut. Ask for counts and the columns you need, not whole rows of people."

## What makes it read only

An agent runs as the owner. It can take the password from the key store, or ask Core as `yard` does, and use a
client of its own. **So only the login on the database holds against an agent that goes around `yard`.**
What `yard` does holds for an agent that uses it.

| Layer | Holds | Does not hold |
|---|---|---|
| **A login that can only read**, made by the owner | Against every way, also around `yard`. | What was granted by mistake or later. Functions with their owner's rights. Load and locks. |
| **`yard` runs the statement** | Postgres: `BEGIN READ ONLY`, a `SELECT 1` of ours, the agent's text through the extended protocol, which takes one statement, then `ROLLBACK` and the end of the connection. Tried with a login that may write: no `INSERT`, DDL, `nextval`, temporary table, `SELECT FOR UPDATE`, `EXPLAIN ANALYZE INSERT`, `DO` block or definer function writes; after our `SELECT 1` the mode cannot be switched. | What is no table write. `COPY … TO PROGRAM` and server files, for a superuser or the roles `pg_execute_server_program` and `pg_write_server_files` (tried: it ran). `dblink` with another login. `LOCK TABLE … ACCESS EXCLUSIVE` for a login with that right (tried). Ending sessions, advisory locks. |
| `default_transaction_read_only` on the role or session | Nothing by itself. Tried: `SET … = off` and `BEGIN READ WRITE` both write. `yard` sets it anyway. | |
| **MongoDB: a list of commands** | The agent's text is a document, not a program. Allowed: `find`, `aggregate`, `count`, `distinct`, `listCollections`, `listIndexes`, `listDatabases`, `collStats`, `dbStats`, and `explain` of these. Refused anywhere in it: `$out`, `$merge`, `$where`, `$function`, `$accumulator`. | MongoDB has no read-only session: around `yard` only the role holds. |
| Server-side JavaScript | It cannot write. It costs CPU, so it is refused. | |

**The check of the login**, at every "Try", and before a query when the last check is older than a day:
- *Postgres*: one fixed query on `pg_roles` and the `has_*_privilege` functions. It names: superuser, `CREATEROLE`, `CREATEDB`, replication, predefined roles other than the reading ones, `INSERT`, `UPDATE`, `DELETE` or `TRUNCATE` on any table, `CREATE` on a schema or the database, objects it owns.
- *MongoDB*: `connectionStatus` with `showPrivileges`. Every action outside a list of reading actions is named.
- A login that can write is `needs_you`, and `yard query` refuses it. Noted without refusing: definer functions it may call, `dblink` or `postgres_fdw` installed.
- The check sees that moment, not what a function does. The row says "Reads only", never "safe".

## Limits

- **Time**: 10 seconds to connect; 30 for the statement (`statement_timeout`, `maxTimeMS`), then `yard` cancels. Tried: a statement cannot lift its own timeout.
- **Rows**: 500, asked for in the protocol (`Execute`, `limit`, a last `$limit`), so the rest is never sent. **Size**: 1 MB; a value over 2,000 characters is cut with `…`.
- The owner sets time and rows per database, at most 600 seconds and 10,000 rows. One connection per call, 4 at once.
- **No limit on load.** A 30-second scan is a scan, and a read makes an `ALTER TABLE` wait, with everything behind it. The form says: "Use a replica if you have one."

## Certificates, and the way there

- **Public authority**: the usual roots, built in. **A CA file**: Core keeps the text of a PEM file the owner chooses; the way for RDS and DocumentDB. Both verify chain and name.
- **This certificate only**: accepted in the app by its fingerprint, as for RDP.
- **Passwords**: SCRAM where offered. MD5 or a clear password (an AWS token is one) only inside verified TLS.
- **Through a server** (a jump host of the owner's SSH configuration works as today): `yard` starts the `ssh` of `yard connect` with `-W ADDRESS:PORT` and speaks through it. That server's key, password and refusal rules apply unchanged; TLS runs inside. The server must allow TCP forwarding.

## AWS

- **RDS and Aurora Postgres**: `yard` runs `aws rds generate-db-auth-token … --profile NAME --region REGION` where the agent runs and uses the answer as the password. It lives 15 minutes and is never stored. The database user needs the role `rds_iam`.
- Only SSO profiles. No role is assumed; `aws sso login` is never run.
- **DocumentDB**: by password first. Its AWS login (`MONGODB-AWS`, 5.0 instance clusters only) needs AWS keys in `yard`'s memory and request signing of our own: the last task, perhaps a release later.
- DocumentDB answers inside its VPC only: "through a server" gets there.

## Personal data

A result then stands in the chat with the AI provider, in the agent's transcript on disk, and in what Switchyard
indexes of it. Switchyard cannot tell a name from a product.
- What holds: a login that may not read those columns (a column grant, a view).
- **Hide columns**: values of result columns or MongoDB fields whose name matches are printed as `[hidden]`. It catches `SELECT *` and is no barrier: `SELECT email AS e` goes through, and the form says so.

## Data and calls (all additive)

- `Server` and `ServerInput` gain `database`, `tls: {mode, ca?}`, `through?` (a server's id), `aws?: {profile, region}`, `limits: {seconds, rows}`, `hide: string[]`; `Server` also `access?: {checked_at, reads_only, findings: string[]}`. `auth` gains `aws_sso`.
- `Servers` gains `database_protocols`; `protocols` stays, so an older app offers nothing it cannot fill in.
- `servers.secret` with the prompt `postgres` or `mongodb`; `servers.host_key` carries a pinned certificate; `servers.result` gains `access`.
- Capability `databases`. The same row of `session_servers`; nothing to migrate. Names and the limit of 20 are shared with the servers. A server that a database goes through cannot be removed.
- Hosts: the four methods the Runner passes on today suffice. An older Runner: "Update Switchyard on COMPUTER to use databases."

## Failures

Owner and agent read the same sentence.

| What happens | Sentence |
|---|---|
| Login refused | The database refused the login. |
| The login can write | This login can write: WHAT. Use a login that can only read. |
| Certificate | The certificate of ADDRESS is not signed by the chosen authority. / The certificate has changed. / ADDRESS offers no TLS. Nothing was sent. |
| Not one reading statement | One statement at a time. / `$out` writes. yard query only reads. |
| Time, rows, size | Stopped after 30 seconds. / 500 rows shown; there are more. / Cut at 1 MB. |
| AWS | The AWS login of NAME has expired. Run `aws sso login --profile NAME` on COMPUTER. |

## Tests

- **Throwaway containers** of Postgres and MongoDB, as `scripts/servers-real.sh` does it: every row of the tables above, with a login that can write and one that cannot; the secret in no argument, variable, file or log; a CA, a pinned and a changed certificate; through an `sshd`.
- **Recorded conversations** where no container helps: an RDS token (a stand-in `aws`), DocumentDB, `MONGODB-AWS`.
- The form and rows in pictures, alike in the three apps. Never a real database, AWS account or the owner's Core.

**Done when** those pass and the owner has seen an agent count rows in a database of their own.

## Size

Twelve tasks. 1 first; then 2 to 11 side by side; 12 last.

1. Try TLS without a C compiler. Half a day; it decides task 5.
2. Contract and Core: fields, rules, `access`, the told text, the version gate.
3. `yard`: the Postgres client, the read-only run, limits, output. 4. The MongoDB client and its command list.
5. `yard`: TLS, the certificate ways, "through a server". 6. The two checks of the login, and the texts to copy.
7. AWS login for Postgres. 8. AWS login for DocumentDB. 9, 10, 11. KDE, GNOME, macOS: form and rows.
12. The container tests and the docs.

**Shared with other work:** `crates/proto`; `crates/core/src/engine/servers/{book,secret}.rs`, `taught.rs`;
`crates/yard/src/{commands,connect,servers}.rs`; `Cargo.lock`; each app's Servers form, row and tab (the servers
release, the macOS settings branch); docs/api.md (all five designs).

## Calls we made

| Call | If it is wrong |
|---|---|
| Databases are protocols in the Servers list. | A panel of their own is a new view on the same rows. |
| A login that can write is refused; there is no "use it anyway". | The owner makes a second login. |
| TLS in pure Rust: `rustls` with `rustls-graviola`, which calls itself "very new" and needs a 64-bit Intel or ARM processor of about 2015 or later; else `rustls-rustcrypto`, a pre-release. | If task 1 finds neither good enough, TLS moves into Core (approach C) for agents on this computer, and hosts wait. |

## Facts

Tried on 2026-12-26 with PostgreSQL 19.0 in a throwaway container: every "tried" above; `COMMIT` in a `DO` block
or procedure fails inside our transaction.

Read on 2026-12-26:
- Read-only is "a high-level notion … that does not prevent all writes to disk": https://www.postgresql.org/docs/current/sql-set-transaction.html
- One statement per `Parse`; the row count of `Execute`: https://www.postgresql.org/docs/current/protocol-flow.html
- The file and program roles "could be used to gain superuser-level access": https://www.postgresql.org/docs/current/predefined-roles.html
- `$out` and `$merge` are last stages, not allowed in nested pipelines: https://www.mongodb.com/docs/manual/reference/operator/aggregation/out/
- `showPrivileges`: https://www.mongodb.com/docs/manual/reference/command/connectionStatus/
- RDS tokens (15 minutes, Signature Version 4, `rds_iam`): https://docs.aws.amazon.com/AmazonRDS/latest/UserGuide/UsingWithRDS.IAMDBAuth.html
- DocumentDB: `MONGODB-AWS` on 5.0 instance clusters only; no `$where`, `$function`, `$accumulator`; `connectionStatus` supported: https://docs.aws.amazon.com/documentdb/latest/developerguide/iam-identity-auth.html, `mongo-apis.html`
- `postgres-protocol` 0.6.13 (MIT or Apache-2.0), `bson` 3.1.0 (MIT), `rustls-graviola` 0.4.6 (Apache-2.0, ISC or MIT-0; "no C compiler, assembler or other tooling needed"), `rustls-rustcrypto` 0.1.0-pre.0: crates.io, https://github.com/ctz/graviola

## Not verified

- That two statements fail through the extended protocol: read, not tried.
- MongoDB and DocumentDB: read, not tried. The actions of `read`; that `$out` needs write rights; `showPrivileges` on DocumentDB.
- `dblink` from a read-only transaction; Aurora and RDS Proxy; where Amazon's CA bundle is.
- That `rustls` with either provider builds for the Runner's targets and speaks to both databases: task 1.
- `ssh -W` with the options of `yard connect` (ssh(1) says it implies `ClearAllForwardings`).
- TypeSafe did not score the approaches: live calls need the owner's leave.
