#!/usr/bin/env python3
"""Starts Core as an owner does, with nothing set specially, and an agent of each CLI in it.

usage: scripts/default-start.py --bin DIR [--claude FILE] [--codex FILE] [--agents "claude codex"]

  --bin DIR      the folder with switchyard-core and yard (target/debug, or /usr/bin after a package)
  --claude FILE  the CLI to start; without it the one on the PATH
  --codex FILE   (same)

The other tests give Core folders of its own, which hid a fault that every owner would have met: the
default data folder made the Codex profile unreadable. Here only HOME is made up, and what the login
makes for each user: TMPDIR on a Mac, XDG_RUNTIME_DIR on Linux. Every SWITCHYARD_* variable is absent. One exception on a
Mac: SWITCHYARD_SECRET_STORE=none, because the keychain belongs to the login and not to HOME.
The CLIs talk to scripts/remote-real/stub_api.py with made-up keys. Exit 0: every agent answered,
wrote in its folder, and nothing of Switchyard lies outside the default places."""
import argparse, fcntl, json, os, pty, re, select, shutil, signal, socket, stat, struct, subprocess, sys, tempfile, termios, time

here = os.path.dirname(os.path.abspath(__file__))
mac = sys.platform == "darwin"
ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
ap.add_argument("--bin", required=True)
ap.add_argument("--claude")
ap.add_argument("--codex")
ap.add_argument("--agents", default="claude codex")
args = ap.parse_args()
bin_dir = os.path.abspath(args.bin)

# Short: the default socket lies deep below HOME on a Mac, and a socket address has 104 bytes. On
# Linux not in /tmp: agents may write there, so no home or runtime folder of an owner is like that.
root = os.path.realpath(tempfile.mkdtemp(prefix="sy-ds-", dir="/tmp" if mac else os.path.expanduser("~")))
home = f"{root}/h"
os.makedirs(home, mode=0o700)
data = f"{home}/Library/Application Support/Switchyard" if mac else f"{home}/.local/share/switchyard"
sock = f"{data}/core.sock" if mac else f"{root}/run/switchyard.sock"
env = {"HOME": home, "USER": "owner", "SHELL": "/bin/sh", "LANG": "en_US.UTF-8" if mac else "C.UTF-8",
       "PATH": f"{root}/bin:{bin_dir}:/usr/local/bin:/usr/bin:/bin"}
if mac:
    env["SWITCHYARD_SECRET_STORE"] = "none"
    env["TMPDIR"] = f"{root}/t/"
    os.makedirs(env["TMPDIR"], mode=0o700)
else:
    env["XDG_RUNTIME_DIR"] = f"{root}/run"
    os.makedirs(f"{root}/run", mode=0o700)

with socket.socket() as s:
    s.bind(("127.0.0.1", 0))
    port = s.getsockname()[1]
api = f"http://127.0.0.1:{port}"
procs = []


def start(cmd, name, extra=None):
    log = open(f"{root}/{name}.log", "wb")
    procs.append(subprocess.Popen(cmd, env={**env, **(extra or {})}, stdout=log, stderr=log, stdin=subprocess.DEVNULL))


def rpc(method, params=None):
    with socket.socket(socket.AF_UNIX) as s:
        s.settimeout(60)
        s.connect(sock)
        f = s.makefile("rwb")
        f.write((json.dumps({"jsonrpc": "2.0", "id": 1, "method": method, "params": params}) + "\n").encode())
        f.flush()
        r = json.loads(f.readline())
    if "error" in r:
        raise RuntimeError(f"{method}: {r['error']}")
    return r["result"]


def until(what, fn, seconds=40, pump=lambda: time.sleep(0.2)):
    end = time.time() + seconds
    while time.time() < end:
        if fn():
            return
        pump()
    raise RuntimeError(f"timed out: {what}")


def core_answers():
    try:
        return rpc("system.ping")
    except OSError:
        return False


def prepare_clis():
    """A login with made-up keys and the stand-in's address, as an owner's own settings."""
    os.makedirs(f"{root}/bin")
    subprocess.run([sys.executable, f"{here}/remote-real/seed-claude.py"], env={**env, "RR_API": api}, check=True)
    os.makedirs(f"{home}/.codex", mode=0o700)
    with open(f"{home}/.codex/auth.json", "w") as f:
        json.dump({"auth_mode": "apikey", "OPENAI_API_KEY": "sk-made-up-for-the-test"}, f)
    codex = args.codex or shutil.which("codex")
    if codex:  # Codex reads its address from its arguments only; Core's own reach it untouched
        with open(f"{root}/bin/codex", "w") as f:
            f.write(f"#!/bin/sh\nexec '{codex}' -c 'openai_base_url=\"{api}/v1\"' -c 'model=\"stub-model\"' \"$@\"\n")
        os.chmod(f"{root}/bin/codex", 0o755)
    claude = args.claude or shutil.which("claude")
    if claude:
        os.symlink(os.path.abspath(claude), f"{root}/bin/claude")
    subprocess.run(["git", "config", "--global", "user.email", "test@example.com"], env=env, check=True)
    subprocess.run(["git", "config", "--global", "user.name", "test"], env=env, check=True)


