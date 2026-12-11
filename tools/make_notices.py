"""Writes THIRD_PARTY_NOTICES.md and THIRD_PARTY_LICENSES.md from the lock file.

Run it from the top of the repository after any change to `Cargo.lock`:

    python tools/make_notices.py

It asks cargo which crates a build uses and under which licence each is
published (`cargo metadata`, which builds nothing and, with `--locked
--offline`, fetches nothing). The node and the wallet window share one
workspace and one lock file since 12 December 2026, and are still built
apart: the crates of each are those its own packages lead to, and nothing
the window alone needs is in the node.

It does this for each system in SYSTEMS. Cargo can name the crates of a
system only when their sources are in the local cargo registry. If they are
not, that system is left out, nothing is fetched, and the opening text of
THIRD_PARTY_NOTICES.md says so. To bring a system in, put its crates in the
registry (`cargo fetch --target <system>` on a machine that may go online),
then run this again.

The licence texts come from each crate's own source folder in the registry.
Crates whose text is byte for byte the same (line endings aside) share one
copy. The script needs no network and writes the same bytes every time.

A crate that ships no licence file is looked up by hand, once for each
version: BY_HAND below names the text that was found for it, kept in
`tools/licences_by_hand/`, and where it was taken from. A crate without a
file that is not in BY_HAND at its version is listed as not yet checked.

A crate may carry the work of others in a folder of its own, with that work's
licence file beside it (ring's `third_party/fiat`, say). So licence files are
looked for at every depth of a crate's source, not in its top folder alone.
NOT_BUILT names the folders that are passed over and why.

The wallet window's screens are JavaScript, built with Vite, and the npm
packages compiled into them are no crates: SCREEN names them, at the version
that was looked at, with their licence texts kept in
`tools/licences_by_hand/`. The script stops if `package-lock.json` names
another version, or if a kept text differs from the one in
`wallet-window/node_modules` (when that folder is there). Which packages are
in the screens is found by building them with a source map
(`npx vite build --sourcemap --outDir <a folder elsewhere>`) and reading the
map's list of sources; do that again whenever `package-lock.json` changes.

`tools/check_notices.py` looks for every text by itself and says which are
not in THIRD_PARTY_LICENSES.md. Run it after this.
"""
import json
import re
import subprocess
import sys
from collections import Counter
from pathlib import Path

TOP = Path(__file__).resolve().parent.parent
OUT = TOP / "THIRD_PARTY_NOTICES.md"
OUT_LICENCES = TOP / "THIRD_PARTY_LICENSES.md"
# The first is required. The others are left out if cargo cannot name their crates offline.
SYSTEMS = [
    "x86_64-pc-windows-msvc",
    "x86_64-unknown-linux-gnu",
    "aarch64-unknown-linux-gnu",
]
SYSTEM_NAMES = {
    "x86_64-pc-windows-msvc": "Windows on a 64-bit Intel or AMD processor",
    "x86_64-unknown-linux-gnu": "Linux on a 64-bit Intel or AMD processor",
    "aarch64-unknown-linux-gnu": "Linux on a 64-bit ARM processor",
}
MANIFEST = TOP / "Cargo.toml"
# The package the wallet window is built from. Every other member of the
# workspace belongs to the node, the miner and the text wallet.
WINDOW_PACKAGE = "cvn-wallet-window"

# A file in a crate's source is a licence file if its name starts like this.
LICENCE_FILE = re.compile(r"^(licen[cs]e|copying|copyright|notice|unlicense|unicode-license)", re.IGNORECASE)
# Licences whose standard text is well known, by SPDX name.
STANDARD = {
    "0BSD", "Apache-2.0", "BSD-2-Clause", "BSD-3-Clause", "BSL-1.0", "CC0-1.0",
    "CDLA-Permissive-2.0", "ISC", "LLVM-exception", "MIT", "MIT-0", "MPL-2.0",
    "Unicode-3.0", "Unicode-DFS-2016", "Unlicense", "Zlib",
}

