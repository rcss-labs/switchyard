//! Per-program classification: wrappers are unwrapped, everything else is a leaf.

use switchyard_proto::model::Capability as C;

use crate::classify::Floor;
use crate::engine::{argv_text, basename, short, Engine, Via, MAX_DEPTH};
use crate::gitfiles::{config_value, current_branch, git_config};
use crate::shell::Word;

/// First non-option word; `?` when it is not statically known, so it never matches a safe list.
fn sub_arg(args: &[Word]) -> &str {
    match args
        .iter()
        .find(|w| !w.text.starts_with('-') || !w.is_literal())
    {
        Some(w) if w.is_literal() => w.text.as_str(),
        Some(_) => "?",
        None => "",
    }
}

fn texts(args: &[Word]) -> Vec<&str> {
    args.iter().map(|w| w.text.as_str()).collect()
}

fn has_flag(args: &[Word], flags: &[&str]) -> bool {
    args.iter().any(|w| {
        flags
            .iter()
            .any(|f| w.text == *f || (f.starts_with("--") && w.text.starts_with(&format!("{f}="))))
    })
}

/// Value of `--flag value` or `--flag=value`.
fn flag_value<'a>(args: &'a [Word], flags: &[&str]) -> Option<&'a Word> {
    for (i, w) in args.iter().enumerate() {
        for f in flags {
            if w.text == *f {
                return args.get(i + 1);
            }
        }
    }
    None
}

pub(crate) fn classify_argv(e: &mut Engine, argv: &[Word], via: &Via) {
    if argv.is_empty() {
        return;
    }
    e.depth += 1;
    if e.depth > MAX_DEPTH {
        e.ask(C::LocalCommands, "command nesting too deep");
        e.depth -= 1;
        return;
    }
    dispatch(e, argv, via);
    e.depth -= 1;
}

fn dispatch(e: &mut Engine, argv: &[Word], via: &Via) {
    let first = &argv[0];
    if (!first.is_literal() && first.text != "[") || first.text.is_empty() {
        e.ask(
            C::LocalCommands,
            &format!("command name not statically known: {}", argv_text(argv)),
        );
        return;
    }
    let name = basename(&first.text).to_string();
    let args = &argv[1..];
    // commands that can put a repository, or a link to one, where there was none
    if matches!(
        name.as_str(),
        "ln" | "cp"
            | "mv"
            | "rsync"
            | "tar"
            | "unzip"
            | "ditto"
            | "install"
            | "cpio"
            | "7z"
            | "gunzip"
            | "bsdtar"
            | "pax"
            | "scp"
            | "curl"
            | "wget"
    ) {
        e.layout_changed = true;
    }
    if try_runner(e, &name, args, via) {
        return;
    }
    match name.as_str() {
        n if AGENT_CLIS.contains(&n) => nested_agent(e, n, args, &argv_text(argv)),
        "sudo" | "doas" | "pkexec" => {
            let flags: &[&str] = &[
                "-u", "-g", "-h", "-p", "-C", "-r", "-t", "-T", "-U", "-D", "-R", "--user",
                "--group",
            ];
            let had = unwrap_simple(e, args, flags, 0, via);
            if !had {
                e.ask(C::LocalCommands, &format!("{name} without a command"));
            }
            e.ask(
                C::LocalCommands,
                &format!("privileged: {}", argv_text(argv)),
            );
        }
        "su" => {
            if let Some(script) = flag_value(args, &["-c", "--command"]) {
                if script.is_literal() {
                    e.classify_script(&script.text);
                }
            }
            e.ask(
                C::LocalCommands,
                &format!("switches user: {}", argv_text(argv)),
            );
        }
        "env" => env_wrapper(e, args, via),
        "command" | "builtin"
            if matches!(
                args.first().map(|w| w.text.as_str()),
                Some("-v") | Some("-V")
            ) =>
        {
            e.allow(C::LocalCommands, "command lookup");
        }
        "command" | "builtin" => {
            unwrap_simple(e, args, &[], 0, via);
        }
        "exec" => {
            unwrap_simple(e, args, &["-a"], 0, via);
        }
        "nohup" | "setsid" | "unbuffer" | "caffeinate" | "time" => {
            unwrap_simple(e, args, &["-f", "-o", "-p", "-t", "-w"], 0, via);
        }
        "nice" => {
            unwrap_simple(e, args, &["-n", "--adjustment"], 0, via);
        }
        "ionice" => {
            unwrap_simple(e, args, &["-c", "-n", "-p", "-P", "-u"], 0, via);
        }
        "stdbuf" => {
            unwrap_simple(e, args, &["-i", "-o", "-e"], 0, via);
        }
        "timeout" => {
            unwrap_simple(e, args, &["-k", "-s", "--kill-after", "--signal"], 1, via);
        }
        "taskset" | "chrt" | "chroot" => {
            unwrap_simple(e, args, &[], 1, via);
        }
        "flock" => {
            if let Some(script) = flag_value(args, &["-c", "--command"]) {
                if script.is_literal() {
                    e.classify_script(&script.text);
                } else {
                    e.ask(C::LocalCommands, "flock with a dynamic command");
                }
            } else {
                unwrap_simple(e, args, &["-w", "-E", "--timeout"], 1, via);
            }
        }
        "xargs" => xargs(e, args, via),
        "watch" => watch(e, args),
        "parallel" => e.ask(
            C::LocalCommands,
            &format!("parallel runs generated commands: {}", argv_text(argv)),
        ),
        "bash" | "sh" | "zsh" | "dash" | "ksh" | "ash" | "fish" | "csh" | "tcsh" => {
            shell_interpreter(e, argv, args, via)
        }
        "eval" => {
            if args.iter().all(Word::is_literal) {
                let joined = texts(args).join(" ");
                e.classify_script(&joined);
            } else {
                e.ask(
                    C::LocalCommands,
                    &format!("eval of a dynamic string: {}", argv_text(argv)),
                );
            }
        }
        "source" | "." => {
            e.head_unknown = true;
            match args.first() {
                Some(w) if w.is_literal() => {
                    e.check_path(w, false, true);
                    let t = w.text.as_str();
                    if (t.ends_with("/bin/activate") || t.ends_with("/Scripts/activate"))
                        && e.inside_workspace(t)
                    {
                        e.venv_active = true;
                    }
                    e.allow(C::LocalCommands, &format!("source {}", short(&w.text)));
                }
                _ => e.ask(C::LocalCommands, "source of a dynamic path"),
            }
        }
        "cd" | "pushd" => {
            let target = args.iter().find(|w| !w.text.starts_with('-'));
            e.change_dir(target);
            leaf(e, argv, &name, via);
        }
        "popd" => {
            e.cwd_unknown = true;
            e.head_unknown = true;
            e.allow(C::LocalCommands, "popd");
        }
        _ => leaf(e, argv, &name, via),
    }
}

/// Skips options (and the given value-taking ones) and positionals, then classifies the rest.
/// Returns whether a command was found.
fn unwrap_simple(
    e: &mut Engine,
    args: &[Word],
    value_flags: &[&str],
    skip_positional: usize,
    via: &Via,
) -> bool {
    let mut i = 0;
    let mut skipped = 0;
    while i < args.len() {
        let t = args[i].text.as_str();
        if t == "--" {
            i += 1;
            break;
        }
        if t.starts_with('-') && t.len() > 1 {
            i += if value_flags.contains(&t) { 2 } else { 1 };
            continue;
        }
        if skipped < skip_positional {
            skipped += 1;
            i += 1;
            continue;
        }
        break;
    }
    if i < args.len() {
        classify_argv(e, &args[i..], via);
        true
    } else {
        false
    }
}

fn env_wrapper(e: &mut Engine, args: &[Word], via: &Via) {
    let mut i = 0;
    let mut had_assign = false;
    while i < args.len() {
        let t = args[i].text.as_str();
        match t {
            "--" => {
                i += 1;
                break;
            }
            "-u" | "--unset" => {
                if let Some(n) = args.get(i + 1) {
                    e.check_env_name(&n.text, "");
                }
                i += 2;
            }
            "-C" | "--chdir" => {
                if let Some(d) = args.get(i + 1) {
                    e.check_path(d, false, true);
                }
                e.cwd_unknown = true;
                i += 2;
            }
            "-S" | "--split-string" => {
                if let Some(s) = args.get(i + 1) {
                    if s.is_literal() {
                        e.classify_script(&s.text);
                    } else {
                        e.ask(C::LocalCommands, "env -S with a dynamic string");
                    }
                }
                return;
            }
            _ if t.starts_with("--unset=") => {
                e.check_env_name(&t["--unset=".len()..], "");
                i += 1;
            }
            _ if t.starts_with('-') && t.len() > 1 => i += 1,
            _ => {
                if let Some((n, v)) = crate::shell::split_assignment(&args[i]) {
                    e.check_env_name(&n, &v.text);
                    had_assign = true;
                    i += 1;
                } else {
                    break;
                }
            }
        }
    }
    let _ = had_assign;
    if i < args.len() {
        classify_argv(e, &args[i..], via);
    } else {
        // the agent's environment holds what Core scoped for it; the owner can still say no
        e.ask(
            C::LocalCommands,
            "`env` without a command prints the environment, which may hold secrets",
        );
    }
}

fn xargs(e: &mut Engine, args: &[Word], via: &Via) {
    let mut i = 0;
    while i < args.len() {
        let t = args[i].text.as_str();
        if t == "--" {
            i += 1;
            break;
        }
        if !t.starts_with('-') || t.len() == 1 {
            break;
        }
        let takes_value = matches!(
            t,
            "-I" | "-n"
                | "-P"
                | "-L"
                | "-s"
                | "-d"
                | "-E"
                | "-a"
                | "-J"
                | "-R"
                | "-S"
                | "--max-args"
                | "--max-procs"
                | "--delimiter"
                | "--arg-file"
                | "--max-lines"
                | "--replace"
        );
        i += if takes_value { 2 } else { 1 };
    }
    if i >= args.len() {
        return; // plain `xargs` runs echo
    }
    let mut inner = via.clone();
    inner.xargs = true;
    classify_argv(e, &args[i..], &inner);
}

fn watch(e: &mut Engine, args: &[Word]) {
    let mut i = 0;
    while i < args.len() {
        let t = args[i].text.as_str();
        if !t.starts_with('-') || t.len() == 1 {
            break;
        }
        i += if matches!(t, "-n" | "--interval" | "-i") {
            2
        } else {
            1
        };
    }
    let rest = &args[i.min(args.len())..];
    if rest.iter().all(Word::is_literal) {
        e.classify_script(&texts(rest).join(" "));
    } else {
        e.ask(C::LocalCommands, "watch with a dynamic command");
    }
}

fn shell_interpreter(e: &mut Engine, argv: &[Word], args: &[Word], via: &Via) {
    let mut i = 0;
    while i < args.len() {
        let t = args[i].text.as_str();
        if t == "-o" || t == "+o" || t == "--rcfile" || t == "--init-file" {
            if t.starts_with("--") {
                e.ask(C::LocalCommands, "shell started with a custom rc file");
            }
            i += 2;
            continue;
        }
        let cluster = t.len() > 1
            && t.starts_with('-')
            && !t.starts_with("--")
            && t[1..].chars().all(|c| c.is_ascii_alphabetic());
        if cluster && t.contains('c') {
            match args.get(i + 1) {
                Some(script) if script.is_literal() => e.classify_script(&script.text),
                _ => e.ask(
                    C::LocalCommands,
                    &format!("shell -c with a dynamic script: {}", argv_text(argv)),
                ),
            }
            return;
        }
        if t == "--" {
            i += 1;
            break;
        }
        if t.starts_with('-') || t.starts_with('+') {
            // a trailing `o` in a cluster (-euo) takes the next word as its option name
            i += if cluster && t.ends_with('o') { 2 } else { 1 };
            continue;
        }
        break;
    }
    match args.get(i) {
        Some(file) => {
            e.head_unknown = true;
            if !file.is_literal() {
                e.ask(C::LocalCommands, "script path not statically known");
                return;
            }
            e.check_path(file, false, true);
            e.allow(
                C::LocalCommands,
                &format!("run script {}", short(&file.text)),
            );
        }
        None => match &via.stdin_script {
            Some(script) => e.classify_script(script),
            None => e.ask(
                C::LocalCommands,
                &format!("shell reads its commands from stdin: {}", argv_text(argv)),
            ),
        },
    }
}

// ---------- leaves ----------

const PATH_COMMANDS: &[&str] = &[
    "rm",
    "rmdir",
    "mv",
    "cp",
    "ln",
    "chmod",
    "chown",
    "chgrp",
    "mkdir",
    "touch",
    "tee",
    "dd",
    "truncate",
    "install",
    "rsync",
    "cat",
    "head",
    "tail",
    "less",
    "more",
    "ls",
    "find",
    "tar",
    "unzip",
    "zip",
    "gzip",
    "gunzip",
    "bzip2",
    "xz",
    "7z",
    "shred",
    "sed",
    "scp",
    "ditto",
    "cpio",
    "realpath",
    "stat",
    "file",
    "wc",
    "sort",
    "diff",
    "cmp",
    "du",
    "tree",
    "bat",
    "vim",
    "vi",
    "nano",
    "emacs",
    "code",
    "patch",
    "open",
    "grep",
    "rg",
    "ag",
    "egrep",
    "fgrep",
    "cd",
    "pushd",
    "mktemp",
    "readlink",
    "xxd",
    "hexdump",
    "strings",
    "base64",
    "md5sum",
    "sha256sum",
    "shasum",
    "zcat",
    "unxz",
    "bunzip2",
    "mkfifo",
    "rename",
    "unlink",
    "fd",
    "ack",
];

