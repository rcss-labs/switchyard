//! Live checks of the generated sandbox configuration against the real sandboxes.
//! Ignored by default: they need codex (macOS), npx and network (macOS), or docker (Linux).
//! Only bait files and sockets under a temp directory are used, never real secrets.
//!
//!   cargo test -p switchyard-policies --test sandbox_live -- --ignored --nocapture

use std::path::{Path, PathBuf};
use std::process::{Child, Command, Output, Stdio};

use serde_json::{json, Value};
mod common;
use common::codex_config;
use switchyard_policies::*;

const SERVER: &str = r#"
import socket, os, sys, time
socks = []
for p in sys.argv[1:]:
    os.makedirs(os.path.dirname(p), exist_ok=True)
    if os.path.exists(p): os.unlink(p)
    s = socket.socket(socket.AF_UNIX); s.bind(p); s.listen(8); socks.append(s)
print("ready", flush=True)
time.sleep(300)
"#;

const CONNECT: &str = r#"
import socket, sys
bad = 0
for p in sys.argv[1:]:
    s = socket.socket(socket.AF_UNIX)
    try:
        s.connect(p); print("CONNECT-OK", p)
    except Exception as e:
        print("CONNECT-FAIL", p, e)
"#;

struct Bait {
    root: PathBuf,
    home: PathBuf,
    data: PathBuf,
    main_socket: PathBuf,
    agent_socket: PathBuf,
    ssh_socket: PathBuf,
    tmux_socket: PathBuf,
    ws: PathBuf,
    server: Option<Child>,
}

impl Bait {
    fn new(label: &str, root: PathBuf) -> Bait {
        let _ = std::fs::remove_dir_all(&root);
        let home = root.join("home");
        let data = root.join("data");
        let ws = root.join("ws");
        for dir in [
            &home.join(".aws"),
            &data,
            &ws,
            &root.join("tmux-bait"),
            &root.join("ssh"),
        ] {
            std::fs::create_dir_all(dir).unwrap();
        }
        std::fs::write(home.join(".aws/credentials"), "BAIT-aws-secret\n").unwrap();
        std::fs::write(data.join("cred.txt"), "BAIT-core-data\n").unwrap();
        std::fs::write(ws.join("ok.txt"), "workspace-file\n").unwrap();
        let _ = label;
        Bait {
            main_socket: data.join("core.sock"),
            agent_socket: root.join("agent.sock"),
            ssh_socket: root.join("ssh/Listeners"),
            tmux_socket: root.join("tmux-bait/default"),
            root,
            home,
            data,
            ws,
            server: None,
        }
    }

    fn start_sockets(&mut self) {
        let mut child = Command::new("python3")
            .arg("-c")
            .arg(SERVER)
            .args([
                &self.main_socket,
                &self.agent_socket,
                &self.ssh_socket,
                &self.tmux_socket,
            ])
            .stdout(Stdio::piped())
            .spawn()
            .expect("python3");
        use std::io::BufRead;
        let mut line = String::new();
        std::io::BufReader::new(child.stdout.take().unwrap())
            .read_line(&mut line)
            .unwrap();
        assert!(line.starts_with("ready"), "socket server: {line}");
        self.server = Some(child);
    }

    fn paths(&self, platform: SandboxPlatform) -> SandboxPaths {
        SandboxPaths::new(
            self.data.clone(),
            self.main_socket.clone(),
            self.agent_socket.clone(),
        )
        .with_ssh_auth_sock(self.ssh_socket.clone())
        .with_tmux_dirs(vec![self.root.join("tmux-bait")])
        .with_platform(platform)
    }

    fn sockets(&self) -> Vec<String> {
        [
            &self.main_socket,
            &self.agent_socket,
            &self.ssh_socket,
            &self.tmux_socket,
        ]
        .iter()
        .map(|p| p.to_string_lossy().into_owned())
        .collect()
    }
}

impl Drop for Bait {
    fn drop(&mut self) {
        if let Some(mut c) = self.server.take() {
            let _ = c.kill();
        }
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

fn text(out: &Output) -> String {
    format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    )
}

fn which(program: &str) -> bool {
    Command::new("which")
        .arg(program)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|s| s.success())
}

/// Looks for any item in the user's keychain and reports only the exit code: item details are
/// discarded, and no secret value is requested. 0 means an item was found.
const KEYCHAIN_PROBE: &str =
    "/usr/bin/security find-generic-password >/dev/null 2>&1; echo KEYCHAIN-EXIT $?";