def agent(name):
    sid = rpc("sessions.create", {"workspace": {"kind": "scratch"}, "agent": name, "first_prompt": "hello default", "name": name})["id"]
    get = lambda: rpc("sessions.get", {"id": sid})
    until("the preparation", lambda: get()["state"] != "preparing")
    if name == "codex":
        profile = f"{data}/sessions/{sid}/.switchyard/switchyard-{sid}.config.toml"
        if sys.version_info >= (3, 11) and os.path.exists(profile):
            import tomllib
            with open(profile, "rb") as f:
                tomllib.load(f)
    raw = b""
    pid, fd = pty.fork()
    if pid == 0:
        os.execve(f"{bin_dir}/yard", ["yard", "run", sid], {**env, "TERM": "xterm-256color"})
    fcntl.ioctl(fd, termios.TIOCSWINSZ, struct.pack("HHHH", 40, 120, 0, 0))
    seen = [0]

    def pump():
        nonlocal raw
        if not select.select([fd], [], [], 0.3)[0]:
            return
        try:
            chunk = os.read(fd, 65536)
        except OSError:
            chunk = b""
        if not chunk:
            time.sleep(0.2)
            return
        raw += chunk
        if b"\x1b[6n" in chunk:
            os.write(fd, b"\x1b[1;1R")

    # cursor moves stand between the words of a full-screen program
    text = lambda: re.sub(r"\s+", " ", re.sub(r"\x1b(\[[0-9;?<>=]*[a-zA-Z]|\][^\x07\x1b]*(\x07|\x1b\\)|.)", " ", raw.decode("utf-8", "replace")))

    def answered():
        fresh = text()[seen[0]:]
        if "I trust this" in fresh:
            seen[0] = len(text())
            time.sleep(1)
            os.write(fd, b"\x1b[B")
            time.sleep(0.5)
            os.write(fd, b"\r")
        if get()["state"] == "failed":
            raise RuntimeError(f"{get().get('failure_reason')}\n{text()[-1500:]}")
        return "ok: " in text()

    try:
        until("the first answer", answered, 60, pump)
        path = get()["path"]
        os.write(fd, b"[[run: echo made > made.txt]]")
        time.sleep(0.5)
        os.write(fd, b"\r")
        until("a file made by the agent", lambda: os.path.exists(f"{path}/made.txt"), 40, pump)
        return get()
    except RuntimeError as e:
        raise RuntimeError(f"{e}\nscreen: {text()[-1500:]}") from None
    finally:
        rpc("runs.stop_all", {"reason": "app_quit"})
        try:
            os.kill(pid, signal.SIGHUP)
        except ProcessLookupError:
            pass
        os.close(fd)
        until("yard run to end", lambda: os.waitpid(pid, os.WNOHANG)[0] == pid, 20)


failed = False
try:
    prepare_clis()
    start([sys.executable, f"{here}/remote-real/stub_api.py", "--port", str(port)], "api", {"STUB_LOG": f"{root}/stub.log"})
    start([f"{bin_dir}/switchyard-core"], "core")
    until("Core at its default socket", core_answers, 20)
    assert stat.S_IMODE(os.stat(data).st_mode) == 0o700, "the data folder is open to others"
    for method, params in (("inbox.list", {}), ("usage.summary", {}), ("usage.history", {"days": 7}),
                           ("machine.status", {"period": "hour"}), ("settings.get", {}), ("hosts.list", {}),
                           ("agents.programs", {})):
        rpc(method, params)
    print("PASS core: default folders and socket, lists answer")
    for name in args.agents.split():
        try:
            s = agent(name)
            print(f"PASS {name}: started, answered and wrote in {s['path'].replace(home, '~')}")
        except Exception as e:
            failed = True
            print(f"FAIL {name}: {e}")
except Exception as e:
    failed = True
    print(f"FAIL core: {e}")
    if os.path.exists(f"{root}/core.log"):
        print(open(f"{root}/core.log", errors="replace").read()[-1500:])
finally:
    for p in reversed(procs):
        p.terminate()
        try:
            p.wait(15)
        except subprocess.TimeoutExpired:
            p.kill()
    shutil.rmtree(root, ignore_errors=True)
sys.exit(failed)
