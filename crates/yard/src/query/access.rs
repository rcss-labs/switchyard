//! The check of the login: whether it can write. What is not known is a finding, so that a check
//! that yard does not understand passes no login.

use bson::{Bson, Document};
use chrono::{DateTime, Duration, Utc};
use switchyard_proto::{Access, AccessReport};

/// One statement for [`super::postgres::fixed`]: rows of `(kind, name)`, for PostgreSQL 12 and
/// newer.
///
/// `reach` is the login and every role it is a member of, inherited or not: around `yard` a
/// `SET ROLE` is enough. A right is asked for each of them. A role may set its own `search_path`,
/// so every function, table and operator is named with `pg_catalog`. The row `ran` is always
/// there: an answer without it is not a clean one. `MAINTAIN` is a word that PostgreSQL 16 and
/// older refuse, so it is asked inside a `CASE` only. At most 20 names a kind come back, and the
/// count of more in `KIND:total`.
pub const POSTGRES_CHECK: &str = r#"
WITH RECURSIVE reach(oid) AS (
    SELECT r.oid FROM pg_catalog.pg_roles r
    WHERE r.rolname OPERATOR(pg_catalog.=) session_user
       OR r.rolname OPERATOR(pg_catalog.=) current_user
  UNION
    SELECT m.roleid FROM pg_catalog.pg_auth_members m
    JOIN reach x ON m.member OPERATOR(pg_catalog.=) x.oid
),
relation AS (
    SELECT c.oid, c.relkind::pg_catalog.text AS relkind,
        CASE WHEN n.nspname OPERATOR(pg_catalog.=) 'public' THEN c.relname::pg_catalog.text
             ELSE pg_catalog.concat(n.nspname, '.', c.relname) END AS name
    FROM pg_catalog.pg_class c
    JOIN pg_catalog.pg_namespace n ON n.oid OPERATOR(pg_catalog.=) c.relnamespace
    -- Everybody may UPDATE pg_settings: it changes the settings of the own session.
    WHERE NOT (n.nspname OPERATOR(pg_catalog.=) 'pg_catalog'
               AND c.relname OPERATOR(pg_catalog.=) 'pg_settings')
),
table_ AS (
    SELECT oid, name FROM relation
    WHERE relkind OPERATOR(pg_catalog.=) ANY (ARRAY['r', 'p', 'v', 'm', 'f']::pg_catalog.text[])
),
found(kind, name) AS (
    SELECT v.kind, r.rolname::pg_catalog.text
    FROM pg_catalog.pg_roles r
    JOIN reach x ON r.oid OPERATOR(pg_catalog.=) x.oid
    CROSS JOIN LATERAL (VALUES
        ('superuser', r.rolsuper), ('createrole', r.rolcreaterole),
        ('createdb', r.rolcreatedb), ('replication', r.rolreplication),
        ('bypassrls', r.rolbypassrls)) v(kind, has)
    WHERE v.has
  UNION ALL
    SELECT 'role', r.rolname::pg_catalog.text
    FROM pg_catalog.pg_roles r
    JOIN reach x ON r.oid OPERATOR(pg_catalog.=) x.oid
    WHERE (pg_catalog.starts_with(r.rolname::pg_catalog.text, 'pg_')
           OR r.rolname::pg_catalog.text OPERATOR(pg_catalog.=) ANY
              (ARRAY['rds_superuser', 'rdsadmin', 'rds_replication']::pg_catalog.text[]))
      AND r.rolname::pg_catalog.text OPERATOR(pg_catalog.<>) ALL
          (ARRAY['pg_read_all_data', 'pg_read_all_settings', 'pg_read_all_stats',
                 'pg_stat_scan_tables', 'pg_monitor', 'rds_iam']::pg_catalog.text[])
  UNION ALL
    SELECT v.kind, t.name
    FROM table_ t
    CROSS JOIN reach x
    CROSS JOIN (VALUES ('insert', 'INSERT'), ('update', 'UPDATE'), ('delete', 'DELETE'),
                       ('truncate', 'TRUNCATE'), ('trigger', 'TRIGGER'),
                       ('maintain', 'MAINTAIN')) v(kind, privilege)
    WHERE CASE
        WHEN v.privilege OPERATOR(pg_catalog.<>) 'MAINTAIN'
            THEN pg_catalog.has_table_privilege(x.oid, t.oid, v.privilege)
        WHEN pg_catalog.current_setting('server_version_num')::pg_catalog.int4
             OPERATOR(pg_catalog.>=) 170000
            THEN pg_catalog.has_table_privilege(x.oid, t.oid, v.privilege)
        ELSE false END
  UNION ALL
    -- A right on single columns, where the role has none on the whole table.
    SELECT 'column', t.name
    FROM table_ t
    CROSS JOIN reach x
    CROSS JOIN (VALUES ('INSERT'), ('UPDATE')) v(privilege)
    WHERE pg_catalog.has_any_column_privilege(x.oid, t.oid, v.privilege)
      AND NOT pg_catalog.has_table_privilege(x.oid, t.oid, v.privilege)
  UNION ALL
    SELECT 'sequence', s.name
    FROM relation s
    CROSS JOIN reach x
    WHERE CASE WHEN s.relkind OPERATOR(pg_catalog.=) 'S'
        THEN pg_catalog.has_sequence_privilege(x.oid, s.oid, 'UPDATE')
             OR pg_catalog.has_sequence_privilege(x.oid, s.oid, 'USAGE')
        ELSE false END
  UNION ALL
    SELECT 'create_schema', n.nspname::pg_catalog.text
    FROM pg_catalog.pg_namespace n
    CROSS JOIN reach x
    WHERE NOT pg_catalog.starts_with(n.nspname::pg_catalog.text, 'pg_temp_')
      AND NOT pg_catalog.starts_with(n.nspname::pg_catalog.text, 'pg_toast_temp_')
      AND pg_catalog.has_schema_privilege(x.oid, n.oid, 'CREATE')
  UNION ALL
    SELECT 'create_database', pg_catalog.current_database()::pg_catalog.text
    FROM reach x
    WHERE pg_catalog.has_database_privilege(x.oid, pg_catalog.current_database(), 'CREATE')
  UNION ALL
    -- Every kind of object of this database, and databases and tablespaces.
    SELECT 'owner', pg_catalog.concat(i.type, ': ', i.identity)
    FROM pg_catalog.pg_shdepend s
    JOIN reach x ON s.refobjid OPERATOR(pg_catalog.=) x.oid
    CROSS JOIN LATERAL pg_catalog.pg_identify_object(s.classid, s.objid, s.objsubid) i
    WHERE s.refclassid OPERATOR(pg_catalog.=) 'pg_catalog.pg_authid'::pg_catalog.regclass
      AND s.deptype OPERATOR(pg_catalog.=) 'o'
      AND (s.dbid OPERATOR(pg_catalog.=) 0::pg_catalog.oid
           OR s.dbid OPERATOR(pg_catalog.=)
              (SELECT d.oid FROM pg_catalog.pg_database d
               WHERE d.datname OPERATOR(pg_catalog.=) pg_catalog.current_database()))
  UNION ALL
    SELECT 'large_object', l.oid::pg_catalog.text
    FROM pg_catalog.pg_largeobject_metadata l
    CROSS JOIN LATERAL pg_catalog.aclexplode(l.lomacl) a
    WHERE a.privilege_type OPERATOR(pg_catalog.=) 'UPDATE'
      AND (a.grantee OPERATOR(pg_catalog.=) 0::pg_catalog.oid
           OR EXISTS (SELECT 1 FROM reach x WHERE x.oid OPERATOR(pg_catalog.=) a.grantee))
  UNION ALL
    SELECT 'server_file', p.proname::pg_catalog.text
    FROM pg_catalog.pg_proc p
    CROSS JOIN reach x
    WHERE p.pronamespace OPERATOR(pg_catalog.=) 'pg_catalog'::pg_catalog.regnamespace
      AND p.proname OPERATOR(pg_catalog.=) 'lo_export'
      AND pg_catalog.has_function_privilege(x.oid, p.oid, 'EXECUTE')
  UNION ALL
    SELECT 'definer',
        CASE WHEN n.nspname OPERATOR(pg_catalog.=) 'public' THEN p.proname::pg_catalog.text
             ELSE pg_catalog.concat(n.nspname, '.', p.proname) END
    FROM pg_catalog.pg_proc p
    JOIN pg_catalog.pg_namespace n ON n.oid OPERATOR(pg_catalog.=) p.pronamespace
    CROSS JOIN reach x
    WHERE p.prosecdef
      AND n.nspname::pg_catalog.text OPERATOR(pg_catalog.<>) ALL
          (ARRAY['pg_catalog', 'information_schema']::pg_catalog.text[])
      AND pg_catalog.has_function_privilege(x.oid, p.oid, 'EXECUTE')
  UNION ALL
    SELECT 'extension', e.extname::pg_catalog.text
    FROM pg_catalog.pg_extension e
    WHERE e.extname::pg_catalog.text OPERATOR(pg_catalog.=) ANY
          (ARRAY['dblink', 'postgres_fdw']::pg_catalog.text[])
),
numbered AS (
    SELECT d.kind, d.name,
        pg_catalog.row_number() OVER (PARTITION BY d.kind ORDER BY d.name) AS place,
        pg_catalog.count(*) OVER (PARTITION BY d.kind) AS total
    FROM (SELECT DISTINCT kind, name FROM found) d
)
SELECT 'ran' AS kind, pg_catalog.count(*)::pg_catalog.text AS name FROM reach
UNION ALL
SELECT kind, name FROM numbered WHERE place OPERATOR(pg_catalog.<=) 20
UNION ALL
SELECT pg_catalog.concat(kind, ':total'), total::pg_catalog.text FROM numbered
WHERE place OPERATOR(pg_catalog.=) 1 AND total OPERATOR(pg_catalog.>) 20
"#;

