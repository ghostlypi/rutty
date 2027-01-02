#!/usr/bin/python3
"""Tests of rutty as a whole: a real window on a hidden screen, with real keys and exact pixels.

    run.py               how it behaves; several at a time
    run.py --measure     speed, memory, start and idling; one at a time, on an otherwise idle computer
    run.py NAME...       only these

RUTTY=path tests another build. --measure keeps the best results of this computer in
target/ci/best.json and fails when one gets 15 % worse; the limits on memory and idling are fixed."""
import concurrent.futures, json, os, shutil, subprocess, sys, time, traceback, zlib, base64

sys.dont_write_bytecode = True
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from screen import *

behaves, measures = [], []
BACK = (24, 24, 24)  # the default background
# Every line has its number as its colour, so that a picture says what is where.
NUMBERED = "import sys,time\nfor i in range(%d): sys.stdout.write(f'\\x1b[48;2;{i>>8};{i&255};77m\\x1b[K\\x1b[m\\r\\n')\nsys.stdout.flush(); time.sleep(60)"
# Writes the keys it gets to a file.
KEYLOG = "import sys,os,tty\ntty.setraw(0); os.write(1,%r)\nf=open(%r,'wb',0)\nwhile 1: f.write(os.read(0,999))"


class Skip(Exception):
    pass


def test(f):
    behaves.append(f)
    return f


def measure(f):
    measures.append(f)
    return f


def python(code):
    return ["-e", "python3", "-I", "-c", code]


def settled(path):
    """The program has written its file, and the window has the keyboard and is where it stays."""
    until(lambda: os.path.exists(path), 5, "the program")
    time.sleep(0.7)


def number(picture, line):
    r, g, b = picture.cell(line, 50)
    return r << 8 | g if b == 77 else None


def same(got, want, what=""):
    assert got == want, f"{what}: got {got!r}, want {want!r}"


# A shell that shows which one it is: the first pane has colour 1, the next one 2, and so on. It writes down its
# keys, its size and its process, and says when it is asked to.
PANE = """#!/usr/bin/python3 -I
import os, sys, tty, signal, fcntl
d = %r
for n in range(1, 99):
    try: os.close(os.open(f"{d}/pane{n}", os.O_CREAT | os.O_EXCL)); break
    except FileExistsError: pass
def paint(*_):
    w, h = os.get_terminal_size(0)
    open(f"{d}/size{n}", "w").write(f"{w}x{h}")
    os.write(1, b"\\x1b[?25l\\x1b[48;2;%%d;0;99m\\x1b[2J" %% n)
open(f"{d}/pid{n}", "w").write(str(os.getpid()))
tty.setraw(0); signal.signal(signal.SIGWINCH, paint); paint()
f = open(f"{d}/keys{n}", "wb", 0)
while True:
    k = os.read(0, 999)
    if k == b"q" or not k: break
    f.write(k)
"""


class Panes:
    """A screen whose shells are like that, and what one wants to know of them."""
    def __init__(self, s):
        self.s = s
        s.env["SHELL"] = s.write("pane.sh", PANE % s.dir)
        os.chmod(s.env["SHELL"], 0o755)

    def keys(self, n):
        time.sleep(0.15)
        return read(self.s.path(f"keys{n}"))

    def size(self, n):
        time.sleep(0.3)
        return read(self.s.path(f"size{n}")).decode()

    def alive(self, n):
        pid = read(self.s.path(f"pid{n}"))
        return bool(pid) and read(f"/proc/{pid.decode()}/stat").rpartition(b") ")[2][:1] not in (b"", b"Z")

    def wait(self, n):
        until(lambda: read(self.s.path(f"size{n}")), 5, f"pane {n}")
        time.sleep(0.15)


def aim(s):
    """Where a cell of the first window is on the screen, as a function of column and line."""
    log = s.path("aim")
    p = s.rutty(*python(KEYLOG % (b"\x1b[?1003h\x1b[?1006h\x1b[14t", log)))
    settled(log)
    until(lambda: b"t" in read(log), 3, "its size")
    h, w = map(int, re.search(rb"\[4;(\d+);(\d+)t", read(log)).groups())
    cw, ch = w // 100, h // 30

    def edge(move, which, size):
        last = None
        for d in range(size + 2):
            s.move(*move(d))
            time.sleep(0.03)
            at = int(read(log).decode().rpartition("\x1b[<")[2].rstrip("Mm").split(";")[which])
            if last is not None and at != last:
                return d, at - 1
            last = at
        raise AssertionError("the mouse does not get there")
    (x, col), (y, line) = edge(lambda d: (900 + d, 600), 1, cw), edge(lambda d: (900, 600 + d), 2, ch)
    p.kill(), p.wait()
    time.sleep(0.2)
    return lambda c, l: (900 + x + (c - col) * cw, 600 + y + (l - line) * ch)


def panes(picture, *cells):
    """Which pane is at these lines and columns. 0: none of them."""
    at = [picture.cell(l, c) for l, c in cells]
    return [c[0] if c[1:] == (0, 99) else 0 for c in at]


# Drawing.


@test
def colors_are_exact(s):
    cells = [(l, c, (l * 8, c * 2, (l * c) % 256)) for l in range(30) for c in range(100)]
    text = "\x1b[?25l" + "".join(f"\x1b[{l + 1};{c + 1}H\x1b[48;2;{r};{g};{b}m " for l, c, (r, g, b) in cells)
    p = s.picture("-e", "sh", "-c", f"cat {s.write('t', text)}; sleep 60")
    for l, c, want in cells:
        for x, y in ((0, 0), (p.cw - 1, p.ch - 1)):
            same(p.at(c * p.cw + x, l * p.ch + y), want, f"line {l} column {c}")


@test
def text_and_styles(s):
    text = "\x1b[?25lA A\x1b[1mA\x1b[m\x1b[3mA\x1b[m\x1b[4mA\x1b[m\x1b[7mA\x1b[m\x1b[8mA\x1b[m\r\n漢\r\ne\u0301e"
    p = s.picture("-e", "sh", "-c", f"cat {s.write('t', text)}; sleep 60")
    a, blank, *styled = [p.pixels(0, c) for c in range(8)]
    same(styled[0], a, "the same letter again")
    assert not p.blank(0, 0) and p.blank(0, 1), "a letter shows and a space does not"
    same(len({a, *styled[1:5]}), 5, "different looks of plain, bold, italic, underlined and inverse")
    same(styled[5], blank, "hidden text")
    assert not p.blank(1, 0) and not p.blank(1, 1) and p.blank(1, 2), "a wide character takes two cells"
    assert p.pixels(2, 0) != p.pixels(2, 1), "an accent of its own is drawn"


@test
def software_drawing_matches(s):
    """Without a graphics card, which is also how this runs on JitHub."""
    driver = next((f"/usr/share/vulkan/icd.d/{f}" for f in os.listdir("/usr/share/vulkan/icd.d") if f.startswith("lvp_icd")), None)
    if not driver:
        raise Skip("no lavapipe")
    text = "\x1b[?25l" + "".join(f"\x1b[3{i % 8};4{(i + 3) % 8}mword {i} \x1b[m漢 " for i in range(150))
    cmd = ["-e", "sh", "-c", f"cat {s.write('t', text)}; sleep 60"]
    a, b = s.picture(*cmd), s.picture(*cmd, env={"VK_DRIVER_FILES": driver}, after=4000)
    worst = max(abs(x - y) for x, y in zip(a.b, b.b))
    assert worst <= 2, f"a color differs by {worst}"


@test
def vulkan_is_used_correctly(s):
    if not any("khronos_validation" in f for d in ("/usr/share", "/etc") if os.path.isdir(d + "/vulkan/explicit_layer.d") for f in os.listdir(d + "/vulkan/explicit_layer.d")):
        raise Skip("no vulkan-validation-layers")
    loaded = []
    p = s.rutty("-e", "sh", "-c", f"seq 9999; cat {s.write('i', image(90, 40, (9, 99, 199)))}; sleep 60", env={"VK_INSTANCE_LAYERS": "VK_LAYER_KHRONOS_validation"})
    time.sleep(1.5)
    loaded = "khronos_validation" in open(f"/proc/{p.pid}/maps").read()
    s.drag((1411, 901), (1300, 800), (1500, 1000))  # resizing makes new buffers
    s.key(SHIFT, "PageUp")
    time.sleep(0.5)
    p.terminate()
    p.wait(5)
    log = read(s.path("rutty.log")).decode()
    assert loaded, "the validation layer was not loaded"
    assert "Validation" not in log and "VUID" not in log, log[:1500]


