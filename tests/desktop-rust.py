"""Run the debug AppKit probe against a private aitd and the fake model."""
import os
from pathlib import Path
import socket
import subprocess
import tempfile
import time

ROOT = Path(__file__).resolve().parents[1]
BIN = Path(os.environ.get("CARGO_TARGET_DIR", "target")) / "debug" / "AITranslate"


def wait_for_exit(pid):
    for _ in range(100):
        try:
            os.kill(pid, 0)
        except ProcessLookupError:
            return
        time.sleep(0.05)
    raise AssertionError("Model process still running")


def check(home):
    models = home / "models"
    models.mkdir()
    for quant in ("Q4_K_M", "Q8_0"):
        (models / f"Index-Translate-2B.{quant}.gguf").touch()
    starts = home / "starts"
    env = {k: v for k, v in os.environ.items() if not k.startswith(("AIT_", "FAKE_LLAMA_"))}
    with socket.socket() as occupied:
        occupied.bind(("127.0.0.1", 0))
        occupied.listen()
        port = occupied.getsockname()[1]
        env.update(
            AIT_HOME=str(home),
            AIT_PORT=str(port),
            AIT_LLAMA_SERVER=str(ROOT / "tests/fake-llama-server.sh"),
            FAKE_LLAMA_DELAY_MS="230",
            FAKE_LLAMA_STARTS=str(starts),
            TMPDIR=str(home),
        )
        subprocess.run([str(BIN.resolve()), "--probe"], env=env, timeout=35, check=True)
        for pid in starts.read_text().splitlines():
            wait_for_exit(int(pid))
        for candidate in range(port + 1, min(port + 10, 65536)):
            with socket.socket() as probe:
                assert probe.connect_ex(("127.0.0.1", candidate)) != 0
        print("fallback port, service and model cleanup OK")

        # Kill only the new test App once its private model has started.
        env.update(AIT_URL=f"http://127.0.0.1:{port + 1}", FAKE_LLAMA_DELAY_MS="5000")
        before = starts.read_text().splitlines()
        with subprocess.Popen([str(BIN.resolve()), "--check-service"], env=env) as process:
            try:
                for _ in range(200):
                    current = starts.read_text().splitlines()
                    if len(current) > len(before):
                        break
                    if process.poll() is not None:
                        raise AssertionError("App exited before model startup")
                    time.sleep(0.05)
                else:
                    raise AssertionError("Model did not start")
            finally:
                process.kill()
                process.wait(timeout=5)
        wait_for_exit(int(current[-1]))
        for _ in range(100):
            with socket.socket() as probe:
                if probe.connect_ex(("127.0.0.1", port + 1)) != 0:
                    break
            time.sleep(0.05)
        else:
            raise AssertionError("Service still listening after parent exit")
        print("abnormal parent exit cleanup OK")


if __name__ == "__main__":
    directory = ROOT / ".tmp" / "desktop-rust"
    directory.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(dir=directory) as scratch:
        check(Path(scratch))