/// The actions of MongoDB that are reading: what the built-in roles `read`, `readAnyDatabase` and
/// `clusterMonitor` hold in MongoDB 8.0.40 and 8.3.18 (`rolesInfo`). Left out is
/// `operationMetrics` (8.0, gone in 8.3): where a server measures operations, its stage can also
/// discard what was measured. `killCursors` and `performRawDataOperations` write nothing and are
/// in `read` itself.
pub const MONGO_READING: &[&str] = &[
    "allCollectionStats",
    "changeStream",
    "collStats",
    "connPoolStats",
    "dbHash",
    "dbStats",
    "find",
    "getCmdLineOpts",
    "getDatabaseVersion",
    "getDefaultRWConcern",
    "getLog",
    "getParameter",
    "getShardMap",
    "getShardVersion",
    "getTransitionToDedicatedConfigServerStatus",
    "hostInfo",
    "indexStats",
    "inprog",
    "killCursors",
    "listClusterCatalog",
    "listCollections",
    "listDatabases",
    "listExtensions",
    "listIndexes",
    "listSampledQueries",
    "listSearchIndexes",
    "listSessions",
    "listShards",
    "netstat",
    "performRawDataOperations",
    "planCacheRead",
    "queryStatsRead",
    "queryStatsReadTransformed",
    "replSetGetConfig",
    "replSetGetStatus",
    "serverStatus",
    "shardDrainingStatus",
    "shardedDataDistribution",
    "shardingState",
    "top",
    "useUUID",
];