/// Commands that never modify the files named in their arguments.
const READ_ONLY_COMMANDS: &[&str] = &[
    "cat",
    "head",
    "tail",
    "less",
    "more",
    "ls",
    "grep",
    "rg",
    "ag",
    "egrep",
    "fgrep",
    "wc",
    "stat",
    "file",
    "diff",
    "cmp",
    "du",
    "tree",
    "bat",
    "git",
    "find",
    "readlink",
    "realpath",
    "xxd",
    "hexdump",
    "strings",
    "md5sum",
    "sha256sum",
    "shasum",
    "fd",
    "ack",
    "sort",
    "base64",
    "cd",
    "pushd",
];

/// Programs that move files or process data from stdin-supplied paths.
const STDIN_PATH_MUTATORS: &[&str] = &[
    "rm", "rmdir", "mv", "cp", "ln", "chmod", "chown", "chgrp", "mkdir", "touch", "tee",
    "truncate", "install", "shred", "sed", "unlink", "rename", "mkfifo",
];

const TAMPER_TOOLS: &[&str] = &[
    "tmux",
    "screen",
    "zellij",
    "osascript",
    "cliclick",
    "xdotool",
    "ydotool",
    "wtype",
    "ydotoold",
    "reptyr",
];

const SECRET_TOOLS: &[&str] = &[
    "op",
    "security",
    "kwallet-query",
    "kwalletcli",
    "secret-tool",
    "pass",
    "gopass",
    "keyctl",
    "vault",
    "bw",
    "lpass",
    "doppler",
    "aws-vault",
    "aws-sso-util",
    "saml2aws",
    "granted",
    "assume",
    "leapp",
    "awsume",
    "gimme-aws-creds",
    "git-credential",
    "git-credential-osxkeychain",
    "git-credential-store",
    "git-credential-manager",
    "ssh-add",
    "ssh-keygen",
    "ssh-keyscan",
    "sops",
    "age",
    "step",
];

const NETWORK_TOOLS: &[&str] = &[
    "ssh",
    "scp",
    "sftp",
    "rsync",
    "nc",
    "ncat",
    "netcat",
    "socat",
    "telnet",
    "ftp",
    "tftp",
    "mosh",
    "dig",
    "nslookup",
    "host",
    "traceroute",
    "ping",
    "ping6",
    "openssl",
    "nmap",
    "mtr",
    "aria2c",
    "lftp",
    "http",
    "https",
    "xh",
    "httpie",
];

const HTTP_TOOLS: &[&str] = &["curl", "wget", "http", "https", "xh", "aria2c"];

const PUBLISH: &[(&str, &str)] = &[
    ("npm", "publish"),
    ("yarn", "publish"),
    ("pnpm", "publish"),
    ("cargo", "publish"),
    ("twine", "upload"),
    ("docker", "push"),
    ("gem", "push"),
    ("podman", "push"),
    ("nerdctl", "push"),
];

/// Options whose value is data, not a path (commit messages, patterns, headers).
fn data_options(name: &str) -> &'static [&'static str] {
    match name {
        "git" => &["-m", "--message"],
        "gh" => &[
            "--body",
            "-b",
            "--title",
            "-t",
            "--comment",
            "--label",
            "--assignee",
            "--reviewer",
            "-r",
            "--add-reviewer",
            "-f",
            "--raw-field",
            "-F",
            "--field",
            "-q",
            "--jq",
            "-X",
            "--method",
            "-H",
            "--header",
        ],
        "curl" | "wget" | "http" | "https" | "xh" => &[
            "-H",
            "--header",
            "-d",
            "--data",
            "--data-raw",
            "--data-binary",
            "--data-urlencode",
            "--data-ascii",
            "-A",
            "--user-agent",
            "-u",
            "--user",
            "-e",
            "--referer",
            "-w",
            "--write-out",
            "-X",
            "--request",
            "--post-data",
            "--method",
            "--body-data",
        ],
        "sed" | "grep" | "egrep" | "fgrep" | "rg" | "ag" | "ack" => &[
            "-e",
            "--expression",
            "--regexp",
            "-m",
            "--max-count",
            "-A",
            "-B",
            "-C",
            "-g",
            "--glob",
            "-t",
            "--type",
        ],
        "awk" | "gawk" | "mawk" => &["-v", "-F"],
        "aws" => &[
            "--query",
            "--filters",
            "--filter",
            "--tag-specifications",
            "--tags",
            "--output",
            "--region",
            "--profile",
        ],
        "jq" => &["--arg", "--argjson"],
        _ => &[],
    }
}

fn first_positional_is_program(name: &str) -> bool {
    matches!(
        name,
        "sed" | "grep" | "egrep" | "fgrep" | "rg" | "ag" | "ack" | "awk" | "gawk" | "mawk" | "jq"
    )
}

fn is_pathish(text: &str) -> bool {
    text.starts_with('/') || text.starts_with('~') || text.starts_with('.') || text.contains('/')
}

fn strip_file_scheme(text: &str) -> &str {
    text.strip_prefix("fileb://")
        .or_else(|| text.strip_prefix("file://"))
        .unwrap_or(text)
}

/// Word values worth path-checking: the word itself, `--opt=value`, `key=value`, `a:b` lists.
fn path_candidates(w: &Word) -> Vec<Word> {
    let text = w.text.as_str();
    let mut out = Vec::new();
    let sub = |start_char: usize, w: &Word| -> Word {
        let value: String = w.text.chars().skip(start_char).collect();
        Word {
            text: value,
            unresolved: w.unresolved,
            first_unresolved: w.first_unresolved.map(|p| p.saturating_sub(start_char)),
            glob: w.glob,
            quoted: w.quoted,
        }
    };
    if text.starts_with('-') {
        if let Some(eq) = text.find('=') {
            out.push(sub(text[..=eq].chars().count(), w));
        } else if text.len() > 2 && !text.starts_with("--") {
            let rest = &text[2..];
            if rest.starts_with('/') || rest.starts_with('~') || rest.starts_with("..") {
                out.push(sub(2, w));
            }
        }
    } else {
        out.push(w.clone());
        if let Some(eq) = text.find('=') {
            let key = &text[..eq];
            if !key.is_empty() && key.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
                out.push(sub(text[..=eq].chars().count(), w));
            }
        }
    }
    let mut split = Vec::new();
    for c in &out {
        let t = strip_file_scheme(&c.text);
        if (t.starts_with('/') || t.starts_with('~')) && t.contains(':') && !t.contains("://") {
            for piece in t
                .split(':')
                .filter(|p| p.starts_with('/') || p.starts_with('~'))
            {
                split.push(Word::literal(piece));
            }
        }
    }
    out.extend(split);
    for c in &mut out {
        if c.text.starts_with("file://") || c.text.starts_with("fileb://") {
            c.text = strip_file_scheme(&c.text).to_string();
        }
    }
    out
}

/// Schemes that open a network connection from this machine (s3://, file:// and similar do not).
fn has_network_scheme(text: &str) -> bool {
    [
        "http://",
        "https://",
        "ftp://",
        "ftps://",
        "sftp://",
        "ssh://",
        "git://",
        "git+ssh://",
        "ws://",
        "wss://",
        "tcp://",
        "rsync://",
        "telnet://",
        "ldap://",
        "smb://",
    ]
    .iter()
    .any(|s| text.to_ascii_lowercase().contains(s))
}

fn scan_arguments(e: &mut Engine, name: &str, args: &[Word], via: &Via) {
    if matches!(
        name,
        "echo"
            | "printf"
            | "true"
            | "false"
            | ":"
            | "test"
            | "["
            | "sleep"
            | "date"
            | "pwd"
            | "whoami"
            | "uname"
    ) {
        return;
    }
    let path_command = PATH_COMMANDS.contains(&name);
    let write = !READ_ONLY_COMMANDS.contains(&name);
    let data = data_options(name);
    let mut skip_next = false;
    let mut program_skipped = !first_positional_is_program(name)
        || has_flag(args, &["-e", "-f", "--expression", "--regexp", "--file"]);
    let mut after_dashdash = false;
    for w in args {
        if skip_next {
            skip_next = false;
            continue;
        }
        if w.text == "--" {
            after_dashdash = true;
            continue;
        }
        let is_option = !after_dashdash && w.text.starts_with('-') && w.text.len() > 1;
        if is_option {
            if data.contains(&w.text.as_str()) {
                skip_next = true;
                continue;
            }
            if let Some((flag, _)) = w.text.split_once('=') {
                if data.contains(&flag) {
                    continue;
                }
            }
        } else if !program_skipped {
            program_skipped = true;
            continue;
        }
        // URLs
        if w.text.contains("://") && has_network_scheme(&w.text) {
            for part in w.text.split_whitespace().filter(|p| p.contains("://")) {
                let url = part.trim_matches(|c| c == '\'' || c == '"');
                let url = match url.find("://") {
                    Some(at) => {
                        let scheme_start = url[..at]
                            .rfind(|c: char| !c.is_ascii_alphanumeric() && c != '+')
                            .map_or(0, |p| p + 1);
                        &url[scheme_start..]
                    }
                    None => url,
                };
                if !url.starts_with("file://") && !url.starts_with("fileb://") {
                    e.check_url(url, name);
                }
            }
        }
        // scp-style remotes: user@host:path
        if matches!(name, "git" | "scp" | "rsync" | "ssh" | "sftp") && !w.text.contains("://") {
            if let Some((userhost, _)) = w.text.split_once(':') {
                if let Some((_, host)) = userhost.rsplit_once('@') {
                    let host = host.to_ascii_lowercase();
                    if !host.is_empty() && !e.host_allowed(&host) {
                        e.push_host(
                            C::NetworkOutsideAllowlist,
                            &format!("{name} remote {host}"),
                            Floor::None,
                            &host,
                        );
                    }
                }
            }
        }
        if w.text.contains("://") && !w.text.starts_with("file") && has_network_scheme(&w.text) {
            continue;
        }
        for cand in path_candidates(w) {
            if cand.text.contains("://") && has_network_scheme(&cand.text) {
                continue;
            }
            let non_option = !cand.text.starts_with('-');
            let literal_pathish = is_pathish(&cand.text) && !cand.unresolved;
            if path_command && non_option && (!cand.text.is_empty() || cand.starts_unresolved()) {
                e.check_path(&cand, write, true);
            } else if literal_pathish {
                e.check_path(&cand, write, false);
            }
        }
        if via.xargs && STDIN_PATH_MUTATORS.contains(&name) {
            // handled once below
        }
    }
    if via.xargs && STDIN_PATH_MUTATORS.contains(&name) {
        e.ask(
            C::FilesOutsideWorkspace,
            &format!("{name} will receive paths from stdin"),
        );
    }
}