@test
def joined_emoji_are_one_picture(s):
    text = "\x1b[?25l👨\u200d👩\u200d👧|\r\n👨|\r\n🇮🇳|\r\n1\ufe0f\u20e3|\r\n\x1b[?2027l👨\u200d👩\u200d👧|"
    p = s.picture("-e", "sh", "-c", f"cat {s.write('t', text)}; sleep 60")
    bar = p.pixels(0, 2)
    same([p.pixels(l, 2) == bar for l in range(1, 4)], [True] * 3, "each takes two cells, with the bar after it")
    same(p.pixels(4, 6), bar, "and six when a program turns joining off")
    assert not p.blank(0, 0, 2) and p.pixels(0, 0, 2) != p.pixels(1, 0, 2), "a family is not a man"


# Scrolling and history.


@test
def scrolls_back_and_forth(s):
    up = lambda: s.key(SHIFT, "Home")
    same(number(s.picture(*python(NUMBERED % 500), do=up), 0), 0, "first line of history")

    def back():
        up()
        s.key(SHIFT, "PageDown")
        s.key(SHIFT, "End")

    same(number(s.picture(*python(NUMBERED % 500), do=back), 0), 471, "first line after coming back")


@test
def history_has_its_limit(s):
    p = s.picture(*python(NUMBERED % 5000), config="[scrolling]\nhistory = 1000\ncommands = 0", do=lambda: s.key(SHIFT, "Home"))
    same(number(p, 0), 5000 - 29 - 1000, "oldest line")


# A shell that types for itself would not do: what counts is Enter while the shell is waiting.
SHELL = """[scrolling]\nhistory = 1000\n[terminal.shell]\nprogram = "bash"\nargs = ["--norc", "--noprofile"]"""


def run_at_shell(s, *commands):
    for c in commands:
        s.type(c + "\n")
        time.sleep(0.6)


@test
def long_commands_are_kept_whole(s):
    s.write("n", NUMBERED.replace("time.sleep(60)", "") % 5000)

    def oldest(*more):
        def do():
            run_at_shell(s, "python3 n", *more)
            s.key(SHIFT, "Home")
            s.key(SHIFT, "PageDown")

        return number(s.picture("--working-directory", s.dir, config=SHELL, after=3000 + 700 * len(more), do=do), 0)

    assert oldest() in range(25, 31), "the start of a long command is gone"
    assert oldest("echo b", "echo c", "echo d", "echo e") in range(25, 31), "the fifth last command is not whole"
    got = oldest("echo b", "seq 40", "seq 40", "seq 40", "seq 40", "seq 40")
    assert got and 4000 < got < 4500, f"an old command is still whole, or too little is left: {got}"


@test
def resizing_keeps_text(s):
    log = s.path("sizes")
    code = f"""import os,signal,sys,time
def size(*_): open({log!r},'a').write('%d %d\\n' % (os.get_terminal_size()[1], os.get_terminal_size()[0]))
signal.signal(signal.SIGWINCH, size); size()
sys.stdout.write('\\x1b[48;2;1;2;3m' + ' ' * 150 + '\\x1b[m\\r\\n'); sys.stdout.flush()
while 1: time.sleep(1)"""

    def narrower():
        s.drag((1411, 916), (1300, 850), (1100, 700))
        time.sleep(0.3)
        s.key(SHIFT, "Home")  # the first of its lines went into the history

    p = s.picture(*python(code), after=3500, do=narrower)
    lines, cols = map(int, until(lambda: read(log).split(b"\n")[-2:-1], 2, "a size")[0].split())
    assert cols < 90 and lines < 28, f"told the program {lines}x{cols}"
    p.cw, p.ch = p.w // cols, p.h // lines
    colored = sum(p.cell(l, c) == (1, 2, 3) for l in range(lines) for c in range(cols))
    same(colored, 150, "cells of a wrapped line")


# Input.


@test
def keys_arrive(s):
    log = s.path("keys")
    s.rutty(*python(KEYLOG % (b"", log)), config='[[keyboard.bindings]]\nkey = "Return"\nmods = "Shift"\nchars = "\\u001b\\r"')
    settled(log)
    s.type("hello World")
    s.key(CTRL, "c")
    s.key("Up")
    s.key(ALT, "x")
    s.key(SHIFT, "Return")
    want = b"hello World\x03\x1b[A\x1bx\x1b\r"
    until(lambda: len(read(log)) >= len(want), 3, f"keys, got {read(log)!r}")
    same(read(log), want, "keys")


@test
def newer_keyboard_protocol(s):
    log = s.path("keys")
    s.rutty(*python(KEYLOG % (b"\x1b[>1u", log)))
    settled(log)
    s.key(CTRL, "i")
    s.key("Tab")
    s.key("Escape")
    want = b"\x1b[105;5u\t\x1b[27u"
    until(lambda: len(read(log)) >= len(want), 3, f"keys, got {read(log)!r}")
    same(read(log), want, "Ctrl+I, Tab and Escape told apart")


@test
def mouse_reaches_programs(s):
    log = s.path("keys")
    s.rutty(*python(KEYLOG % (b"\x1b[?1000h\x1b[?1006h", log)))
    settled(log)
    s.drag((900, 600), (900, 600))
    until(lambda: b"m" in read(log), 3, "a click")
    press, release = read(log).decode().split("\x1b[<")[1:]
    b, col, line = press[:-1].split(";")
    same((b, press[-1], release[-1]), ("0", "M", "m"), "press and release")
    assert 40 <= int(col) <= 47 and 10 <= int(line) <= 18, f"at {line}, {col}"


@test
def copies_and_pastes(s):
    log = s.path("keys")
    s.rutty(*python(KEYLOG % ("\r\n".join(["one two 漢字 three"] * 40).encode() + b"\x1b[?2004h", log)))
    settled(log)
    s.drag((560, 600), (700, 600), (1300, 600))  # not from the edge, which resizes
    s.key(CTRL, SHIFT, "c")
    time.sleep(0.3)
    s.key(CTRL, SHIFT, "v")
    until(lambda: b"\x1b[201~" in read(log), 3, f"the pasted text, got {read(log)!r}")
    got = read(log).decode()
    text = got.split("\x1b[200~")[1].split("\x1b[201~")[0]
    same(text, "o 漢字 three", "pasted")


ASKER = """
import os, sys, time, tty
tty.setraw(0)
print("\\x1b[?25lsecret words", end="", flush=True)
out = open({log!r}, "wb", 0)
out.write(b"up;")
while True:
    b = os.read(0, 4096)
    out.write(b)
    if b == b"w":
        os.write(1, b"\\x1b]52;c;5ryi5a2X\\x07")
    if b == b"q":
        os.write(1, b"\\x1b]52;c;?\\x07" + b"\\x1b[5n")
"""


@test
def programs_may_read_the_clipboard(s):
    for allowed in True, False:
        log = s.path("keys" + str(allowed))
        p = s.rutty(*python(ASKER.format(log=log)), config="" if allowed else "[terminal]\nclipboard_read = false")
        settled(log)
        s.key("w")
        time.sleep(0.4)
        s.key("q")
        until(lambda: b"\x1b[0n" in read(log), 3, "an answer to the other question")
        time.sleep(0.5)
        answer = b"\x1b]52;c;5ryi5a2X\x07" in read(log)
        same(answer, allowed, f"whether it was told, being allowed: {allowed}, got {read(log)!r}")
        p.terminate()
        p.wait(5)


# What only rutty has.


def image(w, h, color, more=""):
    data = base64.b64encode(zlib.compress(bytes(color) * (w * h))).decode()
    return f"\x1b_Ga=T,f=24,o=z,q=2,s={w},v={h}{more};{data}\x1b\\"


@test
def pictures_in_text(s):
    text = "\x1b[?25labove\r\n" + image(90, 40, (200, 90, 40)) + "\r\n" + image(10, 10, (1, 2, 250), ",c=20,r=3") + "\r\nbelow"
    p = s.picture("-e", "sh", "-c", f"cat {s.write('t', text)}; sleep 60")
    for x, y in ((0, 20), (89, 20), (0, 59), (89, 59)):
        same(p.at(x, y), (200, 90, 40), f"the picture at {x}, {y}")
    same(p.at(90, 30), BACK, "right of it")
    same((p.at(1, 61), p.at(20 * p.cw - 2, 60 + 3 * p.ch - 2)), ((1, 2, 250),) * 2, "one stretched over 20 by 3 cells")
    assert not p.blank(6, 0), "text below"