/// The kinds of a right, the widest first: an app shows the first few findings only.
const KINDS: &[&str] = &[
    "superuser",
    "role",
    "createrole",
    "createdb",
    "replication",
    "bypassrls",
    "server_file",
    "owner",
    "insert",
    "update",
    "delete",
    "truncate",
    "column",
    "large_object",
    "sequence",
    "maintain",
    "trigger",
    "create_database",
    "create_schema",
];

/// The actions of MongoDB that a finding names first.
const WRITES: &[&str] = &["insert", "update", "remove"];

/// The longest finding, in characters.
const SENTENCE: usize = 120;
/// The longest name inside a finding.
const NAME: usize = 48;
/// The most findings of one check.
const FINDINGS: usize = 30;

const UNKNOWN: &str =
    "The database answered the check of the login in a way that yard does not know.";
const NO_ACCESS_CONTROL: &str = "Everybody may do everything there: access control is off.";

/// A name of the database: without control and formatting characters and quotes, and not long.
fn plain(name: &str) -> String {
    let shown = |c: &char| {
        !c.is_control()
            && !matches!(c, '\u{ad}' | '\u{61c}' | '\u{200b}'..='\u{200f}'
                | '\u{2028}'..='\u{202e}' | '\u{2060}'..='\u{206f}' | '\u{feff}')
    };
    let mut chars = name
        .chars()
        .filter(shown)
        .map(|c| if c == '"' { '\'' } else { c });
    let mut kept: String = chars.by_ref().take(NAME).collect();
    if chars.next().is_some() {
        kept.pop();
        kept.push('…');
    }
    kept
}

