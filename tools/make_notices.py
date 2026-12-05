"""Writes THIRD_PARTY_NOTICES.md from the two lock files.

Run it from the top of the repository after any change to a Cargo.lock:

    python tools/make_notices.py

It asks cargo which crates a build uses and under which licence each is
published (`cargo metadata`, which builds nothing and, with `--locked
--offline`, fetches nothing). The node's workspace and the wallet window's
are asked apart, because they are built apart: nothing the window needs is
in the node.

The list is for one system, SYSTEM below. A lock file also names crates
that only a build for another system uses, and cargo can say their licence
only once it has fetched them. Before a program for another system is
published, run this for that system too.
"""
import json
import subprocess
import sys
from collections import Counter
from pathlib import Path

TOP = Path(__file__).resolve().parent.parent
OUT = TOP / "THIRD_PARTY_NOTICES.md"
SYSTEM = "x86_64-pc-windows-msvc"


def crates(manifest):
    """Every crate a build for SYSTEM uses that is not this repository's own:
    (name, version, licence, where it is published)."""
    asked = subprocess.run(
        ["cargo", "metadata", "--format-version", "1", "--locked", "--offline",
         "--filter-platform", SYSTEM, "--manifest-path", str(manifest)],
        capture_output=True, text=True, encoding="utf-8",
    )
    if asked.returncode != 0:
        sys.exit(f"cargo metadata failed for {manifest}:\n{asked.stderr}")
    found = []
    for package in json.loads(asked.stdout)["packages"]:
        if package["source"] is None:  # one of this repository's own
            continue
        licence = package.get("license") or (
            "see the file " + package["license_file"] if package.get("license_file") else "NOT STATED"
        )
        found.append((package["name"], package["version"], licence, package.get("repository") or ""))
    return sorted(set(found))


def listed(found):
    lines = []
    for name, version, licence, where in found:
        line = f"- `{name}` {version}: {licence}"
        if where:
            line += f" ({where})"
        lines.append(line)
    return "\n".join(lines)


def counted(found):
    count = Counter(licence for _, _, licence, _ in found)
    return "\n".join(f"- {licence}: {number}" for licence, number in sorted(count.items()))


node = crates(TOP / "Cargo.toml")
window = crates(TOP / "wallet-window" / "src-tauri" / "Cargo.toml")
only_window = [crate for crate in window if crate not in set(node)]

text = f"""# Third-party notices

The Rust writing of Covenant Standard (CVN) is published under the MIT licence (see `LICENSE`). It contains, or is built with, the work of others listed here. Each is used under its own licence.

This file is written by `tools/make_notices.py` from the two lock files. It names each crate that a build for Windows on a 64-bit Intel or AMD processor uses (`{SYSTEM}`), and the licence its authors publish it under. A build for Linux uses a few others in place of the Windows ones; they are named in the lock files and are not listed here yet. It does not reproduce the licence texts: each crate carries its own text in its source, which cargo downloads when the program is built. No program built from this repository is published yet. Before one is, this file must carry the texts themselves, as the Go program's `THIRD_PARTY_NOTICES.md` does.

## Kept inside this repository

**RandomX engine** (`crates/cvn-randomx/`). Written in Rust from the Go implementation of RandomX at `git.gammaspectra.live/P2Pool/go-randomx`, version 4.7.0, as the Go program keeps it. BSD 3-clause licence; its text is in `crates/cvn-randomx/LICENSE`.

**The recovery word list** (`crates/cvn-core/src/recovery_wordlist.rs`). The 2,048 English words of Bitcoin's BIP39, in their published order, unchanged.

**The wallet window's built screens** (`wallet-window/dist`). Built from `wallet-window/src` with Svelte and Vite, and the Svelte runtime is compiled into them. Svelte is under the MIT licence. What the screens are built with is named in `wallet-window/package.json` and `wallet-window/package-lock.json`.

## Separate programs

**CVN edition of XMRig** (the optional fast miner). None of its code is in this repository. It is a separate program, a modified XMRig, published under the GNU General Public License version 3 at https://github.com/kalashnikovski/cvn-xmrig.

## Built with

**The Rust programming language and its standard library.** MIT or Apache 2.0 licence, at the user's choice: https://www.rust-lang.org/policies/licenses

### The node, the miner and the text wallet

{len(node)} crates, at the versions `Cargo.lock` names. By licence:

{counted(node)}

{listed(node)}

### The wallet in a window, in addition

The window is built from a lock file of its own, `wallet-window/src-tauri/Cargo.lock`. A build of it uses {len(window)} crates. {len(window) - len(only_window)} of them, at the same version, are also in the list above. The other {len(only_window)} are here; most come with Tauri, which draws the window. By licence:

{counted(only_window)}

{listed(only_window)}
"""
OUT.write_text(text, encoding="utf-8", newline="\n")
print(f"{OUT.name}: {len(node)} crates for the node, {len(only_window)} more for the window")
unstated = [crate for crate in node + only_window if crate[2] == "NOT STATED"]
if unstated:
    print("no licence stated:", unstated)
