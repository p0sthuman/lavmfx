#!/usr/bin/env python3
"""Checks LAVMFX and its MCP server in the running app, without a human.

    python tools/mcp-check.py                    # start the app, try every MCP tool, write a report
    python tools/mcp-check.py --claude           # ... and let Claude Code do a task through the server
    python tools/mcp-check.py serve              # start the app and leave it open to try things by hand
    python tools/mcp-check.py call get_overview  # one tool call to the app `serve` started
    python tools/mcp-check.py call set_parameter '{"address": "/composition/master", "value": 0.5}'
    python tools/mcp-check.py stop

It needs Python 3.9 or newer and nothing else. Build the two programs first:
`cargo build --release -p lavmfx -p lavmfx-mcp` in app/, or give a folder that
holds them (an unpacked package) with --bin.

What it starts is its own: a copy of the app with a new settings folder
(LAVMFX_HOME), a free port that only this computer can reach, and test media it
makes itself. The sound in that media is silence. It never touches the user's
settings, compositions or a LAVMFX that is already running, and it ends only
the programs it started. The app's window does show on the screen, and outputs
stay closed unless --outputs is given.

The report (report.md, report.json, the snapshots and the app's log) goes into
--out. User name, computer name and home folder are taken out of the text, so
that it can be shared. Exit status: 0 only when nothing failed.
"""

import argparse
import base64
import getpass
import json
import os
import platform
import queue
import re
import shutil
import signal
import socket
import struct
import subprocess
import sys
import tempfile
import threading
import time
import urllib.error
import urllib.request
import wave
import zlib
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
WINDOWS = sys.platform == "win32"
EXE = ".exe" if WINDOWS else ""
STATE = Path(tempfile.gettempdir()) / "lavmfx-mcp-check.json"  # where `call` finds `serve`'s app


class Failed(Exception):
    """A check that didn't get what it expected."""


class NotChecked(Exception):
    """A check that can't run here."""


def expect(ok, what):
    if not ok:
        raise Failed(what)


# --- Programs ---------------------------------------------------------------


def find_programs(folder):
    """(app, MCP server) in `folder`, or the newest build in app/target."""
    if folder:
        places = [Path(folder)]
    else:
        target = Path(os.environ.get("CARGO_TARGET_DIR", ROOT / "app/target"))
        places = [target / "release", target / "windows-msvc/x86_64-pc-windows-msvc/release"]
    found = [(p / f"lavmfx{EXE}", p / f"lavmfx-mcp{EXE}") for p in places]
    found = [f for f in found if f[0].is_file() and f[1].is_file()]
    if not found:
        sys.exit(
            f"lavmfx{EXE} and lavmfx-mcp{EXE} not found in {', '.join(map(str, places))}.\n"
            "Build them in app/: cargo build --release -p lavmfx -p lavmfx-mcp"
        )
    app, mcp = max(found, key=lambda f: f[0].stat().st_mtime)
    return app.resolve(), mcp.resolve()


def ffmpeg_folders():
    """Where the FFmpeg that the build uses may be (Windows)."""
    deps = Path(os.environ.get("LAVMFX_BUILD_DEPS", Path.home() / ".local/opt/lavmfx-build"))
    given = os.environ.get("FFMPEG_DIR")
    return ([given] if given else []) + ([deps / "ffmpeg-win"] if WINDOWS else [])


def find_ffmpeg(given):
    """The ffmpeg program: --ffmpeg, the FFmpeg the build uses, or PATH."""
    places = [Path(given)] if given else []
    places += [Path(p) / "bin" / f"ffmpeg{EXE}" for p in ffmpeg_folders()]
    for p in places:
        if p.is_file():
            return str(p)
    return shutil.which("ffmpeg")


def free_port():
    with socket.socket() as s:
        s.bind(("127.0.0.1", 0))
        return s.getsockname()[1]


class App:
    """A LAVMFX of our own, with its own settings folder."""

    def __init__(self, exe, home, backend=None, files=(), hooks=None):
        """`files` are opened at the start; `hooks` are LAVMFX_SCREENSHOT… variables."""
        self.files, self.hooks = [str(f) for f in files], hooks or {}
        self.exe, self.home, self.backend = exe, Path(home), backend
        ffmpeg = [Path(p) / "bin" for p in ffmpeg_folders()]
        # Not for a package: it must bring its own, and using others would hide that it doesn't.
        self.packaged = any(self.exe.parent.glob("avcodec*.dll"))
        self.dlls = None if self.packaged else next((p for p in ffmpeg if p.is_dir()), None)
        self.port = free_port()
        self.url = f"http://127.0.0.1:{self.port}"
        self.process = None
        self.logs = []
        (self.home / "config").mkdir(parents=True, exist_ok=True)
        prefs = {
            "general": {"check_for_updates": False},
            "webserver": {"enabled": True, "port": self.port, "address": "127.0.0.1", "announce": False},
        }
        (self.home / "config/preferences.json").write_text(json.dumps(prefs), encoding="utf-8")

    def start(self, wait=None):
        # DirectX 12 compiles the shaders at every start: about 1.5 minutes.
        wait = wait or (240 if self.backend == "dx12" else 60)
        env = {k: v for k, v in os.environ.items() if not k.startswith("LAVMFX_")}
        env["LAVMFX_HOME"] = str(self.home)
        env["RUST_BACKTRACE"] = "1"
        env.update(self.hooks)
        # A build in app/target finds FFmpeg's DLLs on PATH.
        if WINDOWS and self.packaged:
            folders = env.get("PATH", "").split(os.pathsep)
            env["PATH"] = os.pathsep.join(p for p in folders if p and not any(Path(p).glob("avcodec*.dll")))
        elif WINDOWS and self.dlls:
            env["PATH"] = f"{self.dlls}{os.pathsep}{env.get('PATH', '')}"
        if self.backend:
            env["WGPU_BACKEND"] = self.backend
        # Each start begins lavmfx.log anew: keep the one before, it may hold a crash.
        for old in (self.home / "data").rglob("lavmfx.log"):
            old.replace(old.with_name(f"lavmfx-{len(self.logs)}.log"))
        console = self.home / f"console-{len(self.logs) + 1}.log"
        self.logs.append(console)
        with open(console, "wb") as out:
            self.process = subprocess.Popen(
                [str(self.exe), *self.files], env=env, cwd=self.home, stdin=subprocess.DEVNULL, stdout=out, stderr=out
            )
        began = time.monotonic()
        while time.monotonic() - began < wait:
            if self.process.poll() is not None:
                raise Failed(f"the app ended while starting (exit status {self.process.returncode}):\n{self.log()[-2000:]}")
            try:
                urllib.request.urlopen(self.url + "/api/v1/product", timeout=2).read()
                return time.monotonic() - began
            except (urllib.error.URLError, OSError):
                time.sleep(0.2)
        raise Failed(f"the app didn't answer on its port within {wait} s:\n{self.log()[-2000:]}")

    def answers(self):
        """False when it crashed or hangs. (A busy one gets 10 s.)"""
        for _ in range(3):
            if self.process.poll() is not None:
                return False
            try:
                urllib.request.urlopen(self.url + "/api/v1/lavmfx/mixers", timeout=5).read()
                return True
            except (urllib.error.URLError, OSError):
                time.sleep(1)
        return False

    def log(self):
        """Everything the app logged: a console, or lavmfx.log (Windows release builds)."""
        text = [p.read_text(encoding="utf-8", errors="replace") for p in self.logs if p.is_file()]
        text += [p.read_text(encoding="utf-8", errors="replace") for p in sorted(self.home.rglob("lavmfx*.log"))]
        return "\n".join(t for t in text if t.strip())

    def close(self, wait=15):
        """Close the window as a user would. Seconds it took and the exit status."""
        if not WINDOWS:
            raise NotChecked("closing the window from outside is only built for Windows")
        began = time.monotonic()
        subprocess.run(["taskkill", "/PID", str(self.process.pid)], capture_output=True, check=False)
        try:
            return self.process.wait(wait), time.monotonic() - began
        except subprocess.TimeoutExpired:
            raise Failed(f"the app is still running {wait} s after its window was closed "
                "(hanging, or asking about unsaved changes)") from None

    def stop(self):
        if self.process and self.process.poll() is None:
            self.process.terminate()
            try:
                self.process.wait(10)
            except subprocess.TimeoutExpired:
                self.process.kill()
                self.process.wait(10)