/// The findings of one check; only notes leave the login a reading one.
#[derive(Default)]
struct Report {
    findings: Vec<String>,
    notes: Vec<String>,
}

impl Report {
    fn finding(&mut self, sentence: impl Into<String>) {
        let sentence = sentence.into();
        if !self.findings.contains(&sentence) {
            self.findings.push(sentence);
        }
    }

    fn done(self) -> AccessReport {
        let reads_only = self.findings.is_empty();
        let mut findings = self.findings;
        findings.extend(self.notes);
        if findings.len() > FINDINGS {
            let more = findings.len() - (FINDINGS - 1);
            findings.truncate(FINDINGS - 1);
            findings.push(format!("And {more} more."));
        }
        AccessReport {
            reads_only,
            findings,
        }
    }
}

/// The sentence about one kind of row; `None` for a kind that is not known. `more` is how many
/// names beside the first have the same kind.
fn sentence(kind: &str, name: &str, more: u64) -> Option<String> {
    let and = |one: &str| match more {
        0 => String::new(),
        1 => format!(" and 1 more {one}"),
        _ => format!(" and {more} more {one}s"),
    };
    let tables = |verb: &str| format!("It may {verb} \"{}\"{}.", plain(name), and("table"));
    Some(match kind {
        "superuser" => "It is a superuser.".into(),
        "createrole" => "It may create roles.".into(),
        "createdb" => "It may create databases.".into(),
        "replication" => "It may use replication.".into(),
        "bypassrls" => "It may read past row security.".into(),
        "role" => format!("It is a member of \"{}\"{}.", plain(name), and("role")),
        "insert" => tables("insert into"),
        "update" => tables("update"),
        "delete" => tables("delete from"),
        "truncate" => tables("empty"),
        "maintain" => tables("maintain and lock"),
        "trigger" => tables("add triggers to"),
        "column" => tables("write columns of"),
        "sequence" => format!(
            "It may change the sequence \"{}\"{}.",
            plain(name),
            and("sequence")
        ),
        "create_schema" => format!(
            "It may create in the schema \"{}\"{}.",
            plain(name),
            and("schema")
        ),
        "create_database" => {
            format!("It may create schemas in the database \"{}\".", plain(name))
        }
        "owner" => {
            let (object, identity) = name.split_once(": ")?;
            format!(
                "It owns the {} \"{}\"{}.",
                plain(object),
                plain(identity),
                and("object")
            )
        }
        "large_object" => format!(
            "It may write the large object \"{}\"{}.",
            plain(name),
            and("one")
        ),
        "server_file" => format!("It may write files on the server with \"{}\".", plain(name)),
        _ => return None,
    })
}