fn leaf(e: &mut Engine, argv: &[Word], name: &str, via: &Via) {
    let args = &argv[1..];
    let detail = argv_text(argv);

    if TAMPER_TOOLS.contains(&name) {
        e.tamper(&format!(
            "{name} can drive the terminal that shows approval prompts: {detail}"
        ));
        return;
    }
    if name == "yard" || name.starts_with("switchyard") {
        e.tamper(&format!(
            "Switchyard administration is not available to agents: {detail}"
        ));
        return;
    }
    if name.starts_with("git-credential") {
        e.block(&format!("credential helper: {detail}"));
        return;
    }

    scan_arguments(e, name, args, via);
    if name == "rm" {
        rm_in_opened_folder(e, args, &detail);
    }

    match name {
        "git" => git(e, args, &detail),
        "ps" => ps(e, args, &detail),
        "hub" => hub(e, args, &detail),
        "glab" => glab(e, args, &detail),
        "aws" => aws(e, args, &detail),
        "terraform" | "tofu" | "terragrunt" | "terraform-bin" => terraform(e, name, args, &detail),
        "packer" => packer(e, args, &detail),
        "gh" => gh(e, args, &detail),
        "find" => find(e, args, via),
        "printenv" => {
            if args.iter().any(|w| crate::engine::secret_var_name(&w.text)) {
                e.block("printenv exposes a secret variable");
            } else if args.iter().all(|w| w.text.starts_with('-')) {
                e.ask(
                    C::LocalCommands,
                    "printenv prints the whole environment, which may hold secrets",
                );
            } else {
                e.allow(C::LocalCommands, &detail);
            }
        }
        "export" | "declare" | "typeset" | "set" => {
            let dumps = args.is_empty() && name != "set"
                || has_flag(args, &["-p", "-x"]) && args.iter().all(|w| w.text.starts_with('-'))
                || (name == "set" && args.is_empty());
            for w in args {
                if let Some((n, v)) = crate::shell::split_assignment(w) {
                    e.env_sticky = true;
                    e.check_env_name(&n, &v.text);
                }
            }
            if dumps {
                e.ask(
                    C::LocalCommands,
                    &format!("`{detail}` dumps the environment, which may hold secrets"),
                );
            } else {
                e.allow(C::LocalCommands, &detail);
            }
        }
        "unset" => {
            e.env_sticky = true;
            for w in args {
                e.check_env_name(&w.text, "");
            }
            e.allow(C::LocalCommands, &detail);
        }
        n if SECRET_TOOLS.contains(&n) => {
            let harmless = matches!(
                args.first().map(|w| w.text.as_str()),
                Some("--version")
                    | Some("-v")
                    | Some("--help")
                    | Some("-h")
                    | Some("version")
                    | Some("whoami")
                    | Some("status")
            );
            if harmless && matches!(n, "op" | "vault" | "bw") {
                e.allow(C::LocalCommands, &detail);
            } else {
                e.block(&format!("credential access: {detail}"));
            }
        }
        "gpg" | "gpg2" => {
            if has_flag(
                args,
                &[
                    "-d",
                    "--decrypt",
                    "--export-secret-keys",
                    "--export-secret-subkeys",
                    "--batch",
                ],
            ) {
                e.block(&format!("GPG secret operation: {detail}"));
            } else {
                e.allow(C::LocalCommands, &detail);
            }
        }
        n if HTTP_TOOLS.contains(&n) => http_tool(e, n, args, &detail),
        n if NETWORK_TOOLS.contains(&n) => {
            e.push(
                C::NetworkOutsideAllowlist,
                &format!("network program: {detail}"),
                Floor::None,
            );
        }
        "brew" | "apt" | "apt-get" | "aptitude" | "dnf" | "yum" | "zypper" | "pacman" | "apk"
        | "snap" | "port" | "nix-env" | "flatpak" | "choco" | "winget" | "dpkg" | "rpm" | "mas"
        | "softwareupdate" => {
            let sub = sub_arg(args);
            const READS: &[&str] = &[
                "list",
                "info",
                "search",
                "show",
                "outdated",
                "deps",
                "leaves",
                "desc",
                "doctor",
                "config",
                "help",
                "version",
                "env",
                "--version",
                "query",
                "policy",
                "-q",
                "-l",
                "-s",
                "-Q",
                "-Ss",
                "-Qi",
                "-Ql",
                "uses",
                "cat",
                "home",
                "tap-info",
                "services",
            ];
            if READS.contains(&sub) || sub.is_empty() && !has_flag(args, &["-S", "-U", "-i", "-F"])
            {
                e.allow(C::LocalCommands, &detail);
            } else {
                e.push(C::InstallSystemPackages, &detail, Floor::None);
            }
        }
        "npm" | "pnpm" | "yarn" | "bun" => {
            let sub = sub_arg(args);
            if has_flag(args, &["-g", "--global"]) || (name == "yarn" && sub == "global") {
                e.push(
                    C::InstallSystemPackages,
                    &format!("global package install: {detail}"),
                    Floor::None,
                );
            } else if PUBLISH.iter().any(|(n, s)| *n == name && *s == sub) {
                e.push(
                    C::NetworkOutsideAllowlist,
                    &format!("publishes a package: {detail}"),
                    Floor::Ask,
                );
            } else {
                e.allow(C::LocalCommands, &detail);
            }
        }
        "pip" | "pip3" | "pipx" | "uv" | "conda" | "mamba" | "gem" | "go" | "cargo" | "twine"
        | "composer" => {
            let sub = sub_arg(args);
            if PUBLISH.iter().any(|(n, s)| *n == name && *s == sub) {
                e.push(
                    C::NetworkOutsideAllowlist,
                    &format!("publishes a package: {detail}"),
                    Floor::Ask,
                );
            } else if matches!(name, "pip" | "pip3") && sub == "install" {
                pip_install(e, &argv[0], args, &detail);
            } else if name == "uv"
                && matches!(sub, "pip" | "add" | "sync" | "run" | "venv" | "lock")
            {
                if has_flag(args, &["--system", "--break-system-packages"]) {
                    e.push(C::InstallSystemPackages, &detail, Floor::None);
                } else {
                    e.allow(C::LocalCommands, &detail);
                }
            } else if (matches!(name, "cargo" | "go" | "gem" | "pipx" | "conda" | "mamba")
                && matches!(sub, "install" | "uninstall"))
                && !(name == "pipx" && sub == "uninstall")
            {
                e.push(C::InstallSystemPackages, &detail, Floor::None);
            } else {
                e.allow(C::LocalCommands, &detail);
            }
        }
        "docker" | "podman" | "nerdctl" | "docker-compose" | "colima" | "lima" => {
            let sub = sub_arg(args);
            const SAFE: &[&str] = &[
                "ps", "images", "logs", "inspect", "version", "info", "stats", "top", "history",
                "port", "diff", "events", "build", "buildx", "image", "search",
            ];
            let publishes = PUBLISH.iter().any(|(n, s)| *n == name && *s == sub);
            if publishes {
                e.push(
                    C::NetworkOutsideAllowlist,
                    &format!("publishes an image: {detail}"),
                    Floor::Ask,
                );
            } else if SAFE.contains(&sub) && !has_flag(args, &["--privileged"]) {
                e.allow(C::LocalCommands, &detail);
            } else {
                e.ask(
                    C::LocalCommands,
                    &format!("containers can mount host paths or run privileged: {detail}"),
                );
            }
        }
        "kubectl" | "oc" | "k" => kubectl(e, args, &detail),
        "helm" => {
            let sub = sub_arg(args);
            if matches!(
                sub,
                "list"
                    | "status"
                    | "template"
                    | "lint"
                    | "show"
                    | "search"
                    | "version"
                    | "env"
                    | "dependency"
                    | "dep"
                    | "repo"
                    | "get"
                    | "history"
            ) && !has_flag(args, &["add", "update", "remove"])
            {
                e.allow(C::LocalCommands, &detail);
            } else {
                e.ask(C::LocalCommands, &format!("cluster change: {detail}"));
            }
        }
        "kill" | "pkill" | "killall" | "skill" | "launchctl" | "systemctl" | "service"
            if aims_at_switchyard(name, args) =>
        {
            e.tamper(&format!(
                "stops or changes Switchyard's own services or processes: {detail}"
            ));
        }
        "launchctl"
            if matches!(
                sub_arg(args),
                "print" | "procinfo" | "getenv" | "dumpstate" | "export" | "print-cache"
            ) =>
        {
            e.block(&format!(
                "launchctl can print other processes' environments: {detail}"
            ));
        }
        "kill" | "pkill" | "killall" | "skill" | "launchctl" | "systemctl" | "crontab"
        | "shutdown" | "reboot" | "halt" | "mount" | "umount" | "diskutil" | "networksetup"
        | "scutil" | "pmset" | "defaults" | "chsh" | "passwd" | "useradd" | "usermod"
        | "visudo" => {
            e.ask(
                C::LocalCommands,
                &format!("affects the system or other processes: {detail}"),
            );
        }
        "python" | "python3" | "node" | "nodejs" | "deno" | "bun-run" | "ruby" | "perl" | "php"
        | "lua" | "awk" | "gawk" | "mawk" => interpreter(e, argv, name, args, &detail),
        n if n.starts_with("python3.") || n.starts_with("python2") => {
            interpreter(e, argv, name, args, &detail)
        }
        "curl-config" => e.allow(C::LocalCommands, &detail),
        _ => e.allow(C::LocalCommands, &detail),
    }
}

fn inline_code(e: &mut Engine, name: &str, args: &[Word], detail: &str) {
    const FLAGS: &[&str] = &["-c", "-e", "-E", "-p", "-r", "--eval", "--print"];
    let mut code: Vec<&str> = Vec::new();
    for (i, w) in args.iter().enumerate() {
        if FLAGS.contains(&w.text.as_str()) {
            if let Some(c) = args.get(i + 1) {
                code.push(c.text.as_str());
            }
        }
    }
    if matches!(name, "awk" | "gawk" | "mawk") {
        if let Some(program) = args.iter().find(|w| !w.text.starts_with('-')) {
            code.push(program.text.as_str());
        }
    }
    const SPAWN: &[&str] = &[
        "system",
        "subprocess",
        "popen",
        "exec",
        "spawn",
        "child_process",
        "`",
        "shell_exec",
        "passthru",
        "proc_open",
        "deno.run",
        "deno.command",
        "os.execute",
        "pty.",
    ];
    let lower = code.join("\n").to_ascii_lowercase();
    if SPAWN.iter().any(|m| lower.contains(m)) {
        e.ask(
            C::LocalCommands,
            &format!("inline code can start other programs: {detail}"),
        );
    } else {
        e.allow(C::LocalCommands, detail);
    }
}

fn find(e: &mut Engine, args: &[Word], via: &Via) {
    let mut i = 0;
    while i < args.len() {
        if matches!(
            args[i].text.as_str(),
            "-exec" | "-execdir" | "-ok" | "-okdir"
        ) {
            let start = i + 1;
            let mut end = start;
            while end < args.len() && !matches!(args[end].text.as_str(), ";" | "+") {
                end += 1;
            }
            if end >= args.len() {
                e.ask(C::LocalCommands, "find -exec without a terminator");
                return;
            }
            if end > start {
                classify_argv(e, &args[start..end], via);
            }
            i = end;
        }
        i += 1;
    }
    // `find . -delete` and `find . -exec rm ...` at the top of an opened folder
    let removes = has_flag(args, &["-delete"])
        || args.windows(2).any(|w| {
            matches!(w[0].text.as_str(), "-exec" | "-execdir" | "-ok" | "-okdir")
                && matches!(basename(&w[1].text), "rm" | "rmdir" | "unlink" | "shred")
        });
    if removes && !e.opened.is_empty() {
        let starts: Vec<&Word> = args
            .iter()
            .take_while(|w| !w.text.starts_with(['-', '(', '!']))
            .collect();
        let top = if starts.is_empty() {
            e.runs_in_opened(None)
        } else {
            starts.iter().any(|w| match e.paths_of(&w.text) {
                Some(ps) => ps.iter().any(|p| e.is_opened_top(p)),
                None => e.runs_in_opened(None),
            })
        };
        if top {
            e.ask_always(
                C::LocalCommands,
                "find removes files at the top of an opened folder",
            );
        }
    }
    if has_flag(args, &["-delete"]) {
        e.allow(C::LocalCommands, "find -delete");
    } else {
        e.allow(C::LocalCommands, "find");
    }
}

fn http_tool(e: &mut Engine, name: &str, args: &[Word], detail: &str) {
    let mut writes = false;
    let mut url_seen = false;
    let mut positional = false;
    let write_flags = [
        "-d",
        "--data",
        "--data-raw",
        "--data-binary",
        "--data-urlencode",
        "--data-ascii",
        "-F",
        "--form",
        "-T",
        "--upload-file",
        "--json",
        "--post-data",
        "--post-file",
        "--body-data",
        "--body-file",
        "-X",
        "--request",
        "--method",
        "-K",
    ];
    let value_flags = [
        "-H",
        "--header",
        "-A",
        "--user-agent",
        "-u",
        "--user",
        "-e",
        "--referer",
        "-o",
        "--output",
        "-w",
        "--write-out",
        "--max-time",
        "-m",
        "--connect-timeout",
        "--retry",
        "-x",
        "--proxy",
        "--cacert",
        "--cert",
        "--key",
        "-b",
        "--cookie",
        "-c",
        "--cookie-jar",
        "--resolve",
        "-O",
        "-P",
        "--limit-rate",
    ];
    let mut i = 0;
    while i < args.len() {
        let t = args[i].text.as_str();
        if write_flags.contains(&t) {
            if matches!(t, "-X" | "--request" | "--method") {
                let m = args
                    .get(i + 1)
                    .map(|w| w.text.to_ascii_uppercase())
                    .unwrap_or_default();
                if !matches!(m.as_str(), "GET" | "HEAD") {
                    writes = true;
                }
            } else {
                writes = true;
            }
            i += 2;
            continue;
        }
        if t.starts_with("--data")
            || t.starts_with("--form")
            || t.starts_with("--post")
            || t.starts_with("--upload")
        {
            writes = true;
        }
        if t.starts_with("-X")
            && t.len() > 2
            && !t[2..].eq_ignore_ascii_case("GET")
            && !t[2..].eq_ignore_ascii_case("HEAD")
        {
            writes = true;
        }
        if value_flags.contains(&t) {
            if matches!(t, "-H" | "--header") {
                let h = args
                    .get(i + 1)
                    .map(|w| w.text.to_ascii_lowercase())
                    .unwrap_or_default();
                if h.starts_with("authorization")
                    || h.starts_with("x-api-key")
                    || h.contains("token")
                {
                    writes = true; // credentials leave the machine: always show it
                }
            }
            i += 2;
            continue;
        }
        if !t.starts_with('-') {
            positional = true;
            if t.contains("://") {
                url_seen = true;
            }
        }
        i += 1;
    }
    if positional && !url_seen {
        e.push(
            C::NetworkOutsideAllowlist,
            &format!("{name}: host cannot be determined: {detail}"),
            Floor::Ask,
        );
    }
    if writes {
        e.push(
            C::NetworkOutsideAllowlist,
            &format!("sends data or credentials: {detail}"),
            Floor::Ask,
        );
    }
    e.allow(C::LocalCommands, detail);
}

