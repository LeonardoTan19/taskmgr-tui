"""Exercise live input and terminal output on Linux with a disposable PTY."""
import argparse
import contextlib
import itertools
import json
import math
import os
from pathlib import Path
import pty
import re
import resource
import select
import subprocess
import tempfile
import termios
import time


def p95(values):
    return sorted(values)[math.ceil(len(values) * .95) - 1]


def cpu():
    usage = resource.getrusage(resource.RUSAGE_CHILDREN)
    return usage.ru_utime + usage.ru_stime


def run(binary, root, size, interval, record):
    width, height = size
    config = root / "test.toml"
    config.write_text(f"""[intervals]
system = "{interval}"
processes = "{interval}"
disks = "{interval}"
networks = "{interval}"
gpus = "{interval}"
[record]
interval = "{interval}"
output_dir = "{root}"
[logging]
dir = "{root}"
""")
    master, slave = pty.openpty()

    def send(data, delay=.005):
        if data:
            os.write(master, data)
        end = time.monotonic() + delay
        while select.select([master], [], [], max(0, end - time.monotonic()))[0]:
            os.read(master, 65536)
            if time.monotonic() >= end:
                break

    start, before = time.monotonic(), cpu()
    with contextlib.ExitStack() as stack:
        stack.callback(os.close, master)
        stack.callback(os.close, slave)
        termios.tcsetwinsize(slave, (height, width))
        proc = stack.enter_context(subprocess.Popen(
            [binary, "--readonly", "--config", config], stdin=slave, stdout=slave,
            env=dict(os.environ, TERM="xterm-256color", RUST_LOG="ui_frame=trace",
                     XDG_DATA_HOME=str(root), XDG_STATE_HOME=str(root))))
        stack.callback(proc.kill)
        send(b"", .5)
        send(b"o" if record else b"", .1)
        # Scroll three rows at a time, then drag the thumb between both ends.
        send(b"\x1b[H")
        for _ in range(50):
            send(b"\x1b[<65;5;5M")
            send(b"\x1b[<64;5;5M")
        send(f"\x1b[<0;{width};3M".encode())
        for _ in range(50):
            for y in (height - 2, 3):
                send(f"\x1b[<32;{width};{y}M".encode())
        send(f"\x1b[<0;{width};3m".encode())
        send(b"\t", .3)
        send(b" ", .1)
        for _ in range(50):
            send(b"\x1b[B")
            send(b"\x1b[A")
        for _ in range(50):
            for y in (4, 5):
                send(f"\x1b[<0;5;{y}M\x1b[<0;5;{y}m".encode())
        send(b"q", .1)
        if proc.wait(timeout=5):
            raise RuntimeError("TUI exited unsuccessfully")
    elapsed = time.monotonic() - start
    logs = "".join(p.read_text() for p in sorted(root.glob("*.log")))
    frames = re.findall(r"input=(\w+) latency_us=(\d+) render_us=(\d+) backend_us=(\d+)", logs)
    latencies = []
    for kind in ("key", "click", "wheel", "drag"):
        samples = [int(t) for k, t, _, _ in frames if k == kind]
        if len(samples) < 100:
            raise RuntimeError(f"only {len(samples)} {kind} frames")
        latencies.append(p95(samples[-100:]))
    dropped = "-"
    if record:
        (path,) = root.rglob("*.jsonl")
        footer = json.loads(path.read_text().splitlines()[-1])
        if footer["kind"] != "footer" or not footer["samples"]:
            raise RuntimeError("missing recording data")
        dropped = footer["dropped"]
    print(f"{width}x{height}", interval, int(record), *latencies,
          p95([int(f[2]) for f in frames]), p95([int(f[3]) for f in frames]),
          round(100 * (cpu() - before) / elapsed, 1), round(len(frames) / elapsed, 1),
          dropped, flush=True)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", nargs="?", default="target/release/taskmgr-tui")
    args = parser.parse_args()
    print("size interval record key_us click_us wheel_us drag_us "
          "render_us backend_us CPU% FPS dropped", flush=True)
    with contextlib.ExitStack() as workers:
        # Guarantee overflow even inside a minimal PID namespace.
        for _ in range(max(0, 55 - len(list(Path("/proc").glob("[0-9]*"))))):
            worker = workers.enter_context(subprocess.Popen(["sleep", "120"]))
            workers.callback(worker.terminate)
        for case in itertools.product([(80, 24), (160, 50)], ["250ms", "1s"], [False, True]):
            with tempfile.TemporaryDirectory() as tmp:
                run(args.binary, Path(tmp), *case)