# --- MCP client -------------------------------------------------------------


class ToolError(Failed):
    """The tool answered with isError."""


class Mcp:
    """`lavmfx-mcp` over stdin / stdout, as an AI client runs it."""

    def __init__(self, exe, url):
        self.process = subprocess.Popen(
            [str(exe), "--url", url], stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.DEVNULL
        )
        self.lines = queue.Queue()
        threading.Thread(target=self._read, daemon=True).start()
        self.last_id = 0
        self.used = set()
        self.slowest = (0.0, "")
        self.server = self.request(
            "initialize",
            {"protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": {"name": "mcp-check", "version": "1"}},
        )
        self.send({"jsonrpc": "2.0", "method": "notifications/initialized"})
        self.tools = [t["name"] for t in self.request("tools/list", {})["tools"]]

    def _read(self):
        for line in self.process.stdout:
            self.lines.put(line)
        self.lines.put(None)

    def send(self, message):
        self.process.stdin.write(json.dumps(message).encode() + b"\n")
        self.process.stdin.flush()

    def request(self, method, params, wait=30):
        self.last_id += 1
        self.send({"jsonrpc": "2.0", "id": self.last_id, "method": method, "params": params})
        try:
            line = self.lines.get(timeout=wait)
        except queue.Empty:
            raise Failed(f"no answer to {method} within {wait} s") from None
        expect(line is not None, f"lavmfx-mcp ended during {method}")
        answer = json.loads(line)
        expect(answer.get("id") == self.last_id, f"answer to another request: {line[:200]!r}")
        expect("result" in answer, f"{method}: {answer.get('error')}")
        return answer["result"]

    def content(self, tool, **args):
        self.used.add(tool)
        began = time.monotonic()
        got = self.request("tools/call", {"name": tool, "arguments": args})
        self.slowest = max(self.slowest, (time.monotonic() - began, tool))
        if got.get("isError"):
            raise ToolError(f"{tool} {json.dumps(args)}: {got['content'][0].get('text')}")
        return got["content"]

    def __call__(self, tool, **args):
        """Call a tool. Its JSON, or its text when it isn't JSON."""
        text = self.content(tool, **args)[0].get("text", "")
        try:
            return json.loads(text)
        except ValueError:
            return text

    def refused(self, tool, **args):
        """The error text of a call that must fail."""
        try:
            got = self(tool, **args)
        except ToolError as e:
            return str(e)
        raise Failed(f"{tool} {json.dumps(args)} should have been refused, but answered {str(got)[:200]}")

    def value(self, address):
        got = self("get_parameters", addresses=[address])[address]
        expect(got is not None, f"no parameter {address}")
        return got["value"]

    def picture(self, width=320):
        """A snapshot as (PNG bytes, width, height, rows of RGB tuples)."""
        png = base64.b64decode(self.content("snapshot", width=width)[0]["data"])
        return (png, *read_png(png))

    def close(self):
        self.process.stdin.close()
        try:
            self.process.wait(5)
        except subprocess.TimeoutExpired:
            self.process.kill()
            raise Failed("lavmfx-mcp didn't end when its input closed") from None


# --- Test media -------------------------------------------------------------


def read_png(data):
    """(width, height, rows) of an 8-bit RGB or RGBA PNG; rows hold (r, g, b)."""
    expect(data[:8] == b"\x89PNG\r\n\x1a\n", "not a PNG")
    at, packed = 8, b""
    while at < len(data):
        size, kind = struct.unpack(">I4s", data[at : at + 8])
        body = data[at + 8 : at + 8 + size]
        if kind == b"IHDR":
            w, h, depth, colour = struct.unpack(">IIBB", body[:10])
        elif kind == b"IDAT":
            packed += body
        at += 12 + size
    expect(depth == 8 and colour in (2, 6), f"PNG with depth {depth}, colour type {colour}")
    n = 3 if colour == 2 else 4
    raw, stride, rows, above = zlib.decompress(packed), w * n, [], bytes(w * n)
    for y in range(h):
        kind = raw[y * (stride + 1)]
        line = bytearray(raw[y * (stride + 1) + 1 : (y + 1) * (stride + 1)])
        for i in range(stride if kind else 0):
            a, b = line[i - n] if i >= n else 0, above[i]
            c = above[i - n] if i >= n else 0
            if kind == 1:
                add = a
            elif kind == 2:
                add = b
            elif kind == 3:
                add = (a + b) // 2
            else:
                p = a + b - c
                near = (abs(p - a), abs(p - b), abs(p - c))
                add = (a, b, c)[near.index(min(near))]
            line[i] = (line[i] + add) & 255
        above = bytes(line)
        rows.append([tuple(above[i : i + 3]) for i in range(0, stride, n)])
    return w, h, rows


def write_png(path, w, h, colour):
    write_png_rows(path, w, h, (b"\0" + bytes(colour) * w) * h)


def ppm_to_png(ppm, png):
    data = ppm.read_bytes()
    kind, w, h, top = data.split(maxsplit=4)[:4]
    expect((kind, top) == (b"P6", b"255"), f"{ppm.name}: not an 8-bit PPM")
    w, h = int(w), int(h)
    pixels = data[-w * h * 3 :]
    write_png_rows(png, w, h, b"".join(b"\0" + pixels[y * w * 3 : (y + 1) * w * 3] for y in range(h)))


def write_png_rows(path, w, h, rows):
    chunk = lambda k, d: struct.pack(">I", len(d)) + k + d + struct.pack(">I", zlib.crc32(k + d))
    path.write_bytes(
        b"\x89PNG\r\n\x1a\n"
        + chunk(b"IHDR", struct.pack(">IIBBBBB", w, h, 8, 2, 0, 0, 0))
        + chunk(b"IDAT", zlib.compress(rows))
        + chunk(b"IEND", b"")
    )


def average(rows):
    n = len(rows) * len(rows[0])
    return tuple(sum(p[c] for r in rows for p in r) / n for c in range(3))


def difference(a, b):
    """Mean difference per channel of two pictures' rows, 0..255."""
    total = sum(abs(x - y) for ra, rb in zip(a, b) for p, q in zip(ra, rb) for x, y in zip(p, q))
    return total / (len(a) * len(a[0]) * 3)


# name: (file, ffmpeg arguments). Every sound track is silence.
VIDEOS = {
    "H.264 with sound": ("h264.mp4", "-c:v libx264 -preset ultrafast -pix_fmt yuv420p -c:a aac"),
    "HEVC": ("hevc.mp4", "-c:v libx265 -preset ultrafast -x265-params log-level=error -pix_fmt yuv420p -an"),
    "VP9 (WebM)": ("vp9.webm", "-c:v libvpx-vp9 -deadline realtime -cpu-used 8 -pix_fmt yuv420p -an"),
    "ProRes": ("prores.mov", "-c:v prores_ks -profile:v 0 -an"),
    "HAP": ("hap.mov", "-c:v hap -an"),
    "MJPEG (AVI)": ("mjpeg.avi", "-c:v mjpeg -q:v 4 -pix_fmt yuvj420p -an"),
    "GIF": ("anim.gif", "-r 10 -an"),
}


