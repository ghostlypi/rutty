#!/usr/bin/python3
"""The standard benchmark of rutty: with 1, 2 and 4 panes, next to other terminals.

    bench/suite.py                      # everything, about 20 minutes
    bench/suite.py --panes 1            # only the table of the main README
    bench/suite.py --quick              # one round of each, to see that it works
    bench/suite.py --also OLD=PATH      # another build of rutty next to it

What is measured is in bench/README.md. It needs mutter, python3-gobject, Alacritty, Ghostty and systemd.
Results go to target/bench/. Leave the computer alone meanwhile, and plugged in."""
import argparse, hashlib, io, json, os, platform, random, re, shutil, signal, statistics, subprocess, sys, tarfile, time, urllib.request

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
sys.path.insert(0, ROOT + "/tests/window")
sys.dont_write_bytecode = True
from screen import ALT, CTRL, SHIFT, Screen, read, until

OUT = ROOT + "/target/bench"
COLS, LINES, HZ = 100, 30, 165
TEXTS = {"color": "Coloured text", "plain": "Plain text"}
# The official build. What is installed may have been changed.
ZELLIJ = "0.46.2"
ZELLIJ_SUM = "f2b958c18cbb44dd05b6bc470e49fa96e1e20954de2b7c6436f9e8f2afc0e838"
# What runs in the terminals, and does not count as their memory.
JOBS = {"bash", "cat", "sleep"}
FIXED = "rutty, fixed buffer"

# In every pane: waits for each of its turns, prints, and asks the terminal a question. The answer comes once
# it has read everything.
JOB = r"""#!/bin/bash
for i in 0 1 2 3; do mkdir "$DIR/pane$i" 2>/dev/null && break; done
me=$DIR/pane$i
turn() { until [ -e "$DIR/go.$1" ]; do read -rt .005 <> <(:); done; }
ready() { stty size > "$me/size.new"; mv "$me/size.new" "$me/size"; }
ready
if [ -e "$DIR/memory" ]; then
  turn memory; for ((n = 0; n < $(< "$DIR/memory"); n++)); do cat "$TEXTS/plain.txt" "$TEXTS/color.txt"; done
  printf '\e[c'; IFS= read -rs -d c _; : > "$me/memory"
else
  for t in color plain; do
    turn $t; ready; cat "$TEXTS/$t.txt" "$TEXTS/$t.txt" "$TEXTS/$t.txt"
    printf '\e[c'; IFS= read -rs -d c _; echo $EPOCHREALTIME > "$me/new"; mv "$me/new" "$me/$t"
  done
fi
sleep 999
"""


def zellij():
    path = f"{OUT}/zellij-{ZELLIJ}/zellij"
    if not os.path.exists(path):
        url = f"https://github.com/zellij-org/zellij/releases/download/v{ZELLIJ}/zellij-x86_64-unknown-linux-musl.tar.gz"
        print("getting", url, file=sys.stderr)
        data = urllib.request.urlopen(url, timeout=60).read()
        assert hashlib.sha256(data).hexdigest() == ZELLIJ_SUM, "not the Zellij we know"
        os.makedirs(os.path.dirname(path), exist_ok=True)
        new = tarfile.open(fileobj=io.BytesIO(data)).extractfile("zellij").read()
        with open(path + ".new", "wb") as f:
            f.write(new)
        os.chmod(path + ".new", 0o755)
        os.rename(path + ".new", path)
    return path