/// What is said and not refused.
fn note(kind: &str, name: &str, more: u64) -> Option<String> {
    Some(match kind {
        "definer" if more == 0 => format!(
            "It may call \"{}\", which runs with its owner's rights.",
            plain(name)
        ),
        "definer" => format!(
            "It may call \"{}\" and {more} more that run with their owner's rights.",
            plain(name)
        ),
        "extension" => format!(
            "The extension \"{}\" is installed: with a login of its own it can write.",
            plain(name)
        ),
        _ => return None,
    })
}

/// The findings of the rows of [`POSTGRES_CHECK`].
pub fn of_postgres(rows: &[Vec<Option<String>>]) -> AccessReport {
    let mut report = Report::default();
    let mut ran = false;
    // In the order of the rows: each kind, its names, and the count of the database.
    let mut kinds: Vec<(&str, Vec<&str>)> = Vec::new();
    let mut totals: Vec<(&str, &str)> = Vec::new();
    for row in rows {
        let [Some(kind), Some(name)] = row.as_slice() else {
            report.finding(UNKNOWN);
            continue;
        };
        if kind == "ran" {
            ran = name.parse::<u64>().is_ok_and(|roles| roles > 0);
        } else if let Some(kind) = kind.strip_suffix(":total") {
            totals.push((kind, name));
        } else {
            match kinds.iter_mut().find(|(k, _)| k == kind) {
                Some((_, names)) => names.push(name),
                None => kinds.push((kind, vec![name])),
            }
        }
    }
    if !ran {
        report.finding(UNKNOWN);
    }
    for (kind, total) in &totals {
        let counted = kinds
            .iter()
            .any(|(k, names)| k == kind && total.parse::<usize>().is_ok_and(|t| t >= names.len()));
        if !counted {
            report.finding(UNKNOWN);
        }
    }
    // A kind that is not known comes first.
    kinds.sort_by_key(|(kind, _)| KINDS.iter().position(|known| known == kind));
    for (kind, names) in kinds {
        let total = totals
            .iter()
            .find(|(k, _)| *k == kind)
            .and_then(|(_, total)| total.parse::<u64>().ok())
            .unwrap_or(0)
            .max(names.len() as u64);
        // Extensions are two at most and each has its note.
        if kind == "extension" {
            report
                .notes
                .extend(names.iter().filter_map(|name| note(kind, name, 0)));
        } else if let Some(said) = note(kind, names[0], total - 1) {
            report.notes.push(said);
        } else {
            report.finding(sentence(kind, names[0], total - 1).unwrap_or_else(|| UNKNOWN.into()));
        }
    }
    for text in report.findings.iter_mut().chain(&mut report.notes) {
        if text.chars().count() > SENTENCE && text != UNKNOWN {
            *text = text.chars().take(SENTENCE - 1).chain(['…']).collect();
        }
    }
    report.done()
}

/// Where a privilege of MongoDB holds.
fn place(resource: &Document) -> String {
    if matches!(resource.get_bool("cluster"), Ok(true)) {
        return "on the cluster".into();
    }
    if matches!(resource.get_bool("anyResource"), Ok(true)) {
        return "everywhere".into();
    }
    // Short, so that two names and the actions fit one finding.
    let short = |name: &str| plain(name).chars().take(24).collect::<String>();
    match (resource.get_str("db"), resource.get_str("collection")) {
        (Ok(""), Ok("")) => "in every database".into(),
        (Ok(db), Ok("")) => format!("in \"{}\"", short(db)),
        (Ok(""), Ok(collection)) => format!("in every collection \"{}\"", short(collection)),
        (Ok(db), Ok(collection)) => format!("in \"{}.{}\"", short(db), short(collection)),
        _ => "on a resource of its own".into(),
    }
}