class Media:
    def __init__(self, folder, ffmpeg):
        self.folder, self.ffmpeg, self.failed = folder, ffmpeg, {}
        folder.mkdir(parents=True, exist_ok=True)
        self.red = folder / "red é ü.png"  # a name with letters outside ASCII, on purpose
        self.green = folder / "green.png"
        write_png(self.red, 320, 180, (220, 20, 20))
        write_png(self.green, 320, 180, (20, 200, 20))
        self.wav = folder / "silence.wav"
        with wave.open(str(self.wav), "wb") as w:
            w.setparams((2, 2, 48000, 0, "NONE", ""))
            w.writeframes(bytes(4 * 48000 * 2))
        if ffmpeg:
            jobs = {n: self._start(f, a) for n, (f, a) in VIDEOS.items()}
            for name, job in jobs.items():
                err = job.communicate(timeout=60)[1].decode(errors="replace")
                if job.returncode:
                    self.failed[name] = (err.strip().splitlines() or ["ffmpeg failed"])[-1]

    def _start(self, file, args):
        # A moving picture that is never dark, 640×360 (HAP needs multiples of 4), 4 s.
        cmd = [self.ffmpeg, "-loglevel", "error", "-nostdin", "-y"]
        cmd += ["-f", "lavfi", "-i", "testsrc2=size=640x360:rate=30:duration=4"]
        cmd += ["-f", "lavfi", "-i", "anullsrc=r=48000:cl=stereo:d=4", "-shortest", *args.split()]
        return subprocess.Popen(cmd + [str(self.folder / file)], stdout=subprocess.DEVNULL, stderr=subprocess.PIPE)

    def video(self, name="H.264 with sound"):
        if not self.ffmpeg:
            raise NotChecked("no ffmpeg program to make test videos with (give one with --ffmpeg)")
        if name in self.failed:
            raise NotChecked(f"this ffmpeg can't make the file: {self.failed[name]}")
        return str(self.folder / VIDEOS[name][0])


# --- The checks -------------------------------------------------------------

CHECKS = []
PLASMA = "ISF/Plasma Flow"  # a moving generated picture that ships with the app
SMALL = 160  # snapshot width for comparing pictures


def check(name):
    """Add a function to the checks, in this order. It may return a detail for the report."""

    def add(f):
        CHECKS.append((name, f))
        return f

    return add


class Run:
    """What the checks share."""

    def __init__(self, o, out):
        self.o, self.out = o, out
        self.exe, self.mcp_exe = find_programs(o.bin)
        self.home = Path(tempfile.mkdtemp(prefix="lavmfx-mcp-check-"))
        self.media = Media(self.home / "media", find_ffmpeg(o.ffmpeg))
        self.app = App(self.exe, self.home, o.backend)
        self.mcp = None
        self.used, self.tools, self.slowest = set(), [], (0.0, "")

    def start(self):
        """Start the app and a new MCP server for it."""
        took = self.app.start()
        self.connect()
        return took

    def connect(self):
        self.disconnect()
        self.mcp = Mcp(self.mcp_exe, self.app.url)
        self.mcp.used, self.tools = self.used, self.mcp.tools

    def disconnect(self):
        if self.mcp:
            self.slowest = max(self.slowest, self.mcp.slowest)
            mcp, self.mcp = self.mcp, None
            mcp.close()

    def fresh(self):
        self.mcp("new_composition", discard_unsaved=True)
        return self.mcp

    def layer(self, n):
        return self.mcp("get_overview")["layers"][n - 1]

    def position(self, layer, column):
        return self.mcp.value(f"/composition/layers/{layer}/clips/{column}/transport/position")

    def wait(self, what, test, seconds=8.0):
        """`test()` until it answers something true."""
        end = time.monotonic() + seconds
        while True:
            got = test()
            if got:
                return got
            expect(time.monotonic() < end, f"{what}: not within {seconds:g} s")
            time.sleep(0.05)

    def lit(self, width=SMALL):
        """Wait for a picture that isn't black; its rows."""
        return self.wait("a picture that isn't black", lambda: self.not_black(width))

    def not_black(self, width=SMALL):
        rows = self.mcp.picture(width)[3]
        return rows if any(max(p) > 12 for r in rows for p in r) else None

    def play(self, layer, column, **what):
        self.mcp("load_clip", layer=layer, column=column, play=True, **what)

    def decoder(self, file):
        """How the app decodes `file`, from its log."""
        found = re.findall(rf"Layer \d+: {re.escape(Path(file).name)} · (.*)", self.app.log())
        return found[-1] if found else "decoder not in the log"


@check("MCP: handshake and tool list")
def handshake(t):
    expect(t.mcp.server["serverInfo"]["name"] == "lavmfx", f"server info: {t.mcp.server}")
    expect(len(t.tools) > 30, f"only {len(t.tools)} tools")
    return f"{len(t.tools)} tools, version {t.mcp.server['serverInfo']['version']}"


@check("Overview of an empty composition")
def empty(t):
    o = t.mcp("get_overview")
    expect(len(o["layers"]) == 3 and o["columns"] == 8, f"layers {len(o['layers'])}, columns {o['columns']}")
    expect(average(t.mcp.picture(SMALL)[3]) == (0, 0, 0), "the picture isn't black")


@check("Wrong calls are refused with a reason")
def errors(t):
    m = t.mcp
    for tool, args, reason in [
        ("trigger", {"address": "/composition/nonsense"}, "unknown address"),
        ("set_parameter", {"address": "/composition/nonsense", "value": 1}, "unknown address"),
        ("load_clip", {"layer": 1, "column": 1, "file": str(t.home / "no such file.mp4")}, "no such file"),
        ("load_clip", {"layer": 1, "column": 1, "source": "No Such Source"}, "no source named"),
        ("load_clip", {"layer": 99, "column": 1, "source": "Checkered"}, "3 layers"),
        ("add_effect", {"target": "/composition/layers/1", "effect": "No Such Effect"}, "No Such Effect"),
        ("open_composition", {"file": str(t.home / "nothing.lavmfx")}, "no such file"),
        ("edit_bins", {"action": "explode"}, "unknown action"),
        ("set_outputs", {"mode": "fullscreen", "display": 99}, "display must be"),
        ("set_parameter", {"address": "/composition/layers/1/video/opacity", "value": "loud"}, "a number"),
        ("set_parameter", {"address": "/composition/layers/1/video/mixer/blendmode", "value": "Nope"}, "one of"),
        ("edit_signals", {"action": "add", "type": "value", "nme": "typo"}, "no 'nme'"),
        ("edit_mixers", {"action": "add", "a": {"layer": 1}, "b": {"layer": 1}}, "different"),
        ("connect_clip", {"layer": 9, "column": 1}, "no layer 9"),
        ("cue", {"layer": 1, "action": "jump", "cue": 1}, "no clip"),
    ]:
        got = m.refused(tool, **args)
        expect(reason in got, f"{tool}: expected {reason!r} in: {got}")
    expect(m("get_parameters", addresses=["/composition/nonsense"])["/composition/nonsense"] is None, "not null")


def plays(name):
    def f(t):
        file = t.media.video(name)
        t.fresh()
        t.play(1, 1, file=file)
        t.wait("the playhead moves", lambda: t.position(1, 1) > 0)
        a = t.lit()
        t.wait("the picture moves", lambda: difference(a, t.mcp.picture(SMALL)[3]) > 0.5)
        # Real time: the playhead against the clock, before the 4 s clip loops.
        t.mcp("connect_clip", layer=1, column=1)
        t.wait("the clip starts again", lambda: 0 < t.position(1, 1) < 1500)
        p, began = t.position(1, 1), time.monotonic()
        time.sleep(1)
        speed = (t.position(1, 1) - p) / 1000 / (time.monotonic() - began)
        expect(0.85 < speed < 1.15, f"plays at {speed:.2f}× its speed")
        return t.decoder(file)

    return f