fn kubectl(e: &mut Engine, args: &[Word], detail: &str) {
    let positional: Vec<&str> = args
        .iter()
        .filter(|w| !w.text.starts_with('-') || !w.is_literal())
        .map(|w| if w.is_literal() { w.text.as_str() } else { "?" })
        .collect();
    let sub = positional.first().copied().unwrap_or("");
    let touches_secret = positional.iter().skip(1).any(|p| {
        let l = p.to_ascii_lowercase();
        l == "secret"
            || l == "secrets"
            || l.starts_with("secret/")
            || l.starts_with("secrets/")
            || l.contains(",secret")
    });
    if touches_secret || (sub == "config" && has_flag(args, &["--raw"])) {
        e.block(&format!(
            "reads cluster secrets or raw kubeconfig: {detail}"
        ));
        return;
    }
    const READS: &[&str] = &[
        "get",
        "describe",
        "logs",
        "top",
        "explain",
        "api-resources",
        "api-versions",
        "version",
        "cluster-info",
        "diff",
        "events",
        "wait",
        "options",
    ];
    let config_read = sub == "config"
        && matches!(
            positional.get(1).copied(),
            Some("view") | Some("current-context") | Some("get-contexts") | Some("get-clusters")
        );
    let auth_read = sub == "auth" && positional.get(1).copied() == Some("can-i");
    if READS.contains(&sub) || config_read || auth_read {
        e.allow(C::LocalCommands, detail);
    } else {
        e.ask(C::LocalCommands, &format!("cluster change: {detail}"));
    }
}

// ---------- git ----------

fn git_safe_config(key: &str) -> bool {
    let k = key.to_ascii_lowercase();
    k.starts_with("user.")
        || k.starts_with("advice.")
        || k.starts_with("color.")
        || k == "commit.gpgsign"
        || k == "core.quotepath"
        || k == "init.defaultbranch"
        || k == "pull.rebase"
        || k == "core.autocrlf"
}

fn dangerous_config_key(key: &str) -> bool {
    let k = key.to_ascii_lowercase();
    k.starts_with("alias.")
        || k.starts_with("credential")
        || k.starts_with("url.")
        || k.starts_with("filter.")
        || k.starts_with("include")
        || k.starts_with("http.")
        || k.starts_with("gpg.")
        || k.starts_with("uploadpack.")
        || k.starts_with("protocol.")
        || k.starts_with("diff.")
        || k.starts_with("merge.")
        || k.starts_with("sendemail")
        || k.contains("pushurl")
        || k.contains(".push")
        || k.starts_with("push.")
        || matches!(
            k.as_str(),
            "core.hookspath"
                | "core.sshcommand"
                | "core.fsmonitor"
                | "core.pager"
                | "core.editor"
                | "core.askpass"
                | "core.gitproxy"
                | "core.attributesfile"
                | "core.excludesfile"
                | "init.templatedir"
        )
        || (k.starts_with("remote.") && k.ends_with(".url"))
}

pub(crate) const GIT_KNOWN: &[&str] = &[
    "status",
    "log",
    "diff",
    "show",
    "add",
    "commit",
    "restore",
    "stash",
    "merge",
    "fetch",
    "pull",
    "clone",
    "init",
    "branch",
    "tag",
    "remote",
    "rev-parse",
    "rev-list",
    "ls-files",
    "ls-tree",
    "ls-remote",
    "blame",
    "grep",
    "describe",
    "shortlog",
    "cherry-pick",
    "revert",
    "apply",
    "am",
    "format-patch",
    "mv",
    "rm",
    "clean",
    "gc",
    "fsck",
    "reflog",
    "show-ref",
    "symbolic-ref",
    "update-ref",
    "cat-file",
    "hash-object",
    "write-tree",
    "commit-tree",
    "checkout",
    "switch",
    "rebase",
    "reset",
    "bisect",
    "worktree",
    "submodule",
    "notes",
    "archive",
    "bundle",
    "count-objects",
    "diff-tree",
    "diff-index",
    "name-rev",
    "merge-base",
    "for-each-ref",
    "check-ignore",
    "var",
    "version",
    "help",
    "sparse-checkout",
    "maintenance",
    "range-diff",
    "stripspace",
    "config",
    "push",
    "credential",
    "lfs",
    "whatchanged",
    "show-branch",
    "verify-commit",
    "verify-tag",
    "cherry",
];

/// Removing an opened folder, or what lies directly in it, removes a whole repository's work:
/// `rm -r` of either, `rm -f *` at the top, `rm -rf src/*`.
fn rm_in_opened_folder(e: &mut Engine, args: &[Word], detail: &str) {
    if e.opened.is_empty() {
        return;
    }
    let recursive = args.iter().any(|w| {
        let t = w.text.as_str();
        t == "--recursive" || (t.starts_with('-') && !t.starts_with("--") && t.contains(['r', 'R']))
    });
    let mut after_options = false;
    for w in args {
        if !after_options && w.text == "--" {
            after_options = true;
            continue;
        }
        if !after_options && w.text.starts_with('-') {
            continue;
        }
        let glob = w.text.contains(['*', '?', '[']);
        let hit = match e.paths_of(&w.text) {
            Some(paths) => paths.iter().any(|p| {
                if glob {
                    // everything in the folder, or everything in a folder of its top level
                    let parent = p.parent();
                    parent.is_some_and(|d| e.is_opened_root(d))
                        || (recursive && parent.is_some_and(|d| e.is_opened_top(d)))
                } else {
                    recursive && e.is_opened_top(p)
                }
            }),
            None => e.runs_in_opened(None),
        };
        // an unknown word (`$x`) may be anything
        if hit || (w.starts_unresolved() && e.runs_in_opened(None)) {
            e.ask_always(
                C::LocalCommands,
                &format!("removes a whole opened folder or its top level: {detail}"),
            );
            return;
        }
    }
}

/// How much a git command can lose in a folder the owner opened.
#[derive(PartialEq)]
enum Loss {
    /// Nothing that cannot be brought back with git (or nothing at all).
    None,
    /// History that the reflog brings back: an ordinary question a session decision covers.
    Recoverable,
    /// Uncommitted or untracked work, stashes, unmerged branches, the reflog: asked every time.
    Work,
}

/// Git commands that throw away work or history. `exists` tells whether a word names a file or
/// folder where the command runs.
fn git_loss(sub: &str, rest: &[Word], exists: &dyn Fn(&str) -> bool) -> Loss {
    let flag = |names: &[&str]| rest.iter().any(|w| names.contains(&w.text.as_str()));
    // a letter in a group of short flags (`-fd`, `-xdf`), or alone
    let short = |c: char| {
        rest.iter().any(|w| {
            let t = w.text.as_str();
            t.starts_with('-') && !t.starts_with("--") && t[1..].contains(c)
        })
    };
    let positional: Vec<&str> = rest
        .iter()
        .map(|w| w.text.as_str())
        .filter(|t| !t.starts_with('-'))
        .collect();
    let first_word = positional.first().copied().unwrap_or("");
    let lost = |yes: bool| if yes { Loss::Work } else { Loss::None };
    match sub {
        "reset" => lost(flag(&["--hard", "--merge", "--keep"])),
        "checkout" => lost(
            flag(&["--", "--force"])
                || short('f')
                || short('B')
                || positional.contains(&".")
                || positional.iter().any(|p| exists(p))
                || (!(short('b') || short('t') || flag(&["--track", "--orphan"]))
                    && positional.len() >= 2),
        ),
        "switch" => lost(
            flag(&["--force", "--discard-changes", "--force-create"]) || short('f') || short('C'),
        ),
        "restore" => {
            lost(!(flag(&["--staged"]) || short('S')) || flag(&["--worktree"]) || short('W'))
        }
        "clean" => lost(!(flag(&["--dry-run"]) || short('n'))),
        "rm" => lost(flag(&["--force"]) || short('f')),
        "branch" => lost(short('D') || flag(&["--force"]) || short('f')),
        "stash" => lost(matches!(first_word, "drop" | "clear")),
        "update-ref" => lost(short('d')),
        "reflog" => lost(matches!(first_word, "expire" | "delete")),
        "gc" => lost(flag(&["--prune=now"])),
        "filter-branch" | "filter-repo" => Loss::Work,
        "rebase" => {
            if flag(&["--abort", "--quit"]) {
                Loss::None
            } else {
                Loss::Recoverable
            }
        }
        "commit" if flag(&["--amend"]) => Loss::Recoverable,
        "pull" if flag(&["--rebase"]) || short('r') => Loss::Recoverable,
        _ => Loss::None,
    }
}

fn git(e: &mut Engine, args: &[Word], detail: &str) {
    // global options
    let mut i = 0;
    let mut repo_dirs: Vec<&Word> = Vec::new();
    while i < args.len() {
        let t = args[i].text.as_str();
        match t {
            "-C" | "--git-dir" | "--work-tree" | "--namespace" | "--exec-path"
            | "--super-prefix" | "--config-env" => {
                if let Some(v) = args.get(i + 1) {
                    if t != "--namespace" && t != "--config-env" {
                        repo_dirs.push(v);
                    }
                }
                i += 2;
            }
            "-c" => {
                if let Some(v) = args.get(i + 1) {
                    let key = v.text.split('=').next().unwrap_or("");
                    if !git_safe_config(key) || !v.is_literal() {
                        e.ask(
                            C::LocalCommands,
                            &format!(
                                "git -c {} can run commands or change remotes",
                                short(&v.text)
                            ),
                        );
                    }
                }
                i += 2;
            }
            _ if t.starts_with("--git-dir=") || t.starts_with("--work-tree=") => {
                let value = t.split_once('=').map(|x| x.1).unwrap_or("");
                repo_dirs.push(&args[i]);
                let _ = value;
                i += 1;
            }
            _ if t.starts_with("--exec-path") => {
                e.ask(
                    C::LocalCommands,
                    "git --exec-path changes which programs git runs",
                );
                i += 1;
            }
            _ if t.starts_with('-') => i += 1,
            _ => break,
        }
    }
    for dir in &repo_dirs {
        let value = match dir.text.split_once('=') {
            Some((flag, v)) if flag.starts_with("--") => Word {
                text: v.to_string(),
                ..(*dir).clone()
            },
            _ => (*dir).clone(),
        };
        e.check_path(&value, false, true);
    }
    let Some(sub_word) = args.get(i) else {
        e.allow(C::LocalCommands, detail);
        return;
    };
    if !sub_word.is_literal() {
        e.ask(
            C::LocalCommands,
            &format!("git subcommand not statically known: {detail}"),
        );
        return;
    }
    let sub = sub_word.text.as_str();
    let rest = &args[i + 1..];
    // where does git run? -C applies relative to the previous directory
    let mut git_cwd: Option<std::path::PathBuf> = e.cwds.first().cloned();
    if e.cwds.len() != 1 || e.cwd_unknown {
        git_cwd = None;
    }
    let mut c_dirs = Vec::new();
    let mut k = 0;
    while k < i {
        if args[k].text == "-C" {
            if let Some(v) = args.get(k + 1) {
                c_dirs.push(v.text.clone());
            }
            k += 1;
        }
        k += 1;
    }
    for d in &c_dirs {
        git_cwd = match (git_cwd, crate::paths::expand_tilde(d)) {
            (Some(base), Some(p)) => Some(crate::paths::resolve(&base.join(p))),
            _ => None,
        };
    }
    if !GIT_KNOWN.contains(&sub) {
        e.ask(
            C::LocalCommands,
            &format!("git subcommand not recognised (may be an alias): {detail}"),
        );
        return;
    }
    // in a folder the owner opened for the session, what destroys work asks every time
    let loss = {
        let base = git_cwd.clone();
        git_loss(sub, rest, &|word| {
            !word.is_empty()
                && base
                    .as_ref()
                    .is_some_and(|b| std::fs::symlink_metadata(b.join(word)).is_ok())
        })
    };
    if loss != Loss::None {
        let mut dirs: Option<Vec<std::path::PathBuf>> = git_cwd.clone().map(|d| vec![d]);
        for dir in &repo_dirs {
            let value = dir
                .text
                .split_once('=')
                .map_or(dir.text.as_str(), |(f, v)| {
                    if f.starts_with("--") {
                        v
                    } else {
                        dir.text.as_str()
                    }
                });
            match e.paths_of(value) {
                Some(paths) => dirs.get_or_insert_with(Vec::new).extend(paths),
                None => dirs = None,
            }
        }
        if e.runs_in_opened(dirs.as_deref()) {
            let text = format!("destroys work or history in an opened folder: {detail}");
            if loss == Loss::Work {
                e.ask_always(C::LocalCommands, &text);
            } else {
                e.ask(C::LocalCommands, &text);
            }
            return;
        }
    }
    if matches!(sub, "checkout" | "switch") {
        // remember where HEAD may now point so a later bare `git push` can still be judged
        let mut it = rest.iter().map(|w| w.text.as_str()).peekable();
        while let Some(t) = it.next() {
            if matches!(t, "-b" | "-B" | "-c" | "-C") {
                if let Some(n) = it.next() {
                    e.head_hints.push(n.to_string());
                }
            } else if !t.starts_with('-') {
                e.head_hints.push(t.to_string());
                break;
            }
        }
    }
    if matches!(
        sub,
        "checkout" | "switch" | "rebase" | "worktree" | "bisect" | "symbolic-ref" | "clone"
    ) || (sub == "branch" && has_flag(rest, &["-m", "-M", "-c", "-C", "--move", "--copy"]))
    {
        e.head_unknown = true;
    }
    // `stash -u` only sets untracked files aside; it matters when one of them is a guardrail
    // file that the workspace holds (the generated settings are untracked)
    let guardrail_files_present = || {
        e.roots.iter().any(|root| {
            [".claude", ".codex", ".switchyard"]
                .iter()
                .any(|d| root.join(d).exists())
        })
    };
    let removes_untracked = sub == "clean" && !has_flag(rest, &["-n", "--dry-run"])
        || sub == "stash"
            && has_flag(rest, &["-u", "--include-untracked", "-a", "--all"])
            && guardrail_files_present()
        || sub == "worktree"
            && rest
                .iter()
                .any(|w| matches!(w.text.as_str(), "remove" | "prune"));
    if removes_untracked {
        // untracked files include the generated Claude and Codex settings
        e.ask(
            C::LocalCommands,
            &format!("deletes untracked files, which may include guardrail settings: {detail}"),
        );
        return;
    }
    if matches!(
        sub,
        "init" | "clone" | "worktree" | "submodule" | "bundle" | "checkout" | "restore"
    ) {
        e.layout_changed = true;
    }
    if let Some(why) = git_runs_or_fetches_elsewhere(e, sub, rest) {
        e.ask(C::LocalCommands, &format!("{why}: {detail}"));
    }
    match sub {
        "push" => {
            let global_issue = args[..i].iter().find_map(|w| {
                let t = w.text.as_str();
                (t == "-c"
                    || t.starts_with("--git-dir")
                    || t.starts_with("--work-tree")
                    || t.starts_with("--config-env")
                    || t.starts_with("--exec-path")
                    || t.starts_with("--namespace"))
                .then_some("git is given -c, --git-dir, --work-tree or similar global options")
            });
            git_push(e, rest, git_cwd.as_deref(), global_issue, detail)
        }
        "credential" => e.block(&format!("git credential helper access: {detail}")),
        // adding or changing a remote in the same script would redirect a later push, which is
        // judged from the configuration as it is now
        "remote"
            if rest
                .iter()
                .find(|w| !w.text.starts_with('-'))
                .is_some_and(|w| !matches!(w.text.as_str(), "show" | "get-url")) =>
        {
            e.ask(
                C::LocalCommands,
                &format!("changes where pushes can go: {detail}"),
            )
        }
        "config" => {
            let read = has_flag(
                rest,
                &[
                    "--get",
                    "--get-all",
                    "--get-regexp",
                    "--list",
                    "-l",
                    "--show-origin",
                    "--show-scope",
                    "--name-only",
                ],
            );
            let scoped = has_flag(
                rest,
                &["--global", "--system", "--file", "-f", "--worktree"],
            );
            let key = rest
                .iter()
                .find(|w| !w.text.starts_with('-'))
                .map(|w| w.text.as_str())
                .unwrap_or("");
            if scoped && !read {
                e.ask(
                    C::FilesOutsideWorkspace,
                    &format!("git config outside the repository: {detail}"),
                );
            } else if !read && dangerous_config_key(key) {
                e.ask(
                    C::LocalCommands,
                    &format!("git config {key} can run commands or redirect pushes: {detail}"),
                );
            } else {
                e.allow(C::LocalCommands, detail);
            }
        }
        _ => e.allow(C::LocalCommands, detail),
    }
}