/// "It may insert and remove in "events".", with as many of the actions as fit.
fn may(actions: &[String], place: &str) -> String {
    for named in (1..=actions.len()).rev() {
        let mut said: Vec<String> = actions[..named].to_vec();
        if named < actions.len() {
            said.push(format!("{} more", actions.len() - named));
        }
        let last = said.pop().unwrap_or_default();
        let list = match said.is_empty() {
            true => last,
            false => format!("{} and {last}", said.join(", ")),
        };
        let sentence = format!("It may {list} {place}.");
        if sentence.chars().count() <= SENTENCE || named == 1 {
            return sentence;
        }
    }
    UNKNOWN.into()
}

/// The findings of the answer of [`super::mongo::privileges`].
pub fn of_mongo(status: &bson::Document) -> AccessReport {
    let mut report = Report::default();
    let Ok(auth) = status.get_document("authInfo") else {
        report.finding(UNKNOWN);
        return report.done();
    };
    let (Ok(users), Ok(privileges)) = (
        auth.get_array("authenticatedUsers"),
        auth.get_array("authenticatedUserPrivileges"),
    ) else {
        report.finding(UNKNOWN);
        return report.done();
    };
    if users.is_empty() {
        report.finding(NO_ACCESS_CONTROL);
        return report.done();
    }
    if privileges.is_empty() {
        report.finding("MongoDB names no privilege of this login.");
    }
    for privilege in privileges {
        let known = privilege.as_document().and_then(|p| {
            let resource = p.get_document("resource").ok()?;
            let actions: Option<Vec<&str>> = p
                .get_array("actions")
                .ok()?
                .iter()
                .map(Bson::as_str)
                .collect();
            Some((resource, actions?))
        });
        let Some((resource, actions)) = known else {
            report.finding(UNKNOWN);
            continue;
        };
        let mut other: Vec<&str> = actions
            .into_iter()
            .filter(|action| !MONGO_READING.contains(action))
            .collect();
        other.sort_by_key(|action| !WRITES.contains(action));
        let other: Vec<String> = other.into_iter().map(plain).collect();
        if !other.is_empty() {
            report.finding(may(&other, &place(resource)));
        }
    }
    report.done()
}

