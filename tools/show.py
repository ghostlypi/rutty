#!/usr/bin/env python3
"""Shows a picture (SVG too) or plays a video in the terminal (Kitty graphics protocol). Needs ffmpeg.

usage: show.py <file> [--mute]      Ctrl+C stops a video."""
import base64, fcntl, gzip, json, os, re, shutil, signal, struct, subprocess, sys, tempfile, termios, time

def svg_shape(data):
    """Width and height of the viewBox, for a drawing that does not say how large it is."""
    root = re.search(rb"<(?:\w+:)?svg\b[^>]*>", re.sub(rb"<!--.*?-->", b"", data, flags=re.S))
    said = dict(re.findall(rb"""\s(width|height|viewBox)\s*=\s*["']\s*([^"']*)""", root[0])) if root else {}
    if all(said.get(k, b"%").strip()[-1:] not in (b"%", b"") for k in (b"width", b"height")):
        return None
    try:
        _, _, w, h = map(float, said[b"viewBox"].replace(b",", b" ").split())
    except (KeyError, ValueError):
        return None
    return (w, h) if w > 0 and h > 0 else None

def main():
    args = [a for a in sys.argv[1:] if a != "--mute"]
    if len(args) != 1 or args[0].startswith("--"):
        sys.exit(__doc__)
    path = os.path.abspath(args[0])
    svg = path.lower().endswith((".svg", ".svgz"))
    source = ["-i", path]
    if svg:
        try:
            with open(path, "rb") as f:
                data = f.read()
            if data[:2] == b"\x1f\x8b":  # ffmpeg does not take compressed ones
                data = gzip.decompress(data)
                temp = tempfile.NamedTemporaryFile(suffix=".svg")
                temp.write(data)
                temp.flush()
                source = ["-i", temp.name]
        except (OSError, EOFError) as e:
            sys.exit(str(e))
        source = ["-f", "svg_pipe", *source]  # nor always recognise them
    probe = subprocess.run(["ffprobe", "-v", "error", "-of", "json", "-show_streams", "-show_format", *source],
                           capture_output=True, text=True)
    if probe.returncode:
        sys.exit(probe.stderr.strip())
    info = json.loads(probe.stdout)
    video = next((s for s in info["streams"] if s["codec_type"] == "video"), None)
    if not video or not video.get("width"):
        sys.exit("no picture in that file")
    still = info["format"]["format_name"].endswith("_pipe") or info["format"]["format_name"] == "image2"
    rows, cols, xpx, ypx = struct.unpack("HHHH", fcntl.ioctl(1, termios.TIOCGWINSZ, b"\0" * 8))
    cw, ch = (xpx / cols, ypx / rows) if xpx and ypx else (10, 20)
    w, h = video["width"], video["height"]
    if any(abs(d.get("rotation", 0)) == 90 for d in video.get("side_data_list", [])):
        w, h = h, w
    if svg:
        w, h = svg_shape(data) or (w, h)
    scale = min(cols * cw / w, (rows - 2) * ch / h)
    if not svg:
        scale = min(scale, 1)  # an SVG stays sharp at any size
    w, h = max(1, int(w * scale)), max(1, int(h * scale))
    # ffmpeg draws an SVG with the transparency already mixed into the colours, unlabelled.
    unmix = ",setparams=alpha_mode=premultiplied,format=gbrap,unpremultiply=inplace=1"
    pixels = "rgba" if still else "rgb24"
    size = w * h * (4 if still else 3)
    num, den = map(int, video.get("avg_frame_rate", "0/0").split("/"))
    rate = min(num / den, 60) if num and den else 30
    if svg:
        source = ["-width", str(w), "-height", str(h), "-keep_ar", "0", *source]
    cmd = ["ffmpeg", "-v", "error", "-nostdin"] + source + ["-map", "0:v:0",
           "-vf", f"scale={w}:{h}" + (unmix if svg else ""), "-pix_fmt", pixels, "-f", "rawvideo"]
    ff = subprocess.Popen(cmd + (["-frames:v", "1"] if still else ["-r", str(rate)]) + ["-"], stdout=subprocess.PIPE)
    shared, out = [], sys.stdout.buffer

    def send(frame, keys):
        # A file in memory, which the terminal removes once it has read it. Zellij does not
        # take the protocol's own shared memory kind.
        name = f"/dev/shm/tty-graphics-protocol-show-{os.getpid()}-{send.n}"
        send.n += 1
        fd = os.open(name, os.O_CREAT | os.O_EXCL | os.O_WRONLY, 0o600)
        with open(fd, "wb") as f:
            f.write(frame)
        shared.append(name)
        out.write(b"\x1b_Ga=T,q=2,t=t,s=%d,v=%d,S=%d,%s;%s\x1b\\" % (w, h, size, keys, base64.b64encode(name.encode())))
        out.flush()
    send.n = 0

    if still:
        frame = ff.stdout.read(size)
        if len(frame) == size:
            send(frame, b"f=32")
            out.write(b"\n")
            out.flush()
        return
    sound = None
    if "--mute" not in sys.argv and shutil.which("ffplay") and any(s["codec_type"] == "audio" for s in info["streams"]):
        sound = subprocess.Popen(["ffplay", "-v", "quiet", "-nodisp", "-autoexit", path], stdin=subprocess.DEVNULL)
    for s in (signal.SIGTERM, signal.SIGHUP):
        signal.signal(s, lambda *_: sys.exit())
    shown = dropped = 0
    start = None
    out.write(b"\x1b[?1049h\x1b[?25l")
    try:
        while len(frame := ff.stdout.read(size)) == size:
            # Our own clock: ffmpeg hands frames over in bursts.
            now = time.monotonic()
            start = start or now
            due = start + (shown + dropped) / rate
            time.sleep(max(0, due - now))
            shared[:] = [p for p in shared if os.path.exists(p)]
            if len(shared) > 2 or now > due + 0.1:
                dropped += 1  # the terminal, or decoding, is behind
                continue
            out.write(b"\x1b[H")
            send(frame, b"f=24,i=1,p=1,C=1")
            shown += 1
    except KeyboardInterrupt:
        pass
    finally:
        for p in filter(None, (ff, sound)):
            p.kill()
        try:
            out.write(b"\x1b_Ga=d,d=I,i=1,q=2\x1b\\\x1b[?25h\x1b[?1049l")
            out.flush()
        except OSError:
            shown = 0  # the terminal is gone, so nobody will take the last frame
        for p in shared[:-1] if shown else shared:
            if os.path.exists(p):
                os.unlink(p)
    print(f"{w}x{h}: {shown} frames shown, {dropped} dropped")

main()