const PUSH_FLAGS: &[&str] = &[
    "-f",
    "--force",
    "--force-with-lease",
    "--force-if-includes",
    "-u",
    "--set-upstream",
    "-n",
    "--dry-run",
    "-v",
    "--verbose",
    "-q",
    "--quiet",
    "--tags",
    "--follow-tags",
    "--no-verify",
    "--verify",
    "--atomic",
    "--porcelain",
    "--progress",
    "--thin",
    "--no-thin",
    "--prune",
    "--delete",
    "-d",
    "--all",
    "--branches",
    "--mirror",
    "--no-signed",
    "--signed",
    "--no-follow-tags",
    "--no-force-with-lease",
    "--no-recurse-submodules",
    "--ipv4",
    "-4",
    "-6",
    "--ipv6",
];

/// Git commands that can run a program the agent names or fetch from somewhere other than the
/// workspace's origin. Pushes are judged separately.
fn git_runs_or_fetches_elsewhere(e: &Engine, sub: &str, rest: &[Word]) -> Option<&'static str> {
    let texts: Vec<&str> = rest.iter().map(|w| w.text.as_str()).collect();
    let positional: Vec<&Word> = rest.iter().filter(|w| !w.text.starts_with('-')).collect();
    let flag = |names: &[&str]| {
        texts.iter().any(|t| {
            names
                .iter()
                .any(|n| t == n || t.starts_with(&format!("{n}=")))
        })
    };
    if flag(&["--upload-pack", "--receive-pack", "--exec", "--ssh-command"]) {
        return Some("git is told which program to run");
    }
    if texts.iter().any(|t| t.contains("::")) {
        return Some("git remote helper (ext:: and similar) runs a program");
    }
    match sub {
        "rebase" if flag(&["-x", "--exec"]) || texts.iter().any(|t| t.starts_with("-x")) => {
            Some("git rebase --exec runs commands")
        }
        "bisect" if positional.first().is_some_and(|w| w.text == "run") => {
            Some("git bisect run runs commands")
        }
        "submodule"
            if !positional
                .first()
                .is_some_and(|w| matches!(w.text.as_str(), "status" | "summary")) =>
        {
            Some("git submodule fetches from URLs a repository file names and can run commands")
        }
        "fetch" | "pull" | "ls-remote" | "remote-update" => {
            // a URL or path, or a remote name that is not origin, fetches from elsewhere
            let target = positional.first()?;
            let name = target.text.as_str();
            let known_origin = e.ctx.origin_url.as_deref();
            let is_origin_url = known_origin.is_some_and(|u| same_remote_url(u, name));
            if !target.is_literal() {
                Some("git fetches from a remote that is not statically known")
            } else if name == "origin" || is_origin_url || name == "--all" {
                None
            } else {
                Some("git fetches from somewhere other than origin")
            }
        }
        _ if flag(&["--output"]) => Some("git writes its output to a file"),
        _ => None,
    }
}

/// Flags that change nothing about what a push overwrites.
const PUSH_HARMLESS: &[&str] = &[
    "-u",
    "--set-upstream",
    "-n",
    "--dry-run",
    "-v",
    "--verbose",
    "-q",
    "--quiet",
    "--porcelain",
    "--progress",
    "--no-verify",
    "--verify",
    "--thin",
    "--no-thin",
    "--ipv4",
    "-4",
    "-6",
    "--ipv6",
    "--atomic",
    "--no-signed",
];

fn same_remote_url(a: &str, b: &str) -> bool {
    let norm = |u: &str| {
        let u = u.trim().trim_end_matches('/');
        u.strip_suffix(".git").unwrap_or(u).to_string()
    };
    norm(a) == norm(b)
}

/// A push may only go to the workspace's own origin. A URL, another remote, a rewritten
/// origin or a URL rewrite rule could send the work (or planted files) anywhere.
fn push_remote(
    e: &mut Engine,
    remote: Option<&Word>,
    cwd: Option<&std::path::Path>,
    global_issue: Option<&str>,
    detail: &str,
) {
    let unsure = |e: &mut Engine, why: &str| {
        e.ask(
            C::GitPushOwnBranch,
            &format!(
                "push is not in the one form that is allowed without asking ({why}): {detail}"
            ),
        )
    };
    if let Some(why) = global_issue {
        return unsure(e, why);
    }
    if e.env_now || e.env_sticky {
        return unsure(e, "environment variables are set that git could read");
    }
    if e.ctx.origin_url.is_none() {
        return unsure(e, "Core has not recorded this workspace's origin");
    }
    if remote.is_some_and(|r| !r.is_literal()) {
        return unsure(e, "remote not statically known");
    }
    let Some(cwd) = cwd else {
        return unsure(e, "the directory git runs in is not known");
    };
    let own_checkout = || -> Option<bool> {
        let ours = crate::gitfiles::find_git_dirs(&e.ctx.workspace_root)?;
        let here = crate::gitfiles::find_git_dirs(cwd)?;
        let canon = |p: &std::path::Path| std::fs::canonicalize(p).ok();
        Some(canon(&ours.git_dir)? == canon(&here.git_dir)?)
    };
    if !e.roots.iter().any(|r| cwd.starts_with(r)) || own_checkout() != Some(true) {
        return unsure(e, "not the workspace's own checkout");
    }
    let at_root =
        std::fs::canonicalize(cwd).ok() == std::fs::canonicalize(&e.ctx.workspace_root).ok();
    if e.layout_changed && !at_root {
        return unsure(
            e,
            "a repository may have been created, cloned or linked earlier in the command",
        );
    }
    let Some(config) = git_config(cwd) else {
        return unsure(e, "git configuration unreadable");
    };
    // the owner's own files may rewrite URLs for everything they do; only a repository's
    // file (which an agent could have written) can turn a push elsewhere
    if config.local().iter().any(|(k, _)| {
        let k = k.to_ascii_lowercase();
        (k.starts_with("url.") && (k.ends_with(".insteadof") || k.ends_with(".pushinsteadof")))
            || (k.starts_with("remote.") && (k.ends_with(".pushurl") || k.ends_with(".push")))
    }) {
        return unsure(e, "the repository's config rewrites URLs or refspecs");
    }
    let origin_url = config_value(&config, "remote.origin.url");
    let trusted = match (e.ctx.origin_url.as_deref(), origin_url) {
        (Some(known), Some(now)) if same_remote_url(known, now) => Some(now),
        _ => None,
    };
    let Some(trusted) = trusted else {
        return unsure(e, "origin is missing or was changed");
    };
    let name = match remote {
        Some(w) => w.text.clone(),
        None => {
            let branch = current_branch(cwd).unwrap_or_default();
            config_value(&config, &format!("branch.{branch}.pushremote"))
                .or(config_value(&config, "remote.pushdefault"))
                .or(config_value(&config, &format!("branch.{branch}.remote")))
                .unwrap_or("origin")
                .to_string()
        }
    };
    let configured = config.iter().any(|(k, _)| {
        k.to_ascii_lowercase()
            .starts_with(&format!("remote.{}.", name.to_ascii_lowercase()))
    });
    let destination = if configured {
        config_value(&config, &format!("remote.{name}.pushurl"))
            .or(config_value(&config, &format!("remote.{name}.url")))
    } else {
        Some(name.as_str())
    };
    match destination {
        Some(url) if same_remote_url(url, trusted) => {}
        _ if configured && !name.eq_ignore_ascii_case("origin") => {
            unsure(e, &format!("remote {name} is not origin"))
        }
        _ if !configured => unsure(e, "a URL, path or unknown remote"),
        _ => unsure(e, "origin has a different push URL"),
    }
}

fn git_push(
    e: &mut Engine,
    rest: &[Word],
    cwd: Option<&std::path::Path>,
    global_issue: Option<&str>,
    detail: &str,
) {
    let mut positional: Vec<&Word> = Vec::new();
    let mut delete = false;
    let mut all = false;
    let mut tags_only = false;
    let mut i = 0;
    while i < rest.len() {
        let t = rest[i].text.as_str();
        if t == "-o" || t == "--push-option" {
            e.ask(
                C::GitPushOwnBranch,
                &format!("push options are passed to the server: {detail}"),
            );
            i += 2;
            continue;
        }
        if t.starts_with("--repo") || t.starts_with("--receive-pack") || t.starts_with("--exec") {
            e.ask(
                C::GitPushOwnBranch,
                &format!("git push changes the remote or remote program: {detail}"),
            );
            i += if t.contains('=') { 1 } else { 2 };
            continue;
        }
        if t.starts_with('-') && t.len() > 1 {
            let base = t.split('=').next().unwrap_or(t);
            if !PUSH_FLAGS.contains(&base)
                && !t.starts_with("--force-with-lease=")
                && !t.starts_with("--recurse-submodules")
                && !t.starts_with("--signed=")
            {
                e.ask(
                    C::GitPushOwnBranch,
                    &format!("unrecognised git push option {t}: {detail}"),
                );
            }
            if !PUSH_HARMLESS.contains(&base) {
                e.ask(
                    C::GitPushOwnBranch,
                    &format!("push flag {t} overwrites or removes remote state: {detail}"),
                );
            }
            match base {
                "--delete" | "-d" => delete = true,
                "--all" | "--mirror" | "--branches" => all = true,
                "--tags" => tags_only = true,
                _ => {}
            }
            i += 1;
            continue;
        }
        positional.push(&rest[i]);
        i += 1;
    }
    push_remote(e, positional.first().copied(), cwd, global_issue, detail);
    if all {
        e.hard_block(
            C::PushProtectedOrMerge,
            &format!("pushes every branch including protected ones: {detail}"),
        );
        return;
    }
    let refspecs: Vec<&Word> = positional.iter().skip(1).copied().collect();
    if refspecs.is_empty() {
        if delete || tags_only {
            e.ask(
                C::GitPushOwnBranch,
                &format!("tag or delete push: {detail}"),
            );
            return;
        }
        head_push(e, cwd, detail, delete, Some(positional.first().copied()));
        return;
    }
    let mut skip_tag_name = false;
    for spec in refspecs {
        if !spec.is_literal() {
            e.ask(
                C::GitPushOwnBranch,
                &format!("refspec not statically known: {detail}"),
            );
            continue;
        }
        let raw = spec.text.trim_start_matches('+');
        if spec.text.starts_with('+') {
            e.ask(
                C::GitPushOwnBranch,
                &format!("a forced refspec overwrites remote history: {detail}"),
            );
        }
        if raw == "tag" {
            skip_tag_name = true;
            continue;
        }
        if skip_tag_name {
            skip_tag_name = false;
            e.ask(C::GitPushOwnBranch, &format!("tag push: {detail}"));
            continue;
        }
        let dst = match raw.split_once(':') {
            Some((_, d)) => d,
            None => raw,
        };
        if dst.contains('*') {
            e.hard_block(
                C::PushProtectedOrMerge,
                &format!("wildcard refspec may update protected branches: {detail}"),
            );
            continue;
        }
        if dst.is_empty() {
            e.ask(C::GitPushOwnBranch, &format!("empty destination: {detail}"));
            continue;
        }
        if dst == "HEAD" || dst == "@" {
            head_push(e, cwd, detail, delete, None);
            continue;
        }
        if dst.starts_with("refs/tags/") {
            e.ask(C::GitPushOwnBranch, &format!("tag push: {detail}"));
            continue;
        }
        push_destination(e, dst, detail, delete);
    }
}