class Bench:
    def __init__(self, s, a):
        self.s, self.a, self.n = s, a, 0
        self.dir = s.path("run")
        self.job = s.write("job", JOB)
        os.chmod(self.job, 0o755)
        s.env.update(TEXTS=a.texts, DIR=self.dir, ZELLIJ_SOCKET_DIR=s.path("zj"), **s.keep())
        del s.env["RUTTY_PRESSURE"]  # the real one
        s.write("rutty.json", "")  # default settings
        s.write("fixed.json", '{"scrolling": {"history": 10000, "commands": 0}}')
        s.write("zellij.kdl", "show_startup_tips false\nshow_release_notes false\nshow_setup_screen false\n")
        self.ours = None

    def command(self, name, job):
        """Default settings, in a window of the same size."""
        if name in self.a.ruttys:
            return [self.a.ruttys[name], "--config", self.s.path("fixed.json" if name == FIXED else "rutty.json"), "-e", *job]
        ala = ["alacritty", "--config-file", ROOT + "/bench/readme/ala.toml", "-e"]
        if name == "Alacritty":
            return ala + job
        if name == "Alacritty + Zellij":
            return ala + [zellij(), "--config", self.s.path("zellij.kdl"), "--session", f"bench{self.n}"]
        return ["ghostty", "--config-default-files=false", "--gtk-single-instance=false", f"--window-width={COLS}", f"--window-height={LINES}", "--confirm-close-surface=false",
                # Its own key for this is one of GNOME's.
                "--keybind=ctrl+shift+h=goto_split:left", *(["-e", *job] if len(job) > 1 else [f"--command={job[0]}"])]

    def start(self, name, job, same=False, debug=False):
        """In a control group of its own, which has everything that belongs to it and nothing else."""
        shutil.rmtree(self.dir, ignore_errors=True)
        os.mkdir(self.dir)
        self.n += 1
        self.unit = f"rutty-bench-{os.getpid()}-{self.n}"
        env = {**self.s.env, "SHELL": self.job, **({"WAYLAND_DEBUG": "1"} if debug else {})}
        limits = ["-p", "MemoryMax=1G", "-p", "MemorySwapMax=0"] if same else []
        pin = ["taskset", "-c", self.a.fast] if same else []
        for t in os.listdir(f"/proc/{self.mutter}/task"):
            os.sched_setaffinity(int(t), cores(self.a.spare) if same else os.sched_getaffinity(0))
        run = ["systemd-run", "--user", "--scope", "--quiet", "--collect", "--unit", self.unit, *limits, *pin, "env", "-i", *(f"{k}={v}" for k, v in env.items())]
        run += ["bash", "-c", 'echo $EPOCHREALTIME > "$0"; exec "$@"', self.s.path("t0"), *self.command(name, job)]
        log = open(self.s.path("log"), "w")
        self.p = subprocess.Popen(run, stdin=subprocess.DEVNULL, stdout=log, stderr=log)
        self.ours = None

    @property
    def mutter(self):
        return next(p.pid for p in self.s.children if p.args[0] == "mutter")

    def pids(self):
        if not self.ours:
            group = read(f"/proc/{self.p.pid}/cgroup").decode().strip().split("::")[-1]
            if not group.endswith(f"/{self.unit}.scope"):
                return []
            self.ours = f"/sys/fs/cgroup{group}/cgroup.procs"
        return [int(p) for p in read(self.ours).split()] if os.path.exists(self.ours) else []

    def end(self):
        # At once: nothing is to come back in the next window.
        while pids := self.pids():
            for p in pids:
                try:
                    os.kill(p, signal.SIGKILL)
                except ProcessLookupError:
                    pass
            time.sleep(0.02)
        if self.p.poll() is None and not self.ours:
            self.p.kill()
        self.p.wait(10)
        for f in (self.s.path("keeper"), self.s.path("keeper.lock")):
            if os.path.exists(f):
                os.unlink(f)
        for d in ("state", "zj"):
            shutil.rmtree(self.s.path(d), ignore_errors=True)
        os.mkdir(self.s.path("state"))

    def panes(self, name, panes):
        """Wait for the first, and split it."""
        up = lambda n: until(lambda: all(os.path.exists(f"{self.dir}/pane{i}/size") for i in range(n)), 15, f"pane {n} of {name}")
        s = self.s
        up(1)
        if panes > 1:
            time.sleep(1)
            # Right, down, then the left one down: two by two. rutty has Zellij's keys.
            for i, way in enumerate(("right", "down", "left down")[: panes - 1]):
                if name == "Ghostty":
                    if "left" in way:
                        s.key(CTRL, SHIFT, "h")
                        time.sleep(0.1)
                    s.key(CTRL, SHIFT, "e" if "down" in way else "o")
                else:
                    if "left" in way:
                        s.key(ALT, "Left")
                        time.sleep(0.1)
                    s.key(CTRL, "p")
                    s.key("d" if "down" in way else "r")
                up(i + 2)
                time.sleep(0.2)
        time.sleep(0.8)

    def go(self, what, panes):
        t = time.time()
        open(f"{self.dir}/go.{what}", "w").close()
        until(lambda: all(os.path.exists(f"{self.dir}/pane{i}/{what}") for i in range(panes)), 180, f"{what} in {panes} panes")
        return t

    def speed(self, name, panes, same):
        """MB/s of all panes together, until the last one is done."""
        self.start(name, [self.job], same)
        self.panes(name, panes)
        got = {}
        for text in TEXTS:
            t = self.go(text, panes)
            end = max(float(read(f"{self.dir}/pane{i}/{text}")) for i in range(panes))
            got[text] = panes * 3 * os.path.getsize(f"{self.a.texts}/{text}.txt") / 1e6 / (end - t)
            time.sleep(0.3)
        self.sizes = " ".join("x".join(reversed(read(f"{self.dir}/pane{i}/size").decode().split())) for i in range(panes))
        areas = [int(c) * int(l) for c, l in (z.split("x") for z in self.sizes.split())]
        assert min(areas) > 0.75 * max(areas), f"{name} has panes of different size: {self.sizes}"
        self.end()
        return got

    def appears(self, name):
        """ms until the first picture is on its way to the screen."""
        self.start(name, ["bash", "-c", "sleep .6"], debug=True)
        self.p.wait(20)
        t0 = read(self.s.path("t0")).decode().strip()
        ms = subprocess.run([sys.executable, "-I", ROOT + "/bench/readme/first.py", t0], stdin=open(self.s.path("log")), capture_output=True, text=True).stdout
        self.pids()
        self.end()
        return float(ms)

    def memory(self):
        """MB of everything that belongs to the terminal: windows, servers, keepers."""
        total, files = 0, {}
        for p in self.pids():
            # Shared memory that is open but not mapped is in nobody's share: rutty's history is there.
            try:
                for f in os.scandir(f"/proc/{p}/fd"):
                    if os.readlink(f.path).startswith("/memfd:rutty"):
                        st = os.stat(f.path)
                        files[st.st_ino] = st.st_blocks * 512
            except OSError:
                pass
            try:
                if read(f"/proc/{p}/comm").decode().strip() not in JOBS:
                    total += int(re.search(rb"^Pss:\s+(\d+)", read(f"/proc/{p}/smaps_rollup"), re.M)[1]) / 1024
            except (OSError, TypeError):
                pass  # it ended
        return total + sum(files.values()) / 2**20

    def memories(self, name, panes):
        self.start(name, [self.job])
        # Before the panes look for it.
        open(f"{self.dir}/memory", "w").write(f"{4 // panes}\n")
        self.panes(name, panes)
        time.sleep(1.5)
        idle = most = self.memory()
        open(f"{self.dir}/go.memory", "w").close()
        end = time.time() + 120
        while not all(os.path.exists(f"{self.dir}/pane{i}/memory") for i in range(panes)):
            assert time.time() < end, f"{name} did not finish"
            most = max(most, self.memory())
            time.sleep(0.1)
        most = max(most, self.memory())
        self.end()
        return {"idle": idle, "most": most}


