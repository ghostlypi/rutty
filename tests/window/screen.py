"""A hidden screen with a keyboard and a mouse, and rutty on it. Stops only what it started."""
import os, re, shutil, signal, statistics, subprocess, tempfile, threading, time

import gi

gi.require_version("Gio", "2.0")
from gi.repository import Gio, GLib

ROOT = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
RUTTY = os.path.abspath(os.environ.get("RUTTY", ROOT + "/target/release/rutty"))
SHIFT, CTRL, ALT = 42, 29, 56
SHIFTED = {">": ".", "_": "-", ":": ";", "\"": "'"}
KEYS = {"Home": 102, "End": 107, "PageUp": 104, "PageDown": 109, "Return": 28, "Up": 103, "Down": 108, "Left": 105, "Right": 106, "Tab": 15, "Escape": 1}
KEYS.update({c: start + i for start, row in ((2, "1234567890-="), (16, "qwertyuiop[]"), (30, "asdfghjkl;'"), (44, "zxcvbnm,./"), (57, " ")) for i, c in enumerate(row)})
LEFT, RIGHT = 272, 273


class Screen:
    def __init__(self, hz=60):
        # Short, because sockets have to fit in 108 bytes.
        self.dir = tempfile.mkdtemp(prefix="rt-")
        self.children = []
        self.busy = self.gone = False
        self.env = {k: v for k, v in os.environ.items() if not k.startswith(("ZELLIJ", "WAYLAND_", "DISPLAY", "RUTTY"))}
        home = {f"XDG_{k}_HOME": f"{self.dir}/{k.lower()}" for k in ("CONFIG", "CACHE", "DATA", "STATE")}
        # Nobody's own settings, shell greeting or sessions.
        self.env.update(home, HOME=self.dir, SHELL="/bin/sh", WAYLAND_DISPLAY=os.path.basename(self.dir))
        for d in home.values():
            os.mkdir(d)
        # How busy the computer is, for all rutty knows: the tests must not depend on it.
        self.env["RUTTY_PRESSURE"] = self.path("pressure")
        # Nobody's own sessions. Tests of the keeper give it a place.
        self.env["RUTTY_KEEPER"] = "off"
        self.pressure(0)
        self.waiting = threading.Thread(target=self._waiting, daemon=True)
        self.waiting.start()
        bus = subprocess.Popen(["dbus-daemon", "--session", "--nofork", "--print-address"], stdout=subprocess.PIPE, stderr=subprocess.DEVNULL, env=self.env, text=True)
        self.children.append(bus)
        self.env["DBUS_SESSION_BUS_ADDRESS"] = bus.stdout.readline().strip()
        if not os.path.exists(os.environ["XDG_RUNTIME_DIR"] + "/pipewire-0"):  # GNOME's remote mouse wants it
            self.env["PIPEWIRE_RUNTIME_DIR"] = self.dir
            self.children.append(subprocess.Popen(["pipewire"], stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL, env=self.env))
            until(lambda: os.path.exists(self.dir + "/pipewire-0"), 5, "pipewire")
        cmd = ["mutter", "--headless", "--wayland", "--no-x11", "--virtual-monitor", f"1920x1200@{hz}", "--wayland-display", self.env["WAYLAND_DISPLAY"]]
        self.log = open(self.dir + "/mutter.log", "w")
        self.children.append(subprocess.Popen(cmd, stdout=self.log, stderr=self.log, env=self.env))
        until(lambda: os.path.exists(f"{os.environ['XDG_RUNTIME_DIR']}/{self.env['WAYLAND_DISPLAY']}"), 10, "the hidden screen")
        # Before any window, as on a desk: GNOME does not tell a window about the clipboard when
        # its keyboard appears later.
        until(self._connect, 10, "the keyboard and mouse")

    def _waiting(self):
        total = 0
        while not self.gone:
            total += 50_000 * self.busy
            self.pressure(total)
            time.sleep(0.05)

    def __enter__(self):
        return self

    def keep(self):
        """Give this screen's windows a keeper of their own. Returns what they need for it."""
        return {"RUTTY_KEEPER": self.path("keeper")}

    def windows(self):
        """Those that rutty opened by itself on this screen."""
        ours = f"RUTTY_KEEPER={self.path('keeper')}".encode()
        args = lambda pid: read(f"/proc/{pid}/cmdline").split(b"\0")
        return [int(pid) for pid in os.listdir("/proc") if pid.isdigit() and {b"--window", b"--new-window"} & set(args(pid)) and ours in environment(pid)]

    def end_keeper(self, how=signal.SIGTERM):
        pid = int(read(self.path("keeper.lock")) or 0)
        if pid and b"--keeper" in read(f"/proc/{pid}/cmdline"):
            os.kill(pid, how)
            until(lambda: b"--keeper" not in read(f"/proc/{pid}/cmdline"), 5, "the keeper to end")

    def __exit__(self, *_):
        self.gone = True
        self.waiting.join()
        ours = [p for p in self.children if p.args[0] == RUTTY]
        for p in ours:
            if p.poll() is None:  # or they would start another keeper
                p.kill()
                p.wait()
        for pid in self.windows():
            os.kill(pid, signal.SIGKILL)
        self.end_keeper()
        for p in reversed(self.children):
            if p.poll() is None:
                p.terminate()
            try:
                p.wait(5)
            except subprocess.TimeoutExpired:
                p.kill()
                p.wait()
        shutil.rmtree(self.dir, ignore_errors=True)

    def path(self, name):
        return f"{self.dir}/{name}"

    def pressure(self, total):
        """Programs have waited for a processor for this many microseconds."""
        # In place, since rutty keeps it open, like the real one.
        fd = os.open(self.path("pressure"), os.O_WRONLY | os.O_CREAT, 0o600)
        os.pwrite(fd, b"some avg10=0.00 avg60=0.00 avg300=0.00 total=%012d\n" % total, 0)
        os.close(fd)

    def write(self, name, text):
        open(self.path(name), "wb").write(text if isinstance(text, bytes) else text.encode())
        return self.path(name)

    def rutty(self, *args, config="", env={}, debug=False):
        """`debug`: what it says to the compositor ends up in rutty.log."""
        # The bar takes a row, so only those have it that are about it.
        conf = self.write("config.toml", config if "[tabs]" in config else config + "\n[tabs]\nbar = \"auto\"\nhints = \"auto\"\nshape = \"square\"\n")
        log = open(self.path("rutty.log"), "w")  # no longer that of the last one
        env = {**self.env, **env, **({"WAYLAND_DEBUG": "1"} if debug else {})}
        p = subprocess.Popen([RUTTY, "--config", conf, *args], stdout=log, stderr=log, stdin=subprocess.DEVNULL, env=env)
        self.children.append(p)
        return p

    def picture(self, *args, after=2500, do=None, **more):
        """rutty's window after some milliseconds, `do` being called once it is up."""
        shot = self.path("shot.ppm")
        p = self.rutty("--screenshot", shot, str(after), *args, **more)
        if do:
            time.sleep(1.2)
            do()
        p.wait(after / 1000 + 20)
        if "KEEP" in os.environ and os.path.exists(shot):
            shutil.copy(shot, os.environ["KEEP"])
        assert os.path.exists(shot), "no picture: " + open(self.path("rutty.log")).read()[-500:]
        return Picture(shot)

    # Input.

    def _call(self, name, path, method, args=None):
        return self.bus.call_sync(name, path, method.rpartition(".")[0], method.rpartition(".")[2], args, None, 0, 5000, None)

    def _connect(self):
        try:
            self._session()
            return True
        except GLib.Error:  # not up yet
            return False

    def _session(self):
        flags = Gio.DBusConnectionFlags
        self.bus = Gio.DBusConnection.new_for_address_sync(self.env["DBUS_SESSION_BUS_ADDRESS"], flags.AUTHENTICATION_CLIENT | flags.MESSAGE_BUS_CONNECTION, None, None)
        rd, sc = "org.gnome.Mutter.RemoteDesktop", "org.gnome.Mutter.ScreenCast"
        self.remote = self._call(rd, "/org/gnome/Mutter/RemoteDesktop", rd + ".CreateSession")[0]
        sid = self._call(rd, self.remote, "org.freedesktop.DBus.Properties.Get", GLib.Variant("(ss)", (rd + ".Session", "SessionId")))[0]
        cast = self._call(sc, "/org/gnome/Mutter/ScreenCast", sc + ".CreateSession", GLib.Variant("(a{sv})", ({"remote-desktop-session-id": GLib.Variant("s", sid)},)))[0]
        self.pointer = self._call(sc, cast, sc + ".Session.RecordMonitor", GLib.Variant("(sa{sv})", ("Meta-0", {})))[0]
        self._input("Start")
        self.move(900, 600)
        self.key(SHIFT)

    def _input(self, method, args=None):
        self._call("org.gnome.Mutter.RemoteDesktop", self.remote, "org.gnome.Mutter.RemoteDesktop.Session." + method, args)

    def key(self, *keys):
        codes = [k if isinstance(k, int) else KEYS[k] for k in keys]
        for c in codes:
            self._input("NotifyKeyboardKeycode", GLib.Variant("(ub)", (c, True)))
        for c in reversed(codes):
            self._input("NotifyKeyboardKeycode", GLib.Variant("(ub)", (c, False)))
        time.sleep(0.02)

    def type(self, text):
        for c in text:
            self.key(*([SHIFT] if c.isupper() or c in SHIFTED else []), "Return" if c == "\n" else SHIFTED.get(c, c.lower()))

    def move(self, x, y):
        self._input("NotifyPointerMotionAbsolute", GLib.Variant("(sdd)", (self.pointer, float(x), float(y))))
        time.sleep(0.03)

    def button(self, down, which=LEFT):
        self._input("NotifyPointerButton", GLib.Variant("(ib)", (which, down)))
        time.sleep(0.03)

    def click(self, x, y, which=LEFT, times=1):
        self.move(x, y)
        for _ in range(times):
            self.button(True, which)
            self.button(False, which)
        time.sleep(0.15)

    def drag(self, *points):
        self.move(*points[0])
        self.button(True)
        for p in points[1:]:
            self.move(*p)
        self.button(False)