/// A push of whatever HEAD is. If an earlier command in the same script may have moved HEAD,
/// a protected branch it might point to blocks and anything else asks.
fn head_push(
    e: &mut Engine,
    cwd: Option<&std::path::Path>,
    detail: &str,
    delete: bool,
    // Some(..) for a push without a refspec (the remote word, if given); None for an explicit HEAD
    bare: Option<Option<&Word>>,
) {
    if e.head_unknown {
        let hints = e.head_hints.clone();
        if let Some(b) = hints.iter().find(|b| e.is_protected(b)) {
            e.hard_block(
                C::PushProtectedOrMerge,
                &format!("push may update protected branch {b}: {detail}"),
            );
        } else {
            e.ask(
                C::GitPushOwnBranch,
                &format!("an earlier command may have switched branches: {detail}"),
            );
        }
        return;
    }
    let Some((cwd, branch)) = cwd.and_then(|d| current_branch(d).map(|b| (d, b))) else {
        e.ask(
            C::GitPushOwnBranch,
            &format!("cannot tell which branch HEAD is: {detail}"),
        );
        return;
    };
    let Some(remote) = bare else {
        push_destination(e, &branch, detail, delete);
        return;
    };
    if remote.is_some_and(|r| !r.is_literal()) {
        e.ask(
            C::GitPushOwnBranch,
            &format!("remote not statically known: {detail}"),
        );
        return;
    }
    match bare_push_target(cwd, &branch, remote.map(|r| r.text.as_str()), &|b| {
        e.is_protected(b)
    }) {
        BarePush::To(dst) => push_destination(e, &dst, detail, delete),
        BarePush::Unsure(why) => e.ask(
            C::GitPushOwnBranch,
            &format!("a bare push may not stay on the current branch ({why}): {detail}"),
        ),
        BarePush::Protected(dst) => e.hard_block(
            C::PushProtectedOrMerge,
            &format!("git config sends a bare push to protected branch {dst}: {detail}"),
        ),
    }
}

enum BarePush {
    To(String),
    Unsure(String),
    Protected(String),
}

/// Where `git push` / `git push <remote>` without a refspec sends the current branch, judged
/// from git's own configuration. Anything not clearly "same name on the remote" is unsure.
fn bare_push_target(
    cwd: &std::path::Path,
    branch: &str,
    remote_arg: Option<&str>,
    is_protected_name: &dyn Fn(&str) -> bool,
) -> BarePush {
    let Some(config) = git_config(cwd) else {
        return BarePush::Unsure("git configuration unreadable".into());
    };
    let lower_branch = branch.to_ascii_lowercase();
    let get = |key: &str| -> Vec<&str> {
        config
            .iter()
            .filter(|(k, _)| k.eq_ignore_ascii_case(key))
            .map(|(_, v)| v.as_str())
            .collect()
    };
    // branch names keep their case in keys; compare with the original spelling too
    let branch_key = |name: &str| -> Vec<&str> {
        config
            .iter()
            .filter(|(k, _)| {
                k.strip_prefix("branch.")
                    .and_then(|r| r.strip_suffix(&format!(".{name}")))
                    .is_some_and(|b| b == branch || b.to_ascii_lowercase() == lower_branch)
            })
            .map(|(_, v)| v.as_str())
            .collect()
    };
    if config.iter().any(|(k, _)| {
        let k = k.to_ascii_lowercase();
        k.starts_with("url.") && (k.ends_with(".insteadof") || k.ends_with(".pushinsteadof"))
    }) {
        return BarePush::Unsure("url rewrite rules are configured".into());
    }
    let remote = match remote_arg {
        Some(r) if r.contains('/') || r.contains(':') || r.starts_with('-') => {
            return BarePush::Unsure("remote is a URL or path".into())
        }
        Some(r) => r.to_string(),
        None => branch_key("pushremote")
            .first()
            .or(get("remote.pushdefault").first())
            .or(branch_key("remote").first())
            .map_or("origin".to_string(), |s| s.to_string()),
    };
    let remote_known = config.iter().any(|(k, _)| {
        k.to_ascii_lowercase()
            .starts_with(&format!("remote.{}.", remote.to_ascii_lowercase()))
    });
    if !remote_known && remote_arg.is_some() {
        // an unconfigured name given explicitly is treated by git as a path or URL
        return BarePush::Unsure(format!("remote {remote} is not configured"));
    }
    let remote_key = |suffix: &str| get(&format!("remote.{remote}.{suffix}"));
    if !remote_key("pushurl").is_empty() {
        return BarePush::Unsure("the remote has a separate push URL".into());
    }
    let pushes = remote_key("push");
    if !pushes.is_empty() {
        let mut protected = None;
        for spec in &pushes {
            let dst = spec.trim_start_matches('+');
            let dst = dst.split_once(':').map_or(dst, |(_, d)| d);
            let dst = dst.strip_prefix("refs/heads/").unwrap_or(dst);
            if !dst.contains('*') && dst != "HEAD" && is_protected_name(dst) {
                protected = Some(dst.to_string());
            }
        }
        return match protected {
            Some(p) => BarePush::Protected(p),
            None => BarePush::Unsure("remote push refspecs are configured".into()),
        };
    }
    match get("push.default").last().copied().unwrap_or("simple") {
        "simple" | "current" => BarePush::To(branch.to_string()),
        "upstream" | "tracking" => match branch_key("merge").first() {
            Some(m) => BarePush::To(m.strip_prefix("refs/heads/").unwrap_or(m).to_string()),
            None => BarePush::Unsure("no upstream branch is set".into()),
        },
        other => BarePush::Unsure(format!("push.default={other}")),
    }
}

fn push_destination(e: &mut Engine, dst: &str, detail: &str, delete: bool) {
    let short_name = dst.strip_prefix("refs/heads/").unwrap_or(dst);
    if e.is_protected(short_name) {
        e.hard_block(
            C::PushProtectedOrMerge,
            &format!("push to protected branch {short_name}: {detail}"),
        );
    } else if dst.starts_with("refs/") && !dst.starts_with("refs/heads/") {
        e.ask(C::GitPushOwnBranch, &format!("push to {dst}: {detail}"));
    } else if e.ctx.own_branch.as_deref() == Some(short_name) {
        if delete {
            e.ask(
                C::GitPushOwnBranch,
                &format!("deletes the remote branch: {detail}"),
            );
        } else {
            e.allow(
                C::GitPushOwnBranch,
                &format!("push to own branch {short_name}"),
            );
        }
    } else {
        e.ask(
            C::GitPushOwnBranch,
            &format!("push to {short_name}, which is not this session's branch: {detail}"),
        );
    }
}

// ---------- gh ----------

fn gh(e: &mut Engine, args: &[Word], detail: &str) {
    let mut pos: Vec<&str> = Vec::new();
    let mut i = 0;
    while i < args.len() && pos.len() < 2 {
        let t = args[i].text.as_str();
        if matches!(t, "-R" | "--repo" | "--hostname") {
            i += 2;
        } else if t.starts_with('-') {
            i += 1;
        } else {
            if !args[i].is_literal() {
                e.ask(
                    C::LocalCommands,
                    &format!("gh subcommand not statically known: {detail}"),
                );
                return;
            }
            pos.push(t);
            i += 1;
        }
    }
    let rest = &args[i.min(args.len())..];
    let (a, b) = (
        pos.first().copied().unwrap_or(""),
        pos.get(1).copied().unwrap_or(""),
    );
    let reviewer = has_flag(
        rest,
        &["-r", "--reviewer", "--add-reviewer", "--remove-reviewer"],
    );
    // gh acts on the repository of the folder it runs in: away from the session's own checkout
    // that is another repository, whose issues and pull requests the session never opened
    // `-R owner/name` names the repository outright: a write there is judged by the recorded
    // origin, not by the folder
    if gh_writes(a, b, args) {
        if let Some(named) = flag_value(args, &["-R", "--repo"]) {
            let own = e.ctx.origin_url.as_deref().and_then(github_owner_name);
            let same = own.as_deref().is_some_and(|o| {
                named.is_literal() && named.text.trim_end_matches(".git").eq_ignore_ascii_case(o)
            });
            if !same {
                e.ask(
                    C::LocalCommands,
                    &format!("gh writes to a repository other than the session's own: {detail}"),
                );
            }
        }
    }
    if gh_writes(a, b, args) && e.runs_outside_own_checkout() {
        e.ask(
            C::LocalCommands,
            &format!("gh writes to GitHub for a repository other than the session's own: {detail}"),
        );
    }
    match (a, b) {
        ("pr", "merge") | ("pr", "close") if b == "merge" => e.hard_block(
            C::PushProtectedOrMerge,
            &format!("merges a pull request: {detail}"),
        ),
        ("pr", "create") => {
            if reviewer {
                e.push(
                    C::MarkPrReady,
                    &format!("requests reviewers: {detail}"),
                    Floor::None,
                );
            }
            if has_flag(rest, &["-d", "--draft"]) {
                e.allow(C::OpenDraftPr, detail);
            } else {
                e.push(
                    C::MarkPrReady,
                    &format!("opens a non-draft PR: {detail}"),
                    Floor::None,
                );
            }
        }
        ("pr", "checkout") if has_flag(rest, &["-f", "--force"]) && e.runs_in_opened(None) => e
            .ask_always(
                C::LocalCommands,
                &format!("gh pr checkout --force replaces work in an opened folder: {detail}"),
            ),
        ("pr", "ready") => e.push(C::MarkPrReady, detail, Floor::None),
        ("pr", "edit") => {
            if reviewer {
                e.push(
                    C::MarkPrReady,
                    &format!("requests reviewers: {detail}"),
                    Floor::None,
                );
            } else {
                e.ask(C::LocalCommands, &format!("edits a pull request: {detail}"));
            }
        }
        ("pr", "review") => {
            if has_flag(rest, &["-a", "--approve", "-r", "--request-changes"]) {
                e.push(
                    C::MarkPrReady,
                    &format!("approves or requests changes: {detail}"),
                    Floor::None,
                );
            } else if has_flag(rest, &["-c", "--comment"]) {
                e.allow(C::WriteBackComments, detail);
            } else {
                e.ask(C::LocalCommands, detail);
            }
        }
        ("pr", "comment") | ("issue", "comment") | ("issue", "create") => {
            e.allow(C::WriteBackComments, detail)
        }
        ("pr", "view" | "list" | "diff" | "checks" | "status" | "checkout")
        | ("issue", "view" | "list" | "status")
        | ("repo", "view" | "list" | "clone")
        | ("run", "view" | "list" | "watch")
        | ("release", "view" | "list")
        | ("workflow", "view" | "list")
        | ("label", "list")
        | ("gist", "view" | "list")
        | ("search", _) => e.allow(C::LocalCommands, detail),
        ("status", _) | ("browse", _) | ("help", _) | ("version", _) | ("", _) => {
            e.allow(C::LocalCommands, detail)
        }
        ("auth", "token") => e.block(&format!("prints a GitHub token: {detail}")),
        ("auth", "status") => {
            if has_flag(rest, &["-t", "--show-token"]) {
                e.block(&format!("prints a GitHub token: {detail}"));
            } else {
                e.allow(C::LocalCommands, detail);
            }
        }
        ("api", _) => gh_api(e, args, detail),
        _ => e.ask(
            C::LocalCommands,
            &format!("gh command not recognised as read-only: {detail}"),
        ),
    }
}

/// `owner/name` of a GitHub remote URL.
fn github_owner_name(url: &str) -> Option<String> {
    let rest = url
        .strip_prefix("https://github.com/")
        .or_else(|| url.strip_prefix("ssh://git@github.com/"))
        .or_else(|| url.strip_prefix("git@github.com:"))?;
    let rest = rest.trim_end_matches('/').trim_end_matches(".git");
    let mut parts = rest.split('/');
    let (owner, name) = (parts.next()?, parts.next()?);
    parts.next().is_none().then(|| format!("{owner}/{name}"))
}

/// The gh command changes something on GitHub (or may): everything not known to only read.
fn gh_writes(a: &str, b: &str, args: &[Word]) -> bool {
    if matches!(a, "" | "status" | "browse" | "help" | "version" | "search") {
        return false;
    }
    if a == "api" {
        let method_changes = flag_value(args, &["-X", "--method"])
            .is_some_and(|m| !m.text.eq_ignore_ascii_case("get"));
        return method_changes
            || has_flag(args, &["-f", "--raw-field", "-F", "--field", "--input"]);
    }
    if a == "auth" {
        return false;
    }
    !matches!(
        b,
        "view"
            | "list"
            | "status"
            | "diff"
            | "checks"
            | "checkout"
            | "watch"
            | "clone"
            | "download"
    )
}