# crate -> (a folder of its source, the feature that builds it). The folder's
# licence files are passed over while the feature is off: nothing of it is
# built. `libdbus-sys` carries the whole D-Bus library there, under licences
# of its own, and uses the system's library instead unless told otherwise.
NOT_BUILT = {"libdbus-sys": ("vendor", "vendored")}

BY_HAND_FOLDER = TOP / "tools" / "licences_by_hand"
# The npm packages compiled into the wallet window's screens:
# (name, version looked at, licence declared, repository, [(file kept in BY_HAND_FOLDER, file in the package)]).
SCREEN_ON = "10 December 2026"
SCREEN = [
    ("svelte", "5.57.2", "MIT", "https://github.com/sveltejs/svelte",
     [("svelte.LICENSE.md", "LICENSE.md")]),
    ("@tauri-apps/api", "2.13.0", "Apache-2.0 OR MIT", "https://github.com/tauri-apps/tauri",
     [("tauri-apps-api.LICENSE-APACHE-2.0", "LICENSE-APACHE-2.0"),
      ("tauri-apps-api.LICENSE-MIT", "LICENSE-MIT")]),
]
SCREEN_MARK = ", an npm package compiled into the wallet window's screens"
BY_HAND_ON = "6 December 2026"
# (name, version) -> ([(file in BY_HAND_FOLDER, where it was taken from)], what else was found).
# The version is part of the key on purpose: a newer version is checked again.
_DLOPEN2 = ("dlopen2.LICENSE", "https://github.com/OpenByteDev/dlopen2, file `LICENSE`, branch `master`")
_WEBVIEW2 = ("webview2-rs.LICENSE", "https://github.com/wravery/webview2-rs, file `LICENSE`, branch `main`")
BY_HAND = {
    ("alloc-stdlib", "0.3.0"): (
        [("rust-alloc-no-stdlib.LICENSE",
          "https://github.com/dropbox/rust-alloc-no-stdlib, file `LICENSE`, branch `master`")],
        "The crate is a folder of that repository, which has one licence file for all of it.",
    ),
    ("dlopen2", "0.8.2"): ([_DLOPEN2], "The crate's README points to this file."),
    ("dlopen2_derive", "0.4.3"): ([_DLOPEN2], "The crate is a folder of the same repository as `dlopen2`."),
    ("libappindicator-sys", "0.10.0"): (
        [("libappindicator-rs.LICENSE-APACHE",
          "https://github.com/tauri-apps/libappindicator-rs, file `LICENSE-APACHE`, branch `main`"),
         ("libappindicator-rs.LICENSE-MIT",
          "https://github.com/tauri-apps/libappindicator-rs, file `LICENSE-MIT`, branch `main`")],
        "The crate names no repository; it is the folder `sys` of the one above, whose `Cargo.toml` declares "
        "the same licence. Used on Linux only. It holds no code of the system's tray library "
        "(`libayatana-appindicator3` or `libappindicator3`, under the LGPL): it looks for that library on the "
        "user's machine when the window starts, and nothing of it is built into the program or shipped with it.",
    ),
    ("selectors", "0.41.0"): (
        [],
        "The repository (https://github.com/servo/stylo, branch `main`) has no licence file either. Every "
        "source file of the crate opens with the notice of the Mozilla Public License 2.0, which is what that "
        "licence asks for. Its text is in this file, as shipped by `cssparser`. The licence asks that whoever "
        "is given the program can get the source of these files: `THIRD_PARTY_NOTICES.md` names the "
        "repository, and the files are used unchanged.",
    ),
    ("webview2-com", "0.39.1"): ([_WEBVIEW2], ""),
    ("webview2-com-macros", "0.8.1"): ([_WEBVIEW2], ""),
    ("webview2-com-sys", "0.39.1"): (
        [_WEBVIEW2,
         ("Microsoft.Web.WebView2.LICENSE.txt",
          "https://www.nuget.org/packages/Microsoft.Web.WebView2/1.0.3650.58/License")],
        "Used on Windows only. Besides its own code the crate carries Microsoft's WebView2 loader as built "
        "libraries (`WebView2Loader.dll`, `WebView2Loader.dll.lib` and `WebView2LoaderStatic.lib` for x64, x86 "
        "and arm64), taken from Microsoft's WebView2 SDK, and one of them is linked into the window on Windows. "
        "The crate says nothing of their licence. The second text is the SDK's own, as NuGet shows it for the "
        "version the crate's list of changes names; it asks that its notice travel with a program in built form.",
    ),
}


