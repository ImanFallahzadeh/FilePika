"""Build the offline assistant for one desktop target. No downloads at runtime."""
import hashlib
import os
from pathlib import Path
import platform
import subprocess
import sys

root = Path(__file__).resolve().parents[2]
out = root / "target" / "llm"
out.mkdir(parents=True, exist_ok=True)
version = "b6500"
source = out / ("llama.cpp-" + version)
revision = "09816acd5d99df7be770d85ea30822623dab342c"


def run(*args):
    subprocess.run(args, check=True)


def fetch(name, url, digest):
    dest = out / name
    if not dest.exists():
        run("curl.exe" if os.name == "nt" else "curl", "-fsSL", "--retry", "4",
            "--proto", "=https", url, "-o", dest)
    if hashlib.sha256(dest.read_bytes()).hexdigest() != digest:
        sys.exit("Checksum mismatch: " + name)
    return dest


archive = fetch("source.tar.gz",
                f"https://codeload.github.com/ggml-org/llama.cpp/tar.gz/refs/tags/{version}",
                "f2a188b194f25178460eecda7a7619b34d0b53421588faa2e6f0287a96674f28")
fetch("model.gguf",
      f"https://huggingface.co/bartowski/SmolLM2-135M-Instruct-GGUF/resolve/{revision}/SmolLM2-135M-Instruct-Q4_0.gguf",
      "bcc3af2849ad6095af57e9b5cd43775256efdc66e306acb529172f92d0c04b03")
run("tar", "-xzf", archive, "-C", out)
extra = []
if sys.platform == "darwin":
    arch = {"x86_64-apple-darwin": "x86_64", "aarch64-apple-darwin": "arm64"}.get(
        os.getenv("TARGET"), platform.machine())
    extra.append("-DCMAKE_OSX_ARCHITECTURES=" + arch)
elif os.name == "nt":
    extra.extend(["-A", "x64"])
build = out / ("build-" + os.getenv("TARGET", platform.machine()))
run("cmake", "-S", root / "packaging/llm", "-B", build, "-DLLAMA_SOURCE=" + str(source),
    "-DCMAKE_BUILD_TYPE=Release", *extra)
run("cmake", "--build", build, "--config", "Release", "--target", "filepika-llm", "--parallel", "4")
run("cmake", "--install", build, "--config", "Release", "--prefix", out, "--strip")
exe = out / ("filepika-llm.exe" if os.name == "nt" else "filepika-llm")
if sys.platform == "darwin":
    run("lipo", exe, "-verify_arch", arch)
    run("codesign", "--force", "--sign", "-", exe)
if sys.platform == "linux":
    run("ldd", exe)
print("Offline assistant ready:", exe)