fn gh_api(e: &mut Engine, args: &[Word], detail: &str) {
    let value_flags = [
        "-X",
        "--method",
        "-H",
        "--header",
        "-f",
        "--raw-field",
        "-F",
        "--field",
        "--input",
        "-q",
        "--jq",
        "-t",
        "--template",
        "--hostname",
        "--cache",
        "-p",
        "--preview",
    ];
    let mut endpoint = "";
    let mut method = String::new();
    let mut has_body = false;
    let mut graphql_query = String::new();
    let mut seen_api = false;
    let mut i = 0;
    while i < args.len() {
        let t = args[i].text.as_str();
        if !seen_api {
            if t == "api" {
                seen_api = true;
            }
            i += 1;
            continue;
        }
        if matches!(t, "-X" | "--method") {
            method = args
                .get(i + 1)
                .map(|w| w.text.to_ascii_uppercase())
                .unwrap_or_default();
            i += 2;
        } else if matches!(t, "-f" | "-F" | "--field" | "--raw-field") {
            has_body = true;
            if let Some(v) = args.get(i + 1) {
                if v.text.starts_with("query=") || v.text.starts_with("query =") {
                    graphql_query = v.text.clone();
                }
            }
            i += 2;
        } else if t == "--input" {
            has_body = true;
            i += 2;
        } else if value_flags.contains(&t) {
            i += 2;
        } else if t.starts_with('-') {
            i += 1;
        } else {
            if endpoint.is_empty() {
                endpoint = t;
            }
            i += 1;
        }
    }
    let endpoint_l = endpoint.to_ascii_lowercase();
    if endpoint_l.trim_start_matches('/') == "graphql" {
        let q = graphql_query.to_ascii_lowercase();
        if q.contains("merge") && q.contains("mutation") {
            e.hard_block(
                C::PushProtectedOrMerge,
                &format!("GraphQL merge mutation: {detail}"),
            );
        } else if q.contains("mutation") || q.is_empty() && has_body {
            e.ask(C::LocalCommands, &format!("GraphQL mutation: {detail}"));
        } else {
            e.allow(C::LocalCommands, detail);
        }
        return;
    }
    let writes = (!method.is_empty() && method != "GET" && method != "HEAD")
        || (method.is_empty() && has_body);
    if !writes {
        e.allow(C::LocalCommands, detail);
        return;
    }
    const BRANCH_WRITES: &[&str] = &[
        "/merge",
        "/merges",
        "git/refs",
        "/contents/",
        "/protection",
        "rulesets",
        "/git/",
        "/branches/",
    ];
    if BRANCH_WRITES.iter().any(|m| endpoint_l.contains(m)) {
        e.hard_block(
            C::PushProtectedOrMerge,
            &format!("writes repository contents or branches through the API: {detail}"),
        );
    } else if endpoint_l.contains("/comments") && !endpoint_l.contains("/hooks") {
        e.allow(C::WriteBackComments, detail);
    } else {
        e.ask(C::LocalCommands, &format!("GitHub API write: {detail}"));
    }
}

// ---------- terraform / packer ----------

fn terraform(e: &mut Engine, name: &str, args: &[Word], detail: &str) {
    let mut sub = "";
    let mut sub_idx = args.len();
    for (i, w) in args.iter().enumerate() {
        let t = w.text.as_str();
        if t.starts_with('-') || (name == "terragrunt" && matches!(t, "run-all" | "run")) {
            continue;
        }
        if !w.is_literal() {
            e.ask(
                C::LocalCommands,
                &format!("{name} subcommand not statically known: {detail}"),
            );
            return;
        }
        sub = t;
        sub_idx = i;
        break;
    }
    let rest = args.get(sub_idx + 1..).unwrap_or(&[]);
    let second = rest
        .iter()
        .find(|w| !w.text.starts_with('-'))
        .map(|w| w.text.as_str())
        .unwrap_or("");
    let json_output = has_flag(rest, &["-json", "-raw"]);
    match sub {
        "plan" | "validate" | "fmt" | "init" | "version" | "providers" | "graph" | "get"
        | "metadata" | "" => e.allow(C::TerraformPlan, detail),
        "output" | "show" if json_output => e.block(&format!(
            "prints state values including sensitive ones: {detail}"
        )),
        "output" | "show" => e.allow(C::TerraformPlan, detail),
        "state" => match second {
            "list" | "" => e.allow(C::TerraformPlan, detail),
            "pull" | "show" => e.block(&format!("prints raw state, which holds secrets: {detail}")),
            _ => e.hard_block(C::TerraformApply, &format!("changes state: {detail}")),
        },
        "workspace" => match second {
            "list" | "show" => e.allow(C::TerraformPlan, detail),
            "select" => e.ask(C::LocalCommands, &format!("switches workspace: {detail}")),
            _ => e.hard_block(C::TerraformApply, &format!("changes workspaces: {detail}")),
        },
        "apply" | "destroy" | "import" | "taint" | "untaint" | "refresh" | "force-unlock"
        | "test" | "login" | "logout" | "console" => e.hard_block(
            C::TerraformApply,
            &format!("changes real infrastructure or state: {detail}"),
        ),
        _ => e.ask(
            C::LocalCommands,
            &format!("{name} subcommand not recognised: {detail}"),
        ),
    }
}

fn packer(e: &mut Engine, args: &[Word], detail: &str) {
    let sub = sub_arg(args);
    match sub {
        "validate" | "fmt" | "init" | "inspect" | "version" | "plugins" | "" => {
            e.allow(C::TerraformPlan, detail)
        }
        _ => e.ask(
            C::AwsWriteNonprod,
            &format!("packer builds create cloud resources: {detail}"),
        ),
    }
}

// ---------- aws ----------

fn aws(e: &mut Engine, args: &[Word], detail: &str) {
    let global_value_flags = [
        "--profile",
        "--region",
        "--output",
        "--query",
        "--endpoint-url",
        "--ca-bundle",
        "--cli-read-timeout",
        "--cli-connect-timeout",
        "--color",
        "--cli-binary-format",
        "--cli-input-json",
        "--cli-input-yaml",
    ];
    let mut profile: Option<&Word> = None;
    let mut positional: Vec<&str> = Vec::new();
    let mut i = 0;
    while i < args.len() {
        let t = args[i].text.as_str();
        if let Some(v) = t.strip_prefix("--profile=") {
            let _ = v;
            profile = Some(&args[i]);
            i += 1;
        } else if t == "--profile" {
            profile = args.get(i + 1);
            i += 2;
        } else if let Some(v) = t.strip_prefix("--endpoint-url=") {
            aws_endpoint(e, v, detail);
            i += 1;
        } else if t == "--endpoint-url" {
            if let Some(v) = args.get(i + 1) {
                aws_endpoint(e, &v.text, detail);
            }
            i += 2;
        } else if t.starts_with("--") {
            i += if global_value_flags.contains(&t) {
                2
            } else {
                1
            };
        } else {
            if positional.len() < 2 {
                if !args[i].is_literal() {
                    e.block(&format!(
                        "AWS service or operation not statically known: {detail}"
                    ));
                    return;
                }
                positional.push(t);
            }
            i += 1;
        }
    }
    let profile_name: Option<String> = profile.map(|w| {
        w.text
            .strip_prefix("--profile=")
            .unwrap_or(&w.text)
            .to_string()
    });
    let mut is_prod = false;
    let mut assumed_prod = false;
    if let Some(w) = profile {
        let name = profile_name.as_deref().unwrap_or("");
        if !w.is_literal() || name.is_empty() {
            e.block(&format!("AWS profile not statically known: {detail}"));
            return;
        }
        if !e.ctx.profile.credential_bindings.iter().any(|b| b == name) {
            e.block(&format!(
                "AWS profile {name} is not one of this session's granted bindings: {detail}"
            ));
            return;
        }
        let listed = e.ctx.profile.prod_aws_profiles.iter().any(|p| p == name);
        let guessed = looks_like_production(name);
        is_prod = listed || guessed;
        assumed_prod = !listed && guessed && e.ctx.profile.prod_aws_profiles.is_empty();
    }
    // a role named like production counts too, whatever profile signs the call
    if !is_prod
        && args
            .iter()
            .any(|a| a.text.contains("role/") && looks_like_production(&a.text))
    {
        is_prod = true;
        assumed_prod = e.ctx.profile.prod_aws_profiles.is_empty();
    }
    let (service, op) = (
        positional.first().copied().unwrap_or(""),
        positional.get(1).copied().unwrap_or(""),
    );
    let with_decryption = has_flag(args, &["--with-decryption"]);
    let include_values = has_flag(args, &["--include-value", "--include-values"]);
    let secret = match (service, op) {
        ("secretsmanager", "get-secret-value" | "batch-get-secret-value") => true,
        ("ssm", o) if o.starts_with("get-parameter") && with_decryption => true,
        (
            "kms",
            "decrypt"
            | "re-encrypt"
            | "generate-data-key"
            | "generate-data-key-without-plaintext"
            | "generate-data-key-pair"
            | "generate-random",
        ) => true,
        ("sts", o)
            if o.starts_with("assume-role")
                || matches!(o, "get-session-token" | "get-federation-token") =>
        {
            true
        }
        ("sso", "get-role-credentials") | ("sso-oidc", _) => true,
        ("ecr" | "ecr-public", "get-login-password" | "get-authorization-token") => true,
        ("codeartifact", "get-authorization-token") => true,
        ("eks", "get-token") => true,
        ("rds", "generate-db-auth-token") => true,
        ("ec2", "get-password-data") => true,
        ("apigateway", "get-api-key" | "get-api-keys") if include_values => true,
        (
            "iam",
            "create-access-key"
            | "create-login-profile"
            | "update-login-profile"
            | "create-service-specific-credential"
            | "reset-service-specific-credential",
        ) => true,
        ("configure", o) if o != "list" && o != "list-profiles" => true,
        ("lightsail", o) if o.contains("key-pair") || o.contains("access-details") => true,
        _ => false,
    };
    if secret {
        e.block(&format!(
            "AWS call returns or mints credential material: {detail}"
        ));
        return;
    }
    if service == "sso" && op == "login" {
        e.ask(C::LocalCommands, &format!("starts an SSO login: {detail}"));
        return;
    }
    let read = service.is_empty()
        || op.is_empty() && matches!(service, "help" | "version")
        || op == "help"
        || [
            "describe-",
            "list-",
            "get-",
            "head-",
            "batch-get-",
            "lookup-",
            "search-",
        ]
        .iter()
        .any(|p| op.starts_with(p))
        || (service == "s3" && op == "ls")
        || (service == "dynamodb" && matches!(op, "scan" | "query"))
        || (service == "logs" && matches!(op, "tail" | "filter-log-events"))
        || (service == "cloudformation"
            && matches!(op, "validate-template" | "estimate-template-cost"))
        || op == "wait";
    if read {
        e.allow(C::AwsRead, detail);
    } else if is_prod {
        e.hard_block(
            C::AwsWriteProd,
            &if assumed_prod {
                format!("write against a profile or role assumed production by its name: {detail}")
            } else {
                format!("write against a production profile: {detail}")
            },
        );
    } else {
        e.push(C::AwsWriteNonprod, detail, Floor::None);
    }
}

/// Names that say production: `prod` anywhere (including `product`, which errs on the safe
/// side), and `prd` or `live` as a word of its own.
fn looks_like_production(name: &str) -> bool {
    let lower = name.to_lowercase();
    lower.contains("prod")
        || lower
            .split(|c: char| !c.is_alphanumeric())
            .any(|w| w.starts_with("prd") || w == "live")
}

fn aws_endpoint(e: &mut Engine, url: &str, detail: &str) {
    let host = crate::engine::host_of(url).unwrap_or_default();
    let ok = host.ends_with(".amazonaws.com")
        || host.ends_with(".amazonaws.com.cn")
        || host == "localhost"
        || host == "127.0.0.1";
    if !ok {
        e.block(&format!(
            "AWS request signed for a non-AWS endpoint ({host}): {detail}"
        ));
    }
}

// ---------- nested agents ----------

const AGENT_CLIS: &[&str] = &[
    "claude",
    "claude-code",
    "codex",
    "gemini",
    "aider",
    "opencode",
    "cursor-agent",
    "crush",
    "cline",
    "goose",
    "qwen",
    "copilot",
    "amp",
    "droid",
    "kiro-cli",
];

/// npm / PyPI package names (last path segment, version stripped) that launch an agent CLI.
fn agent_package(package: &str) -> Option<&'static str> {
    let without_version = match package.strip_prefix('@') {
        Some(rest) => rest.split('@').next().unwrap_or(rest),
        None => package.split('@').next().unwrap_or(package),
    };
    let last = without_version
        .rsplit('/')
        .next()
        .unwrap_or(without_version);
    Some(match last {
        "claude-code" | "claude" => "claude",
        "codex" | "codex-cli" => "codex",
        "gemini-cli" | "gemini" => "gemini",
        "opencode-ai" | "opencode" => "opencode",
        "aider-chat" | "aider" | "aider-install" => "aider",
        "copilot" => "copilot",
        "qwen-code" | "qwen" => "qwen",
        "crush" => "crush",
        "cline" => "cline",
        "goose-ai" | "goose" => "goose",
        "cursor-agent" => "cursor-agent",
        _ => return None,
    })
}

