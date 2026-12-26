# Read-only database login for an agent

**Status.** Reviewed against the code of `feat/agent-servers` on 2026-12-26 and corrected; to be built by
`docs/superpowers/plans/2026-12-26-database-login.md`. Nothing is built. It builds on "Servers of an agent"
(`2026-12-26-agent-servers-design.md`) and uses its words. The owner answered three questions: a login that can
write is always refused; the pure Rust TLS library may be used after a time-boxed trial, and what happens when the
trial fails is planned; DocumentDB's AWS login comes a release later. What the review decided beyond that is
marked "our call".

**What the owner gets, and why.** An agent that looks for a bug needs to look at data. Today that means a
connection string with its password in a chat, and a full client. Instead: a database beside the
servers in the agent's "Servers" panel, Postgres or MongoDB, with a name. The agent runs
`yard query NAME 'SELECT …'` and gets rows. Switchyard logs in, runs that one statement so that it cannot write,
cuts the answer, and says whether the login itself can write.

**Goals**
- Postgres and MongoDB; also RDS and Aurora (password or AWS login) and DocumentDB (password; its AWS login a release later).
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
 Sign in with (o) Password  ( ) AWS login (SSO profile)      (AWS login: Postgres only)
 Password     [********       ]  Kept in KWallet. The agent is not shown it.
 Reach it     [through db1 v]    Directly, or through an SSH server of this agent
 Certificate  [A CA file v]      Public authority · A CA file · This certificate only · None (only through a server)
 Limits       [30] seconds  [500] rows
 Hide columns [email, phone, *name*]
 How to make a login that can only read             [Cancel] [Save and try]
```

- "How to make…" shows a text to copy (`GRANT pg_read_all_data`, or `SELECT` on chosen tables; for PostgreSQL 14 and older also `REVOKE CREATE ON SCHEMA public FROM PUBLIC`; the role `read`). The text is Core's (`Servers.database_howto`), the same in the three apps. Switchyard never runs it.
- "AWS login": a profile and a region, typed (the profile is one of the computer where the agent runs, which may be a host). SSO profiles only, as in the AWS Inbox; `yard` checks that there.
- "Try" logs in and checks the login. The row never shows data.
- "Certificate → A CA file": the app reads the file and sends its text; afterwards the row shows the file's name and how many certificates it holds, never the text.

## How an agent asks

```
yard servers                         lists databases too
yard query NAME 'SELECT …'           one statement; from stdin when left out
yard query NAME '{"find":"orders","filter":{"state":"stuck"}}'    MongoDB: one command, as JSON
   --rows N  --timeout S   up to the owner's limits      --json   one object per row