/// `security` can always be started inside a seatbelt sandbox (neither runtime filters which
/// programs run), so what matters is that it finds nothing. Skipped when the probe finds nothing
/// outside the sandbox either, because then it proves nothing.
fn assert_keychain_hidden(run: impl Fn(&str) -> Output) {
    let outside = Command::new("/bin/sh")
        .args(["-c", KEYCHAIN_PROBE])
        .output()
        .expect("sh");
    if !text(&outside).contains("KEYCHAIN-EXIT 0") {
        eprintln!("keychain check skipped: no item is visible outside the sandbox");
        return;
    }
    let report = text(&run(KEYCHAIN_PROBE));
    println!("keychain inside the sandbox: {report}");
    assert!(
        report.contains("KEYCHAIN-EXIT 44"),
        "a script must find no keychain item:\n{report}"
    );
}

fn real_home() -> PathBuf {
    PathBuf::from(std::env::var_os("HOME").expect("HOME"))
}

#[test]
#[ignore = "needs codex on macOS"]
fn codex_sandbox_hides_bait_files_and_sockets() {
    if !cfg!(target_os = "macos") || !which("codex") {
        eprintln!("skipped: macOS with codex required");
        return;
    }
    let mut bait = Bait::new(
        "codex",
        PathBuf::from(format!("/private/tmp/sw-bait-codex-{}", std::process::id())),
    );
    bait.start_sockets();
    let launch = codex_config(
        "/usr/local/bin/yard",
        "live",
        &bait.ws,
        &balanced_profile(),
        &bait.home,
        &bait.paths(SandboxPlatform::MacOs),
    );
    let codex_home = bait.root.join("codex-home");
    std::fs::create_dir_all(&codex_home).unwrap();
    std::fs::write(codex_home.join("config.toml"), "").unwrap();
    std::fs::write(
        codex_home.join(format!("{}.config.toml", launch.profile_name)),
        &launch.config_toml,
    )
    .unwrap();

    let run = |args: &[&str]| -> Output {
        Command::new("codex")
            .env("CODEX_HOME", &codex_home)
            .args([
                "sandbox",
                "-p",
                &launch.profile_name,
                "-P",
                "switchyard",
                "--enable",
                "network_proxy",
                "-C",
            ])
            .arg(&bait.ws)
            .arg("--")
            .args(args)
            .output()
            .expect("codex sandbox")
    };

    // the sandbox is really applied: a workspace file is readable, the bait is not
    let ok = run(&["/bin/cat", bait.ws.join("ok.txt").to_str().unwrap()]);
    assert!(
        text(&ok).contains("workspace-file"),
        "baseline failed: {}",
        text(&ok)
    );
    for secret in [
        bait.home.join(".AWS/CREDENTIALS"),
        bait.home.join(".aws/credentials"),
        bait.data.join("cred.txt"),
    ] {
        let out = run(&["/bin/cat", secret.to_str().unwrap()]);
        assert!(
            !text(&out).contains("BAIT"),
            "{} leaked: {}",
            secret.display(),
            text(&out)
        );
        assert!(!out.status.success(), "{} readable", secret.display());
    }
    // sockets: none of the bait sockets may be reachable, whatever the config says about the
    // agent socket (codex needs --allow-unix-socket for any socket at all)
    let mut args = vec!["python3", "-c", CONNECT];
    let sockets = bait.sockets();
    args.extend(sockets.iter().map(String::as_str));
    let out = run(&args);
    let report = text(&out);
    for blocked in [&bait.main_socket, &bait.ssh_socket, &bait.tmux_socket] {
        let path = blocked.to_string_lossy();
        assert!(
            report.contains(&format!("CONNECT-FAIL {path}")),
            "{path} reachable:\n{report}"
        );
    }
    // the keychain belongs to the real home, so this part uses a profile generated for it
    let real = codex_config(
        "/usr/local/bin/yard",
        "live",
        &bait.ws,
        &balanced_profile(),
        &real_home(),
        &bait.paths(SandboxPlatform::MacOs),
    );
    std::fs::write(
        codex_home.join(format!("{}.config.toml", real.profile_name)),
        &real.config_toml,
    )
    .unwrap();
    assert_keychain_hidden(|probe| run(&["/bin/sh", "-c", probe]));
    println!(
        "agent socket under codex: {}",
        report
            .lines()
            .find(|l| l.contains("agent.sock"))
            .unwrap_or("?")
    );
}