for _name in VIDEOS:
    check(f"Plays: {_name}")(plays(_name))


@check("Plays: PNG with é ü in its name")
def still(t):
    t.fresh()
    t.play(1, 1, file=str(t.media.red))
    r, g, b = average(t.lit())
    expect(r > 4 * g and r > 4 * b, f"not red: {r:.0f}, {g:.0f}, {b:.0f}")


@check("Plays: WAV (silence)")
def sound(t):
    t.fresh()
    t.play(1, 1, file=str(t.media.wav))
    t.wait("the playhead moves", lambda: t.position(1, 1) > 200)
    bad = [l for l in t.app.log().splitlines() if t.media.wav.name in l and ("WARN" in l or "ERROR" in l)]
    expect(not bad, "\n".join(bad))
    found = re.findall(r"audio output: (.*\(\d+ ch, \d+ Hz\))", t.app.log())
    return f"output {found[-1]}" if found else "no audio output device"


@check("Parameters: read, set, patch")
def parameters(t):
    m = t.fresh()
    names = m("list_parameters", filter="layers/2/video/opacity")
    expect(names["addresses"] == ["/composition/layers/2/video/opacity"], f"list: {names}")
    m("set_parameter", address="/composition/tempocontroller/tempo", value=93.5)
    expect(abs(m("get_overview")["bpm"] - 93.5) < 0.01, "tempo not set")
    m("set_parameter", address="/composition/layers/2/video/opacity", value=0.25, normalized=True)
    expect(abs(t.layer(2)["opacity"] - 0.25) < 1e-6, "opacity not set")
    m("set_parameter", address="/composition/layers/2/video/blendmode", value="Multiply")
    expect(m.value("/composition/layers/2/video/blendmode") == "Multiply", "blend mode not set")
    m("set_parameter", address="/composition/layers/2/bypassed", value=True)
    expect(t.layer(2)["bypassed"] is True, "bypass not set")
    m("patch_object", path="layers/2", patch={"video": {"opacity": {"value": 0.75}}, "bypassed": {"value": False}})
    now = t.layer(2)
    expect(now["bypassed"] is False and abs(now["opacity"] - 0.75) < 1e-6, f"patch: {now}")
    expect(m("get_object", path="layers/2")["video"]["opacity"]["value"] == now["opacity"], "get_object differs")


@check("Undo and redo")
def undo(t):
    m = t.fresh()
    m("add_layer")
    expect(len(m("get_overview")["layers"]) == 4, "no fourth layer")
    m("undo")
    expect(len(m("get_overview")["layers"]) == 3, "undo didn't remove it")
    m("redo")
    expect(len(m("get_overview")["layers"]) == 4, "redo didn't bring it back")


@check("Grid: columns, layers, stop all")
def grid(t):
    m = t.fresh()
    m("load_clip", layer=1, column=2, file=str(t.media.red))
    m("load_clip", layer=2, column=2, source="Checkered")
    m("connect_column", column=2)
    t.wait("both clips play", lambda: t.layer(1)["playing"] and t.layer(2)["playing"])
    t.lit()
    m("disconnect_all")
    expect(not any(l["playing"] for l in m("get_overview")["layers"]), "a clip still plays")
    t.wait("the picture goes black", lambda: not t.not_black())
    expect(m("add_column", position=1)["column"] == 1, "new column's number")
    expect(m("get_overview", layer=1)["layers"][0]["clips"][0]["column"] == 3, "the clip didn't move over")
    m("remove_column", column=1)
    expect(m("add_layer", position=1)["layer"] == 1, "new layer's number")
    expect(t.layer(2)["filled_slots"] == 1, "the layer didn't move up")
    m("remove_layer", layer=1)
    expect(len(m("get_overview")["layers"]) == 3, "layer not removed")


@check("Video effect changes the picture")
def effect(t):
    m = t.fresh()
    t.play(1, 1, file=str(t.media.green))
    before = t.lit()
    at = m("add_effect", target="/composition/layers/1", effect="Colorize")
    expect(m("list_parameters", filter=at["address"])["total"] > 3, "no parameters at its address")
    t.wait("the picture changes", lambda: difference(before, m.picture(SMALL)[3]) > 5)
    m("remove_effect", target="/composition/layers/1", index=at["index"])
    t.wait("the old picture is back", lambda: difference(before, m.picture(SMALL)[3]) < 1)


@check("Every video effect draws without an error")
def all_effects(t):
    m = t.fresh()
    t.play(1, 1, source="Checkered")
    t.lit(16)
    # A second Transform can be added but not removed.
    every = [e for group in m("list_effects").values() for e in group if e["renders"] and e["name"] != "Transform"]
    mark, slow, black = len(t.app.log()), [], []
    for e in every:
        began = time.monotonic()
        try:
            at = m("add_effect", target="/composition/layers/1", effect=e["name"])
            m.picture(16)
            time.sleep(0.02)
            if not t.not_black(16):
                black.append(e["name"])
            m("remove_effect", target="/composition/layers/1", index=at["index"])
        except Failed as err:
            raise Failed(f"{e['name']}: {err}") from None
        slow.append((time.monotonic() - began, e["name"]))
    bad = [l for l in t.app.log()[mark:].splitlines() if "ERROR" in l]
    expect(not bad, "\n".join(bad[:10]))
    worst = max(slow)
    return f"{len(every)} effects; slowest {worst[1]} {worst[0]:.2f} s; black at its defaults: {', '.join(black) or 'none'}"


@check("Every source draws without an error")
def all_sources(t):
    m = t.fresh()
    groups = m("list_sources")
    every = [s if isinstance(s, str) else s["name"] for group in groups.values() for s in group]
    mark, black = len(t.app.log()), []
    for s in every:
        try:
            t.play(1, 1, source=s)
            for _ in range(10):
                if t.not_black(64):
                    break
                time.sleep(0.03)
            else:
                black.append(s)
        except Failed as err:
            raise Failed(f"{s}: {err}") from None
    bad = [l for l in t.app.log()[mark:].splitlines() if "ERROR" in l]
    expect(not bad, "\n".join(bad[:10]))
    expect(len(black) < len(every) / 2, f"black: {', '.join(black)}")
    return f"{len(every)} sources; black at their defaults: {', '.join(black) or 'none'}"


@check("Audio effects")
def audio_effects(t):
    m = t.fresh()
    names = m("list_audio_effects")
    for n in names:
        at = m("add_audio_effect", target="/composition/layers/1", effect=n)
        expect(m("list_parameters", filter=at["address"])["total"] > 0, f"{n}: no parameters")
    for _ in names:
        m("remove_audio_effect", target="/composition/layers/1", index=1)
    t.play(1, 1, file=t.media.video())
    # The sound is found while the clip loads, a moment after its slot is filled.
    t.wait("the clip has sound", lambda: m("list_parameters", filter="layers/1/clips/1/audio/")["total"])
    m("add_audio_effect", target="/composition/layers/1/clips/1", effect="LowPass")
    return ", ".join(names)


@check("Cue points")
def cues(t):
    m = t.fresh()
    t.play(1, 1, file=t.media.video())
    t.wait("the playhead moves", lambda: t.position(1, 1) > 1000)
    m("cue", layer=1, action="set")
    at = t.position(1, 1)
    time.sleep(0.8)
    m("cue", layer=1, action="jump", cue=1)
    t.wait("the playhead is back at the cue", lambda: abs(t.position(1, 1) - at) < 400, 1)
    expect("isn't set" in m.refused("cue", layer=1, action="jump", cue=5), "jumped to a cue that isn't there")