```

Output: a header line and rows, separated by tabs (a tab, a line end and `\` inside a value are written `\t`, `\n`,
`\\`; no value is `\N`; other control characters are dropped); stderr says how it ended. Exit code 0; 1 when the
database refused the statement, with the database's own message on stderr (our call: an agent has to tell a wrong
statement from a database it cannot use); 255 with `yard query:` and a sentence when nothing ran.
`yard connect orders` answers "orders is a database. Use `yard query orders`." `yard connect orders --check` is the
try: a host's Runner starts exactly that for `servers.try` today, so the try needs no new call.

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
- The Postgres check follows every role the login is a member of, also where the membership is not inherited: around `yard` a `SET ROLE` is enough. Reading roles are `pg_read_all_data`, `pg_read_all_settings`, `pg_read_all_stats`, `pg_stat_scan_tables`, `pg_monitor`, and `rds_iam`. `TEMPORARY` on the database (everybody has it) is not named.
- PostgreSQL 14 and older let everybody create in the schema `public`. The check names that; the text to copy has the `REVOKE`.
- A login that can write is `needs_you` with the problem `can_write`, and `yard query` refuses it. There is no "use it anyway" (the owner's answer). Core then holds the password back as after a refused login, until the owner presses "Try" or changes the login. Noted without refusing: definer functions it may call, `dblink` or `postgres_fdw` installed.
- The check and the statement use one connection: when the check finds a login that can write, the statement is not sent.
- The check sees that moment, not what a function does. The row says "Reads only", never "safe".

**Corrected by the container test (2026-12-26, PostgreSQL 14 and 19), and binding:**
- *A statement can outlive its timeout.* A `DO` block that catches `query_canceled` runs past `statement_timeout`, past a cancel and past a client that is gone. `ANALYZE` writes statistics that a `ROLLBACK` keeps, for an owner or a login with `MAINTAIN`; `LOCK TABLE` and `COPY … TO PROGRAM` are no table writes. So `yard` looks at the first word too, as for MongoDB: after white space, comments and opening brackets it must be `SELECT`, `WITH`, `VALUES`, `TABLE`, `SHOW` or `EXPLAIN`. Anything else is refused before anything is sent: "yard query only reads: WORD is not one of …". This stands beside the read-only transaction and never in its place. `EXPLAIN ANALYZE CREATE TABLE … AS` runs in a read-only transaction (only our `ROLLBACK` takes it back), so after `EXPLAIN` and its options one of the first four words must follow. `EXPLAIN ANALYZE SELECT … INTO` does the same, so `INTO` as a word anywhere in an `EXPLAIN` is refused, also inside a string.
- What stays: a function that already exists on the database and catches `query_canceled` itself can run on after the limit. `yard` ends its own call in time and sends the cancel; only the owner can end such a backend.
- The check also names: `MAINTAIN` (PostgreSQL 17 and newer), a write right on single columns (`has_any_column_privilege`), and `UPDATE` or `USAGE` on a sequence (`setval`, `nextval` change it).
- `dblink` with a login of its own writes from a read-only transaction and the `ROLLBACK` does not take it back: it stays a note of the check, and the guide says it.
- MongoDB's own role `read` holds `killCursors`, and `performRawDataOperations` from 8.3; both count as reading.

## Limits

- **Time**: 10 seconds to connect; 30 for the statement (`statement_timeout`, `maxTimeMS`), then `yard` cancels. A statement that starts with a reading word cannot lift its own timeout (see the correction above).
- **Rows**: 500, asked for in the protocol (`Execute`, `limit`, a last `$limit`), so the rest is never sent. **Size**: 1 MB; a value over 2,000 characters is cut with `…`.
- The owner sets time and rows per database, at most 600 seconds and 10,000 rows. One connection per call. There is no count of calls at once (our call: `yard` is one process per call and nothing counts them; Core's limit of 8 waiting reads of one secret applies as for servers).
- **No limit on load.** A 30-second scan is a scan, and a read makes an `ALTER TABLE` wait, with everything behind it. The form says: "Use a replica if you have one."

## Certificates, and the way there

- **Public authority**: the usual roots, built in. **A CA file**: Core keeps the certificates of a PEM file the owner chooses, at most 512 KB (Amazon's bundle for all regions fits; https://truststore.pki.rds.amazonaws.com/global/global-bundle.pem, or the one of a region); the way for RDS and DocumentDB. Both verify chain and name. The text is in no list: `yard` gets the certificates when it connects.
- **This certificate only**: accepted in the app by its fingerprint, as for RDP. `yard` completes the TLS handshake first, so the server has proved that it owns the certificate, and sends no login before Core says it is the accepted one.
- **None**: only together with "through a server", and only with SCRAM, which never sends the password. What the database answers is then readable on the network between that server and the database. An AWS login cannot use it.
- **Passwords**: SCRAM where offered. MD5 or a clear password (an AWS token is one) only inside verified TLS.
- A processor too old for the TLS library (see "Calls we made") is said in a sentence; `yard` never crashes on it.
- **Through a server** (a jump host of the owner's SSH configuration works as today): `yard` starts the `ssh` of `yard connect` with `-W ADDRESS:PORT` and speaks through it. That is a connection to that server like any other: an attempt of its own, its key, password and refusal rules unchanged, its result reported. A server that needs the owner stops the query with that server's sentence. TLS runs inside. The server must allow TCP forwarding. Only an SSH server of the same agent can be chosen.

## AWS

- **RDS and Aurora Postgres**: `yard` runs `aws rds generate-db-auth-token … --profile NAME --region REGION` where the agent runs and uses the answer as the password. It lives 15 minutes and is never stored. The database user needs the role `rds_iam`.
- Only SSO profiles: `yard` refuses a profile without `sso_session` or `sso_start_url`, or with `role_arn` or `credential_process`. No role is assumed; `aws sso login` is never run. The token is read from the standard output of `aws` and is in no argument. It needs verified TLS.
- **DocumentDB**: by password. Its AWS login (`MONGODB-AWS`) needs AWS keys in `yard`'s memory and request signing of our own: a release later (the owner's answer), and not in the plan.
- DocumentDB answers inside its VPC only: "through a server" gets there.

## Personal data

A result then stands in the chat with the AI provider, in the agent's transcript on disk, and in what Switchyard
indexes of it. Switchyard cannot tell a name from a product.
- What holds: a login that may not read those columns (a column grant, a view).
- **Hide columns**: values of result columns or MongoDB fields whose name matches are printed as `[hidden]`. It catches `SELECT *` and is no barrier: `SELECT email AS e` goes through, and the form says so.

## Data and calls (all additive)

- `ServerInput` gains `database?`, `tls?: {mode, ca?}` (`ca`: the PEM text; left out on a change, the stored one stays), `through?` (a server's id), `aws?: {profile, region}`, `limits?: {seconds, rows}`, `hide?: string[]`. `Server` gains the same, with `tls: {mode, ca?: {name, certificates, sha256}}` in place of the text, and `access?: {checked_at, reads_only, findings: string[]}`. `auth` gains `aws_sso`.
- `tls.mode`: `public`, `ca`, `pinned`, `none`. A database without `tls` is refused: so a change from an app that does not know databases cannot strip a database of its fields.
- `Servers` gains `database_protocols` and `database_howto`; `protocols` stays `["ssh", "rdp"]`, so an older app offers nothing it cannot fill in.
- `servers.secret` with the prompt `postgres` or `mongodb`; `servers.host_key` gains `trust`; `servers.result` gains `access` and two outcomes. No new method.
- Capability `databases`. The same row of `session_servers`; nothing to migrate. Names and the limit of 20 are shared with the servers. A server that a database goes through cannot be removed, and cannot become an RDP server.
- Hosts: the four methods the Runner passes on today suffice, and so does its try. An older Runner: "Update Switchyard on COMPUTER to use databases."

## How it fits the servers' rules

Checked against `crates/core/src/engine/servers` and `crates/yard/src` as they are on `feat/agent-servers`.

- **Core gives a secret only to an attempt that showed the accepted key.** A database with `pinned` fits as it is: the certificate is the key, as for RDP. With `public` and `ca` the owner accepted an authority, not a key. So `yard` first asks `servers.host_key` without a key and reads the CA certificates from `lines` (`ASKED x509-ca BASE64`, one a line; none for `public`), verifies chain and name itself, and then shows the server's certificate with `trust: "authority"`. Core takes that as the accepted key of this attempt: `host_key.state` is `accepted` and `host_key.accepted` is the print of the certificate last verified, which may change without the owner. With `none`, `yard` sends `trust: "none"` and no key. Core takes `trust` only for a database whose `tls.mode` says so (-32602 otherwise). All else of the attempt rule holds: once, within 60 seconds, the same revision.
- This is no more of a barrier than the rule is for SSH: Core believes `yard` that it verified. It keeps an attempt that never made a TLS connection from being given the password by mistake.
- **The password is asked for only when the database asks.** A database that lets the user in without one is then shown as servers are: "It let this user in without asking for the password."
- **A refused login** is reported as `refused` and holds the password back, by the rule as it is: an agent cannot lock the account by asking again. Three logins that never finish do the same.
- **`can_write` is held like a refusal**: `servers.secret` answers -32004 while `access.reads_only` is false; `servers.try` clears `access` as it clears a refusal.
- **The revision** grows when `database`, `tls`, `through`, `aws`, the user, the login or the secret change, and then `access` is forgotten. Another `tls` also forgets the accepted certificate, as another address does. `limits`, `hide` and the name change no revision.
- **What Core stores** of a row lists the fields it knows and keeps every other one as a newer version's. The new fields join that list, or a field the owner cleared would come back.
- **Key store**: the same service `switchyard-server` and the same account `SESSION.ID.PART`; nothing new. The CA is no secret and stays in the row. An `aws_sso` login has no entry.
- **When the agent ends**, the password goes as a server's does.
- **What `yard` reports**: the outcomes that exist, and `aws_login` (the AWS login has expired; the next try may work) and `no_tls` (this `yard` cannot speak TLS here: `detail` `cpu` or `build`). An older Core counts both as `failed`.

## Failures

Owner and agent read the same sentence.

| What happens | Sentence |
|---|---|
| Login refused | The database refused the login. |
| The login can write | This login can write: WHAT. Use a login that can only read. |
| Certificate | The certificate of ADDRESS is not signed by the chosen authority. / The certificate has changed. / ADDRESS offers no TLS. Nothing was sent. |
| No TLS, and the database wants the password itself | ADDRESS asks for the password in the clear. Use a certificate. |
| The server on the way | NAME goes through SERVER: and that server's own sentence. / SERVER did not forward to ADDRESS:PORT. It does not allow forwarding, or cannot reach it. |
| No TLS in this `yard` | The processor of COMPUTER is too old for Switchyard's TLS. / Switchyard on COMPUTER cannot speak TLS yet. |
| An old PostgreSQL | This login can write: it may create in the schema public. … |
| Not one reading statement | One statement at a time. / `$out` writes. yard query only reads. |
| Time, rows, size | Stopped after 30 seconds. / 500 rows shown; there are more. / Cut at 1 MB. |
| AWS | The AWS login of NAME has expired. Run `aws sso login --profile NAME` on COMPUTER. / NAME is not an SSO profile. / There is no `aws` program on COMPUTER. |

## Tests

- **Throwaway containers** of Postgres and MongoDB, as `scripts/servers-real.sh` does it: every row of the tables above, with a login that can write and one that cannot; the secret in no argument, variable, file or log; a CA, a pinned and a changed certificate; through an `sshd`.
- **A stand-in `aws`** for the token of RDS: that `yard` asks for it rightly and sends it as the password, inside TLS only.
- **Not tested before the owner tries it**: that RDS takes the token, and DocumentDB at all. Nothing here may use an AWS account, and a conversation with DocumentDB cannot be recorded without one. If Floci (which the AWS tests use) offers either, the container test uses it; the plan's last task finds that out.
- The form and rows in pictures, alike in the three apps. Never a real database, AWS account or the owner's Core.

**Done when** those pass and the owner has seen an agent count rows in a database of their own.

## Size

Thirteen tasks and a trial, in `docs/superpowers/plans/2026-12-26-database-login.md`. The trial of TLS and the
contract come first, side by side; then ten tasks side by side; then the container test, the guide and one run on the Mac.

## Calls we made

| Call | If it is wrong |
|---|---|
| Databases are protocols in the Servers list. | A panel of their own is a new view on the same rows. |
| A login that can write is refused; there is no "use it anyway". The owner's answer. | The owner makes a second login. |
| TLS in pure Rust (the owner's answer). The trial's verdict is **A**: `rustls` 0.23.49 with `rustls-graviola` =0.4.6 (see "Facts"). It needs x86_64 with AES, PCLMULQDQ, SSSE3, AVX, AVX2, BMI1, BMI2 and ADX (Intel from Broadwell, about 2015; Haswell lacks ADX) or 64-bit ARM with NEON, AES, PMULL and SHA-2 (not a Raspberry Pi 4 or older). | A computer outside that reads "The processor of COMPUTER is too old for Switchyard's TLS." `rustls-rustcrypto` and the `ring` fallback stay possible later; neither was tried. |
| DocumentDB's AWS login is left out of this release. The owner's answer. | It is the last task of the old list, unchanged. |
| The try is `yard connect NAME --check`; no call of its own. | A Runner op of its own, later. |
| An authority's word is taken from `yard` (`trust`). | Core verifies the chain itself; it has the libraries. |
| The statement's own failure is exit code 1. | 255 for both. |

## Facts

Tried on 2026-12-26 with PostgreSQL 19.0 in a throwaway container: every "tried" above; `COMMIT` in a `DO` block
or procedure fails inside our transaction.

**The trial of TLS, 2026-12-26: verdict A**, with `rustls` 0.23.49 (`std`, `tls12`), `rustls-graviola` 0.4.6
(`graviola` 0.4.6) and `webpki-roots` 1.0.12. Point by point:
1. No `cc` in the tree and both musl targets build with `rust-lld`, alone and with the crates added to `yard` in a
   copy of the workspace (the Runner too); no version that was locked changed. `cargo check` passes for both Apple
   targets.
2. TLS 1.2 and 1.3 handshakes and a row read, from PostgreSQL 19.0 and MongoDB 8.0.40.
3. Chains under RSA 2048/SHA-256, RSA 4096/SHA-384 and ECDSA P-384/SHA-384 roots verify. Amazon's global bundle:
   114 certificates, all taken, 38 of each of those three kinds. P-521 and RSA 1024 fail; so does an X.509 v1
   certificate, also with "This certificate only".
4. Wrong name, wrong IP address, unknown authority, expired, not yet valid: each fails in the handshake and the
   server gets no byte of ours. So does a certificate with only a CN. A self-signed certificate marked as an
   authority (what `openssl req -x509` makes by default) fails as a CA file (`CaUsedAsEndEntity`) and passes as
   "This certificate only".
5. A verifier of our own that takes one DER certificate and checks the signature with the provider's algorithms
   works; the same certificate with another key fails (`BadSignature`). It also takes an expired one.
6. Without what it needs, `graviola` **panics** (an `assert!`, at the first use, not an error). Under `qemu-x86_64`,
   Nehalem, SandyBridge and Haswell report "too old" when `yard` asks `is_x86_feature_detected!` first. Its own
   check leaves out BMI2 and SSSE3, so `yard`'s list is the guard. The aarch64 build reads a row under `qemu`.
7. A static x86_64 program grows from 0.49 MB to 3.76 MB (aarch64: 0.44 to 3.22). All licences are on the list but
   one: `webpki-roots` is CDLA-Permissive-2.0 (Mozilla's roots as data).
8. `ssh -W` (OpenSSH 10.2) with every option of `ssh_command` forwards, opens no session, and runs `LocalCommand`:
   after the login and before the forward is known to work, so also when it fails. The command shares the
   tunnel's stdin and stdout: it must have `</dev/null >/dev/null`. With `LogLevel=ERROR` a forbidden forward, a
   closed port and an unknown name all say only `stdio forwarding failed`: "SERVER does not allow forwarding."
   cannot be told apart from an address the server cannot reach (with `LogLevel=INFO` it can).

Advisories (osv.dev): none for the versions above or for `postgres-protocol` 0.6.13 and `bson` 3.1.0. Do not go
below `rustls` 0.23.46, `rustls-webpki` 0.103.16, `webpki-roots` 1.0.10, `postgres-protocol` 0.6.12.

Read on 2026-12-26:
- Read-only is "a high-level notion … that does not prevent all writes to disk": https://www.postgresql.org/docs/current/sql-set-transaction.html
- One statement per `Parse`; the row count of `Execute`: https://www.postgresql.org/docs/current/protocol-flow.html
- The file and program roles "could be used to gain superuser-level access": https://www.postgresql.org/docs/current/predefined-roles.html
- `$out` and `$merge` are last stages, not allowed in nested pipelines: https://www.mongodb.com/docs/manual/reference/operator/aggregation/out/
- `showPrivileges`: https://www.mongodb.com/docs/manual/reference/command/connectionStatus/
- RDS tokens (15 minutes, Signature Version 4, `rds_iam`): https://docs.aws.amazon.com/AmazonRDS/latest/UserGuide/UsingWithRDS.IAMDBAuth.html
- DocumentDB: `MONGODB-AWS` on 5.0 instance clusters only; no `$where`, `$function`, `$accumulator`; `connectionStatus` supported: https://docs.aws.amazon.com/documentdb/latest/developerguide/iam-identity-auth.html, `mongo-apis.html`
- `postgres-protocol` 0.6.13 (MIT or Apache-2.0), `bson` 3.1.0 (MIT), `rustls-graviola` 0.4.6 (Apache-2.0, ISC or MIT-0; "no C compiler, assembler or other tooling needed"), `rustls-rustcrypto` 0.1.0-pre.0: crates.io, https://github.com/ctz/graviola

Read at the review, 2026-12-26:
- `ssh -W` "implies -N, -T, ExitOnForwardFailure and ClearAllForwardings", and `-o` options still count: https://man.openbsd.org/ssh. `yard connect` sets `ClearAllForwardings=yes` already.
- DocumentDB supports `connectionStatus`, `find`, `aggregate`, `count`, `distinct`, `listCollections`, `listIndexes`, `listDatabases`, `collStats`, `dbStats`, `explain`; it has no `$where`, `$function`, `$accumulator`; `$merge` only in 8.0: `mongo-apis.html` as above.
- RDS signs with RSA 2048, RSA 4096 or ECC 384 roots; the bundles: https://docs.aws.amazon.com/AmazonRDS/latest/UserGuide/UsingWithRDS.SSL.html
- Graviola: x86_64 needs `aes`, `ssse3`, `avx`, `avx2`, `adx`, `bmi2`, `pclmulqdq`; aarch64 `aes`, `sha2`, `pmull`, `neon`; RSA, ECDSA P-256 and P-384, Ed25519; "very new": https://github.com/ctz/graviola

## Not verified

- That two statements fail through the extended protocol: read, not tried. The container test tries it.
- MongoDB: read, not tried. The actions of `read`; that `$out` needs write rights. The container test tries both.
- DocumentDB (`showPrivileges` there, its SCRAM), Aurora, RDS Proxy, that RDS takes the token: only the owner's first try shows it.
- `dblink` from a read-only transaction.
- Of the TLS trial: a Mac build that links and runs; a real 64-bit ARM computer, and one without the
  cryptographic instructions; a handshake with RDS or Aurora; how the provider takes a hostile server's bytes (not
  fuzzed or audited here; `graviola` calls itself "very new" and has one maintainer); `rustls-rustcrypto`.
- `ssh -W` with OpenSSH 8.5 or the Mac's `ssh`.
- TypeSafe scored neither the approaches nor this review: its calls send text of the design out, and need the owner's leave.