def cores(text):
    parts = (p.split("-") for p in text.split(","))
    return {c for p in parts for c in range(int(p[0]), int(p[-1]) + 1)}


ROWS = [(f"{k}, {c}", f"{t}, {n}", "MB/s") for c, n in (("same", "same two fast cores"), ("free", "all cores free")) for k, t in TEXTS.items()]
ROWS += [("appears", "Window appears", "ms"), ("idle", "Memory, idle", "MB"), ("most", "Memory, at most during 400 MB of text", "MB")]


def table(panes, names, got):
    out = [f"### {panes} pane{'s' if panes > 1 else ''}", "", "| | " + " | ".join(names) + " |", "| --- |" + " --- |" * len(names)]
    for key, label, unit in ROWS:
        values = {n: got[n][key] for n in names if got.get(n, {}).get(key)}
        if not values:
            continue
        mid = {n: statistics.median(v) for n, v in values.items()}
        best = (max if unit == "MB/s" else min)(mid.values())
        cell = lambda n: "" if n not in mid else ("**{}**" if mid[n] == best else "{}").format(f"{mid[n]:.0f} {unit}") + f" ({min(values[n]):.0f}–{max(values[n]):.0f})"
        out.append(f"| {label} | " + " | ".join(map(cell, names)) + " |")
    return "\n".join(out + [""])


def about(a):
    """Everything that one has to know to compare results."""
    run = lambda *c: subprocess.run(c, capture_output=True, text=True).stdout.strip()
    first = lambda s: s.splitlines()[0] if s else "?"
    power = [read(f"/sys/class/power_supply/{d}/online").strip() == b"1" for d in os.listdir("/sys/class/power_supply") if os.path.exists(f"/sys/class/power_supply/{d}/online")]
    cpu = re.search(r"model name\s*: (.*)", read("/proc/cpuinfo").decode())
    return {
        "date": time.strftime("%Y-%m-%d %H:%M"), "commit": run("git", "-C", ROOT, "describe", "--always", "--dirty"),
        "ruttys": {n: first(run(p, "--version")) for n, p in a.ruttys.items()},
        "others": {"Alacritty": first(run("alacritty", "--version")), "Ghostty": first(run("ghostty", "--version")), "Zellij": ZELLIJ},
        "processor": cpu[1] if cpu else "?", "kernel": platform.release(), "plugged in": not power or any(power),
        "load": round(os.getloadavg()[0], 2), "fast cores": a.fast, "window": f"{COLS}x{LINES} at {HZ} Hz",
    }