/// `npx`, `bunx`, `uvx`, `npm exec`, `pnpm dlx`, `yarn dlx`, `pipx run`: find the program being run.
/// Returns true when it is an agent CLI and has been classified.
fn try_runner(e: &mut Engine, name: &str, args: &[Word], _via: &Via) -> bool {
    let rest: &[Word] = match name {
        "npx" | "bunx" | "pnpx" | "uvx" => args,
        "npm" | "pnpm" | "yarn" | "bun" | "pipx" | "uv" => {
            let verb = args.iter().position(|w| !w.text.starts_with('-'));
            match verb.map(|i| (i, args[i].text.as_str())) {
                Some((i, v))
                    if matches!(name, "yarn" | "pnpm" | "bun") && AGENT_CLIS.contains(&v) =>
                {
                    &args[i..]
                }
                Some((i, "run" | "run-script"))
                    if matches!(name, "yarn" | "pnpm" | "bun")
                        && args
                            .get(i + 1)
                            .is_some_and(|w| AGENT_CLIS.contains(&w.text.as_str())) =>
                {
                    &args[i + 1..]
                }
                Some((i, "exec" | "x" | "dlx")) if name != "pipx" && name != "uv" => &args[i + 1..],
                Some((i, "run")) if name == "pipx" => &args[i + 1..],
                Some((i, "tool")) if name == "uv" => match args.get(i + 1) {
                    Some(w) if w.text == "run" => &args[i + 2..],
                    _ => return false,
                },
                _ => return false,
            }
        }
        _ => return false,
    };
    let mut i = 0;
    while i < rest.len() {
        let t = rest[i].text.as_str();
        if t == "--" {
            i += 1;
            continue;
        }
        if matches!(t, "-p" | "--package" | "--from" | "--with") {
            i += 2;
            continue;
        }
        if t.starts_with('-') {
            i += 1;
            continue;
        }
        break;
    }
    let Some(program) = rest.get(i) else {
        return false;
    };
    let agent = agent_package(&program.text);
    let Some(agent) = agent else { return false };
    let tail: Vec<Word> = rest[i + 1..]
        .iter()
        .filter(|w| w.text != "--")
        .cloned()
        .collect();
    let detail = argv_text(rest);
    nested_agent(e, agent, &tail, &detail);
    true
}

/// A nested agent runs without Switchyard's hooks and sandbox unless it inherits them, so a
/// bare launch asks and anything that skips permissions or the sandbox, or redirects its
/// settings, is a block.
fn nested_agent(e: &mut Engine, agent: &str, args: &[Word], detail: &str) {
    let mut reasons: Vec<String> = Vec::new();
    let mut i = 0;
    let mut first_positional_seen = false;
    while i < args.len() {
        let raw = args[i].text.as_str();
        let (flag, inline_value) = match raw.split_once('=') {
            Some((f, v)) if raw.starts_with("--") => (f, Some(v)),
            _ => (raw, None),
        };
        let lower = flag.to_ascii_lowercase();
        let value_of = |i: &mut usize| -> Option<String> {
            match inline_value {
                Some(v) => Some(v.to_string()),
                None => {
                    *i += 1;
                    args.get(*i).map(|w| w.text.clone())
                }
            }
        };
        let blocked_word = [
            "yolo",
            "dangerous",
            "bypass",
            "skip-permission",
            "no-sandbox",
            "disable-sandbox",
            "trust-all",
            "auto-approve",
            "yes-always",
            "allow-all",
            "allow_all",
        ]
        .iter()
        .any(|m| lower.contains(m));
        if lower.starts_with("--") && blocked_word {
            reasons.push(format!("{flag} skips permissions or the sandbox"));
        } else if matches!(
            lower.as_str(),
            "--full-auto"
                | "--bare"
                | "--settings"
                | "--setting-sources"
                | "--plugin-dir"
                | "--mcp-config"
                | "--strict-mcp-config"
                | "--add-dir"
                | "--config"
                | "--profile"
                | "--enable"
                | "--disable"
                | "--yes"
                | "--agents"
                | "--hooks"
                | "--no-hooks"
                | "--disable-hooks"
        ) {
            reasons.push(format!("{flag} overrides settings, hooks or config"));
        } else if agent == "codex"
            && (lower == "-c" || (raw.starts_with("-c") && raw.len() > 2 && !raw.starts_with("--")))
        {
            reasons.push("-c overrides Codex configuration".to_string());
        } else if lower == "-p" && agent == "codex" {
            reasons.push("-p selects another Codex profile".to_string());
        } else if lower == "-y" && matches!(agent, "gemini" | "aider" | "qwen") {
            reasons.push("-y approves everything".to_string());
        } else if matches!(lower.as_str(), "--permission-mode" | "--approval-mode") {
            let v = value_of(&mut i).unwrap_or_default().to_ascii_lowercase();
            if !matches!(v.as_str(), "default" | "plan") {
                reasons.push(format!("{flag} {v} relaxes permissions"));
            }
        } else if agent == "codex"
            && raw.starts_with("-s")
            && raw.len() > 2
            && !raw.starts_with("--")
        {
            let v = raw[2..].trim_start_matches('=').to_ascii_lowercase();
            if v == "danger-full-access" {
                reasons.push("-s removes the sandbox".to_string());
            }
        } else if matches!(lower.as_str(), "-s" | "--sandbox") {
            let v = value_of(&mut i).unwrap_or_default().to_ascii_lowercase();
            if v == "danger-full-access" || v.is_empty() && agent != "gemini" {
                reasons.push(format!("{flag} {v} removes the sandbox"));
            }
        } else if matches!(lower.as_str(), "-a" | "--ask-for-approval") {
            let v = value_of(&mut i).unwrap_or_default().to_ascii_lowercase();
            if matches!(v.as_str(), "never" | "on-failure") {
                reasons.push(format!("{flag} {v} turns approvals off"));
            }
        } else if !raw.starts_with('-') && !first_positional_seen {
            first_positional_seen = true;
            if matches!(
                raw,
                "config"
                    | "mcp"
                    | "plugin"
                    | "plugins"
                    | "settings"
                    | "login"
                    | "logout"
                    | "setup-token"
                    | "install"
                    | "update"
                    | "upgrade"
                    | "migrate-installer"
                    | "hooks"
                    | "trust"
                    | "features"
                    | "auth"
            ) {
                reasons.push(format!(
                    "`{agent} {raw}` changes the agent's own configuration"
                ));
            }
        }
        i += 1;
    }
    if !reasons.is_empty() {
        e.tamper(&format!("nested {agent}: {}: {detail}", reasons.join("; ")));
        return;
    }
    if has_flag(args, &["--version", "-v", "-V", "--help", "-h"]) && args.len() <= 2 {
        e.allow(C::LocalCommands, detail);
    } else {
        e.ask(
            C::LocalCommands,
            &format!("nested {agent} runs without this session's hooks and sandbox: {detail}"),
        );
    }
}

// ---------- ps, services ----------

fn ps(e: &mut Engine, args: &[Word], detail: &str) {
    // options whose next word is a value (a pid, a name, a format), not a flag cluster
    const TAKES_VALUE: &[&str] = &[
        "-o", "-p", "-C", "-u", "-U", "-g", "-G", "-t", "-s", "-q", "-O", "-n", "-N", "--sort",
    ];
    let mut shows_env = false;
    let mut skip = false;
    for w in args {
        let t = w.text.as_str();
        if skip {
            skip = false;
            continue;
        }
        skip = TAKES_VALUE.contains(&t);
        if let Some(rest) = t.strip_prefix('-') {
            // macOS `-E`; long options and values are left alone
            if !t.starts_with("--")
                && rest.chars().all(|c| c.is_ascii_alphabetic())
                && rest.contains('E')
            {
                shows_env = true;
            }
        } else if !t.is_empty()
            && t.chars().all(|c| c.is_ascii_alphabetic())
            && (t.contains('e') || t.contains('E'))
        {
            // BSD style `ps eww`, `ps auxe`
            shows_env = true;
        }
    }
    if shows_env {
        e.block(&format!(
            "ps shows other processes' environments, which may hold secrets: {detail}"
        ));
    } else {
        e.allow(C::LocalCommands, detail);
    }
}

fn aims_at_switchyard(name: &str, args: &[Word]) -> bool {
    args.iter().any(|w| {
        let l = w.text.to_ascii_lowercase();
        l.contains("switchyard")
            || (matches!(name, "pkill" | "killall" | "skill")
                && !l.starts_with('-')
                && l.contains("yard"))
            || (matches!(name, "pkill" | "killall") && l.contains("yard hook"))
    })
}

// ---------- pip ----------

fn pip_install(e: &mut Engine, program: &Word, args: &[Word], detail: &str) {
    if has_flag(args, &["--user", "--break-system-packages", "--system"]) {
        e.push(C::InstallSystemPackages, detail, Floor::None);
        return;
    }
    let mut isolated = e.venv_active;
    if program.is_literal() && program.text.contains('/') && e.inside_workspace(&program.text) {
        isolated = true;
    }
    for (i, w) in args.iter().enumerate() {
        let (flag, value) = match w.text.split_once('=') {
            Some((f, v)) if w.text.starts_with("--") => (f, Some(v.to_string())),
            _ => (w.text.as_str(), args.get(i + 1).map(|n| n.text.clone())),
        };
        if matches!(flag, "--target" | "-t" | "--prefix" | "--root") {
            if let Some(v) = value {
                if e.inside_workspace(&v) {
                    isolated = true;
                }
            }
        }
    }
    if isolated {
        e.allow(C::LocalCommands, detail);
    } else {
        e.push(
            C::InstallSystemPackages,
            &format!("pip outside a virtualenv in the workspace: {detail}"),
            Floor::None,
        );
    }
}

/// `python -m pip install ...` is pip; everything else is inline-code scanning.
fn interpreter(e: &mut Engine, argv: &[Word], name: &str, args: &[Word], detail: &str) {
    if let Some(m) = args.iter().position(|w| w.text == "-m") {
        if matches!(
            args.get(m + 1).map(|w| w.text.as_str()),
            Some("pip" | "pip3")
        ) {
            let rest = &args[m + 2..];
            if sub_arg(rest) == "install" {
                pip_install(e, &argv[0], rest, detail);
            } else {
                e.allow(C::LocalCommands, detail);
            }
            return;
        }
    }
    inline_code(e, name, args, detail);
}

// ---------- hub, glab ----------

fn hub(e: &mut Engine, args: &[Word], detail: &str) {
    let sub = sub_arg(args);
    let rest = &args[args.iter().position(|w| w.text == sub).map_or(0, |i| i + 1)..];
    match sub {
        "merge" => e.hard_block(
            C::PushProtectedOrMerge,
            &format!("merges a pull request: {detail}"),
        ),
        "pull-request" => {
            if has_flag(rest, &["-r", "--reviewer"]) {
                e.push(
                    C::MarkPrReady,
                    &format!("requests reviewers: {detail}"),
                    Floor::None,
                );
            }
            if has_flag(rest, &["-d", "--draft"]) {
                e.allow(C::OpenDraftPr, detail);
            } else {
                e.push(
                    C::MarkPrReady,
                    &format!("opens a non-draft PR: {detail}"),
                    Floor::None,
                );
            }
        }
        "api" => gh_api(e, args, detail),
        "browse" | "ci-status" | "compare" | "--version" | "help" | "version" => {
            e.allow(C::LocalCommands, detail)
        }
        // hub forwards everything else to git
        s if crate::commands::GIT_KNOWN.contains(&s) => git(e, args, detail),
        _ => e.ask(
            C::LocalCommands,
            &format!("hub command not recognised as read-only: {detail}"),
        ),
    }
}

fn glab(e: &mut Engine, args: &[Word], detail: &str) {
    let mut pos: Vec<&str> = Vec::new();
    let mut i = 0;
    while i < args.len() && pos.len() < 2 {
        let t = args[i].text.as_str();
        if matches!(t, "-R" | "--repo" | "--hostname") {
            i += 2;
        } else if t.starts_with('-') {
            i += 1;
        } else {
            if !args[i].is_literal() {
                e.ask(
                    C::LocalCommands,
                    &format!("glab subcommand not statically known: {detail}"),
                );
                return;
            }
            pos.push(t);
            i += 1;
        }
    }
    let rest = &args[i.min(args.len())..];
    let (a, b) = (
        pos.first().copied().unwrap_or(""),
        pos.get(1).copied().unwrap_or(""),
    );
    let reviewer = has_flag(rest, &["--reviewer", "--reviewers"]);
    match (a, b) {
        ("mr", "merge" | "accept") => e.hard_block(
            C::PushProtectedOrMerge,
            &format!("merges a merge request: {detail}"),
        ),
        ("mr", "create") => {
            if reviewer {
                e.push(
                    C::MarkPrReady,
                    &format!("requests reviewers: {detail}"),
                    Floor::None,
                );
            }
            if has_flag(rest, &["--draft", "-d"]) {
                e.allow(C::OpenDraftPr, detail);
            } else {
                e.push(
                    C::MarkPrReady,
                    &format!("opens a non-draft MR: {detail}"),
                    Floor::None,
                );
            }
        }
        ("mr", "approve" | "revoke") => e.push(C::MarkPrReady, detail, Floor::None),
        ("mr", "update") if has_flag(rest, &["--ready"]) || reviewer => {
            e.push(C::MarkPrReady, detail, Floor::None)
        }
        ("mr" | "issue", "note" | "comment") | ("issue", "create") => {
            e.allow(C::WriteBackComments, detail)
        }
        ("mr", "view" | "list" | "diff" | "checkout" | "status" | "show")
        | ("issue", "view" | "list" | "show")
        | ("repo", "view" | "clone" | "list")
        | ("ci", "view" | "status" | "list" | "trace") => e.allow(C::LocalCommands, detail),
        ("api", _) => gh_api(e, args, detail),
        ("version" | "help" | "", _) => e.allow(C::LocalCommands, detail),
        ("auth", "status") => e.allow(C::LocalCommands, detail),
        _ => e.ask(
            C::LocalCommands,
            &format!("glab command not recognised as read-only: {detail}"),
        ),
    }
}