@test
def pictures_scroll_with_text(s):
    text = image(90, 40, (200, 90, 40)) + "\r\n" + "x\r\n" * 200
    p = s.picture("-e", "sh", "-c", f"cat {s.write('t', text)}; sleep 60", do=lambda: s.key(SHIFT, "Home"))
    same((p.at(5, 5), p.at(80, 35)), ((200, 90, 40),) * 2, "the picture in the history")


FLOOD = "import sys,time\nn=0; f=open(%r,'w')\nwhile 1:\n    sys.stdout.write(''.join(f'line {i}\\n' for i in range(n,n+200))); n+=200; f.seek(0); f.write(f'{n} '); f.flush()"


JOINING = "[font]\nsize = 12\nligatures = %s\n[font.normal]\nfamily = \"Fira Code\"\n"


def joining_font(s):
    os.makedirs(s.path("data/fonts"), exist_ok=True)
    shutil.copy(ROOT + "/tests/fonts/FiraCode-ASCII.ttf", s.path("data/fonts"))


@test
def ligatures(s):
    joining_font(s)
    show = lambda text, on="true": s.picture("-e", "sh", "-c", f"cat {s.write('t', text)}; sleep 60", config=JOINING % on)
    text = "\x1b[?25l=> = >\r\n=> = >"
    p, off = show(text), show(text, "false")
    assert p.pixels(0, 0, 2) != off.pixels(0, 0, 2), "an arrow"
    assert p.pixels(0, 3, 3) == off.pixels(0, 3, 3), "but not from what stands alone"
    assert off.pixels(0, 0) == off.pixels(0, 3), "without ligatures it is just the character"
    # The cursor (a block, at the = of the first line) shows what is really there.
    c = show("=> = >\r\n=> = >\x1b[H")
    assert c.pixels(0, 1) == off.pixels(0, 1), "beside the cursor is a plain >"
    assert c.pixels(1, 0, 2) == p.pixels(1, 0, 2), "the arrow below stays one"


