"""Check for mouse reports left in the Linux terminal input queue on exit."""
import os
import pty
import select
import signal
import subprocess
import sys
import tempfile
import termios
import time


def check_exit(binary, trigger):
    master, slave = pty.openpty()
    try:
        termios.tcsetwinsize(slave, (24, 80))
        original = termios.tcgetattr(slave)
        with tempfile.TemporaryDirectory() as root, subprocess.Popen(
            [binary, "--readonly"], stdin=slave, stdout=slave,
            env=dict(os.environ, HOME=root, XDG_CONFIG_HOME=root, XDG_STATE_HOME=root,
                     XDG_DATA_HOME=root, TERM="xterm-256color"),
        ) as proc:
            try:
                deadline = time.monotonic() + 5
                output = b""
                sent = False
                while proc.poll() is None:
                    if time.monotonic() > deadline:
                        raise TimeoutError(f"terminal did not exit after {trigger!r}")
                    if not select.select([master], [], [], .05)[0]:
                        continue
                    output += os.read(master, 65536)
                    if not sent and b"\x1b[?25l" in output:
                        # Queue more mouse reports than fit in a single input read.
                        reports = b"\x1b[<35;164;2M" * 200
                        if isinstance(trigger, signal.Signals):
                            os.write(master, reports)
                            proc.send_signal(trigger)
                        else:
                            os.write(master, trigger + reports)
                        sent = True
            finally:
                if proc.poll() is None:
                    proc.kill()
            while select.select([master], [], [], 0)[0]:
                output += os.read(master, 65536)
            if b"\x1b[?1003l" not in output or b"\x1b[?1049l" not in output:
                raise RuntimeError(f"mouse capture or alternate screen left active after {trigger!r}")
            if not sent or proc.returncode or termios.tcgetattr(slave) != original:
                raise RuntimeError(f"terminal not restored after {trigger!r}")
            # Complete the first line the shell would read after leaving raw mode.
            os.write(master, b"\n")
            if not select.select([slave], [], [], 1)[0] or os.read(slave, 4096) != b"\n":
                raise RuntimeError(f"unexpected terminal input after {trigger!r}")
    finally:
        os.close(master)
        os.close(slave)


if __name__ == "__main__":
    for trigger in (b"q", b"\x03", signal.SIGTERM, signal.SIGINT, signal.SIGHUP, signal.SIGQUIT):
        check_exit(sys.argv[1] if len(sys.argv) > 1 else "target/debug/taskmgr-tui", trigger)