class Picture:
    def __init__(self, path, cols=100, lines=30):
        b = open(path, "rb").read()
        m = re.match(rb"P6\s+(\d+)\s+(\d+)\s+255\s", b)
        self.w, self.h, self.b = int(m[1]), int(m[2]), b[m.end():]
        self.cw, self.ch = self.w // cols, self.h // lines

    def at(self, x, y):
        i = 3 * (y * self.w + x)
        return tuple(self.b[i:i + 3])

    def cell(self, line, col):
        """The colour in a corner of a cell, where no letter reaches."""
        return self.at(col * self.cw + 1, line * self.ch + 1)

    def pixels(self, line, col, n=1):
        rows = range(line * self.ch, (line + 1) * self.ch)
        return b"".join(self.b[3 * (y * self.w + col * self.cw):3 * (y * self.w + (col + n) * self.cw)] for y in rows)

    def blank(self, line, col, n=1):
        return len(set(zip(*[iter(self.pixels(line, col, n))] * 3))) == 1


def until(f, seconds, what):
    end = time.time() + seconds
    while time.time() < end:
        if r := f():
            return r
        time.sleep(0.05)
    raise AssertionError(f"waited {seconds} s for {what}")


def read(path):
    try:
        return open(path, "rb").read()
    except FileNotFoundError:
        return b""


def environment(pid):
    try:
        return read(f"/proc/{pid}/environ").split(b"\0")
    except PermissionError:  # somebody else's
        return []


def pss(p):
    """What the process adds to the computer's memory, in MB."""
    return int(re.search(r"^Pss:\s+(\d+)", open(f"/proc/{p.pid}/smaps_rollup").read(), re.M)[1]) / 1024


def own(p):
    """The same without libraries, whose share depends on what else is running."""
    kb = 0
    for part in re.split(r"\n(?=[0-9a-f]+-[0-9a-f]+ )", open(f"/proc/{p.pid}/smaps").read()):
        if ".so" not in part.split("\n")[0]:
            kb += int(re.search(r"^Pss:\s+(\d+)", part, re.M)[1])
        else:
            kb += int(re.search(r"^Pss_Dirty:\s+(\d+)", part, re.M)[1])
    return kb / 1024


def ticks(p):
    f = open(f"/proc/{p.pid}/stat").read().rpartition(")")[2].split()
    return int(f[11]) + int(f[12])


def frames(log):
    return len(re.findall(rb"-> wl_surface[#@]\d+\.commit", read(log)))


median = statistics.median