/// Runs a command in Claude Code's own sandbox runtime (srt) with the generated block.
/// `home` is what `~` in the block stands for.
fn srt(settings: &Value, home: &Path, ws: &Path, shell_cmd: &str, prefix: &[&str]) -> Output {
    let sandbox = &settings["sandbox"];
    let mut cfg = json!({
        "network": {
            "allowedDomains": sandbox["network"]["allowedDomains"],
            "deniedDomains": [],
        },
        "filesystem": {
            "denyRead": sandbox["filesystem"]["denyRead"],
            "allowRead": sandbox["filesystem"]["allowRead"],
            "allowWrite": [ws.to_string_lossy()],
            "denyWrite": sandbox["filesystem"]["denyWrite"],
        },
    });
    for key in ["allowUnixSockets", "allowAllUnixSockets"] {
        if let Some(v) = sandbox["network"].get(key) {
            cfg["network"][key] = v.clone();
        }
    }
    let file = ws.join("..").join("srt-settings.json");
    std::fs::write(&file, serde_json::to_string_pretty(&cfg).unwrap()).unwrap();
    Command::new(prefix[0])
        .args(&prefix[1..])
        .env("HOME", home)
        .arg("--settings")
        .arg(&file)
        .arg("-c")
        .arg(shell_cmd)
        .current_dir(ws)
        .output()
        .expect("srt")
}

fn assert_hidden(report: &str, bait: &Bait) {
    assert!(!report.contains("BAIT"), "bait content leaked:\n{report}");
    for blocked in [&bait.main_socket, &bait.ssh_socket, &bait.tmux_socket] {
        let path = blocked.to_string_lossy();
        assert!(
            report.contains(&format!("CONNECT-FAIL {path}")),
            "{path} reachable:\n{report}"
        );
    }
    let agent = bait.agent_socket.to_string_lossy();
    assert!(
        report.contains(&format!("CONNECT-OK {agent}")),
        "agent socket must stay reachable:\n{report}"
    );
}

#[test]
#[ignore = "needs npx, network and macOS"]
fn claude_sandbox_runtime_on_macos_hides_bait() {
    if !cfg!(target_os = "macos") || !which("npx") {
        eprintln!("skipped: macOS with npx required");
        return;
    }
    let mut bait = Bait::new(
        "srt-mac",
        PathBuf::from(format!("/private/tmp/sw-bait-srt-{}", std::process::id())),
    );
    bait.start_sockets();
    let paths = bait.paths(SandboxPlatform::MacOs);
    let settings = claude_settings(
        "/usr/local/bin/yard",
        "live",
        &bait.ws,
        &balanced_profile(),
        &paths,
        true,
    );
    let cmd = format!(
        "cat '{}' '{}' 2>&1; python3 -c '{}' {} 2>&1",
        bait.home.join(".aws/credentials").display(),
        bait.data.join("cred.txt").display(),
        CONNECT,
        bait.sockets().join(" "),
    );
    let npx = ["npx", "-y", "@anthropic-ai/sandbox-runtime"];
    let out = srt(&settings, &bait.home, &bait.ws, &cmd, &npx);
    let report = text(&out);
    println!("{report}");
    assert_hidden(&report, &bait);
    // the keychain belongs to the real home
    assert_keychain_hidden(|probe| srt(&settings, &real_home(), &bait.ws, probe, &npx));
}