FEATURES = {}  # (name, version) -> the features it is built with, over every system asked


def ask(system):
    """cargo metadata for one system: (the node's packages, the window's, error text).

    A program's packages are those its own members of the workspace lead
    to, through dependencies of every kind. cargo answers for the whole
    workspace at once, with every feature any member switches on, so a
    crate the two programs share may lead on to a crate that only one of
    them is built with: `serde` is named under the node because the window
    has a shared crate use it. A list can so name a crate too many, and
    never one too few. (`cargo tree`, which works a program's features out
    by itself, was tried on 12 December 2026 and named too few: licence
    texts `check_notices.py` looks for went missing.)
    """
    asked = subprocess.run(
        ["cargo", "metadata", "--format-version", "1", "--locked", "--offline",
         "--filter-platform", system, "--manifest-path", str(MANIFEST)],
        capture_output=True, text=True, encoding="utf-8",
    )
    if asked.returncode != 0:
        return None, None, asked.stderr
    answer = json.loads(asked.stdout)
    leads_to = {node["id"]: node["dependencies"] for node in answer["resolve"]["nodes"]}
    by_id = {package["id"]: package for package in answer["packages"]}
    members = set(answer["workspace_members"])
    window_roots = {i for i in members if by_id[i]["name"] == WINDOW_PACKAGE}
    if len(window_roots) != 1:
        sys.exit(f"the workspace has no one package named {WINDOW_PACKAGE}")

    def reached(roots):
        seen, todo = set(), list(roots)
        while todo:
            at = todo.pop()
            if at not in seen:
                seen.add(at)
                todo.extend(leads_to.get(at, []))
        return [by_id[i] for i in sorted(seen)]
    # The features each crate is built with, so that a folder a feature
    # switches on can be told from one that is not built (NOT_BUILT).
    switched_on = {node["id"]: node["features"] for node in answer["resolve"]["nodes"]}
    for package in answer["packages"]:
        FEATURES.setdefault((package["name"], package["version"]), set()).update(switched_on.get(package["id"], []))
    return reached(members - window_roots), reached(window_roots), ""


def crates(packages):
    """Every crate in the answer that is not this repository's own, as a dict
    keyed by (name, version) -> (licence, where it is published, source folder, licence_file)."""
    found = {}
    for package in packages:
        if package["source"] is None:  # one of this repository's own
            continue
        licence = package.get("license") or (
            "see the file " + package["license_file"] if package.get("license_file") else "NOT STATED"
        )
        folder = Path(package["manifest_path"]).parent
        found[(package["name"], package["version"])] = (
            licence, package.get("repository") or "", folder, package.get("license_file") or "",
        )
    return found


def listed(found):
    lines = []
    for name, version in sorted(found):
        licence, where, _, _ = found[(name, version)]
        line = f"- `{name}` {version}: {licence}"
        if where:
            line += f" ({where})"
        lines.append(line)
    return "\n".join(lines)


def counted(found):
    count = Counter(value[0] for value in found.values())
    return "\n".join(f"- {licence}: {number}" for licence, number in sorted(count.items()))


def plain(file):
    """A file's text, read as UTF-8 (bad bytes replaced) with line endings made LF."""
    raw = file.read_bytes().decode("utf-8", errors="replace")
    return raw.replace("\r\n", "\n").replace("\r", "\n")


def licence_files(folder, declared_file, key=("", "")):
    """The licence files of one crate, at any depth of its source:
    [(path within the crate, text)], by path. A folder whose name begins with
    a dot is passed over (`.github/workflows/license.yml` is no licence), and
    so is one NOT_BUILT names while its feature is off."""
    names = set()
    if folder.is_dir():
        for entry in folder.rglob("*"):
            inside = entry.relative_to(folder).parts
            if not entry.is_file() or not LICENCE_FILE.match(entry.name):
                continue
            if any(part.startswith(".") for part in inside):
                continue
            not_built = NOT_BUILT.get(key[0])
            if not_built and inside[0] == not_built[0] and not_built[1] not in FEATURES.get(key, ()):
                continue
            names.add("/".join(inside))
    if declared_file:
        declared = folder / declared_file
        if declared.is_file():
            names.add(declared_file)
    files = []
    for name in sorted(names):
        raw = (folder / name).read_bytes().decode("utf-8", errors="replace")
        files.append((name, raw.replace("\r\n", "\n").replace("\r", "\n")))
    return files