@check("Save, open, unsaved changes")
def files(t):
    m = t.fresh()
    m("load_clip", layer=2, column=3, file=str(t.media.red))
    m("load_clip", layer=1, column=1, source=PLASMA)
    file = t.home / "show é.lavmfx"
    expect("unsaved" in m.refused("new_composition"), "new without a warning")
    expect(Path(m("save_composition", file=str(file))["file"]).name == file.name, "saved under another name")
    m("new_composition")
    m("add_layer")
    expect("exists" in m.refused("save_composition", file=str(file)), "replaced a file without asking")
    expect("unsaved" in m.refused("open_composition", file=str(file)), "opened over unsaved changes")
    m("open_composition", file=str(file), discard_unsaved=True)
    o = m("get_overview", layer=2)
    expect(len(o["layers"]) == 3 and o["layers"][1]["clips"][0]["column"] == 3, f"opened: {o}")
    m("connect_clip", layer=2, column=3)
    r, g, _ = average(t.lit())
    expect(r > 4 * g, "the saved clip doesn't play")


@check("Parameter cues")
def show_cues(t):
    m = t.fresh()
    # Cues are recorded in the app only, so put two into a saved file.
    file = t.home / "cues.lavmfx"
    m("save_composition", file=str(file))
    saved = json.loads(file.read_text(encoding="utf-8"))
    values = lambda v: [{"address": "/composition/layers/1/video/opacity", "value": v}]
    saved["composition"]["cuelist"] = {
        "next_id": 3,
        "cues": [
            {"id": 1, "name": "Low", "fade": 0.3, "values": values(0.2)},
            {"id": 2, "name": "High", "fade": 0.0, "values": values(0.9)},
        ],
    }
    file.write_text(json.dumps(saved), encoding="utf-8")
    m("open_composition", file=str(file), discard_unsaved=True)
    expect([c["name"] for c in m("show_cue", action="list")["cues"]] == ["Low", "High"], "cue list")
    near = lambda v: lambda: abs(t.layer(1)["opacity"] - v) < 1e-3
    m("show_cue", action="go")
    t.wait("cue 1's value", near(0.2), 2)
    m("show_cue", action="go", cue=2)
    t.wait("cue 2's value", near(0.9), 2)
    m("show_cue", action="back")
    t.wait("cue 1's value again", near(0.2), 2)


@check("Media Bin")
def bins(t):
    m = t.fresh()
    n = m("edit_bins", action="new", name="Test")["bin"]
    missing = str(t.home / "missing.mp4")
    got = m("edit_bins", action="add_files", bin="Test", files=[str(t.media.red), str(t.media.green), missing])
    expect(got["slots"] == [1, 2] and got["skipped"] == [missing], f"add_files: {got}")
    m("load_clip", layer=1, column=1, source="Checkered")
    expect(m("edit_bins", action="copy_clip", bin=n, layer=1, column=1)["slot"] == 3, "copied to another slot")
    m("edit_bins", action="set", bin=n, voice="Mono", layers=[3])
    m("trigger", address=f"/composition/bins/{n}/clips/2/connect")
    clips = lambda: m("get_bins")["bins"][0]["pages"][0]["clips"]
    t.wait("slot 2 plays", lambda: clips()[1]["playing"])
    r, g, _ = average(t.lit())
    expect(g > 4 * r, "the bin's green picture isn't shown")
    m("edit_bins", action="remove_clips", bin=n, slots=[1])
    expect(clips()[0] is None, "no empty slot left")
    m("edit_bins", action="close_gaps", bin=n)
    expect([c["name"] for c in clips()][0] == "green", "the gap is still there")
    m("edit_bins", action="add_page", bin=n, name="Two")
    m("edit_bins", action="remove_page", bin=n, page=2)
    second = m("edit_bins", action="new", name="Second")["bin"]
    m("edit_bins", action="remove", bin=second)
    expect(len(m("get_bins")["bins"]) == 1, "bin not removed")


@check("Signals: values, formulas, LFO, sequencer, panel, bind")
def signals(t):
    m = t.fresh()
    add = lambda **k: m("edit_signals", action="add", **k)["name"]
    out = lambda n: next(s for s in m("get_signals") if s["name"] == n)["out"]
    add(type="value", name="fader", value=0.5)
    add(type="formula", name="half", formula="fader * 0.5")
    add(type="math", name="maths", **{"from": "fader", "math": [{"op": "multiply", "by": 0.5}, {"op": "invert"}]})
    t.wait("the formula's value", lambda: abs(out("half") - 0.25) < 1e-6, 2)
    expect(abs(out("maths") - 0.75) < 1e-6, f"math: {out('maths')}")
    opacity = "/composition/layers/2/video/opacity"
    m("edit_signals", action="bind", address=opacity, signal="half")
    t.wait("the bound parameter follows", lambda: abs(m.value(opacity) - 0.25) < 1e-3, 2)
    m("edit_signals", action="set", name="fader", value=1.0)
    t.wait("it follows a change", lambda: abs(m.value(opacity) - 0.5) < 1e-3, 2)
    m("edit_signals", action="unbind", address=opacity)
    add(type="lfo", name="wobble", wave="sine", unit="seconds", length=0.5)
    m("edit_signals", action="bind", address=opacity, signal="wobble")
    seen = []
    for _ in range(20):
        seen.append(m.value(opacity))
        time.sleep(0.03)
    expect(max(seen) - min(seen) > 0.5, f"the LFO barely moves the parameter: {min(seen):.2f}..{max(seen):.2f}")
    add(type="sequencer", name="steps")
    steps = set()
    for _ in range(12):
        steps.add(next(s for s in m("get_signals") if s["name"] == "steps")["step"])
        time.sleep(0.06)
    expect(len(steps) > 2, f"the sequencer stands still: {steps}")
    add(type="looper", name="loop")
    add(type="panel", name="desk")
    add(type="control", panel="desk", kind="toggle", name="lamp")
    m("trigger", address="/composition/signals/desk/lamp")
    desk = m("edit_signals", action="export", name="desk")["panel"]
    expect(desk["controls"][0]["value"]["value"] is True, "the toggle didn't switch on")
    m("edit_signals", action="import", panel=desk)
    expect(sum(s["type"] == "panel" for s in m("get_signals")) == 2, "panel not imported")
    m("edit_signals", action="remove", name="wobble")


@check("Sender: a signal goes out as OSC")
def sender(t):
    m = t.fresh()
    with socket.socket(socket.AF_INET, socket.SOCK_DGRAM) as s:
        s.bind(("127.0.0.1", 0))
        s.settimeout(3)
        m("edit_signals", action="add", type="value", name="out", value=0.1)
        host = f"127.0.0.1:{s.getsockname()[1]}"
        n = m("edit_signals", action="send", signal="out", to="osc", osc_address="/check", host=host)["sender"]
        expect(m("get_senders")[0]["osc_address"] == "/check", "not in get_senders")
        m("edit_signals", action="set", name="out", value=0.75)
        end = time.monotonic() + 3
        try:
            while True:
                data = s.recv(2048)
                if data.startswith(b"/check\0") and abs(struct.unpack(">f", data[-4:])[0] - 0.75) < 1e-4:
                    break
                expect(time.monotonic() < end, f"last message: {data!r}")
        except socket.timeout:
            raise Failed("no OSC message arrived") from None
        m("edit_signals", action="set_sender", sender=n, enabled=False)
        m("edit_signals", action="unsend", sender=n)
        expect(m("get_senders") == [], "sender not removed")


@check("Mixer: fade between two layers")
def mixers(t):
    m = t.fresh()
    t.play(1, 1, file=str(t.media.red))
    t.play(2, 1, file=str(t.media.green))
    n = m("edit_mixers", action="add", name="AB", a={"layer": 1}, b={"layer": 2}, time=0.3)["mixer"]
    one = lambda: m("get_mixers")["mixers"][0]
    red = lambda: (lambda c: c[0] > 4 * c[1])(average(t.lit()))
    t.wait("side A alone", red, 3)
    m("trigger", address=f"{one()['address']}/fade")
    t.wait("the fade ends", lambda: one()["fader"] == 1.0 and one()["fading_to"] is None, 3)
    t.wait("side B alone", lambda: not red(), 3)
    m("edit_mixers", action="set", mixer=n, curve_a="Gentle")
    m("edit_mixers", action="remove", mixer=n)
    expect(m("get_mixers")["mixers"] == [], "mixer not removed")


