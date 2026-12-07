"""Package a release build for the current x64 host."""

import json
import os
from pathlib import Path
import platform
import shutil
import subprocess
import sys
import tempfile
import tomllib


ROOT = Path(__file__).resolve().parents[1]
TARGET = ROOT / "target"
OUTPUT = TARGET / "packages"
WINDOWS = sys.platform == "win32"
BINARY = "wireglass.exe" if WINDOWS else "wireglass"
VERSION = tomllib.loads((ROOT / "Cargo.toml").read_text(encoding="utf-8"))["package"]["version"]


def run(*args, **kwargs):
    return subprocess.run(args, cwd=ROOT, check=True, **kwargs)


def bundle_python(app, scratch):
    modules = app / "python-packages"
    if WINDOWS:
        # setup-python supplies a complete CPython install. Keep the interpreter
        # and stdlib, and install application dependencies into a separate path.
        base = Path(sys.base_prefix)
        runtime = app / "python"
        runtime.mkdir()
        for name in ("python.exe", "python3.dll", "python312.dll", "LICENSE.txt"):
            shutil.copy2(base / name, runtime)
        for dll in base.glob("vcruntime*.dll"):
            shutil.copy2(dll, runtime)
        shutil.copytree(base / "DLLs", runtime / "DLLs")
        shutil.copytree(
            base / "Lib", runtime / "Lib",
            ignore=shutil.ignore_patterns("site-packages", "__pycache__", "test", "ensurepip"),
        )
        modules = runtime / "Lib/site-packages"

    report = scratch / "pip-report.json"
    run(
        sys.executable, "-m", "pip", "--isolated", "install", "--no-compile",
        "--ignore-installed", "--only-binary=:all:", "--index-url", "https://pypi.org/simple",
        "--target", modules, "--report", report, "-r", ROOT / "requirements.txt",
    )
    return json.loads(report.read_text(encoding="utf-8"))["install"]


def write_notices(app, wheels):
    commit = run("git", "rev-parse", "HEAD", capture_output=True, text=True).stdout.strip()
    source = f"https://github.com/huyhuyvu01/wireglass/tree/{commit}"
    lines = [f"Wireglass {VERSION} source and build instructions: {source}", ""]
    if WINDOWS:
        lines.append(f"CPython source: https://github.com/python/cpython/tree/v{platform.python_version()}")
    lines.extend(["Python packages (licenses are in each package's metadata):", ""])
    for wheel in sorted(wheels, key=lambda entry: entry["metadata"]["name"].lower()):
        name = wheel["metadata"]["name"]
        version = wheel["metadata"]["version"]
        lines.append(f"{name} {version} https://pypi.org/project/{name}/{version}/#files")
    lines.extend([
        "PyAV and its FFmpeg build scripts: https://github.com/PyAV-Org/PyAV/tree/v19.0.2",
        "FFmpeg wheel build: https://github.com/PyAV-Org/pyav-ffmpeg/releases/tag/9.0.2-1",
        "",
        "Rust dependencies (versions and Git revisions are also in Cargo.lock):",
        "",
    ])
    target = "x86_64-pc-windows-msvc" if WINDOWS else "x86_64-unknown-linux-gnu"
    metadata = run(
        "cargo", "metadata", "--locked", "--filter-platform", target, "--format-version", "1",
        stdout=subprocess.PIPE,
    )
    for crate in sorted(json.loads(metadata.stdout)["packages"], key=lambda item: item["name"]):
        origin = crate["source"]
        if origin is None:
            continue
        name, version = crate["name"], crate["version"]
        if origin.startswith("git+"):
            url, revision = origin[4:].split("#", 1)
            origin = f"{url.split('?', 1)[0].removesuffix('.git')}/tree/{revision}"
        else:
            origin = f"https://crates.io/crates/{name}/{version}"
        lines.append(f"{name} {version} ({crate['license'] or 'see license file'}) {origin}")
        directory = Path(crate["manifest_path"]).parent
        notices = {
            path for pattern in ("LICENSE*", "LICENCE*", "COPYING*", "NOTICE*", "COPYRIGHT*")
            for path in directory.glob(pattern) if path.is_file()
        }
        if crate["license_file"]:
            notices.add(directory / crate["license_file"])
        if notices:
            destination = app / "rust-notices" / f"{name}-{version}"
            destination.mkdir(parents=True, exist_ok=True)
            for notice in notices:
                shutil.copy2(notice, destination)
    (app / "SOURCES.txt").write_text("\n".join(lines) + "\n", encoding="utf-8")