def screen_packages():
    """SCREEN, once it is seen to be what `package-lock.json` names and what
    `node_modules` holds. The script stops otherwise: a text kept for one
    version is not passed off as another's."""
    locked = json.loads((TOP / "wallet-window" / "package-lock.json").read_text(encoding="utf-8"))["packages"]
    for name, version, _, _, kept in SCREEN:
        now = locked.get("node_modules/" + name, {}).get("version")
        if now != version:
            sys.exit(f"{name} is {now} in wallet-window/package-lock.json, and its licence was looked at for "
                     f"{version}. Look again (see the top of this file), then change SCREEN.")
        for file_name, shipped in kept:
            in_modules = TOP / "wallet-window" / "node_modules" / name / shipped
            if in_modules.is_file() and plain(in_modules) != plain(BY_HAND_FOLDER / file_name):
                sys.exit(f"tools/licences_by_hand/{file_name} is not the {shipped} that {name} {version} ships.")
    return SCREEN


def standard_only(expression):
    """True if a licence expression names only standard licences."""
    words = [w for w in re.split(r"[\s()/]+", expression) if w and w not in ("AND", "OR", "WITH")]
    return bool(words) and all(w in STANDARD for w in words)


def fence_for(text):
    longest = max((len(run) for run in re.findall(r"~+", text)), default=0)
    return "~" * max(8, longest + 1)


