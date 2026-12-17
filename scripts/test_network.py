"""Exercise FilePika transfers with temporary loopback servers. Run at the repo root."""
import os
import shutil
import socket
import subprocess
import tempfile
import time
from contextlib import ExitStack
from pathlib import Path


def stop(process):
    process.terminate()
    process.wait(timeout=10)


def main():
    exe = shutil.which(os.environ.get("FILEPIKA_TEST_EXE", "rclone"))
    if not exe:
        raise SystemExit("Install rclone or set FILEPIKA_TEST_EXE")
    env = dict(os.environ, FILEPIKA_TEST_EXE=str(Path(exe).resolve()))
    with tempfile.TemporaryDirectory() as folder, ExitStack() as stack:
        base = Path(folder)
        root = base / "served"
        (root / "docs").mkdir(parents=True)
        for protocol in ("ftp", "sftp"):
            with socket.socket() as sock:
                sock.bind(("127.0.0.1", 0))
                port = sock.getsockname()[1]
            env[f"FILEPIKA_TEST_{protocol.upper()}"] = str(port)
            args = [
                exe, "serve", protocol, str(root), "--addr", f"127.0.0.1:{port}",
                "--config", "NUL" if os.name == "nt" else os.devnull, "--user", "tester", "--pass", "local-only",
            ]
            if protocol == "sftp":
                key = base / "hostkey"
                subprocess.run(
                    ["ssh-keygen", "-q", "-t", "ed25519", "-N", "", "-f", str(key)],
                    check=True,
                )
                args.extend(["--key", str(key)])
                hosts = base / "known_hosts"
                hosts.write_text(f"[127.0.0.1]:{port} " + key.with_suffix(".pub").read_text())
                env["FILEPIKA_TEST_HOSTS"] = str(hosts)
            process = subprocess.Popen(args)
            stack.callback(stop, process)
            for _ in range(80):
                if process.poll() is not None:
                    raise RuntimeError(f"{protocol} server exited")
                try:
                    with socket.create_connection(("127.0.0.1", port), timeout=0.2):
                        break
                except OSError:
                    time.sleep(0.1)
            else:
                raise RuntimeError(f"{protocol} server did not start")
        subprocess.run(
            ["cargo", "test", "--locked", "-p", "filepika-core", "loopback_transfer",
             "--", "--ignored"],
            env=env, check=True,
        )


if __name__ == "__main__":
    main()
