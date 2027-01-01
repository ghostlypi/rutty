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
def ligatures_in_zellij(s):
    zellij = ROOT + "/bundle/zellij"
    if not os.path.exists(zellij):
        raise Skip("run ./bundle-zellij.sh")
    joining_font(s)
    name = f"t{os.getpid()}l"
    do = lambda *a: subprocess.run([zellij, *a], env=s.env, capture_output=True, text=True, timeout=10)
    os.mkdir(s.path("config/zellij"))
    s.write("config/zellij/config.kdl", "show_startup_tips false\nshow_release_notes false\n")
    s.write("go", "clear; printf '\\n=> = >\\n'; touch shown; sleep 60\n")
    shell = f"""[terminal.shell]\nprogram = "bash"\nargs = ["--norc", "-c", "exec zellij -s {name}"]"""

    def go():
        until(lambda: name in do("list-sessions", "-ns").stdout, 10, "a session")
        time.sleep(1)
        for _ in range(5):  # the first keys can go to its welcome screen
            s.type("sh go\n")
            time.sleep(0.5)
            if os.path.exists(s.path("shown")):
                break
    try:
        p = s.picture("--working-directory", s.dir, after=6000, do=go, config=JOINING % "true" + shell)
    finally:
        do("delete-session", "--force", name)
    alone = s.picture("-e", "sh", "-c", f"cat {s.write('t', chr(27) + '[?25l=> = >')}; sleep 60", config=JOINING % "true")
    want = alone.pixels(0, 0, 6)
    assert any(p.pixels(l, c, 6) == want for l in range(6) for c in range(3)), "the same arrow through Zellij"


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


@test
def zellij_inside(s):
    zellij = ROOT + "/bundle/zellij"
    if not os.path.exists(zellij):
        raise Skip("run ./bundle-zellij.sh")
    name = "test" + os.path.basename(s.dir)[3:]
    do = lambda *a: subprocess.run([zellij, *a], env=s.env, capture_output=True, text=True, timeout=10)
    os.mkdir(s.path("config/zellij"))
    s.write("config/zellij/config.kdl", "show_startup_tips false\nshow_release_notes false\n")
    s.write("go", f"clear; cat i; type zellij > which\n")
    s.write("i", image(90, 40, (200, 90, 40)))
    try:
        shell = f"""[terminal.shell]\nprogram = "bash"\nargs = ["--norc", "-c", "exec zellij -s {name}"]"""

        def go():
            until(lambda: name in do("list-sessions", "-ns").stdout, 10, "a session of the bundled Zellij")
            time.sleep(1)
            for _ in range(5):  # the first keys can go to its welcome screen
                s.type("sh go\n")
                time.sleep(0.5)
                if read(s.path("which")):
                    break

        p = s.picture("--working-directory", s.dir, config=shell, after=6000, do=go)
        assert zellij.encode() in read(s.path("which")) or b"/rutty/" in read(s.path("which")), f"zellij inside is {read(s.path('which'))!r}"
        found = sum(p.at(x, y) == (200, 90, 40) for x in range(0, p.w, 9) for y in range(0, p.h, 10))
        same(found, 40, "a picture through Zellij, in samples")
    finally:
        do("delete-session", "--force", name)


# Measuring.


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
    r = {}
    for f in floods(s):
        times = []
        for _ in range(5):
            code = f"""import subprocess,time,os,tty
tty.setraw(0); t=time.time(); subprocess.run(['cat',{f!r},{f!r},{f!r}]); os.write(1,b'\\x1b[c')
while not os.read(0,99).endswith(b'c'): pass
open({s.path('t')!r},'w').write(str(time.time()-t))"""
            s.rutty(*python(code)).wait(30)
            times.append(3 * os.path.getsize(f) / 1e6 / float(read(s.path("t"))))
        r[os.path.basename(f)[:-4] + " text"] = median(times)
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


main()