def licences_file(everything):
    """THIRD_PARTY_LICENSES.md for a dict of crates.
    Returns (text, distinct texts, crates without a file and not checked, crates checked by hand)."""
    groups = {}  # text -> set of (name, version)
    without = []
    by_hand = []
    for (name, version), (licence, where, folder, declared) in sorted(everything.items()):
        files = licence_files(folder, declared, (name, version))
        if not files and (name, version) in BY_HAND:
            taken, found = BY_HAND[(name, version)]
            by_hand.append((name, version, licence, where, taken, found))
            for file_name, _ in taken:
                raw = (BY_HAND_FOLDER / file_name).read_bytes().decode("utf-8")
                files.append((file_name, raw.replace("\r\n", "\n").replace("\r", "\n")))
        elif not files:
            without.append((name, version, licence, where))
        for _, text in files:
            groups.setdefault(text, set()).add((name, version))
    for name, version, _, _, kept in screen_packages():
        for file_name, _ in kept:
            groups.setdefault(plain(BY_HAND_FOLDER / file_name), set()).add((name, version + SCREEN_MARK))
    ordered = sorted(groups.items(), key=lambda item: (sorted(item[1]), item[0]))

    parts = [
        "# Third-party licences\n",
        "These are the licence texts of the crates named in `THIRD_PARTY_NOTICES.md`, as each crate's authors "
        "ship them in its source, and of the npm packages compiled into the wallet window's screens. "
        "This file is written by `tools/make_notices.py`.\n",
        "Crates that ship the same text share one copy. Above each copy are the crates it belongs to. "
        "A crate that ships more than one licence file appears under each; a file may lie in a folder of the "
        "crate that holds another's work, and is here all the same. "
        f"There are {len(ordered)} distinct texts. "
        f"{len(by_hand) + len(without)} crates ship no licence file. "
        f"{len(by_hand)} of them were looked up by hand, and {len(without)} "
        f"{'is' if len(without) == 1 else 'are'} not yet checked; both are listed after the texts.\n",
    ]
    for number, (text, owners) in enumerate(ordered, 1):
        parts.append(f"## Text {number}\n")
        parts.append("Used by:\n")
        parts.append("\n".join(f"- `{name}` {version}" for name, version in sorted(owners)) + "\n")
        fence = fence_for(text)
        parts.append(f"{fence}\n{text.rstrip(chr(10))}\n{fence}\n")
    if by_hand:
        parts.append("## Crates that ship no licence file, looked up by hand\n")
        parts.append(
            "These crates carry no licence file in their source as published on crates.io. Each was looked up "
            f"by hand on {BY_HAND_ON}, at the version named: the licence its authors declare was compared with "
            "the place they publish the source, and the licence text found there was copied into "
            "`tools/licences_by_hand/` and is among the texts above, under the crate's name. The check is of "
            "one version; `tools/make_notices.py` lists a newer version as not yet checked. It was made by the "
            "authors of this repository with an AI assistant, and is no lawyer's opinion.\n"
        )
        for name, version, licence, where, taken, found in by_hand:
            parts.append(f"### `{name}` {version}\n")
            lines = [f"- Declared licence: {licence}"]
            if where:
                lines.append(f"- Repository: {where}")
            for file_name, source in taken:
                lines.append(f"- Text taken from: {source} (kept as `tools/licences_by_hand/{file_name}`)")
            if not taken:
                lines.append("- Text taken from: nowhere; the authors publish no licence file")
            parts.append("\n".join(lines) + "\n")
            if found:
                parts.append(found + "\n")
    parts.append("## npm packages compiled into the wallet window's screens\n")
    parts.append(
        "The window's screens (`wallet-window/dist`) are JavaScript built with Vite, and the code of these npm "
        f"packages is compiled into them. Which packages those are was found on {SCREEN_ON} by building the "
        "screens with a source map and reading its list of sources; no other package is in them. Their licence "
        "texts are among the texts above, copied from each package as npm ships it into "
        "`tools/licences_by_hand/`. `tools/make_notices.py` stops if `wallet-window/package-lock.json` names "
        "another version than the one looked at.\n"
    )
    for name, version, licence, where, kept in screen_packages():
        parts.append(f"### `{name}` {version}\n")
        lines = [f"- Declared licence: {licence}", f"- Repository: {where}"]
        for file_name, shipped in kept:
            lines.append(f"- Text taken from: the package's file `{shipped}` (kept as `tools/licences_by_hand/{file_name}`)")
        parts.append("\n".join(lines) + "\n")
    if without:
        parts.append("## Crates that ship no licence file, not yet checked\n")
        parts.append(
            "These crates carry no licence file in their source, and nobody has yet looked them up by hand. "
            "Each is listed with the licence its authors declare and where it is published. Look each up, and "
            "add it to `BY_HAND` in `tools/make_notices.py`, before a program is published.\n"
        )
        for name, version, licence, where in without:
            parts.append(f"### `{name}` {version}\n")
            lines = [f"- Declared licence: {licence}"]
            if where:
                lines.append(f"- Repository: {where}")
            parts.append("\n".join(lines) + "\n")
            if standard_only(licence):
                parts.append("The standard text of each licence named above applies. No copyright line is given here, because the crate ships none.\n")
            else:
                parts.append("The crate ships no text, and the declared licence is not one of the standard ones. Its text must be taken from the repository above before a program is published.\n")
    return "\n".join(parts), len(ordered), without, by_hand


# Ask for every system. The first must work; another that does not is left out.
used = []     # (system, node packages, window packages)
left_out = []
for index, system in enumerate(SYSTEMS):
    node_packages, window_packages, error = ask(system)
    if node_packages is None:
        if index == 0:
            sys.exit(f"cargo metadata failed for {system}:\n{error}")
        left_out.append(system)
        continue
    used.append((system, crates(node_packages), crates(window_packages)))

node = {}
window = {}
for _, node_found, window_found in used:
    node.update(node_found)
    window.update(window_found)
only_window = {key: value for key, value in window.items() if key not in node}