@check("Show timeline: edit and play")
def timeline(t):
    m = t.fresh()
    edit = lambda action, **k: m("edit_timeline", action=action, **k)
    track = edit("add_track", layer=2)["track"]
    a = edit("add_clip", track=track, file=str(t.media.red), start=0, length=4)["id"]
    b = edit("split_clip", id=a, time=2)["id"]
    edit("remove_clip", id=b)
    edit("add_clip", track=track, file=str(t.media.green), start=2, length=2)
    lane = edit("add_lane", address="/composition/layers/2/video/opacity")["lane"]
    edit("add_key", lane=lane, time=0, value=0.8)
    edit("add_key", lane=lane, time=4, value=1.0)
    m("timeline_transport", action="seek", time=1.2)
    m("timeline_transport", action="play")
    colour = lambda i: lambda: (lambda c: c[i] > 4 * c[1 - i])(average(t.lit()))
    t.wait("the first clip shows", colour(0), 3)
    t.wait("the second clip follows", colour(1), 4)
    now = m("get_timeline")
    expect(now["playing"] and now["time"] > 1.9, f"playing {now['playing']}, time {now['time']}")
    expect(0.85 < m.value("/composition/layers/2/video/opacity") <= 1.0, "the lane doesn't move the opacity")
    m("timeline_transport", action="stop")
    expect(not m("get_timeline")["playing"], "still playing")


@check("Show timeline: render to a file")
def render(t):
    m = t.fresh()
    m("edit_timeline", action="add_track", layer=1)
    m("edit_timeline", action="add_clip", track=1, source=PLASMA, start=0, length=1)
    began = time.monotonic()
    m("timeline_transport", action="render")
    t.wait("the render ends", lambda: m("get_timeline")["rendering"] is None, 60)
    took = time.monotonic() - began
    made = [p for p in t.home.rglob("*show*.mov")]
    expect(len(made) == 1 and made[0].stat().st_size > 10_000, f"files made: {[p.name for p in made]}")
    m("timeline_transport", action="stop")
    t.play(2, 1, file=str(made[0]))
    t.lit()
    return f"1 s at 1080p in {took:.1f} s; {t.decoder(made[0])}"


@check("Outputs: read, test card, displays")
def outputs(t):
    m = t.mcp
    o = m("get_outputs")
    expect(o["mode"] == "disabled", f"an output is open: {o['mode']}")
    expect(m("set_outputs", test_card=True)["test_card"] is True, "test card not on")
    m("set_outputs", test_card=False)
    m("set_outputs", screen=1, slice=1, enabled=False)
    m("set_outputs", screen=1, slice=1, enabled=True)
    return ", ".join(f"{d['size'][0]}×{d['size'][1]}" for d in o["displays"]) or "no display found"


@check("Outputs: windowed, fullscreen and advanced")
def output_windows(t):
    if not t.o.outputs:
        raise NotChecked("opens windows on the screen: run with --outputs")
    m = t.fresh()
    t.play(1, 1, source=PLASMA)
    mark = len(t.app.log())
    try:
        m("set_outputs", test_card=True)
        for d in m("get_outputs")["displays"]:
            for mode in ("windowed", "fullscreen"):
                got = m("set_outputs", mode=mode, display=d["display"])
                expect((got["mode"], got["display"]) == (mode, d["display"]), f"{mode}: {got}")
                time.sleep(1.5)
                a = m.picture(SMALL)[3]
                t.wait(f"the picture still moves ({mode})", lambda: difference(a, m.picture(SMALL)[3]) > 0.2, 3)
        m("set_outputs", mode="advanced")
        time.sleep(1.5)
    finally:
        m("set_outputs", mode="disabled", test_card=False)
    bad = [l for l in t.app.log()[mark:].splitlines() if "ERROR" in l or "watchdog" in l]
    expect(not bad, "\n".join(bad[:10]))


@check("Steady frames while playing (10 s, no hitch)")
def steady(t):
    """Playback with signals and links running: no UI frame step over the
    app's hitch limit (it stalls the outputs too)."""
    m = t.fresh()
    t.play(1, 1, file=t.media.video())
    t.play(2, 1, source=PLASMA)
    t.wait("the playhead moves", lambda: t.position(1, 1) > 0)
    m("edit_signals", action="add", type="lfo", name="sway", wave="sine", unit="seconds", length=0.7)
    m("edit_signals", action="bind", address="/composition/layers/2/video/opacity", signal="sway")
    m("edit_signals", action="add", type="panel", name="pads")
    for n, address in enumerate(
        [
            "/composition/layers/1/autopilot/next",
            "/composition/selectedlayer/autopilot/off",
            "/composition/tempocontroller/resync",
            "/composition/connectnextcolumn",
            "/composition/bypassed",
        ]
    ):
        m("edit_signals", action="add", type="control", panel="pads", kind="button", name=f"pad{n}")
        m("edit_signals", action="bind", address=address, signal=f"pad{n}")
    time.sleep(2)  # loading and first frames may be slow; not counted
    before = m("get_overview")["performance"]
    time.sleep(10)
    after = m("get_overview")["performance"]
    new = after["hitches"] - before["hitches"]
    expect(new == 0, f"{new} hitch(es) over {after['hitch_ms']:g} ms; the slowest so far: "
           f"'{after['worst_step']}' {after['worst_ms']} ms (the app's log names each)")
    return f"no step over {after['hitch_ms']:g} ms"


