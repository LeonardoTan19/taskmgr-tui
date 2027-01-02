"""Exercise live input and terminal output on Linux with a disposable PTY."""
import argparse
import contextlib
import itertools
import math
import os
from pathlib import Path
import pty
import re
import resource
import select
import socket
import subprocess
import tempfile
import termios
import time


def p95(values):
    return sorted(values)[math.ceil(len(values) * .95) - 1]


def cpu():
    usage = resource.getrusage(resource.RUSAGE_CHILDREN)
    return usage.ru_utime + usage.ru_stime


def idle_cpu(pid):
    # Linux caps thread names at 15 bytes. schedstat reports CPU time in ns.
    tasks = Path(f"/proc/{pid}/task")
    endpoint = next(t for t in tasks.iterdir()
                    if (t / "comm").read_text().strip() == "endpoints-sampler"[:15])
    ticks = (tasks.parent / "stat").read_text().rsplit(")", 1)[1].split()
    total = (int(ticks[11]) + int(ticks[12])) / os.sysconf("SC_CLK_TCK")
    return total, int((endpoint / "schedstat").read_text().split()[0]) / 1e9


def connections(stack, count):
    listener = stack.enter_context(socket.socket())
    listener.bind(("127.0.0.1", 0))
    listener.listen()
    for _ in range(count):
        client = stack.enter_context(socket.socket())
        client.connect(listener.getsockname())
        stack.enter_context(listener.accept()[0])


def run(binary, root, size, interval, extra_tcp=None):
    width, height = size
    config = root / "test.toml"
    config.write_text(f"""[intervals]
system = "{interval}"
processes = "{interval}"
disks = "{interval}"
networks = "{interval}"
gpus = "{interval}"
[logging]
dir = "{root}"
""")
    master, slave = pty.openpty()
    poller = select.poll()
    poller.register(master, select.POLLIN)

    def send(data, delay=.005):
        if data:
            os.write(master, data)
        end = time.monotonic() + delay
        while poller.poll(max(0, math.ceil((end - time.monotonic()) * 1000))):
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
        if extra_tcp is not None:
            send(b"\t" * 4, 1.5)  # Network page, after initial enumeration.
            begin = time.monotonic()
            total, endpoint = idle_cpu(proc.pid)
            send(b"", 8)
            after, endpoint_after = idle_cpu(proc.pid)
            seconds = time.monotonic() - begin
        else:
            # SGR coordinates are one-based. Both desktop layouts have a sidebar,
            # four title rows, a resource summary and a table header.
            content_x = 21 if width >= 108 else 16
            first_row = 7
            send(b"\x1b[H")
            for _ in range(50):
                send(f"\x1b[<65;{content_x};{first_row}M".encode())
                send(f"\x1b[<64;{content_x};{first_row}M".encode())
            send(f"\x1b[<0;{width};{first_row}M".encode())
            for _ in range(50):
                for y in (height - 2, first_row):
                    send(f"\x1b[<32;{width};{y}M".encode())
            send(f"\x1b[<0;{width};{first_row}m".encode())
            send(b"\t", .3)
            send(b" ", .1)
            for _ in range(50):
                send(b"\x1b[B")
                send(b"\x1b[A")
            for _ in range(50):
                for y in (9, 10):
                    send(f"\x1b[<0;{content_x};{y}M\x1b[<0;{content_x};{y}m".encode())
        send(b"q", .1)
        if proc.wait(timeout=5):
            raise RuntimeError("TUI exited unsuccessfully")
    elapsed = time.monotonic() - start
    if extra_tcp is not None:
        print(f"{width}x{height}", extra_tcp,
              round(100 * (after - total) / seconds, 2),
              round(100 * (endpoint_after - endpoint) / seconds, 2),
              flush=True)
        return
    logs = "".join(p.read_text() for p in sorted(root.glob("*.log")))
    frames = re.findall(r"input=(\w+) latency_us=(\d+) render_us=(\d+) backend_us=(\d+)", logs)
    latencies = []
    for kind in ("key", "click", "wheel", "drag"):
        samples = [int(t) for k, t, _, _ in frames if k == kind]
        if len(samples) < 100:
            raise RuntimeError(f"only {len(samples)} {kind} frames")
        latencies.append(p95(samples[-100:]))
    print(f"{width}x{height}", interval, *latencies,
          p95([int(f[2]) for f in frames]), p95([int(f[3]) for f in frames]),
          round(100 * (cpu() - before) / elapsed, 1), round(len(frames) / elapsed, 1),
          flush=True)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", nargs="?", default="target/release/taskmgr-tui")
    parser.add_argument("--connections", type=int, metavar="N",
                        help="compare idle network CPU with zero and N extra loopback TCP connections")
    args = parser.parse_args()
    if args.connections is not None:
        if args.connections < 1:
            parser.error("--connections must be positive")
        print("size extra_TCP CPU% endpoint_CPU%", flush=True)
        limit, _ = resource.getrlimit(resource.RLIMIT_NOFILE)
        if limit != resource.RLIM_INFINITY and 2 * args.connections + 16 > limit:
            parser.error(f"need at least {2 * args.connections + 16} open files (ulimit -n)")
        for count in (0, args.connections):
            with contextlib.ExitStack() as sockets:
                if count:
                    connections(sockets, count)
                for size in [(80, 24), (160, 50)]:
                    with tempfile.TemporaryDirectory() as tmp:
                        run(args.binary, Path(tmp), size, "250ms", count)
        raise SystemExit
    print("size interval key_us click_us wheel_us drag_us "
          "render_us backend_us CPU% FPS", flush=True)
    with contextlib.ExitStack() as workers:
        # Guarantee overflow even inside a minimal PID namespace.
        for _ in range(max(0, 55 - len(list(Path("/proc").glob("[0-9]*"))))):
            worker = workers.enter_context(subprocess.Popen(["sleep", "120"]))
            workers.callback(worker.terminate)
        for case in itertools.product([(80, 24), (160, 50)], ["250ms", "1s"]):
            with tempfile.TemporaryDirectory() as tmp:
                run(args.binary, Path(tmp), *case)
