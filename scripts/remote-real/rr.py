"""Helpers for scripts/remote-real.sh: Core control, JSON-RPC, a terminal that runs `yard run`,
and commands on the remote computer. Runs in the core container as the user `dev`, or on this Mac
(RR_LAB, a folder made for the test, holds everything: home, data, sockets, programs, ssh setup)."""
import json, os, pty, select, shutil, signal, socket, subprocess, sys, time, fcntl, termios, struct
import pyte

LAB = os.environ.get("RR_LAB")
MAC = LAB is not None
HOME = f"{LAB}/home" if MAC else "/home/dev"
# The data folder has the owner's shape; the sockets are short, as a socket address must be.
DATA = f"{HOME}/Library/Application Support/Switchyard" if MAC else f"{HOME}/data"
RUN = f"{LAB}/r" if MAC else f"{HOME}/run"
SOCK = f"{RUN}/core.sock"
BIN = f"{LAB}/bin" if MAC else f"{HOME}/bin"
YARD = f"{BIN}/yard"
PATH = f"{BIN}:/usr/bin:/bin:/usr/sbin:/sbin" if MAC else f"{BIN}:/usr/local/bin:/usr/bin:/bin"
HOST = "sy-rr-host"
SSH_TARGET = f"dev@{HOST}"
OUT = os.environ.get("RR_OUT", "/tmp")


def empty_data():
    """An empty data folder. It only ever deletes inside the folder made for the test."""
    shutil.rmtree(DATA, ignore_errors=True)
    os.makedirs(DATA, mode=0o700)


def sh(cmd, timeout=60, check=False):
    r = subprocess.run(cmd, shell=True, capture_output=True, text=True, timeout=timeout)
    if check and r.returncode:
        raise RuntimeError(f"{cmd}: {r.stderr or r.stdout}")
    return r


def on_host(cmd, timeout=60):
    """A command on the remote computer, over the same ssh key Core uses."""
    r = subprocess.run(["ssh", "-o", "BatchMode=yes", "-o", "StrictHostKeyChecking=yes", SSH_TARGET, cmd],
                       capture_output=True, text=True, timeout=timeout)
    return r.returncode, (r.stdout + r.stderr)


class Core:
    """A Core process of its own, with its own data folder."""
    def __init__(self):
        self.proc = None
        self.env = {
            "HOME": HOME, "PATH": PATH,
            "SWITCHYARD_DIRECT_TERMINAL": "1", "SWITCHYARD_SECRET_STORE": "none",
            "SWITCHYARD_SOCKET": SOCK, "SWITCHYARD_DATA_DIR": DATA,
            "SWITCHYARD_AGENT_SOCKET_DIR": f"{RUN}/agents", "RUST_LOG": os.environ.get("RR_LOG", "info"),
        }
        if MAC:
            # As launchd gives them to the owner's Core (nothing listens there); no update check.
            self.env.update({"USER": "owner", "SHELL": "/bin/sh", "TMPDIR": f"{LAB}/tmp/",
                             "SSH_AUTH_SOCK": "/private/tmp/com.apple.launchd.madeup/Listeners",
                             "HTTPS_PROXY": "http://127.0.0.1:9"})
        else:
            self.env["XDG_RUNTIME_DIR"] = RUN
        self.log = None

    def start(self):
        os.makedirs(f"{RUN}/agents", mode=0o700, exist_ok=True)
        if os.path.exists(SOCK):
            os.unlink(SOCK)
        self.log = open(f"{OUT}/core.log", "ab")
        self.proc = subprocess.Popen([f"{BIN}/switchyard-core"], env=self.env, stdout=self.log, stderr=self.log)
        for _ in range(100):
            if os.path.exists(SOCK):
                try:
                    Rpc().call("system.ping")
                    return
                except Exception:
                    pass
            time.sleep(0.2)
        raise RuntimeError("core did not start")

    def stop(self, kill=False):
        if self.proc:
            self.proc.send_signal(signal.SIGKILL if kill else signal.SIGTERM)
            try:
                self.proc.wait(20)
            except subprocess.TimeoutExpired:
                self.proc.kill(); self.proc.wait()
            self.proc = None

    def restart(self, kill=False):
        self.stop(kill)
        self.start()


class RpcError(Exception):
    def __init__(self, method, err):
        super().__init__(f"{method}: {err}")
        self.err = err
        self.code = err.get("code")


class Rpc:
    def __init__(self):
        self.s = socket.socket(socket.AF_UNIX)
        self.s.connect(SOCK)
        self.f = self.s.makefile("rwb", buffering=0)
        self.n = 0
        self.events = []

    def call(self, method, params=None, timeout=60):
        self.n += 1
        self.f.write((json.dumps({"jsonrpc": "2.0", "id": self.n, "method": method, "params": params if params is not None else None}) + "\n").encode())
        self.s.settimeout(timeout)
        while True:
            line = self.f.readline()
            if not line:
                raise RuntimeError("core closed the connection")
            v = json.loads(line)
            if v.get("id") == self.n:
                if "error" in v:
                    raise RpcError(method, v["error"])
                return v.get("result")
            self.events.append(v)

    def admin(self):
        return self.call("admin.unlock")["admin_token"]

    def close(self):
        try:
            self.s.close()
        except Exception:
            pass