def main():
    p = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    p.add_argument("--panes", default="1,2,4", help="which tables (1,2,4)")
    p.add_argument("--rounds", type=int, default=5, help="of speed and start-up; memory takes 3")
    p.add_argument("--quick", action="store_true", help="one round of everything")
    p.add_argument("--only", help="only these terminals, with semicolons")
    p.add_argument("--also", action="append", default=[], metavar="NAME=PATH", help="another build of rutty")
    p.add_argument("--fixed", action="store_true", help="rutty also with a fixed buffer of 10,000 lines, which is not compressed")
    p.add_argument("--fast", default="2,3", help="two fast cores (2,3: for a Ryzen AI 9 HX 370)")
    p.add_argument("--spare", default="8-11", help="cores for the screen meanwhile")
    a = p.parse_args()
    a.ruttys = {"rutty": os.path.abspath(os.environ.get("RUTTY", ROOT + "/target/release/rutty"))}
    if a.fixed:
        a.ruttys[FIXED] = a.ruttys["rutty"]
    a.ruttys.update(x.split("=", 1) for x in a.also)
    for c in ("mutter", "alacritty", "ghostty", "systemd-run", *a.ruttys.values()):
        if not shutil.which(c):
            sys.exit(f"needs {c}")
    os.makedirs(OUT, exist_ok=True)
    a.texts = OUT + "/texts"
    if not os.path.exists(a.texts + "/color.txt"):
        os.makedirs(a.texts + ".new", exist_ok=True)
        subprocess.run([sys.executable, "-I", ROOT + "/term/compare/gen.py", a.texts + ".new"], check=True)
        os.rename(a.texts + ".new", a.texts)
    zellij()
    info = about(a)
    print(json.dumps(info, indent=1))
    if not info["plugged in"]:
        print("WARNING: on battery, which is slower and less steady")
    if info["load"] > 2:
        print("WARNING: the computer is busy with something else")
    rounds, memories = (1, 1) if a.quick else (a.rounds, 3)
    results, text = {}, ""
    path = f"{OUT}/{time.strftime('%Y%m%d-%H%M%S')}"
    for panes in map(int, a.panes.split(",")):
        names = [*a.ruttys, "Ghostty"]
        names.insert(len(a.ruttys), "Alacritty" if panes == 1 else "Alacritty + Zellij")
        names = [n for n in names if not a.only or n in a.only.split(";")]
        got = {n: {} for n in names}
        sizes = {}
        with Screen(HZ) as s:
            b = Bench(s, a)
            # Mixed in every round, so that whatever changes meanwhile hits all of them.
            todo = [[(n, k) for n in names for k in ("free", "same", *(["appears"] if panes == 1 else []), *(["memory"] if r < memories else []))] for r in range(rounds)]
            try:
                for name, kind in (x for r in todo for x in random.sample(r, len(r))):
                    if kind == "memory":
                        new = b.memories(name, panes)
                    elif kind == "appears":
                        new = {"appears": b.appears(name)}
                    else:
                        new = {f"{t}, {kind}": v for t, v in b.speed(name, panes, kind == "same").items()}
                        sizes[name] = b.sizes
                    for k, v in new.items():
                        got[name].setdefault(k, []).append(round(v, 1))
                    print(f"{panes} {name}: " + ", ".join(f"{k} {v:.0f}" for k, v in new.items()), file=sys.stderr, flush=True)
            finally:
                if b.n:
                    b.end()
        results[panes] = {"sizes": sizes, "results": got}
        text += "\n" + table(panes, names, got) + "\nPanes: " + "; ".join(f"{n} {z}" for n, z in sizes.items()) + "\n"
        with open(path + ".json", "w") as f:
            json.dump({**info, "rounds": rounds, "panes": results}, f, indent=1)
        with open(path + ".md", "w") as f:
            f.write(f"rutty {info['commit']}, {info['date']}. Medians of {rounds} rounds ({memories} for memory), with the lowest and highest.\n{text}")
    print(read(path + ".md").decode())
    print("saved as", path + ".md and .json")


if __name__ == "__main__":
    main()
