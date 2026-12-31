#!/usr/bin/python3
"""Puts the packages into a JitHub release. Used by .forgejo/workflows/release.yml, in this order:

  release.py start           makes a draft for the tag, which must be the version in Cargo.toml
  release.py upload ARCH     adds the packages of dist/ for one kind of processor
  release.py publish         checks that all are there, adds SHA256SUMS and makes it public

Everything can be run again after a failure. A release that is out already is never changed."""
import hashlib, json, os, re, sys, urllib.error, urllib.parse, urllib.request
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
VERSION = re.search(r'^version = "(.*)"', (ROOT / "Cargo.toml").read_text(), re.M)[1]
TAG = os.environ["GITHUB_REF_NAME"]
API = f"{os.environ['JITHUB_URL']}/api/v1/repos/{os.environ['GITHUB_REPOSITORY']}/releases"
CPUS = {"amd64": "x86_64", "arm64": "aarch64", "riscv64": "riscv64"}
NOTES = """| For | File |
| --- | --- |
| Fedora and others with RPM | `.rpm`: `sudo dnf install ./rutty-….rpm` |
| Debian 12, Ubuntu 22.04 and later | `.deb`: `sudo apt install ./rutty_….deb` |
| Any other Linux with glibc 2.35 or later | `.tar.gz`: unpack it anywhere and start `bin/rutty` |

`x86_64` and `amd64` are the usual PC, `aarch64` and `arm64` the same thing as each other.
"""


def files(arch):
    return [f"rutty-{VERSION}-1.{CPUS[arch]}.rpm", f"rutty_{VERSION}-1_{arch}.deb", f"rutty-{VERSION}-linux-{arch}.tar.gz"]


def call(method, url, data=None, kind="application/json"):
    body = json.dumps(data).encode() if kind == "application/json" and data is not None else data
    r = urllib.request.Request(url, body, {"Authorization": "token " + os.environ["TOKEN"], "Content-Type": kind}, method=method)
    try:
        with urllib.request.urlopen(r, timeout=600) as a:
            return a.read()
    except urllib.error.HTTPError as e:
        sys.exit(f"{method} {urllib.parse.urlparse(url).path}: {e.code} {e.read()[:300].decode(errors='replace')}")


def find():
    for page in range(1, 20):
        got = json.loads(call("GET", f"{API}?limit=50&page={page}"))
        for r in got:
            if r["tag_name"] == TAG:
                return r
        if not got:
            return None


def draft():
    r = find() or sys.exit(f"there is no release for {TAG}")
    return r if r["draft"] else sys.exit(f"{TAG} is out already")


def add(release, name, data):
    for a in release["assets"]:
        if a["name"] == name:  # from an earlier try
            call("DELETE", f"{API}/{release['id']}/assets/{a['id']}")
    edge = "rutty" + hashlib.sha256(data).hexdigest()
    head = f'--{edge}\r\nContent-Disposition: form-data; name="attachment"; filename="{name}"\r\nContent-Type: application/octet-stream\r\n\r\n'
    call("POST", f"{API}/{release['id']}/assets?name={urllib.parse.quote(name)}", head.encode() + data + f"\r\n--{edge}--\r\n".encode(), f"multipart/form-data; boundary={edge}")
    print("added", name)


def main(what, arch=None):
    if TAG != f"v{VERSION}":
        sys.exit(f"the tag is {TAG}, but Cargo.toml says {VERSION}")
    if what == "start":
        if find():
            draft()
        else:
            call("POST", API, {"tag_name": TAG, "name": f"rutty {VERSION}", "body": NOTES, "draft": True})
        print("draft ready for", TAG)
    elif what == "upload":
        r = draft()
        for name in files(arch):
            add(r, name, (ROOT / "dist" / name).read_bytes())
    elif what == "publish":
        r = draft()
        have = {a["name"]: a["browser_download_url"] for a in r["assets"]}
        want = [f for a in CPUS for f in files(a)]
        missing = [f for f in want if f not in have]
        if missing:
            sys.exit("missing: " + ", ".join(missing))
        sums = ""
        for name in want:
            # The address in the answer is the public one; the runner reaches the server by another.
            path = urllib.parse.urlparse(have[name]).path
            sums += f"{hashlib.sha256(call('GET', os.environ['JITHUB_URL'] + path)).hexdigest()}  {name}\n"
        add(r, "SHA256SUMS", sums.encode())
        call("PATCH", f"{API}/{r['id']}", {"draft": False})
        print(sums + "published", TAG)
    else:
        sys.exit(__doc__)


main(*sys.argv[1:])