def stage(app, scratch):
    app.mkdir(parents=True)
    shutil.copy2(TARGET / "release" / BINARY, app)
    for directory, files in (
        ("sidecar", (ROOT / "sidecar").glob("*.py")),
        ("fixtures", [ROOT / "fixtures/viewer.hevc"]),
    ):
        destination = app / directory
        destination.mkdir()
        for path in files:
            shutil.copy2(path, destination)
    shutil.copy2(ROOT / "LICENSE", app)
    shutil.copy2(ROOT / "requirements.txt", app)
    write_notices(app, bundle_python(app, scratch))


def build_deb(scratch):
    package = scratch / "deb"
    app = package / "usr/lib/wireglass"
    stage(app, scratch)
    (package / "usr/bin").mkdir(parents=True)
    (package / "usr/bin/wireglass").symlink_to("../lib/wireglass/wireglass")
    share = package / "usr/share"
    desktop = share / "applications"
    desktop.mkdir(parents=True)
    shutil.copy2(ROOT / "packaging/io.wireglass.desktop.desktop", desktop)
    icons = share / "icons/hicolor/scalable/apps"
    icons.mkdir(parents=True)
    shutil.copy2(ROOT / "assets/wireglass-icon.svg", icons / "io.wireglass.desktop.svg")
    docs = share / "doc/wireglass"
    docs.mkdir(parents=True)
    shutil.copy2(ROOT / "LICENSE", docs / "copyright")
    control = package / "DEBIAN"
    control.mkdir()
    size = sum(path.stat().st_size for path in package.rglob("*") if path.is_file()) // 1024
    (control / "control").write_text(
        f"""Package: wireglass
Version: {VERSION}
Architecture: amd64
Section: utils
Priority: optional
Maintainer: Wireglass <huyhuyvu01@gmail.com>
Installed-Size: {size}
Depends: python3.12, ca-certificates, usbmuxd, libc6 (>= 2.39), libgcc-s1, libfontconfig1, libvulkan1, libwayland-client0, libxcb1, libxkbcommon0, libxkbcommon-x11-0
Recommends: mesa-vulkan-drivers
Homepage: https://github.com/huyhuyvu01/wireglass
Description: USB mirroring and control for trusted iPhones and iPads
""",
        encoding="utf-8",
    )
    artifact = OUTPUT / f"wireglass_{VERSION}_amd64.deb"
    run("dpkg-deb", "--root-owner-group", "--build", package, artifact)
    extracted = scratch / "extracted"
    run("dpkg-deb", "--extract", artifact, extracted)
    check_sidecar(extracted / "usr/bin/wireglass", scratch)


def build_windows(scratch):
    app = scratch / "app"
    stage(app, scratch)
    check_sidecar(app / BINARY, scratch)
    artifact = OUTPUT / f"wireglass-{VERSION}-windows-x64-setup.exe"
    compiler = os.environ.get("WIREGLASS_MAKENSIS") or shutil.which("makensis")
    if compiler is None:
        compiler = Path(os.environ["ProgramFiles(x86)"]) / "NSIS/makensis.exe"
    run(
        compiler, f"/DSTAGE={app}", f"/DOUTPUT={artifact}", f"/DVERSION={VERSION}",
        ROOT / "packaging/wireglass.nsi",
    )


def check_sidecar(binary, scratch):
    # Exercise the installed layout without falling back to developer paths.
    env = {key: value for key, value in os.environ.items() if not key.startswith(("WIREGLASS_", "PYTHON"))}
    subprocess.run([binary, "--check-sidecar"], cwd=scratch, env=env, check=True, timeout=45)


def main():
    if sys.version_info[:2] != (3, 12):
        raise SystemExit("Packaging requires Python 3.12.")
    if platform.machine().lower() not in ("amd64", "x86_64") or sys.platform not in ("linux", "win32"):
        raise SystemExit("Packaging supports x64 Ubuntu and Windows.")
    OUTPUT.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(prefix="pkg-", dir=TARGET) as scratch:
        (build_windows if WINDOWS else build_deb)(Path(scratch))


if __name__ == "__main__":
    main()