per_system = "\n".join(
    f"- `{system}` ({SYSTEM_NAMES[system]}): {len(n)} crates for the node, miner and text wallet, "
    f"{len(w)} for the wallet window"
    for system, n, w in used
)
covered = ", ".join(f"`{system}`" for system, _, _ in used)
if left_out:
    left_text = (
        "These systems are left out: "
        + ", ".join(f"`{system}` ({SYSTEM_NAMES[system]})" for system in left_out)
        + ". Cargo can name the crates of a system only when their sources are in the local cargo registry, "
        "and for these they are not yet. Nothing was fetched to fill the gap. A program for a system that is "
        "left out must not be published until its crates are listed here: fetch them on a machine that may go online "
        "(`cargo fetch --target <system>`), then run `tools/make_notices.py` again."
    )
else:
    left_text = "No system is left out."

everything = dict(node)
everything.update(only_window)
licences_text, distinct, without, by_hand = licences_file(everything)

screen_listed = " and ".join(
    f"`{name}` {version} ({licence}, {where})" for name, version, licence, where, _ in screen_packages()
)

text = f"""# Third-party notices

The Rust writing of Covenant Standard (CVN) is published under the MIT licence (see `LICENSE`). It contains, or is built with, the work of others listed here. Each is used under its own licence.

This file is written by `tools/make_notices.py` from the lock file. It names each crate that a build for these systems uses: {covered}. It gives the licence its authors publish each crate under. The texts of those licences are in `THIRD_PARTY_LICENSES.md`, written by the same script from the source of each crate, and they must travel with any program built from this repository. The count of crates for each system:

{per_system}

{left_text}

## Kept inside this repository

**RandomX engine** (`crates/cvn-randomx/`). Written in Rust from the Go implementation of RandomX at `git.gammaspectra.live/P2Pool/go-randomx`, version 4.7.0, as the Go program keeps it. BSD 3-clause licence; its text is in `crates/cvn-randomx/LICENSE`.

**The recovery word list** (`crates/cvn-core/src/recovery_wordlist.rs`). The 2,048 English words of Bitcoin's BIP39, in their published order, unchanged.

**The wallet window's built screens** (`wallet-window/dist`). Built from `wallet-window/src` with Svelte and Vite. The code of two npm packages is compiled into them: {screen_listed}. Their licence texts are in `THIRD_PARTY_LICENSES.md`, with how they were found. What the screens are built with is named in `wallet-window/package.json` and `wallet-window/package-lock.json`.

## Separate programs

**CVN edition of XMRig** (the optional fast miner). None of its code is in this repository. It is a separate program, a modified XMRig, published under the GNU General Public License version 3 at https://github.com/kalashnikovski/cvn-xmrig.

## Built with

**The Rust programming language and its standard library.** MIT or Apache 2.0 licence, at the user's choice: https://www.rust-lang.org/policies/licenses

### The node, the miner and the text wallet

{len(node)} crates over all the systems above, at the versions `Cargo.lock` names. The node and the wallet window share that lock file, and cargo counts the features of both together, so this list may name a crate that only the window is built with (`serde` and `serde_derive` are such); it leaves out none the node is built with. By licence:

{counted(node)}

{listed(node)}

### The wallet in a window, in addition

The window is a package of the same workspace (`wallet-window/src-tauri`), built by a command of its own from the same `Cargo.lock`. A build of it uses {len(window)} crates over all the systems above. {len(window) - len(only_window)} of them, at the same version, are also in the list above. The other {len(only_window)} are here; most come with Tauri, which draws the window. By licence:

{counted(only_window)}

{listed(only_window)}
"""
OUT.write_text(text, encoding="utf-8", newline="\n")
OUT_LICENCES.write_text(licences_text, encoding="utf-8", newline="\n")
print(f"{OUT.name}: {len(node)} crates for the node, {len(only_window)} more for the window")
for system, n, w in used:
    print(f"  {system}: node {len(n)}, window {len(w)}")
print(f"  left out: {', '.join(left_out) if left_out else 'none'}")
print(f"{OUT_LICENCES.name}: {distinct} distinct texts, {len(by_hand)} crates looked up by hand, "
      f"{len(without)} without a licence file and not yet checked")
for name, version, licence, _ in without:
    print(f"  no file: {name} {version} ({licence})")
unstated = [key for key, value in everything.items() if value[0] == "NOT STATED"]
if unstated:
    print("no licence stated:", sorted(unstated))