/// Whether the login is to be checked again: never checked, or a day ago. A time in the future is
/// taken as it is for the few minutes by which two clocks differ.
pub fn due(access: Option<&Access>, now: DateTime<Utc>) -> bool {
    access.is_none_or(|access| {
        let ago = now - access.checked_at;
        ago >= Duration::days(1) || ago < Duration::minutes(-5)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use bson::doc;
    use chrono::Duration;

    /// The answer of a check that ran, with the given rows.
    fn postgres(rows: &[(&str, &str)]) -> AccessReport {
        let mut all: Vec<Vec<Option<String>>> = vec![vec![Some("ran".into()), Some("1".into())]];
        all.extend(
            rows.iter()
                .map(|(kind, name)| vec![Some(kind.to_string()), Some(name.to_string())]),
        );
        of_postgres(&all)
    }

    fn mongo(privileges: Vec<bson::Document>) -> AccessReport {
        of_mongo(&doc! {
            "authInfo": {
                "authenticatedUsers": [{"user": "agent", "db": "admin"}],
                "authenticatedUserPrivileges": privileges,
            },
            "ok": 1.0,
        })
    }

    fn refused(report: &AccessReport, sentence: &str) {
        assert!(!report.reads_only, "{report:?}");
        assert_eq!(report.findings, [sentence]);
    }

    #[test]
    fn a_reading_login_has_no_finding() {
        let report = postgres(&[]);
        assert!(report.reads_only && report.findings.is_empty());
    }

    #[test]
    fn a_check_that_answered_nothing_is_not_a_clean_one() {
        let unknown =
            "The database answered the check of the login in a way that yard does not know.";
        let text = |a: &str| Some(a.to_string());
        for rows in [
            vec![],
            vec![vec![text("superuser"), text("x")]],
            vec![vec![text("ran"), text("0")]],
            vec![vec![text("ran"), None]],
            vec![vec![text("ran"), text("1")], vec![text("ran")]],
            vec![vec![text("ran"), text("1")], vec![text("grant"), text("x")]],
            vec![vec![text("ran"), text("1")], vec![None, text("x")]],
            vec![
                vec![text("ran"), text("1")],
                vec![text("insert:total"), text("x")],
            ],
            vec![
                vec![text("ran"), text("1")],
                vec![text("insert:total"), text("30")],
            ],
        ] {
            let report = of_postgres(&rows);
            assert!(!report.reads_only, "{rows:?}");
            assert!(report.findings.iter().any(|f| f == unknown), "{report:?}");
        }
    }

    #[test]
    fn each_kind_of_right_is_named() {
        for (kind, name, sentence) in [
            ("superuser", "me", "It is a superuser."),
            ("createrole", "me", "It may create roles."),
            ("createdb", "me", "It may create databases."),
            ("replication", "me", "It may use replication."),
            ("bypassrls", "me", "It may read past row security."),
            (
                "role",
                "pg_signal_backend",
                "It is a member of \"pg_signal_backend\".",
            ),
            ("insert", "orders", "It may insert into \"orders\"."),
            ("update", "orders", "It may update \"orders\"."),
            ("delete", "orders", "It may delete from \"orders\"."),
            ("truncate", "orders", "It may empty \"orders\"."),
            ("maintain", "orders", "It may maintain and lock \"orders\"."),
            ("trigger", "orders", "It may add triggers to \"orders\"."),
            ("column", "orders", "It may write columns of \"orders\"."),
            (
                "sequence",
                "numbers",
                "It may change the sequence \"numbers\".",
            ),
            (
                "create_schema",
                "public",
                "It may create in the schema \"public\".",
            ),
            (
                "create_database",
                "shop",
                "It may create schemas in the database \"shop\".",
            ),
            (
                "owner",
                "materialized view: public.sums",
                "It owns the materialized view \"public.sums\".",
            ),
            (
                "large_object",
                "16400",
                "It may write the large object \"16400\".",
            ),
            (
                "server_file",
                "lo_export",
                "It may write files on the server with \"lo_export\".",
            ),
        ] {
            refused(&postgres(&[(kind, name)]), sentence);
        }
    }

    #[test]
    fn the_widest_right_is_said_first() {
        let report = postgres(&[("create_schema", "public"), ("superuser", "me")]);
        assert_eq!(report.findings[0], "It is a superuser.");
    }

    #[test]
    fn many_tables_are_counted_not_listed() {
        let report = postgres(&[("insert", "orders"), ("insert", "people")]);
        refused(&report, "It may insert into \"orders\" and 1 more table.");
        let report = postgres(&[("insert", "orders"), ("insert:total", "15")]);
        refused(&report, "It may insert into \"orders\" and 14 more tables.");
    }

    #[test]
    fn a_role_that_is_not_inherited_still_counts() {
        // The statement follows the memberships and not `inherit`; the container proves the rows.
        assert!(POSTGRES_CHECK.contains("pg_catalog.pg_auth_members"));
        assert!(!POSTGRES_CHECK.contains("inherit"));
    }

    #[test]
    fn rds_iam_and_the_reading_roles_pass() {
        for role in [
            "pg_read_all_data",
            "pg_read_all_settings",
            "pg_read_all_stats",
            "pg_stat_scan_tables",
            "pg_monitor",
            "rds_iam",
        ] {
            assert!(POSTGRES_CHECK.contains(&format!("'{role}'")), "{role}");
        }
        for role in ["pg_read_server_files", "pg_signal_backend"] {
            assert!(!POSTGRES_CHECK.contains(role), "{role}");
        }
    }

    #[test]
    fn notes_do_not_refuse() {
        let report = postgres(&[("definer", "add_order"), ("extension", "dblink")]);
        assert!(report.reads_only, "{report:?}");
        assert_eq!(
            report.findings,
            [
                "It may call \"add_order\", which runs with its owner's rights.",
                "The extension \"dblink\" is installed: with a login of its own it can write.",
            ]
        );
    }

    #[test]
    fn a_name_with_control_characters_or_quotes_is_made_plain() {
        let report = postgres(&[("insert", "a\"b\u{1b}[31m\n\u{202e}c")]);
        refused(&report, "It may insert into \"a'b[31mc\".");
        let long = "x".repeat(300);
        for kind in ["insert", "owner", "definer", "extension"] {
            let name = format!("table: {long}");
            let report = postgres(&[(kind, &name), (kind, "table: y")]);
            assert!(
                report.findings.iter().all(|f| f.chars().count() <= 120),
                "{report:?}"
            );
        }
    }

    #[test]
    fn mongo_read_passes_and_read_write_is_named() {
        let read = doc! {"resource": {"db": "events", "collection": ""},
        "actions": ["find", "listCollections", "killCursors", "performRawDataOperations"]};
        let report = mongo(vec![read.clone()]);
        assert!(
            report.reads_only && report.findings.is_empty(),
            "{report:?}"
        );
        let write = doc! {"resource": {"db": "events", "collection": ""},
        "actions": ["find", "insert", "remove"]};
        refused(
            &mongo(vec![read, write]),
            "It may insert and remove in \"events\".",
        );
        for (resource, place) in [
            (doc! {"cluster": true}, "on the cluster"),
            (doc! {"anyResource": true}, "everywhere"),
            (doc! {"db": "", "collection": ""}, "in every database"),
            (
                doc! {"db": "", "collection": "c"},
                "in every collection \"c\"",
            ),
            (doc! {"db": "d", "collection": "c"}, "in \"d.c\""),
            (doc! {"odd": 1}, "on a resource of its own"),
        ] {
            refused(
                &mongo(vec![doc! {"resource": resource, "actions": ["shutdown"]}]),
                &format!("It may shutdown {place}."),
            );
        }
        let many: Vec<String> = (0..100).map(|n| format!("action{n}")).collect();
        let report = mongo(vec![doc! {"resource": {"cluster": true}, "actions": many}]);
        assert!(!report.reads_only);
        assert!(report.findings[0].chars().count() <= 120, "{report:?}");
    }

    #[test]
    fn mongo_without_access_control_is_said() {
        let off = of_mongo(&doc! {"authInfo": {
        "authenticatedUsers": [], "authenticatedUserPrivileges": []}, "ok": 1.0});
        refused(
            &off,
            "Everybody may do everything there: access control is off.",
        );
    }

    #[test]
    fn a_strange_mongo_answer_is_a_finding() {
        let user = vec![doc! {"user": "agent", "db": "admin"}];
        for status in [
            doc! {},
            doc! {"authInfo": 1},
            doc! {"authInfo": {"authenticatedUserPrivileges": []}},
            doc! {"authInfo": {"authenticatedUsers": user.clone()}},
            doc! {"authInfo": {"authenticatedUsers": user.clone(), "authenticatedUserPrivileges": []}},
            doc! {"authInfo": {"authenticatedUsers": user.clone(), "authenticatedUserPrivileges": [1]}},
            doc! {"authInfo": {"authenticatedUsers": user.clone(),
            "authenticatedUserPrivileges": [{"resource": {"cluster": true}}]}},
            doc! {"authInfo": {"authenticatedUsers": user,
            "authenticatedUserPrivileges": [{"resource": {"cluster": true}, "actions": [1]}]}},
        ] {
            let report = of_mongo(&status);
            assert!(
                !report.reads_only && !report.findings.is_empty(),
                "{status}"
            );
        }
    }

    #[test]
    fn a_check_is_due_after_a_day() {
        let now = Utc::now();
        let at = |ago: Duration| Access {
            checked_at: now - ago,
            reads_only: true,
            findings: vec![],
        };
        assert!(due(None, now));
        assert!(!due(Some(&at(Duration::hours(23))), now));
        assert!(due(Some(&at(Duration::hours(25))), now));
        // Core's clock may be a little ahead of this computer's, not a day.
        assert!(!due(Some(&at(Duration::seconds(-30))), now));
        assert!(due(Some(&at(Duration::hours(-25))), now));
    }
}
