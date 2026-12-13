#!/usr/bin/env python3
"""Builds the programs of a release so that they can be built again.

    python tools/build_release.py            the node, miner and text wallet,
                                             and the signing program
    python tools/build_release.py --window   the wallet in a window as well
    python tools/build_release.py --check    build, then build a second time
                                             from a copy of the sources in
                                             another folder, and compare
    python tools/build_release.py --any-sdk  on Windows, link with whatever
                                             Windows SDK the machine has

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
  - On Windows a program is linked with the libraries of a Windows SDK,
    and they differ from one version of it to the next (the place of a
    system call in its list, which is written into the program). The
    linker takes the newest SDK a machine has. It is told to take the one
    named below as WINDOWS_SDK, and the script stops if that one is not
    installed (Visual Studio's installer offers each version by its
    number). This was the whole difference between release candidate 15
    as GitHub built it and as the project's machine did: 446 bytes, none
    of them code. With `--any-sdk` the machine's own is used, and what is
    built may differ from a release.

With `--check` it shows that this holds on the machine it runs on: the
second build is made in a folder of another name and another length, and
must come out the same. It does not show that two machines agree; for
that, compare with the sums published with a release.

The node, the signing program and the wallet in a window are built by a
command each, one after the other. Built by one command they would share
the features of the crates they use, and the node would not be the file
it is by itself.
"""

import hashlib
import os
import pathlib
import shutil
import subprocess
import sys
import tempfile

ROOT = pathlib.Path(__file__).resolve().parent.parent
# The Windows SDK a release is linked with. Changed on purpose, in a
# commit of its own, as the compiler in rust-toolchain.toml is: it is the
# one GitHub's Windows machines had on 12 December 2026.
WINDOWS_SDK = "10.0.26100.0"
ANY_SDK = False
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


def windows_sdk_libraries():
    """The two folders of the pinned Windows SDK that a program is linked
    with, or nothing if that SDK is not installed."""
    roots = []
    try:
        import winreg

        for key in (
            r"SOFTWARE\Microsoft\Windows Kits\Installed Roots",
            r"SOFTWARE\WOW6432Node\Microsoft\Windows Kits\Installed Roots",
        ):
            try:
                with winreg.OpenKey(winreg.HKEY_LOCAL_MACHINE, key) as opened:
                    roots.append(pathlib.Path(winreg.QueryValueEx(opened, "KitsRoot10")[0]))
            except OSError:
                pass
    except ImportError:
        pass
    roots.append(pathlib.Path(r"C:\Program Files (x86)\Windows Kits\10"))
    for root in roots:
        lib = root / "Lib" / WINDOWS_SDK
        if (lib / "um" / "x64" / "kernel32.lib").is_file():
            return [lib / "um" / "x64", lib / "ucrt" / "x64"]
    return None


def settings(sources):
    """The environment a release is built in, for sources in `sources`."""
    flags = [
        f"--remap-path-prefix={sources}=cvn_rust",
        f"--remap-path-prefix={cargo_home()}=cargo",
    ]
    if host_is_msvc():
        flags.append("-Clink-arg=/Brepro")
        if not ANY_SDK:
            libraries = windows_sdk_libraries()
            if libraries is None:
                sys.exit(
                    f"the Windows SDK {WINDOWS_SDK} is not installed, and a release is "
                    "linked with that one.\nInstall it with Visual Studio's installer, or "
                    "give --any-sdk to link with the machine's own: the programs then work "
                    "the same and may not be the files of a release."
                )
            # Looked in before the folders the linker is given otherwise.
            flags += [f"-Clink-arg=/LIBPATH:{folder}" for folder in libraries]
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


def build(sources, window):
    """Builds in `sources` and gives the programs made, by name."""
    env = settings(sources)
    # Each by a command of its own (the note above says why), the node
    # first: the signing program shares crates with it and is built after.
    packages = [("cvn-miner", f"cvn_miner{EXE}"), ("cvn-sign", f"cvn_sign{EXE}")]
    if window:
        packages.append(("cvn-wallet-window", f"cvn_wallet{EXE}"))
    made = {}
    for package, program in packages:
        subprocess.run(
            ["cargo", "build", "--release", "--locked", "-p", package],
            cwd=sources,
            env=env,
            check=True,
        )
        made[program] = sources / "target" / "release" / program
    return made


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
    global ANY_SDK
    asked = set(sys.argv[1:])
    unknown = asked - {"--window", "--check", "--any-sdk"}
    if unknown:
        sys.exit(f"not understood: {' '.join(sorted(unknown))}\n{__doc__}")
    window = "--window" in asked
    ANY_SDK = "--any-sdk" in asked
    if host_is_msvc() and not ANY_SDK:
        print(f"linked with the Windows SDK {WINDOWS_SDK}", flush=True)

    print(f"the sources are in {ROOT}", flush=True)
    sums = {name: sha256(path) for name, path in build(ROOT, window).items()}

    if "--check" in asked:
        # A folder of another name and another length than this one.
        again = pathlib.Path(tempfile.mkdtemp(prefix="cvn_rust_built_a_second_time_"))
        differing = list(sums)
        try:
            copy_of_sources(again)
            second = {name: sha256(path) for name, path in build(again, window).items()}
            differing = [name for name in sums if sums[name] != second[name]]
        finally:
            # Kept where the two differ, so that the files can be compared.
            if not differing:
                shutil.rmtree(again, ignore_errors=True)
        for name in sums:
            same = "the same" if name not in differing else "NOT THE SAME"
            print(f"{name}: built in two folders, {same} ({sums[name]} and {second[name]})")
        if differing:
            sys.exit(
                "a release built twice from the same sources must be the same file\n"
                f"the second build is kept in {again}"
            )

    for name, digest in sums.items():
        print(f"{digest}  {name}")


if __name__ == "__main__":
    main()