@check("Many quick clip changes (10 s)")
def stress(t):
    videos = []
    for name in VIDEOS:
        try:
            videos.append(t.media.video(name))
        except NotChecked:
            pass
    if not videos:
        raise NotChecked("no test videos")
    m = t.fresh()
    for layer in (1, 2, 3):
        for i in range(len(videos)):
            m("load_clip", layer=layer, column=i + 1, file=videos[(i + layer) % len(videos)])
    mark, count, end, worst = len(t.app.log()), 0, time.monotonic() + 10, 0.0
    while time.monotonic() < end:
        began = time.monotonic()
        m("connect_clip", layer=count % 3 + 1, column=(count * 5 // 3) % len(videos) + 1)
        m("get_overview")
        worst = max(worst, time.monotonic() - began)
        count += 1
        time.sleep(0.04)
    m("connect_column", column=1)
    t.wait("the clips play on", lambda: all(t.position(l, 1) > 0 for l in (1, 2, 3)))
    a = t.lit()
    t.wait("the picture moves", lambda: difference(a, m.picture(SMALL)[3]) > 0.5)
    bad = [l for l in t.app.log()[mark:].splitlines() if "ERROR" in l or "watchdog" in l]
    expect(not bad, "\n".join(bad[:10]))
    return f"{count} changes, longest wait {worst * 1000:.0f} ms"


@check("Full-size snapshot")
def snapshot(t):
    began = time.monotonic()
    png, w, h, _ = t.mcp.picture(1920)
    took = time.monotonic() - began
    expect((w, h) == (1920, 1080), f"{w}×{h}")
    (t.out / "snapshot.png").write_bytes(png)
    return "saved as snapshot.png: look at it"


# What each picture of the app's window opens first.
WINDOWS_SHOWN = {
    "main": {},
    "media-bin": {"LAVMFX_SCREENSHOT_BIN": "{files}"},
    "timeline": {"LAVMFX_SCREENSHOT_TIMELINE": "1", "LAVMFX_SCREENSHOT_SOURCES": "timeline"},
    "preferences-audio": {"LAVMFX_SCREENSHOT_PREFS": "audio"},
}


@check("Pictures of the app's window")
def window_pictures(t):
    files = [t.media.video(), t.media.video("HAP")]
    names = list(WINDOWS_SHOWN)
    for pair in (names[:2], names[2:]):
        apps = {}
        try:
            for name in pair:
                home = t.home / f"window-{name}"
                hooks = {k: v.format(files=os.pathsep.join(files)) for k, v in WINDOWS_SHOWN[name].items()}
                hooks["LAVMFX_SCREENSHOT"] = str(home / "window.ppm")
                apps[name] = App(t.exe, home, t.o.backend, files, hooks)
                apps[name].start()
            for name, app in apps.items():
                ppm = app.home / "window.ppm"
                t.wait(f"the picture of {name}", lambda: ppm.is_file() and ppm.stat().st_size > 1000, 20)
                time.sleep(0.3)  # until it is written completely
                ppm_to_png(ppm, t.out / f"window-{name}.png")
        finally:
            for app in apps.values():
                app.stop()
    return f"look at them: {', '.join(f'window-{n}.png' for n in names)}"


@check("The window closes while clips play")
def closes(t):
    if not WINDOWS:
        raise NotChecked("closing the window from outside is only built for Windows")
    t.mcp("save_composition", file=str(t.home / "last.lavmfx"), overwrite=True)
    status, took = t.app.close()
    expect(status == 0, f"exit status {status}")
    return f"in {took:.1f} s"


@check("Tools say so when the app isn't running")
def closed(t):
    t.app.stop()
    got = t.mcp.refused("get_overview")
    expect("can't reach LAVMFX" in got, got)


@check("Starts again and opens the last file")
def again(t):
    took = t.start()
    file = t.home / "show é.lavmfx"
    expect(file.is_file(), "no saved composition from the check before")
    t.mcp("open_composition", file=str(file))
    expect(t.layer(2)["filled_slots"] == 1, "its clip is missing")
    return f"in {took:.1f} s"


TASK = """Use only the lavmfx tools. LAVMFX is running with a new, empty composition. Do this:
1. Put the generated source "Checkered" into layer 2, column 1 and play it.
2. Set the tempo to 128 BPM.
3. Add an LFO signal named Pulse (sine, 2 beats long) and make it move the opacity of layer 2.
4. Take a snapshot and look at it.
Then answer with one line of JSON and nothing else:
{"done": true or false, "picture": "what the snapshot shows, in one sentence", "trouble": "anything about the tools that was unclear or failed, or an empty text"}"""


@check("Claude Code does a task through the server")
def claude(t):
    if not t.o.claude:
        raise NotChecked("uses the signed-in Claude account: run with --claude")
    program = shutil.which("claude")
    if not program:
        raise NotChecked("the claude program isn't on PATH")
    m = t.fresh()
    config = t.home / "mcp.json"
    config.write_text(json.dumps(client_config(t.mcp_exe, t.app.url)), encoding="utf-8")
    cmd = [program, "-p", "--output-format", "json", "--model", t.o.model, "--no-session-persistence"]
    cmd += ["--strict-mcp-config", "--mcp-config", str(config), "--allowedTools", "mcp__lavmfx"]
    cmd += ["--disallowedTools", "Bash,PowerShell,Edit,Write,NotebookEdit,WebFetch,WebSearch,Agent"]
    # Started from a Claude Code session, it must not take itself for a part of it.
    keep = ("CLAUDE_CONFIG_DIR", "CLAUDE_CODE_GIT_BASH_PATH", "CLAUDE_CODE_OAUTH_TOKEN")
    env = {k: v for k, v in os.environ.items() if not k.startswith("CLAUDE") or k in keep}
    try:
        got = subprocess.run(cmd, input=TASK.encode(), capture_output=True, timeout=300, cwd=t.home, env=env, check=False)
    except subprocess.TimeoutExpired:
        raise Failed("no answer within 5 minutes") from None
    text = got.stdout.decode(errors="replace")
    try:
        answer = json.loads(text)
    except ValueError:
        raise Failed(f"claude: {(text + got.stderr.decode(errors='replace'))[-1500:]}") from None
    said = str(answer.get("result", ""))
    if answer.get("is_error"):
        raise NotChecked(f"claude couldn't run: {said[:300]}")
    # Look for ourselves instead of believing the answer.
    o = m("get_overview")
    expect((o["layers"][1]["playing"] or {}).get("column") == 1, f"layer 2 doesn't play. Claude said: {said}")
    expect(abs(o["bpm"] - 128) < 0.01, f"tempo {o['bpm']}. Claude said: {said}")
    seen = [(time.sleep(0.05), m.value("/composition/layers/2/video/opacity"))[1] for _ in range(20)]
    expect(max(seen) - min(seen) > 0.3, f"the opacity doesn't move. Claude said: {said}")
    return f"{t.o.model}, {answer.get('num_turns')} turns, {answer.get('duration_ms', 0) / 1000:.0f} s. It said: {said}"


@check("Every tool was called")
def every_tool(t):
    left = [n for n in t.tools if n not in t.used]
    if left:
        raise NotChecked(f"never called: {', '.join(left)}")
    return f"slowest answer: {t.slowest[1]}, {t.slowest[0]:.2f} s"


@check("The app's log has no crash, error or freeze")
def log(t):
    bad = [l for l in t.app.log().splitlines() if re.search(r"\bERROR\b|panicked|crash in thread|watchdog:", l)]
    expect(not bad, "\n".join(bad[:20]))
    warnings = [l for l in t.app.log().splitlines() if re.search(r"\bWARN\b", l)]
    # Slow steps outside the steady check (loading, effects compiling): told, not failed.
    hitches = sum("hitch:" in l for l in warnings)
    return f"{len(warnings)} warnings, {hitches} of them hitches (app.log)" if warnings else None


# --- Report -----------------------------------------------------------------


def redact(text, home=None):
    """`text` without this computer's folders, user and computer name."""
    text = str(text)
    folders = [(home, "<test>"), (ROOT, "<repo>"), (tempfile.gettempdir(), "<temp>"), (Path.home(), "~")]
    for folder, short in folders:
        if folder:
            s = str(folder)
            for form in {s, s.replace("\\", "/"), s.replace("\\", "\\\\")}:
                text = re.sub(re.escape(form), lambda _: short, text, flags=re.I if WINDOWS else 0)
    for name, short in ((getpass.getuser(), "<user>"), (socket.gethostname(), "<computer>")):
        if len(name) > 2:
            text = re.sub(rf"(?<!\w){re.escape(name)}(?!\w)", short, text, flags=re.I)
    return text


def facts(t):
    """What the report says about this computer and build."""
    log = t.app.log()
    find = lambda pattern: (re.findall(pattern, log) or ["not in the log"])[0]
    git = subprocess.run(["git", "-C", str(ROOT), "describe", "--always", "--dirty"], capture_output=True, check=False)
    return {
        "date": time.strftime("%Y-%m-%d %H:%M"),
        "commit": git.stdout.decode().strip(),
        "program": find(r"\] (LAVMFX \d.*)"),
        "programs from": str(t.exe.parent),
        "system": f"{platform.system()} {platform.release()} ({platform.version()})",
        "GPU": find(r"\] GPU: (.* · .*)"),
        "ffmpeg program": t.media.ffmpeg or "none",
        "options": f"backend {t.o.backend or 'default'}, outputs {t.o.outputs}, claude {t.o.claude}",
    }


def report(t, results):
    counts = {k: sum(r["result"] == k for r in results) for k in ("PASS", "FAIL", "NOT CHECKED")}
    summary = ", ".join(f"{n} {k}" for k, n in counts.items())
    about = facts(t)
    cell = lambda s: (s or "").replace("|", "\\|").replace("\n", " ")
    lines = [f"# LAVMFX MCP check: {summary}", ""]
    lines += [f"- {k}: {v}" for k, v in about.items()]
    lines += ["", "| Result | Check | Seconds | Detail |", "|---|---|---|---|"]
    lines += [f"| {r['result']} | {r['check']} | {r['seconds']:.1f} | {cell(r['detail'])[:400]} |" for r in results]
    for r in results:
        if r["result"] == "FAIL":
            lines += ["", f"## FAIL: {r['check']}", "", "```", r["detail"] or "", "```"]
    clean = lambda text: redact(text, t.home)
    (t.out / "report.md").write_text(clean("\n".join(lines) + "\n"), encoding="utf-8")
    data = json.dumps({"summary": counts, "about": about, "results": results}, indent=2, ensure_ascii=False)
    (t.out / "report.json").write_text(clean(data), encoding="utf-8")
    (t.out / "app.log").write_text(clean(t.app.log()), encoding="utf-8")
    return counts, summary


def run(o):
    out = Path(o.out).resolve() if o.out else Path(tempfile.mkdtemp(prefix="lavmfx-mcp-report-"))
    out.mkdir(parents=True, exist_ok=True)
    t = Run(o, out)
    results, starts = [], 0

    def one(name, f):
        began = time.monotonic()
        try:
            result, detail = "PASS", f(t)
        except NotChecked as e:
            result, detail = "NOT CHECKED", str(e)
        except Failed as e:
            result, detail = "FAIL", str(e)
        except Exception as e:  # noqa: BLE001 - a broken check is a failed check, the rest still runs
            result, detail = "FAIL", f"{type(e).__name__}: {e}"
        took = time.monotonic() - began
        if result == "FAIL" and t.mcp and t.app.process.poll() is None:
            try:
                (out / f"fail-{len(results) + 1}.png").write_bytes(t.mcp.picture(640)[0])
            except (Failed, OSError):
                pass
        results.append({"result": result, "check": name, "seconds": took, "detail": redact(detail or "", t.home)})
        print(f"{result:12} {name}{': ' + results[-1]['detail'] if detail else ''}", flush=True)
        return result

    try:
        if one("The app starts and answers", lambda t: f"in {t.start():.1f} s") == "PASS":
            for name, f in CHECKS:
                if t.o.only and t.o.only.lower() not in name.lower():
                    continue
                if f not in (closed, again, every_tool, log) and not t.app.answers():
                    results[-1]["result"] = "FAIL"
                    results[-1]["detail"] += " (after this the app had crashed or hung: see app.log)"
                    print(f"{'':12} … the app has crashed or hangs", flush=True)
                    t.app.stop()
                    starts += 1
                    if starts > 3 or one("The app starts after a crash", lambda t: t.start() and None) != "PASS":
                        break
                one(name, f)
    except KeyboardInterrupt:
        print("stopped")
    finally:
        try:
            t.disconnect()
        except (Failed, OSError):
            pass
        t.app.stop()
        counts, summary = report(t, results)
        if o.keep:
            print(f"kept: {t.home}")
        else:
            shutil.rmtree(t.home, ignore_errors=True)
    print(f"\n{summary}\nReport: {out / 'report.md'}")
    return 1 if counts["FAIL"] or not counts["PASS"] else 0


# --- serve / call -----------------------------------------------------------


def client_config(mcp, url):
    return {"mcpServers": {"lavmfx": {"command": str(mcp), "args": ["--url", url]}}}


def serve(o):
    exe, mcp = find_programs(o.bin)
    home = Path(tempfile.mkdtemp(prefix="lavmfx-mcp-serve-"))
    app = App(exe, home, o.backend)
    media = Media(home / "media", find_ffmpeg(o.ffmpeg))
    try:
        took = app.start()
        config = home / "mcp.json"
        config.write_text(json.dumps(client_config(mcp, app.url), indent=2), encoding="utf-8")
        state = {"mcp": str(mcp), "url": app.url, "pid": app.process.pid}
        STATE.write_text(json.dumps(state), encoding="utf-8")
        print(f"LAVMFX answers at {app.url} after {took:.1f} s")
        print(f"MCP config for a client: {config}")
        print(f"Test media:              {media.folder}")
        print(f"It ends after {o.minutes:g} minutes, or with: mcp-check.py stop", flush=True)
        app.process.wait(o.minutes * 60)
        print("the app was closed")
    except (subprocess.TimeoutExpired, KeyboardInterrupt):
        pass
    finally:
        app.stop()
        STATE.unlink(missing_ok=True)
        print(f"Settings, media and log are still in {home}")


def stop():
    """End the app that `serve` started; `serve` then ends too."""
    if not STATE.is_file():
        sys.exit("no app from `mcp-check.py serve` is running")
    state = json.loads(STATE.read_text(encoding="utf-8"))
    try:
        # Only if it still answers: its process number may belong to another program by now.
        urllib.request.urlopen(state["url"] + "/api/v1/product", timeout=5).read()
    except (urllib.error.URLError, OSError):
        sys.exit(f"nothing answers at {state['url']}")
    os.kill(state["pid"], signal.SIGTERM)


def call(o):
    if o.url:
        mcp, url = find_programs(o.bin)[1], o.url
    elif STATE.is_file():
        state = json.loads(STATE.read_text(encoding="utf-8"))
        mcp, url = state["mcp"], state["url"]
    else:
        sys.exit("no app from `mcp-check.py serve` is running (or give --url)")
    client = Mcp(mcp, url)
    args = Path(o.args[1:]).read_text(encoding="utf-8") if o.args.startswith("@") else o.args
    try:
        for part in client.content(o.tool, **json.loads(args)):
            if part["type"] == "image":
                Path(o.png).write_bytes(base64.b64decode(part["data"]))
                print(f"picture saved: {Path(o.png).resolve()}")
            else:
                print(part["text"])
    except Failed as e:
        sys.exit(str(e))
    finally:
        client.close()


def main():
    for stream in (sys.stdout, sys.stderr):
        stream.reconfigure(encoding="utf-8", errors="replace")
    p = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    p.add_argument("--bin", help="folder with the two programs (default: the newest build in app/target)")
    p.add_argument("--backend", choices=["vulkan", "dx12", "gl"], help="graphics API (WGPU_BACKEND; default: the app's)")
    p.add_argument("--ffmpeg", help="ffmpeg program that makes the test videos")
    p.add_argument("--out", help="report folder (default: a new one in the temporary folder)")
    p.add_argument("--outputs", action="store_true", help="also open output windows with the test card, for a few seconds")
    p.add_argument("--claude", action="store_true", help="also let Claude Code do a task (uses the signed-in account)")
    p.add_argument("--model", default="sonnet", help="model for --claude (default: %(default)s)")
    p.add_argument("--only", help="run only the checks whose name contains this text, e.g. 'steady'")
    p.add_argument("--keep", action="store_true", help="keep the test folder (settings, media, compositions)")
    sub = p.add_subparsers(dest="mode")
    s = sub.add_parser("serve", help="start the app and leave it open")
    s.add_argument("--minutes", type=float, default=30)
    sub.add_parser("stop", help="end the app that `serve` started")
    c = sub.add_parser("call", help="one tool call")
    c.add_argument("tool")
    c.add_argument("args", nargs="?", default="{}", help="arguments as JSON, or @file")
    c.add_argument("--url", help="another LAVMFX than the one `serve` started")
    c.add_argument("--png", default="snapshot.png", help="where a snapshot is saved")
    o = p.parse_args()
    # Being ended from outside must not leave the app behind.
    signal.signal(signal.SIGTERM, signal.default_int_handler)
    signal.signal(signal.SIGINT, signal.default_int_handler)
    if o.mode == "serve":
        serve(o)
    elif o.mode == "stop":
        stop()
    elif o.mode == "call":
        call(o)
    else:
        sys.exit(run(o))


if __name__ == "__main__":
    main()