@test
def sixel_images(s):
    # 40 by 60 pixels: red above, blue below. Then text in its middle, and spaces over its last row.
    six = "\x1bP0;1q\"1;1;40;60#1;2;80;0;0#2;2;0;0;80" + "#1!40~-" * 5 + "#2!40~-" * 4 + "#2!40~\x1b\\"
    p = s.picture("-e", "sh", "-c", f"cat {s.write('t', chr(27) + '[?25l' + six)}; sleep 60", config="[font]\nsize = 12")
    same([p.at(0, 0), p.at(39, 29), p.at(0, 30), p.at(39, 59)], [(204, 0, 0)] * 2 + [(0, 0, 204)] * 2, "the picture")
    same(p.at(40, 10), p.at(200, 10), "beside it")
    w, h = p.cw, p.ch
    p = s.picture("-e", "sh", "-c", f"cat {s.write('t', chr(27) + '[?25l' + six + chr(27) + '[1;2HX' + chr(27) + '[2;1H      ')}; sleep 60", config="[font]\nsize = 12")
    same([p.at(w // 2, 2), p.at(2 * w + 2, 2)], [(204, 0, 0)] * 2, "on both sides of the X")
    assert any(p.at(x, y) == (216, 216, 216) for x in range(w, 2 * w) for y in range(h)), "the X is in front"
    assert not any(p.at(x, y)[0] == 204 for x in range(w, 2 * w) for y in range(h)), "and nothing red is with it"
    same([p.at(w // 2, h + 2), p.at(20, 2 * h - 2)], [(24, 24, 24)] * 2, "erased by spaces")
    same(p.at(5, 2 * h + 2), (0, 0, 204), "and what is below stays")


@test
def a_sixel_video_is_drawn(s):
    # Faster than any screen. Each frame is a lot to decode and almost nothing in text.
    code = """
import sys, time
o = sys.stdout.buffer
frames = [b'\\x1b[H\\x1bP0;1q"1;1;600;300#1;2;%d;50;20' % (i * 9) + (b"#1" + b"~}" * 300 + b"-") * 50 + b"\\x1b\\\\" for i in range(10)]
end = time.time() + 3
while time.time() < end:
    for f in frames: o.write(f)
"""
    p = s.rutty("--stats", *python(code))
    p.wait(15)
    drawn = number_after(open(s.path("rutty.log")).read(), "rutty: ", " frames")
    assert drawn > 60, f"only {drawn} frames in 3 seconds"


def number_after(text, before, after):
    return int(re.search(re.escape(before) + r"(\d+)" + re.escape(after), text)[1])


def lines(path):
    return int(read(path).split()[0])


@test
def log_mode_waits_for_the_reader(s):
    n = s.path("n")
    s.rutty("--output", "log", *python(FLOOD % n), config="[scrolling]\nhistory = 5000")
    settled(n)
    s.key(SHIFT, "PageUp")
    time.sleep(1)
    a = lines(n)
    time.sleep(1)
    same(lines(n), a, "lines printed while scrolled back with a full history")
    s.key(SHIFT, "End")
    time.sleep(0.5)
    assert lines(n) > a, "it goes on at the end"


@test
def live_mode_does_not_wait(s):
    n = s.path("n")
    s.rutty("--output", "live", *python(FLOOD % n), config="[scrolling]\nhistory = 5000")
    settled(n)
    s.key(SHIFT, "PageUp")
    time.sleep(0.5)
    a = lines(n)
    time.sleep(0.5)
    assert lines(n) > a, "the program goes on"


@test
def jump_mode_skips_frames(s):
    big = s.write("big", "".join(f"some line of text {i}\n" for i in range(4_000_000)))
    drawn = {}
    for mode in ("live", "jump"):
        s.rutty("--output", mode, "-e", "sh", "-c", f"cat {big}; sleep .3", debug=True).wait(20)
        drawn[mode] = frames(s.path("rutty.log"))
    assert drawn["jump"] * 2 < drawn["live"], f"frames drawn: {drawn}"


@test
def auto_mode_makes_way_for_others(s):
    """A build's output, with programs waiting for a processor and then not: how often it is drawn, and that
    who types does not wait."""
    code = f"""import sys,time
for i in range(1000): print('line',i,flush=True); time.sleep(.002)
print('END',flush=True); time.sleep(1); open({s.path('done')!r},'w'); input(); open({s.path('typed')!r},'w'); time.sleep(60)"""
    drawn = {}
    for mode, busy in (("auto", False), ("live", True), ("auto", True)):
        s.busy = busy
        s.rutty("--output", mode, *python(code), debug=True)
        until(lambda: frames(s.path("rutty.log")), 5, "a frame")
        before = frames(s.path("rutty.log"))
        until(lambda: os.path.exists(s.path("done")), 20, "the end of the output")
        drawn[mode, busy] = frames(s.path("rutty.log")) - before
        before = frames(s.path("rutty.log"))
        s.key("x")
        time.sleep(0.15)
        assert frames(s.path("rutty.log")) > before, "a key shows at once"
        s.key("Return")
        until(lambda: os.path.exists(s.path("typed")), 5, "the key")
        os.remove(s.path("done"))
        os.remove(s.path("typed"))
        s.children.pop().kill()
    # Two and a half seconds of it, and the first quarter second in which rutty has yet to notice.
    slow = drawn.pop(("auto", True))
    assert slow <= 60 and min(drawn.values()) > 90, f"frames drawn: {slow}, otherwise {drawn}"


@test
def a_tire_rolls_while_output_is_held_back(s):
    text = ["-e", "sh", "-c", "i=0; while [ $i -lt 200 ]; do echo line $i; i=$((i+1)); sleep .01; done; printf '\\033[?25l'; sleep 60"]
    s.busy = True
    rolling, later, end = (s.picture(*text, after=t) for t in (1500, 1800, 3800))
    off = s.picture(*text, after=1500, config='[output]\ntire = "off"')
    s.busy = False
    usual = s.picture(*text, after=3800)
    corner = lambda p: b"".join(p.pixels(r, 86, 14) for r in range(3))
    red = lambda p: corner(p).count(bytes((0xC0, 0x5F, 0x52)))
    assert red(rolling) > 50 and red(later) > 50 and corner(rolling) != corner(later), f"a tire: {red(rolling)}, {red(later)}"
    same((red(off), red(end)), (0, 0), "no tire")
    same(end.b, usual.b, "the picture at the end")


@test
def jumps_between_errors_while_output_goes_on(s):
    """To the last one, then the one before: the text stays there although more comes all the time."""
    code = """import time
for i in range(9999): print('src/a.c:%d:1: error: no' % i if i in (50, 90) else 'line %d' % i, flush=True); time.sleep(.005)"""
    back = (0x18, 0x18, 0x18)

    def show(after, *keys):
        p = s.picture("--output", "auto", *python(code), after=after, do=lambda: [s.key(CTRL, SHIFT, k) for k in keys])
        return p, [p.cell(r, 60) for r in range(30)]
    (one, rows), (later, _), (two, rows2) = show(2200, "Up"), show(3400, "Up"), show(2200, "Up", "Up")
    same(one.b == later.b, True, "the same picture a second later")
    same([r for r in range(30) if rows[r] != back], [10], f"the error, in its own color {rows[10]}")
    same([r for r in range(30) if rows2[r] != back], [10], "the one before")
    assert one.pixels(10, 8, 2) != two.pixels(10, 8, 2), "another line"
    assert one.pixels(0, 90, 10) != two.pixels(0, 90, 10) and not one.blank(0, 90, 10), "which one it is"
    # With the mouse: on the left arrow twice.
    log = s.path("keys")
    s.rutty(*python(KEYLOG % (b"\x1b[?1000h\x1b[?1006h", log)))
    settled(log)
    s.drag((900, 600), (900, 600))
    until(lambda: b"m" in read(log), 3, "a click")
    col, line = map(int, read(log).decode().split("M")[0].split(";")[1:])
    s.children.pop().kill()
    left = (900 + (92 - col) * one.cw, 600 - (line - 1) * one.ch)
    p = s.picture(*python(code), after=2200, do=lambda: [s.drag(left, left) for _ in range(2)])
    same(p.b == two.b, True, "the same as with keys")
    off = s.picture(*python(code), after=2200, do=lambda: s.key(CTRL, SHIFT, "Up"), config="[errors]\nhighlight = false\narrows = false")
    same((off.cell(10, 60), off.blank(0, 90, 10)), (back, True), "only the jump")
    same(off.pixels(10, 0, 4) == off.pixels(9, 0, 4), False, "the error is there all the same")


@test
def jumps_between_commands(s):
    """As a shell marks them. The second one failed, which makes its first line an error."""
    code = r"""import time
for i, status in enumerate((0, 3, 0)):
    print('\x1b]133;A\a$ \x1b]133;B\acommand %d\n\x1b]133;C\a' % i + 'text\n' * 50 + '\x1b]133;D;%d\a' % status, end='')
time.sleep(9)"""
    back = (0x18, 0x18, 0x18)

    def show(*keys):
        return s.picture(*python(code), after=1700, do=lambda: [s.key(CTRL, SHIFT, k) for k in keys])
    last, failed, again, error = show("PageUp"), show("PageUp", "PageUp"), show("PageUp", "PageUp", "PageUp", "PageDown"), show("Up")
    same([p.cell(0, 40) == back for p in (last, failed)], [True, False], "only the one that failed is red")
    assert last.pixels(0, 0, 11) != last.pixels(1, 0, 11), "the command is at the top"
    same(failed.b == again.b, True, "there and back")
    same([r for r in range(30) if error.cell(r, 40) != back], [10], "an error to go to")
    assert not error.blank(0, 90, 10), "and it is counted"


@test
def a_shell_that_fails_says_so(s):
    p = s.rutty(config='[terminal.shell]\nprogram = "/bin/false"')
    time.sleep(1.5)
    assert p.poll() is None, "the window stays"
    s.key("x")
    until(lambda: p.poll() is not None, 3, "the window to close after a key")


@test
def closes_with_its_program(s):
    p = s.rutty("-e", "sh", "-c", "sleep .2; exit 0")
    same(p.wait(5), 0, "exit status")


@test
def odd_settings_do_not_stop_it(s):
    p = s.picture("-e", "sh", "-c", "printf '\\033[48;2;5;6;7m\\033[2J'; sleep 60", config='gpu = "best"\n[font]\nsize = "big"\n[scrolling]\nhistory = -4\ncompact = true\n[output]\nmode = 3')
    same(p.cell(29, 99), (5, 6, 7), "it draws")


@measure
def nothing_is_drawn_when_idle(s):
    p = s.rutty("-e", "sleep", "60", debug=True)
    time.sleep(2.5)
    a, b = frames(s.path("rutty.log")), ticks(p)
    time.sleep(3)
    same((frames(s.path("rutty.log")) - a, ticks(p) - b), (0, 0), "frames and processor time in 3 s")


def floods(s):
    """50 MB each of plain and colored text."""
    d = ROOT + "/target/ci/speed"
    if not os.path.exists(d + "/color.txt"):
        os.makedirs(d, exist_ok=True)
        subprocess.run(["python3", "-I", ROOT + "/term/compare/gen.py", d], check=True, stdout=subprocess.DEVNULL)
    return [d + "/plain.txt", d + "/color.txt"]


@measure
def memory_limits(s):
    """Idle: rutty's own memory. Its share of the graphics libraries is 12 to 20 MB more, depending on
    how many other programs use them. In a flood: everything, 64 MB by the project's own rule, when
    only a number of lines is kept. All 300 MB of a command that is kept whole may take 256."""
    r = {}
    # The very first start on a computer keeps 6 MB more: the driver is compiling its shaders.
    s.rutty("-e", "sleep", "1").wait(10)
    for history, commands, limit in ((10_000, 0, 64), (100_000, 0, 95), (10_000, 5, 256)):
        cat = " ".join(floods(s) * 3)
        p = s.rutty("-e", "sh", "-c", f"sleep 1.5; cat {cat}; echo > {s.path('done')}; sleep 60", config=f"[scrolling]\nhistory = {history}\ncommands = {commands}")
        time.sleep(1.2)
        idle, total, peak = own(p), pss(p), 0
        while not os.path.exists(s.path("done")):
            peak = max(peak, pss(p))
            time.sleep(0.05)
        peak = max(peak, pss(p))
        p.terminate()
        p.wait()
        os.remove(s.path("done"))
        assert idle <= 14, f"{idle:.1f} MB idle"
        assert peak <= limit, f"{peak:.1f} MB at most with {history} lines and {commands} commands, and {limit} allowed"
        # Without the libraries, so that it compares with other days.
        r["at most, a whole command" if commands else f"at most, {history} lines"] = peak - total + idle
    return "MB", False, {"idle": idle, **r}


@measure
def start(s):
    """From running rutty to the first frame."""

    def one():
        t = time.time()
        p = s.rutty("-e", "sleep", "60", debug=True)
        log = s.path("rutty.log")
        while b".attach(" not in read(log) and time.time() - t < 5:
            time.sleep(0.0005)
        t = time.time() - t
        p.terminate()
        p.wait()
        return t * 1000

    one()
    return "ms", False, {"first frame": median(one() for _ in range(9))}


@measure
def speed(s):
    """As `cat` is in a shell. And "raw": the file has the line endings already and the system passes it on
    as it is, which takes it less time than rutty."""
    r = {}
    for f, mode in [(f, m) for f in floods(s) for m in ("cbreak", "raw")]:
        name = os.path.basename(f)[:-4] + (" text" if mode == "cbreak" else " raw")
        if mode == "raw":
            f = s.write("raw.txt", read(f).replace(b"\n", b"\r\n"))
        times = []
        for _ in range(5):
            code = f"""import subprocess,time,os,tty
tty.set{mode}(0); t=time.time(); subprocess.run(['cat',{f!r},{f!r},{f!r}]); os.write(1,b'\\x1b[c')
while not os.read(0,99).endswith(b'c'): pass
open({s.path('t')!r},'w').write(str(time.time()-t))"""
            s.rutty(*python(code)).wait(30)
            times.append(3 * os.path.getsize(f) / 1e6 / float(read(s.path("t"))))
        r[name] = median(times)
    return "MB/s", True, r


@measure
def video_keeps_up(s):
    if not shutil.which("ffmpeg") or "libopenh264" not in subprocess.run(["ffmpeg", "-v", "error", "-encoders"], capture_output=True, text=True).stdout:
        raise Skip("no ffmpeg")
    v = ROOT + "/target/ci/speed/uhd.mp4"
    if not os.path.exists(v):
        subprocess.run(["ffmpeg", "-v", "error", "-f", "lavfi", "-i", "testsrc2=s=3840x2160:r=60:d=4", "-c:v", "libopenh264", "-b:v", "40M", "-pix_fmt", "yuv420p", v], check=True)
    view = os.path.dirname(RUTTY) + "/rutty-view"
    s.rutty("-e", "sh", "-c", f"{view} -m --stats {v} > {s.path('v')} 2>&1", config="[window.dimensions]\ncolumns = 200\nlines = 50").wait(30)
    said = read(s.path("v")).decode()
    assert " 0 dropped" in said, said


# In place of the sound server: takes as long as real sound does and writes down what it gets.
PULSE = """#include <stdio.h>
#include <stdlib.h>
#include <unistd.h>
#include <time.h>
#include <stdint.h>
static FILE *f; static double end;
static double now(void) { struct timespec t; clock_gettime(CLOCK_MONOTONIC, &t); return t.tv_sec + t.tv_nsec / 1e9; }
void *pa_simple_new(char *a, char *b, int c, char *d, char *name, void *e, void *g, void *h, int *err) {
    if (getenv("HEARD_NOTHING")) return 0;
    FILE *n = fopen(getenv("HEARD_NAMES"), "a"); fprintf(n, "%s\\n", name); fclose(n);
    f = fopen(getenv("HEARD"), "ab"); end = now(); return f; }
int pa_simple_write(void *s, void *b, size_t n, int *e) {
    double t = now(); if (end < t) end = t; end += n / 192000.0; fwrite(b, 1, n, f); fflush(f);
    if (end - t > 0.1) usleep((end - t - 0.1) * 1e6); return 0; }
uint64_t pa_simple_get_latency(void *s, int *e) { double l = end - now(); return l > 0 ? l * 1e6 : 0; }
int pa_simple_flush(void *s, int *e) { end = 0; return 0; }
int pa_simple_drain(void *s, int *e) { double l = end - now(); if (l > 0) usleep(l * 1e6); return 0; }
void pa_simple_free(void *s) { fclose(f); }
"""


class Music:
    """Tones of some seconds, and what is heard of them."""
    def __init__(self, s, **tones):
        if not shutil.which("ffmpeg") or not shutil.which("cc"):
            raise Skip("no ffmpeg or C compiler")
        self.s = s
        os.mkdir(s.path("album")), os.mkdir(s.path("lib"))
        ff = lambda *a: subprocess.run(["ffmpeg", "-v", "error", "-y", *a], check=True)
        ff("-f", "lavfi", "-i", "color=c=0x20c040:s=200x200", "-frames:v", "1", s.path("album/cover.png"))
        for name, seconds in tones.items():
            tone = ["-f", "lavfi", "-i", f"sine=f=440:d={seconds}:r=48000"]
            ff(*tone, "-i", s.path("album/cover.png"), "-map", "0", "-map", "1", "-disposition:v", "attached_pic", "-c:v", "png",
               "-metadata", f"title=Song {name}", "-metadata", "artist=Somebody", s.path(f"album/{name}.flac"))
        subprocess.run(["cc", "-w", "-shared", "-fPIC", "-o", s.path("lib/libpulse-simple.so.0"), s.write("pulse.c", PULSE)], check=True)
        s.env.update(LD_LIBRARY_PATH=s.path("lib"), HEARD=s.path("heard"), HEARD_NAMES=s.path("names"))

    def command(self, *args):
        return ["-e", os.path.dirname(RUTTY) + "/rutty-view", *args]

    def heard(self):
        """Seconds, and how many of them were not silent."""
        b = read(self.s.path("heard"))
        loud = sum(any(b[i:i + 1920]) for i in range(0, len(b), 1920))
        return len(b) / 192000, loud / 100

    def names(self):
        return read(self.s.path("names")).decode().split("\n")[:-1]


@test
def music_plays_one_after_the_other(s):
    m = Music(s, a=1.5, z=1)
    p = s.rutty(*m.command(s.path("album")))
    p.wait(10)  # by itself, without stopping at the cover that lies there
    same(m.names(), ["Song a", "Song z"], "songs")
    total, loud = m.heard()
    assert abs(total - 2.5) < 0.05 and abs(loud - 2.5) < 0.1, (total, loud)


@test
def music_has_a_cover_and_keys(s):
    m, got = Music(s, a=300), {}

    def do():
        until(lambda: m.heard()[0] > 0.3, 5, "the sound")
        s.type(" "), time.sleep(0.3)
        got["paused"] = m.heard()[0]
        time.sleep(0.6)
        got["still"] = m.heard()[0]
        s.type(" "), time.sleep(0.4)
        got["on"] = m.heard()[0]
        s.type("m"), time.sleep(0.6)
        got["muted"] = m.heard()
        s.key("Right"), time.sleep(0.5)
        s.type("m"), s.key("Up"), time.sleep(0.5)

    p = s.picture(*m.command(s.path("album/a.flac")), after=6500, do=do)
    same(got["paused"], got["still"], "nothing while paused")
    assert got["on"] > got["still"] + 0.2, got
    assert got["muted"][0] - got["muted"][1] > 0.3, got
    same(len(m.names()), 3, "starts: one, and two for going elsewhere")
    same([p.at(p.w // 2, y)[1] > 150 for y in (p.h // 2 - 2 * p.ch,)], [True], "the cover")
    assert not p.blank(29, 1, 20), "the state"


@test
def music_without_a_sound_server_says_so(s):
    m = Music(s, a=5)
    s.env["HEARD_NOTHING"] = "1"
    s.rutty("-e", "sh", "-c", " ".join(m.command(s.path("album/a.flac"))[1:]) + f" 2> {s.path('said')}").wait(8)
    assert b"neither PipeWire nor PulseAudio" in read(s.path("said")), read(s.path("said"))


def check(f, hz):
    t = time.time()
    try:
        with Screen(hz) as s:
            r = f(s)
        return f.__name__, None, r, time.time() - t
    except Skip as e:
        return f.__name__, f"skipped: {e}", None, 0
    except Exception as e:
        where = [x for x in traceback.extract_tb(e.__traceback__) if x.filename.endswith("run.py")][-1]
        return f.__name__, f"{type(e).__name__} in line {where.lineno}: {e}", None, time.time() - t


def main():
    args = [a for a in sys.argv[1:] if a[0] != "-"]
    chosen = [f for f in behaves + measures if f.__name__ in args] if args else measures if "--measure" in sys.argv else behaves
    assert chosen and os.path.exists(RUTTY), f"no such test, or no {RUTTY}"
    best_file = ROOT + "/target/ci/best.json"
    best = json.loads(read(best_file) or "{}")
    failed = skipped = 0
    alone = any(f in measures for f in chosen)
    with concurrent.futures.ThreadPoolExecutor(1 if alone else max(1, min(6, len(os.sched_getaffinity(0)) // 2))) as pool:
        for name, wrong, r, took in pool.map(lambda f: check(f, 165 if f in measures else 60), chosen):
            if wrong and wrong.startswith("skipped"):
                print(f"-       {name}: {wrong}", flush=True)
                skipped += 1
                continue
            notes = []
            if r and not wrong:
                unit, more_is_better, values = r
                for k, v in values.items():
                    old = best.get(f"{name}: {k}")
                    notes.append(f"{k} {v:.1f} {unit}" + (f" (best {old:.1f})" if old else ""))
                    if old and (v < old / 1.15 if more_is_better else v > old * 1.15):
                        wrong = (wrong or "") + f"{k}: {v:.1f} {unit}, but it was {old:.1f} before\n"
                    if not old or (v > old if more_is_better else v < old):
                        best[f"{name}: {k}"] = v
            failed += bool(wrong)
            print(f"{'FAILED ' if wrong else 'ok     '} {name} ({took:.1f} s){': ' if notes else ''}{', '.join(notes)}", flush=True)
            if wrong:
                print("        " + wrong.strip().replace("\n", "\n        "), flush=True)
    if alone:
        os.makedirs(os.path.dirname(best_file), exist_ok=True)
        open(best_file, "w").write(json.dumps(best, indent=1))
    print(f"{len(chosen) - failed - skipped} of {len(chosen) - skipped} fine")
    sys.exit(failed > 0)

# Panes and tabs.


@test
def panes_split_by_key(s):
    t, got = Panes(s), {}

    def do():
        t.wait(1)
        s.key(CTRL, "p"), s.type("r"), t.wait(2)
        s.type("b")
        s.key(CTRL, "p"), s.type("d"), t.wait(3)
        s.type("c")
        s.key(ALT, "Left"), s.type("a")
        s.key(ALT, "Right"), s.key(ALT, "Up"), s.type("b")
        got.update({n: (t.keys(n), t.size(n)) for n in (1, 2, 3)})

    p = s.picture(after=5500, do=do)
    same(got, {1: (b"a", "50x30"), 2: (b"bb", "49x15"), 3: (b"c", "49x14")}, "keys and sizes")
    same(panes(p, (5, 10), (5, 50), (5, 70), (15, 70), (25, 70), (29, 99), (29, 49)), [1, 0, 2, 0, 3, 3, 1], "panes")
    assert not p.blank(5, 50) and not p.blank(15, 70), "lines between them"


@test
def panes_split_by_mouse(s):
    at = aim(s)
    t, got = Panes(s), {}

    def menu(x, y, line):
        s.click(*at(x, y), RIGHT)
        s.click(*at(x + 3, int(y) + 1.5 + line))

    def do():
        t.wait(1)
        menu(10.5, 2.5, 2), t.wait(2)  # Paste, a line, Split right
        s.drag(at(50.5, 5), at(40, 5), at(30.5, 5))
        s.click(*at(10, 9)), s.type("a")
        s.click(*at(60, 9)), s.type("b")
        got.update({n: (t.keys(n), t.size(n)) for n in (1, 2)})
        menu(60.5, 2.5, 3), t.wait(3)
        menu(60.5, 20.5, 12 + 3)

    p = s.picture(after=6500, do=do)
    same(got, {1: (b"a", "30x30"), 2: (b"b", "69x30")}, "keys and sizes")
    same(panes(p, (5, 29), (5, 30), (5, 31), (25, 50)), [1, 0, 2, 3], "panes")


@test
def keys_for_tabs_never_trap_the_keyboard(s):
    """After Ctrl+T somebody may just go on typing, or click. All of that has to arrive in the program."""
    at = aim(s)
    t, got = Panes(s), {}
    group = lambda: (s.key(CTRL, "t"), time.sleep(0.2))

    def do():
        t.wait(1)
        group(), s.type("z"), s.type("x")                # a key that means nothing there, and then one that would
        got["typed"] = t.keys(1)
        group(), s.click(*at(50, 10)), s.type("x")       # would close the tab
        got["clicked"] = t.keys(1)
        group(), time.sleep(5.3), s.type("x")
        got["waited"] = t.keys(1)
        group(), s.key(SHIFT), s.key("Escape"), s.type("x")
        got["escaped"] = t.keys(1)
        group(), s.key(SHIFT), s.type("n"), t.wait(2)    # Shift alone is no key yet
        s.type("b")
        got["new"] = t.keys(2)

    s.picture(after=13000, do=do)
    same(got, {"typed": b"zx", "clicked": b"zxx", "waited": b"zxxx", "escaped": b"zxxxx", "new": b"b"}, "keys")


# Nothing changes its size when there is another tab, which would have the program draw again.
BARS = "[tabs]\nbar = \"always\""


def back_to_a_tab(s, away, later):
    """A tab prints something while another one is shown. Then it is shown again, and may print more."""
    t = Panes(s)

    def say(color):
        with open(f"/proc/{read(s.path('pid1')).decode()}/fd/1", "wb", 0) as f:
            f.write(b"\x1b[48;2;%d;%d;%dm\x1b[2J" % color)

    def do():
        t.wait(1)
        s.key(CTRL, "t"), s.type("n"), t.wait(2)
        time.sleep(0.3)
        say((0, 150, 0))
        time.sleep(away)
        s.key(ALT, "Left")
        time.sleep(0.4)
        if later:
            say((200, 0, 0))

    p = s.picture(config=BARS, after=6000, do=do)
    same(p.cell(10, 50), (200, 0, 0) if later else (0, 150, 0), "what it printed last")


@test
def a_tab_shows_what_it_printed_meanwhile(s):
    back_to_a_tab(s, 0.3, False)


@test
def a_tab_shows_what_it_printed_long_ago(s):
    back_to_a_tab(s, 1.8, False)


@test
def a_tab_goes_on_after_coming_back(s):
    back_to_a_tab(s, 0.3, True)


@test
def a_busy_program_goes_on_after_coming_back(s):
    """As Claude Code does: it draws all the time, in synchronized frames, and wants to know if it has the focus."""
    job = """import sys,os,time,tty,select
tty.setraw(0); os.write(1,b'\\x1b[?1004h\\x1b[?25l'); f=open(%r,'wb',0); n=0
while 1:
    if select.select([0],[],[],0.05)[0]: f.write(os.read(0,999))
    n+=1; c=(0,150,0) if os.path.exists(%r) else (200,n%%50,0)
    os.write(1,b'\\x1b[?2026h\\x1b[H\\x1b[48;2;%%d;%%d;%%dm\\x1b[2J' %% c); time.sleep(0.01); os.write(1,b'\\x1b[?2026l')""" % (s.path("heard"), s.path("green"))
    t = Panes(s)

    def do():
        s.key(CTRL, "t"), s.type("n"), t.wait(1)
        for away in (0.2, 1.5, 0.5):
            s.key(ALT, "Left"), time.sleep(0.4)
            s.key(ALT, "Left"), time.sleep(away)
        s.key(ALT, "Left"), time.sleep(0.5)
        s.write("green", ""), s.type("x")

    p = s.picture(*python(job), config=BARS, after=8500, do=do)
    same(p.cell(10, 50), (0, 150, 0), "what it draws now")
    heard = read(s.path("heard"))
    assert heard.count(b"\x1b[O") >= 3 and heard.count(b"\x1b[I") >= 3 and heard.endswith(b"x"), heard


@test
def the_last_row_has_buttons(s):
    """It is there without any key, and a click does what the key does."""
    at = aim(s)
    t, got = Panes(s), {}
    config = """[tabs]\nbar = "always"\n[window.dimensions]\ncolumns = 100\nlines = 28
[colors.ui]\nbackground = "#102030"\nactive_tab_background = "#ff7f50"\ntab_background = "#f5e6d3\""""
    row = 29.5

    def do():
        t.wait(1)
        got["first"] = t.size(1)
        s.click(*at(21, row)), s.click(*at(50, 10)), s.type("a")      # pane, and then not after all
        s.click(*at(30, row)), s.click(*at(10, row)), t.wait(2)       # tab, new
        s.type("b")
        s.click(*at(12, row)), s.key(CTRL, "t"), s.type("n")          # lock: all keys are the program's
        s.click(*at(16, row)), s.type("c")                            # unlock
        s.move(*at(50, 10))
        got["keys"] = [t.keys(n) for n in (1, 2)]

    p = s.picture(config=config, after=7000, do=do)
    same(got, {"first": "100x28", "keys": [b"a", b"b\x14nc"]}, "size and keys")
    same(p.at(4 * p.cw, 29 * p.ch + 1), (255, 127, 80), "the name of the row")
    same(p.at(12 * p.cw, 29 * p.ch + 1), (245, 230, 211), "a button")
    same(p.at(99 * p.cw, 29 * p.ch + 1), (16, 32, 48), "the rest of the row")


@test
def one_pane_only(s):
    """With that setting there is no bar, and the keys for panes and tabs are the program's."""
    at = aim(s)
    t, got = Panes(s), {}

    def do():
        t.wait(1)
        got["size"] = t.size(1)
        s.key(CTRL, "t"), s.type("n"), s.key(ALT, "n")
        s.click(*at(50.5, 10.5), RIGHT), s.click(*at(53, 10 + 1.5 + 5))
        time.sleep(1)
        got["keys"], got["second"] = t.keys(1), t.size(2)

    p = s.picture(config='single_pane = true\n[tabs]\nbar = "always"\n[window.dimensions]\ncolumns = 100\nlines = 30', after=5000, do=do)
    same(got["size"], "100x30", "all rows are the program's")
    same(got["keys"], b"\x14n\x1bn", "keys")
    same(got["second"], "", "a second pane")
    same(panes(p, (0, 50), (29, 99)), [1, 1], "panes")


@test
def a_bar_with_one_tab(s):
    """It is there from the start, in the colors of the settings, and its buttons work. The shell has the lines that were asked for."""
    at = aim(s)
    t, got = Panes(s), {}
    config = """[tabs]\nshape = "round"\n[window.dimensions]\ncolumns = 100\nlines = 28
[colors.ui]\nbackground = "#102030"\nactive_tab_background = "#ff7f50"\ntab_background = "#f5e6d3"\nactive_line = "#20c997\""""

    def do():
        t.wait(1)
        got["first"] = t.size(1)
        s.click(*at(89.5, 0.5)), t.wait(2)                          # split right
        s.click(*at(93.5, 0.5)), t.wait(3)                          # split down
        s.click(*at(97.5, 0.5)), s.click(*at(97.5, 1 + 1.5 + 5)), t.wait(4)   # the menu: new tab
        s.click(*at(3, 0.5)), s.type("x")
        time.sleep(0.2)
        got["keys"] = [t.keys(n) for n in (1, 2, 3, 4)]
        s.move(*at(50, 10))

    p = s.picture(config=config, after=7000, do=do)
    same(got, {"first": "100x28", "keys": [b"", b"", b"x", b""]}, "size and keys")
    same(panes(p, (5, 10), (5, 70), (25, 70)), [1, 2, 3], "panes")
    tab, other, bar = p.at(3 * p.cw + 1, 1), p.cell(0, 60), p.cell(0, 70)
    same(tab, (255, 127, 80), "the active tab")
    same((other, bar), ((16, 32, 48),) * 2, "the bar")
    same(p.at(0, 0), (16, 32, 48), "a corner that is cut off")


@test
def tabs_by_key_and_mouse(s):
    at = aim(s)
    t, got = Panes(s), {}

    def do():
        t.wait(1)
        s.key(CTRL, "t"), s.type("n"), t.wait(2)
        s.type("b")
        s.click(*at(3, 0.5)), s.type("a")          # the first tab
        s.click(*at(23.5, 0.5)), t.wait(3)          # the plus
        s.type("c")
        s.key(CTRL, "t"), s.type("1"), s.type("a")
        s.key(CTRL, "t"), s.key("Tab"), s.type("c")
        s.key(ALT, "Left"), s.type("a")
        s.drag(at(3, 0.5), at(10, 0.5), at(16, 0.5))
        s.key(ALT, "Left"), s.type("c")
        got.update({n: (t.keys(n), t.size(n)) for n in (1, 2, 3)})
        s.click(*at(3, 0.5), times=2), s.type("hi there\n")

    p = s.picture(after=7000, do=do)
    same({n: v[0] for n, v in got.items()}, {1: b"aaa", 2: b"b", 3: b"ccc"}, "keys")
    same(got[3][1], "100x29", "a row for the tabs")
    same(panes(p, (0, 5), (1, 5), (29, 99)), [0, 3, 3], "panes")
    assert not p.blank(0, 3, 8), "its name"


@test
def floating_panes(s):
    at = aim(s)
    t, got = Panes(s), {}

    def do():
        t.wait(1)
        s.key(ALT, "f"), t.wait(2)  # from column 20 and row 4 or 5, 60 by 18
        s.type("b")
        s.drag(at(40, 5.5), at(35, 3), at(30, 1.5))
        s.drag(at(69.5, 18.5), at(60, 15), at(59.5, 13.5))
        got[2] = t.keys(2), t.size(2)
        s.key(ALT, "f"), s.type("a")
        got[1] = t.keys(1), t.size(1)
        s.key(ALT, "f")
        s.click(*at(80, 25)), s.type("a")
        got[3] = t.keys(1)

    p = s.picture(after=6000, do=do)
    same(got, {1: (b"a", "100x30"), 2: (b"b", "48x11"), 3: b"aa"}, "keys and sizes")
    same(panes(p, (0, 50), (1, 50), (2, 11), (7, 58), (12, 58), (13, 30), (7, 62), (7, 5)), [1, 0, 2, 2, 2, 0, 1, 1], "panes")


@test
def panes_zoom_close_and_move(s):
    t, got = Panes(s), {}

    def do():
        t.wait(1)
        s.key(CTRL, "p"), s.type("r"), t.wait(2)
        s.key(CTRL, "p"), s.type("f")
        got["zoomed"] = t.size(2)
        s.key(CTRL, "p"), s.type("f")
        s.key(CTRL, "h"), s.type("h"), s.key("Escape")      # to the left
        s.key(CTRL, "n"), s.type("ll"), s.key("Escape")     # ten wider
        got["wider"] = t.size(2)
        s.key(CTRL, "p"), s.type("r"), t.wait(3)
        s.type("q")                                         # ends by itself
        time.sleep(0.3)
        s.key(CTRL, "p"), s.type("px")
        time.sleep(0.5)
        got["left"] = [t.alive(n) for n in (1, 2, 3)]

    p = s.picture(after=6000, do=do)
    same(got["zoomed"], "100x30", "zoomed")
    same(got["wider"], "60x30", "wider")
    same(sorted(got["left"]), [False, False, True], "one is left")
    n = got["left"].index(True) + 1
    same(panes(p, (0, 0), (15, 50), (29, 99)), [n] * 3, "it has all of the window")


@test
def the_last_shell_ends_the_window(s):
    t = Panes(s)
    p = s.rutty()
    t.wait(1)
    time.sleep(0.7)
    s.key(CTRL, "t"), s.type("n"), t.wait(2)
    s.type("q")
    time.sleep(0.4)
    assert p.poll() is None and t.alive(1)
    s.type("q")
    same(p.wait(5), 0, "exit")


@test
def output_in_panes_at_once(s):
    """Each of three panes gets a lot at once, and all of it arrives in order."""
    sh = s.write("many.sh", "#!/bin/sh\nseq 1 200000\nprintf 'end '\nexec sleep 60\n")
    os.chmod(sh, 0o755)
    s.env["SHELL"] = sh

    def do():
        s.key(CTRL, "p"), s.type("r")
        time.sleep(0.1)
        s.key(CTRL, "p"), s.type("d")

    p = s.picture(after=5000, do=do)
    # The last rows say the same in each.
    a, b, c = p.pixels(29, 0, 10), p.pixels(29, 51, 10), p.pixels(14, 51, 10)
    assert a == b or p.pixels(29, 0, 3) == p.pixels(29, 51, 3), "left and right differ"
    for line in range(1, 10):
        same(p.pixels(28 - line, 1, 5), p.pixels(28 - line, 52, 5), f"line {line} from below")
        same(p.pixels(28 - line, 1, 5), p.pixels(13 - line, 52, 5), f"line {line} from below in the upper one")


# Writes lots of lines that do not get much smaller when packed. Every eighth has the next number as its colour.
FILLS = """#!/usr/bin/python3 -I
import os, sys, time, random
d = %r
for n in range(1, 99):
    try: os.close(os.open(f"{d}/pane{n}", os.O_CREAT | os.O_EXCL)); break
    except FileExistsError: pass
r = random.Random(n)
for i in range(0, 240000, 1000):
    sys.stdout.write("".join(f"\\x1b[48;2;{k>>11};{k>>3&255};77m{r.getrandbits(144):036x}\\x1b[K\\x1b[m\\r\\n" for k in range(i, i + 1000)))
sys.stdout.flush()
open(f"{d}/full{n}", "w")
time.sleep(60)
"""


@test
def quiet_panes_make_room(s):
    """Two panes that do not fit together: the one that is not in use loses old lines, unless somebody reads them."""
    s.env["SHELL"] = s.write("fills.sh", FILLS % s.dir)
    os.chmod(s.env["SHELL"], 0o755)

    def oldest(reading):
        for f in ("pane1", "pane2", "full1", "full2"):
            if os.path.exists(s.path(f)):
                os.remove(s.path(f))

        def do():
            until(lambda: os.path.exists(s.path("full1")), 10, "the first pane")
            time.sleep(1.5)
            if reading:
                s.key(SHIFT, "Home")
            s.key(CTRL, "p"), s.type("r")
            until(lambda: os.path.exists(s.path("full2")), 10, "the second pane")
            time.sleep(2.5)
            s.key(SHIFT, "Home"), s.key(ALT, "Left"), s.key(SHIFT, "Home")
            time.sleep(0.3)

        p = s.picture(config="[scrolling]\nhistory = 1000\nmemory = 8", after=9000, do=do)
        colors = [p.cell(5, col) for col in (45, 95)]
        assert all(c[2] == 77 for c in colors), f"no text there: {colors}"
        return [c[0] << 8 | c[1] for c in colors]

    quiet, used = oldest(False)
    assert used < 3, f"the pane in use lost its first {used * 8} lines"
    assert 240000 // 8 // 2 < quiet < 239000 // 8, f"the quiet one starts at line {quiet * 8}"
    quiet, used = oldest(True)
    assert quiet < 3, f"what was being read is gone, up to line {quiet * 8}"

# Sessions without a window.


@test
def closing_keeps_everything(s):
    t, env = Panes(s), s.keep()
    p = s.rutty(env=env)
    t.wait(1)
    time.sleep(0.8)
    s.key(CTRL, "p"), s.type("r"), t.wait(2)
    s.key(CTRL, "t"), s.type("n"), t.wait(3)
    s.key(CTRL, "q")
    same(p.wait(5), 0, "exit")
    time.sleep(0.3)
    assert all(t.alive(n) for n in (1, 2, 3)), "all go on"

    def do():
        s.type("c"), s.key(ALT, "Left"), s.type("b"), s.key(ALT, "Left"), s.type("a")

    q = s.picture(after=3500, env=env, do=do)
    same([t.keys(n) for n in (1, 2, 3)], [b"a", b"b", b"c"], "keys")
    same(panes(q, (0, 5), (5, 10), (5, 50), (5, 70)), [0, 1, 0, 2], "panes")
    assert not os.path.exists(s.path("pane4")), "nothing new was started"


@test
def a_crash_keeps_sessions(s):
    """The window is killed while a program writes. It goes on, and what it wrote is in the next one: all but the
    last second before that, of which this looks at the lines from the start."""
    env = s.keep()
    code = "import sys,time\nfor i in range(40000):\n sys.stdout.write(f'{i}\\r\\n'); i%1000 or (sys.stdout.flush(), time.sleep(.05))\nsys.stdout.write('\\x1b[6n'); sys.stdout.flush(); open(" + repr(s.path("done")) + ",'w').write('1'); time.sleep(60)"
    p = s.rutty(*python(code), env=env, config="[scrolling]\nhistory = 100000\n")
    time.sleep(1.7)
    p.kill()
    p.wait()
    assert not os.path.exists(s.path("done")), "too fast for this test"
    until(lambda: os.path.exists(s.path("done")), 6, "the program, which nobody reads from")
    shot = s.picture(after=2500, env=env, config="[scrolling]\nhistory = 100000\n", do=lambda: (s.key(SHIFT, "Home")))
    want = s.picture("-e", "sh", "-c", "seq 0 28; sleep 60", after=1500)
    for line in range(29):
        same(shot.pixels(line, 0, 6), want.pixels(line, 0, 6), f"line {line}")


@test
def all_closed_windows_come_back(s):
    t, env = Panes(s), s.keep()
    a = s.rutty(env=env)
    t.wait(1)
    b = s.rutty(env=env)
    t.wait(2)
    time.sleep(0.5)
    for p in (a, b):
        p.kill(), p.wait()
    time.sleep(0.3)
    c = s.rutty(env=env)
    other = until(s.windows, 5, "the other window")
    time.sleep(0.8)
    same(len(other), 1, "windows more")
    assert t.alive(1) and t.alive(2) and not os.path.exists(s.path("pane3"))
    # None is closed now, so this is a new one.
    d = s.rutty(env=env)
    t.wait(3)
    assert c.poll() is None and d.poll() is None


@test
def a_pane_moves_to_its_own_window(s):
    t, env = Panes(s), s.keep()
    p = s.rutty(env=env)
    t.wait(1)
    time.sleep(0.8)
    s.key(CTRL, "p"), s.type("r"), t.wait(2)
    s.key(CTRL, "o"), s.type("m")
    until(lambda: t.size(1) == "100x30" and t.size(2) == "100x30", 5, "two windows with a pane each")
    time.sleep(0.5)
    s.type("b")
    until(lambda: t.keys(2) == b"b", 2, "the new one has the keyboard")
    p.kill(), p.wait()
    assert t.alive(1) and t.alive(2)


@test
def an_update_goes_on_with_old_sessions(s):
    t, env = Panes(s), s.keep()
    p = s.rutty(env=env)
    t.wait(1)
    time.sleep(0.8)
    keeper = read(s.path("keeper.lock"))
    started = lambda: read(f"/proc/{int(keeper)}/environ")
    p.kill(), p.wait()
    new = {**env, "RUTTY_VERSION": "99.0.0"}
    q = s.picture(after=2500, env=new, do=lambda: s.type("a"))
    same((t.keys(1), panes(q, (5, 5))), (b"a", [1]), "the old session in the new version")
    same(read(s.path("keeper.lock")), keeper, "the same process")
    time.sleep(0.3)
    r = s.picture(after=2000, env=new, do=lambda: s.type("a"))
    same((t.keys(1), panes(r, (5, 5)), started() != b""), (b"aa", [1], True), "and again")


@test
def pictures_survive_closing(s):
    """The GPU had them, and there is another one now. Also one that came while there was no window."""
    env = s.keep()
    square = lambda n, c: f"\x1b_Ga=T,f=24,s=40,v=40,i={n},C=1;{base64.b64encode(bytes(c) * 1600).decode()}\x1b\\\\"
    code = f"""import time
print({square(1, (250, 10, 20))!r}, end='', flush=True); time.sleep(2.5)
print('\\x1b[1;20H' + {square(2, (10, 250, 20))!r}, end='', flush=True); time.sleep(60)"""
    p = s.rutty(*python(code), env=env)
    time.sleep(1.8)
    s.key(CTRL, "q")
    same(p.wait(5), 0, "exit")
    time.sleep(1.2)
    q = s.picture(after=1500, env=env)
    same([q.at(20, 20), q.at(19 * q.cw + 20, 20)], [(250, 10, 20), (10, 250, 20)], "both")
    q = s.picture(after=1500, env=env)
    same([q.at(20, 20), q.at(19 * q.cw + 20, 20)], [(250, 10, 20), (10, 250, 20)], "and once more")


@test
def zellij_gets_its_keys(s):
    """One that runs in a pane has the same keys, which are for it then."""
    log = s.path("keys")
    s.write("zellij", "#!/usr/bin/python3 -I\n" + KEYLOG % (b"", log))
    os.chmod(s.path("zellij"), 0o755)
    s.rutty("-e", s.path("zellij"))
    settled(log)
    s.key(CTRL, "p"), s.type("n")
    s.key(CTRL, SHIFT, "q")
    until(lambda: read(log).startswith(b"\x10n"), 3, f"the keys, got {read(log)!r}")


def reboot(s, restore):
    """Everything is killed, then rutty opened again."""
    env = s.keep()
    config = f'restore = "{restore}"\n'
    os.makedirs(s.path("here"), exist_ok=True)
    p = s.rutty("--working-directory", s.path("here"), env=env, config=config)
    time.sleep(1.5)
    s.type("echo seen\n")
    s.key(CTRL, "p"), s.type("r")
    time.sleep(0.6)
    s.type("cd /\n")
    time.sleep(1.6)
    p.kill(), p.wait()
    time.sleep(0.2)
    s.end_keeper()
    for f in ("a", "b"):
        if os.path.exists(s.path(f)):
            os.unlink(s.path(f))
    q = s.picture(after=3000, env=env, config=config, do=lambda: (s.type("pwd > " + s.path("b") + "\n"), s.key(ALT, "Left"), s.type("pwd > " + s.path("a") + "\n")))
    got = read(s.path("a")).decode().strip(), read(s.path("b")).decode().strip()
    if restore == "off":
        same(q.blank(5, 50), True, "a line between panes")
    else:
        same(got, (s.path("here"), "/"), "folders")
        assert not q.blank(20, 50), "a line between panes"
    same(not q.blank(1, 0, 4), restore == "text" or not q.blank(1, 0, 4), "what was written")
    if restore == "text":
        assert not q.blank(3, 0, 5), "what was written is there"


@test
def after_a_reboot_the_layout_is_back(s):
    reboot(s, "layout")


@test
def after_a_reboot_the_text_is_back(s):
    reboot(s, "text")


@test
def after_a_reboot_nothing_is_back(s):
    reboot(s, "off")
    assert not os.path.exists(s.env["XDG_STATE_HOME"] + "/rutty/windows.json")


main()
