#!/usr/bin/env python3
"""Builds the programs of a release so that they can be built again.

    python tools/build_release.py            the node, miner and text wallet
    python tools/build_release.py --window   the wallet in a window as well
    python tools/build_release.py --check    build, then build a second time
                                             from a copy of the sources in
                                             another folder, and compare

A release's programs are built by this script and by nothing else, on
GitHub and by anyone who wants to check a download: the same sources, the
same compiler (`rust-toolchain.toml`), the same crates (`Cargo.lock`) and
the same settings give the same file, byte for byte, whatever folder the
sources are in and whoever builds them. The SHA-256 of each program is
printed at the end, in the form of a release's `SHA256SUMS` files.

What it does that a plain `cargo build --release --locked` does not:

  - The folder of the sources and cargo's own folder are written into a
    program wherever a message names a file. They are replaced by fixed
    names (`--remap-path-prefix`), so that the folder does not matter.
  - On Windows the linker stamps a program with the time it was linked.
    It is told to stamp it with a figure worked out from the program's
    own bytes (`/Brepro`).

  - A C compiler writes the folder into what it makes too (one crate
    under the wallet window is partly C). It is told the same.

With `--check` it shows that this holds on the machine it runs on: the
second build is made in a folder of another name and another length, and
must come out the same. It does not show that two machines agree; for
that, compare with the sums published with a release.

The wallet in a window is the exception, and `--check` says less of it.
It is a package apart from the node's, and uses the node's crates from
outside its own folder; cargo then marks everything built from them with
a figure worked out from the full name of the folder they are in, which no
setting changes. So its file is the same only where the sources are in a
folder of the same full name. Its second build is made in the same folder,
into a second place: that shows that nothing in it depends on the time or
on chance, and nothing about the folder. To build the file of a release,
the sources must be where GitHub has them, which a release's notes name.
"""

import hashlib
import os
import pathlib
import shutil
import subprocess
import sys
import tempfile

ROOT = pathlib.Path(__file__).resolve().parent.parent
WINDOWS = os.name == "nt"
EXE = ".exe" if WINDOWS else ""


def cargo_home():
    home = os.environ.get("CARGO_HOME")
    return pathlib.Path(home) if home else pathlib.Path.home() / ".cargo"


def host_is_msvc():
    said = subprocess.run(
        ["rustc", "-vV"], cwd=ROOT, check=True, capture_output=True, text=True
    ).stdout
    return any(line.startswith("host:") and "msvc" in line for line in said.splitlines())


def settings(sources):
    """The environment a release is built in, for sources in `sources`."""
    flags = [
        f"--remap-path-prefix={sources}=cvn_rust",
        f"--remap-path-prefix={cargo_home()}=cargo",
    ]
    if host_is_msvc():
        flags.append("-Clink-arg=/Brepro")
    env = dict(os.environ)
    # One flag to a field, so that a folder with a blank in its name is
    # still one flag. Whatever flags the builder's own settings hold are
    # not used: a release is built with these and no others.
    env.pop("RUSTFLAGS", None)
    env["CARGO_ENCODED_RUSTFLAGS"] = "\x1f".join(flags)
    env["CARGO_INCREMENTAL"] = "0"
    # Some crates compile C (ring does, under the wallet window), and a C
    # compiler writes the folder into what it makes as well.
    mapped = [(sources, "cvn_rust"), (cargo_home(), "cargo")]
    if any(" " in str(folder) or "\t" in str(folder) for folder, _ in mapped):
        # CFLAGS is cut at blanks, so such a folder cannot be named in it.
        print(
            "a folder with a blank in its name: the C compiler is not told to "
            "leave it out, and what is built may differ from a release",
            file=sys.stderr,
        )
    elif host_is_msvc():
        env["CFLAGS"] = " ".join(
            ["/experimental:deterministic"]
            + [f"/pathmap:{folder}={name}" for folder, name in mapped]
        )
    else:
        env["CFLAGS"] = " ".join(
            f"-ffile-prefix-map={folder}={name}" for folder, name in mapped
        )
    env.pop("CARGO_TARGET_DIR", None)
    env.pop("CARGO_BUILD_TARGET_DIR", None)
    return env


def build_node(sources):
    """Builds the node in `sources` and gives the program made."""
    subprocess.run(
        ["cargo", "build", "--release", "--locked", "-p", "cvn-miner"],
        cwd=sources,
        env=settings(sources),
        check=True,
    )
    return sources / "target" / "release" / f"cvn_miner{EXE}"


def build_window(second=False):
    """Builds the wallet window where the sources are and gives the program.

    With `second`, into a place of its own beside the first, from nothing.
    """
    tauri = ROOT / "wallet-window" / "src-tauri"
    target = tauri / "target"
    env = settings(ROOT)
    if second:
        target = target / "a_second_time"
        shutil.rmtree(target, ignore_errors=True)
        env["CARGO_TARGET_DIR"] = str(target)
    subprocess.run(["cargo", "build", "--release", "--locked"], cwd=tauri, env=env, check=True)
    return target / "release" / f"cvn_wallet{EXE}"


def sha256(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


def copy_of_sources(to):
    """Copies the files git keeps, as they stand in this folder."""
    listed = subprocess.run(
        ["git", "ls-files", "-z", "--cached", "--others", "--exclude-standard"],
        cwd=ROOT,
        check=True,
        capture_output=True,
    ).stdout
    for name in listed.decode("utf-8").split("\0"):
        source = ROOT / name
        if not name or not source.is_file():
            continue
        target = to / name
        target.parent.mkdir(parents=True, exist_ok=True)
        shutil.copyfile(source, target)


def main():
    asked = set(sys.argv[1:])
    unknown = asked - {"--window", "--check"}
    if unknown:
        sys.exit(f"not understood: {' '.join(sorted(unknown))}\n{__doc__}")
    window = "--window" in asked

    node, wallet = f"cvn_miner{EXE}", f"cvn_wallet{EXE}"
    print(f"the sources are in {ROOT}", flush=True)
    sums = {node: sha256(build_node(ROOT))}
    if window:
        sums[wallet] = sha256(build_window())

    if "--check" in asked:
        # A folder of another name and another length than this one.
        again = pathlib.Path(tempfile.mkdtemp(prefix="cvn_rust_built_a_second_time_"))
        second = {}
        try:
            copy_of_sources(again)
            second[node] = sha256(build_node(again))
        finally:
            # Kept where the two differ, so that the files can be compared.
            if second.get(node) == sums[node]:
                shutil.rmtree(again, ignore_errors=True)
        if window:
            second[wallet] = sha256(build_window(second=True))
        differing = [name for name in sums if sums[name] != second[name]]
        for name in sums:
            same = "the same" if name not in differing else "NOT THE SAME"
            how = "in two folders" if name == node else "twice in one folder"
            print(f"{name}: built {how}, {same} ({sums[name]} and {second[name]})")
        if differing:
            kept = f"\nthe node's second build is kept in {again}" if node in differing else ""
            sys.exit(f"a release built twice from the same sources must be the same file{kept}")

    for name, digest in sums.items():
        print(f"{digest}  {name}")


if __name__ == "__main__":
    main()