class Term:
    """`yard run <session>` on a pty of 120x40, with a screen that can be read like the owner would."""
    def __init__(self, session_id, extra_args=(), cols=120, rows=40, env_extra=None, argv=None, cwd=None):
        self.screen = pyte.Screen(cols, rows)
        self.stream = pyte.ByteStream(self.screen)
        self.raw = b""
        env = {"HOME": HOME, "PATH": PATH, "TERM": "xterm-256color",
               "SWITCHYARD_SOCKET": SOCK, "LANG": "en_US.UTF-8" if MAC else "C.UTF-8", "COLUMNS": str(cols), "LINES": str(rows)}
        env.update(env_extra or {})
        pid, fd = pty.fork()
        if pid == 0:
            if cwd:
                os.chdir(cwd)
            args = argv or [YARD, "run", *extra_args, session_id]
            os.execve(args[0], args, env)
        self.pid, self.fd = pid, fd
        fcntl.ioctl(fd, termios.TIOCSWINSZ, struct.pack("HHHH", rows, cols, 0, 0))
        self.status = None

    def pump(self, seconds=0.3):
        end = time.time() + seconds
        while True:
            left = end - time.time()
            if left <= 0:
                return
            r, _, _ = select.select([self.fd], [], [], min(left, 0.2))
            if r:
                try:
                    data = os.read(self.fd, 65536)
                except OSError:
                    data = b""
                if not data:
                    self.reap()
                    return
                self.raw += data
                self.stream.feed(data)

    def reap(self):
        if self.status is None:
            try:
                p, st = os.waitpid(self.pid, os.WNOHANG)
                if p:
                    self.status = os.waitstatus_to_exitcode(st)
            except ChildProcessError:
                self.status = -1
        return self.status

    def text(self):
        return "\n".join(l.rstrip() for l in self.screen.display).rstrip()

    def history_has(self, needle):
        return needle in self.raw.decode("utf-8", "replace")

    def wait_for(self, needle, timeout=60, anywhere=False):
        end = time.time() + timeout
        while time.time() < end:
            self.pump(0.3)
            if needle in self.text() or (anywhere and self.history_has(needle)):
                return True
            if self.reap() is not None:
                self.pump(0.3)
                return needle in self.text() or (anywhere and self.history_has(needle))
        return False

    def send(self, s):
        os.write(self.fd, s.encode() if isinstance(s, str) else s)

    def type_line(self, s, delay=0.3):
        self.send(s)
        self.pump(delay)
        self.send("\r")

    def alive(self):
        return self.reap() is None

    def wait_exit(self, timeout=30):
        end = time.time() + timeout
        while time.time() < end:
            self.pump(0.2)
            if self.reap() is not None:
                return self.status
        return None

    def close(self):
        if self.reap() is None:
            try:
                os.kill(self.pid, signal.SIGTERM)
            except ProcessLookupError:
                pass
            self.wait_exit(10)
            if self.reap() is None:
                try:
                    os.kill(self.pid, signal.SIGKILL)
                except ProcessLookupError:
                    pass
                self.wait_exit(5)
        try:
            os.close(self.fd)
        except OSError:
            pass


def wait_until(fn, timeout=30, every=0.3):
    end = time.time() + timeout
    last = None
    while time.time() < end:
        last = fn()
        if last:
            return last
        time.sleep(every)
    return last


def link_host(rpc, name="box", runner_env=""):
    """What `yard host add` does, minus systemd (the container has none) and its tmux check:
    the hash of a fresh link key goes onto the host, the key itself to Core."""
    import hashlib, secrets
    key = secrets.token_hex(32)
    digest = hashlib.sha256(key.encode()).hexdigest()
    r = subprocess.run(["ssh", "-o", "BatchMode=yes", "-o", "StrictHostKeyChecking=yes", SSH_TARGET,
                        "umask 077 && mkdir -p .local/share/switchyard && cat > .local/share/switchyard/runner-link.hash"],
                       input=digest, capture_output=True, text=True, timeout=30)
    assert r.returncode == 0, r.stderr
    restart_runner(runner_env)
    tok = rpc.admin()
    rpc.call("hosts.add", {"name": name, "ssh_target": SSH_TARGET, "link_key": key, "admin_token": tok})
    return wait_until(lambda: [h for h in rpc.call("hosts.list") if h["name"] == name and h["status"] == "connected"], 40)


def restart_runner(env=""):
    """(Re)starts the Runner daemon on the remote computer as the service would: detached, and
    with the environment given (`env` is shell text such as 'ANTHROPIC_API_KEY=x')."""
    on_host("pkill -u dev -f '[s]witchyard-runner serve'; sleep 1; true")
    rc, out = on_host(f"cd ~; ( {env} RUST_LOG=${{RUST_LOG:-info}} setsid nohup switchyard-runner serve > ~/runner.log 2>&1 < /dev/null & ) > /dev/null 2>&1; sleep 1; pgrep -f '[s]witchyard-runner serve'")
    assert rc == 0, out