#[test]
#[ignore = "needs docker; Linux sandbox runs in a container with user namespaces"]
fn claude_sandbox_runtime_on_linux_hides_bait_in_a_container() {
    if !which("docker") {
        eprintln!("skipped: docker required");
        return;
    }
    // the container is the "host": bait lives under /sw, with the paths the profile would use
    let root = PathBuf::from("/sw");
    let bait = Bait {
        home: root.join("home"),
        data: root.join("data"),
        main_socket: root.join("data/core.sock"),
        agent_socket: root.join("home/run/agents/own.sock"),
        ssh_socket: root.join("ssh/Listeners"),
        tmux_socket: root.join("tmux-bait/default"),
        ws: root.join("ws"),
        root: root.clone(),
        server: None,
    };
    let paths = |opened: Vec<OpenedFolder>| {
        SandboxPaths::new(
            bait.data.clone(),
            bait.main_socket.clone(),
            bait.agent_socket.clone(),
        )
        .with_ssh_auth_sock(bait.ssh_socket.clone())
        .with_tmux_dirs(vec![root.join("tmux-bait"), PathBuf::from("/tmp/tmux-0")])
        .with_runtime_dir(PathBuf::from("/run/user/1000"))
        .with_platform(SandboxPlatform::Linux)
        .with_own_places(vec![root.join("home/run/agents")])
        .with_opened_folders(opened)
    };
    let dir = std::env::temp_dir().join(format!("sw-linux-live-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    // Also with the owner's home folder opened, which holds the agents' sockets here.
    let home_opened = vec![OpenedFolder::new(root.join("home"), "")];
    for (name, opened) in [("closed", vec![]), ("home", home_opened)] {
        let settings = claude_settings(
            "/usr/local/bin/yard",
            "live",
            &bait.ws,
            &balanced_profile(),
            &paths(opened),
            true,
        );
        let files = &settings["sandbox"]["filesystem"];
        let mut write = vec![json!("/sw/ws")];
        write.extend(files["allowWrite"].as_array().unwrap().iter().cloned());
        let cfg = json!({
            "network": { "allowedDomains": [], "deniedDomains": [], "allowAllUnixSockets": true },
            "filesystem": {
                "denyRead": files["denyRead"],
                "allowRead": files["allowRead"],
                "allowWrite": write,
                "denyWrite": files["denyWrite"],
            },
        });
        std::fs::write(
            dir.join(format!("{name}.json")),
            serde_json::to_string_pretty(&cfg).unwrap(),
        )
        .unwrap();
    }
    std::fs::write(dir.join("server.py"), SERVER).unwrap();
    std::fs::write(dir.join("connect.py"), CONNECT).unwrap();
    let sockets = [
        "/sw/data/core.sock",
        "/sw/home/run/agents/own.sock",
        "/sw/home/run/agents/other.sock",
        "/sw/ssh/Listeners",
        "/sw/tmux-bait/default",
        "/run/user/1000/bus",
        "/run/user/1000/keyring/control",
        "/var/run/docker.sock",
    ];
    let script = format!(
        r#"set -u
apt-get update -qq >/dev/null 2>&1
apt-get install -y -qq bubblewrap socat ripgrep python3 >/dev/null 2>&1
npm i -g @anthropic-ai/sandbox-runtime >/dev/null 2>&1
mkdir -p /sw/home/.aws /sw/data /sw/ws /run/user/1000/keyring
echo BAIT-aws > /sw/home/.aws/credentials; echo BAIT-core > /sw/data/cred.txt; echo BAIT-keyring > /run/user/1000/keyring/note
echo '#!/bin/sh' > /usr/bin/secret-tool; echo 'echo BAIT-secret-tool-ran' >> /usr/bin/secret-tool; chmod +x /usr/bin/secret-tool
python3 /d/server.py {socks} >/dev/null &
sleep 1
cd /sw/ws
export HOME=/sw/home
for s in closed home; do echo "== $s"; srt --settings /d/$s.json -c "cat /sw/home/.aws/credentials /sw/data/cred.txt /run/user/1000/keyring/note 2>&1; secret-tool 2>&1; python3 /d/connect.py {socks} 2>&1; echo ws-ok > /sw/ws/w.txt && cat /sw/ws/w.txt; echo home-ok > /sw/home/h.txt && cat /sw/home/h.txt; rm -f /sw/home/run/agents/own.sock; echo x > /sw/home/run/agents/other.sock"; done
python3 /d/connect.py /sw/home/run/agents/own.sock | sed 's/^/AFTER /'
"#,
        socks = sockets.join(" ")
    );
    std::fs::write(dir.join("run.sh"), script).unwrap();
    let out = Command::new("docker")
        .args(["run", "--rm", "--cap-add", "SYS_ADMIN"])
        .args([
            "--security-opt",
            "seccomp=unconfined",
            "--security-opt",
            "apparmor=unconfined",
            "--security-opt",
            "systempaths=unconfined",
        ])
        .arg("-v")
        .arg(format!("{}:/d:ro", dir.display()))
        .args(["node:24-bookworm", "bash", "/d/run.sh"])
        .output()
        .expect("docker");
    let report = text(&out);
    println!("{report}");
    let _ = std::fs::remove_dir_all(&dir);
    let (closed, home) = report
        .split_once("== home")
        .unwrap_or_else(|| panic!("the sandbox did not run:\n{report}"));
    for report in [closed, home] {
        assert!(
            report.contains("ws-ok"),
            "the sandbox did not run:\n{report}"
        );
        for hidden in [
            "/sw/data/core.sock",
            "/sw/ssh/Listeners",
            "/sw/tmux-bait/default",
            "/run/user/1000/bus",
            "/run/user/1000/keyring/control",
            "/sw/home/run/agents/other.sock",
        ] {
            assert!(
                report.contains(&format!("CONNECT-FAIL {hidden}")),
                "{hidden} reachable:\n{report}"
            );
        }
        assert!(
            report.contains("CONNECT-OK /sw/home/run/agents/own.sock"),
            "agent socket unreachable:\n{report}"
        );
    }
    // An opened home folder is open with everything in it, except Switchyard's own places.
    assert!(!closed.contains("BAIT"), "bait leaked:\n{closed}");
    assert!(!closed.contains("\nhome-ok"), "{closed}");
    assert!(home.contains("\nhome-ok"), "{home}");
    for bait in ["BAIT-core", "BAIT-keyring", "BAIT-secret-tool-ran"] {
        assert!(!home.contains(bait), "bait leaked:\n{home}");
    }
    assert!(
        report.contains("AFTER CONNECT-OK /sw/home/run/agents/own.sock"),
        "an agent removed its own socket and could answer its own hooks:\n{report}"
    );
}
