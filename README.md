# Covenant Standard (CVN) in Rust

<img src="wallet-window/src-tauri/icons/icon.png" alt="Covenant Standard" width="96">

This is a second writing of [Covenant Standard](https://github.com/kalashnikovski/cvn_node),
a proof-of-work chain, in Rust. That repository, the Go program, is archived since December 2026. This one was made to do exactly what the Go
program does, part by part, and every part of that
program is now written here. It is not finished: [ROADMAP.md](ROADMAP.md)
says what stands before it takes the Go program's place.

**Release candidate 26 is its newest package**, of 1 January 2027, a test release and its
thirteenth: https://github.com/kalashnikovski/cvn_rust/releases. **Since 28
December 2026 the CVN Testnet runs**, the public test of the launch
rules: it started that day from Bitcoin block 982,000, with the six seeds
and the project's pool on release candidate 25. Its coins have no value
and carry over to nothing. From 11 December 2026 until then the
development network was run by this program alone.
What is here builds and runs on the CVN Testnet: a node that mines
(`cvn_miner`), the text wallet inside it (`--wallet`), the wallet in a
window (`wallet-window`, `cvn_wallet.exe`), and the standalone mining app
in a window (`miner-window`, `cvn_miner_window.exe`). Each part has the
tests that hold it to the Go program. It starts the fast miner (the CVN
edition of XMRig) by itself when that is unpacked beside it. It runs a
pool (`--pool`, optional `--pool-fee N`, paid out with `--pool-pay`),
mines at a pool (`--pool-mine HOST`), mines alone through a trusted public
node (`--node-mine HOST`), and opens a work server without running the
built-in miner (`--work-server`). A pool shows its figures on `/pool`,
`/pool.json` and `/pool/stats.json`. On Windows, `cvn_miner_window.exe`
lets you mine alone, mine at a pool, mine through or follow a trusted
public node, or run a pool from one desktop window, and four launcher
files start the terminal programs and wallet by double-clicking, all on
the CVN Testnet: `LaunchMiner.bat`, `LaunchMinerPublic.bat`,
`LaunchMinerPool.bat` (mining at a pool) and `LaunchWallet.bat`.
`Check.bat` starts nothing: it looks at a Windows machine and says whether
the miner can start on it and reach the CVN Testnet, and changes
nothing ([Installation_Guide.md](Installation_Guide.md), section 5).
There are two Windows packages: `cvn_rust_windows.zip` holds the fast
miner, is the faster, and is the one that can mine at a pool, and its
folder is excluded from Windows Defender before it is unpacked;
`cvn_rust_windows_no_fast_miner.zip` holds none of what an antivirus
program objects to, and mines a little slower with the built-in miner.

## Why it can be trusted to match

Two programs that disagree about one block split a chain. So nothing here is
taken on trust:

- The Go program was asked thousands of questions and its answers written
  down (`vectors/`). The Rust code must give the same answers, the odd ones
  included.
- The Go program's own tests are translated one for one where the part they
  test exists here.
- Each part is broken on purpose, many ways, to see that the tests notice.

`PARITY.md` says what must match and what may differ. `PORTING.md` says what
has been ported, what has not, how each part was checked, and what the
checks do not show. Read those two before relying on anything here.

## Guides

| Page | What it is for |
|---|---|
| [TESTERS.md](TESTERS.md) | For someone who wants to mine on the CVN Testnet: which package to take, the steps, and what to report |
| [Installation_Guide.md](Installation_Guide.md) | Getting the program, from a package or from source, and starting a node, the text wallet and the wallet window |
| [RELEASE_NOTES.md](RELEASE_NOTES.md) | What the newest release holds, and what is known and not done |
| [MINING_GUIDE.md](MINING_GUIDE.md) | Mining alone with this program: the built-in miner, the fast miner, and the work server |
| [EXCHANGE_GUIDE.md](EXCHANGE_GUIDE.md) | Adding CVN to an exchange: addresses, deposits, when a deposit is final, withdrawals, and every page a node answers |
| [ROADMAP.md](ROADMAP.md) | What is ported, what is not, what stands before this program takes the Go program's place, and the plan for the chain to the launch and after |
| [WHITEPAPER.md](WHITEPAPER.md) | The rules of the chain, kept in step with each change |
| [deploy/README.md](deploy/README.md) | The scripts that set up a seed or a pool on a Linux server |
| [UPGRADES.md](UPGRADES.md) | How a change to the rules is announced, and how a height is written into this program |
| [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md) | The work of others this program is built with |
| [THIRD_PARTY_LICENSES.md](THIRD_PARTY_LICENSES.md) | The licence texts of that work, in full |

The pages about the chain itself are kept here too. Until 16 December
2026 they were the Go repository's; it is archived, so they were brought
over and brought up to date for this program:

| Page | What it is for |
|---|---|
| [FAIR_LAUNCH.md](FAIR_LAUNCH.md) | How anyone can check that the start is fair, with the script [check_launch.py](check_launch.py) |
| [HARD_QUESTIONS.md](HARD_QUESTIONS.md) | The questions a sceptic would ask, with straight answers |
| [FOR_WRITERS.md](FOR_WRITERS.md) | The facts in one place, for people who write or make videos about CVN |
| [MINING_SOFTWARE.md](MINING_SOFTWARE.md) | What mining software must do, with values to test against (tests hold the page to the program) |
| [SEED_HOSTS.md](SEED_HOSTS.md) | Who runs the seeds, what they are trusted with, and how to host one (a test holds its list to the program's) |
| [POOL_GUIDE.md](POOL_GUIDE.md) | Running a pool with this program and `deploy/install_pool.sh` |

[EXCHANGE_GUIDE.md](EXCHANGE_GUIDE.md) and [UPGRADES.md](UPGRADES.md), above, are the Go
repository's pages of the same names joined with what this repository
said of them.

## What is here

| Folder | What it holds |
|---|---|
| `crates/cvn-core` | The rules: what a valid block and a valid transfer are, difficulty, rewards, the vault, the sweep, replacing blocks |
| `crates/cvn-randomx` | RandomX in the form a node checks blocks with, right and slow, and the whole dataset a miner hashes over |
| `crates/cvn-store` | A node's chain kept in one file, and what a node does when that file is damaged |
| `crates/cvn-net` | How a node reaches the network: asking the home router to open ports, a message on the wire and the limits on what a stranger may send, what a node remembers of the addresses it deals with, what nodes say to each other, private and public nodes, whom a node catches up from, and where Bitcoin's headers come from |
| `crates/cvn-node` | The chain a node keeps and how it catches up, the transfers kept waiting, what a node answers over HTTP, the miner and the work server, backups, and the start of a node |
| `crates/cvn-pool` | A pool's record of shares and its copies, its reading of the chain, and its paying out |
| `crates/cvn-miner` | The program itself, `cvn_miner`: node, miner, pool and text wallet |
| `crates/cvn-sign` | A program of its own, `cvn_sign`: builds and signs transfers with no connection, for an exchange or anyone who pays out from a program of their own ([EXCHANGE_GUIDE.md](EXCHANGE_GUIDE.md), section 4) |
| `crates/cvn-wallet` | The wallet: what it asks of nodes, sending, giving, combining and renewing, the saved key, the text menu, and what a window asks of it |
| `wallet-window` | The wallet in a window, built with Tauri. It is a member of the same workspace, with one lock file for both, and is built only when it is named |
| `miner-window` | The standalone mining app in a window (`cvn_miner_window`), built with Tauri: solo mining, pool mining, trusted public node following and mining, and pool operator tools (pool fee %, port reachability test, server install command) |
| `vectors/` | The Go program's answers, 9,231 blocks of the development network, and the Go program's recorded answers for its pages |
| `tools/` | The script that copied those blocks from a node, the one that worked out the answers for the root of a block's transactions, the one that writes the notices, and the one that builds a release (`build_release.py`) |

## Running the tests

With the compiler `rust-toolchain.toml` names (Rust 1.100.1, which `rustup` fetches by itself):

    cargo test

Two tests work out thousands of RandomX hashes and one reads the machine's
own network settings; they run only when asked for, with `-- --ignored`.

The wallet and miner windows are members of the same workspace and are
left out of a command that names no package, because Tauri, which draws
them, is not built on Linux here. Name them to test or build them, on
Windows:

    cargo test -p cvn-wallet-window
    cargo build --release -p cvn-wallet-window
    cargo test -p cvn-miner-window
    cargo build --release -p cvn-miner-window

Its screen is kept built in `wallet-window/dist`, so cargo alone builds the
program. After a change to the screen (`wallet-window/src`), build it again
in `wallet-window` with `npm install --legacy-peer-deps` and `npm run build`. Until
it is built again, the window's tests fail.

## Building a release

The programs of a release are built by `tools/build_release.py` and by
nothing else:

    python tools/build_release.py --window --check

It builds with the pinned compiler and `Cargo.lock`, replaces the names of
the folders the sources and cargo are in by fixed names, and on Windows
has the linker leave its date out and take one Windows SDK (the script
names it and stops if it is not installed), so that the same sources give
the same file. `--check` builds a second time from a copy of the sources in another
folder and fails if the two builds differ; the release workflow and the
tests on every push do that, for the node and for the wallet window. (In
release candidate 15 the window's file still depended on the folder's
name: it was a package apart then. It joined the workspace for this.) It prints each program's SHA-256, to compare
with a release's `SHA256SUMS` files. [Installation_Guide.md](Installation_Guide.md),
section 3, says what that comparison shows and what it does not.

## What is here and not in the Go program

A router that does not answer UPnP is also asked by PCP and by NAT-PMP. The
Go program stops at UPnP. `PORTING.md` says why this one addition was made
and how it is kept apart from the port.

A node, and a machine mining at a pool, asks GitHub once a day which
releases of this program are out, and says one line when one is newer than
itself. It downloads nothing. Setting `CVN_NO_RELEASE_CHECK` to anything
but `0`, `false`, `no` or `off` switches the asking off; one of those four,
or nothing, leaves it on. A node started `--private` never asks, since
GitHub would see its address, and says so when it starts. The Go program
never asks.

Four rules are written that the Go program does not have, each behind a
block height a network names: two mend odd things the Go program does,
the third gives a block the root of a tree of its transactions, the first
piece of a wallet that keeps no chain, and the fourth lets three keys share an
address that any two of them spend. The development network names
height 1 for the first three since it was begun afresh in December 2026 with
this program alone, so no Go node can follow it, and block 4,000 for the
fourth. The CVN Testnet, which started from Bitcoin block 982,000, names its
first block for all four. Where no height is named this program gives
every block the verdict and the identifier the Go program gives it.
`UPGRADES.md` says what must happen before one is switched on.

## How it was written

Like the Go program, this code was designed by the maintainer and written
with AI. It has been read in four rounds from outside by AI reviewers that wrote
none of it (`PORTING.md` says what they found and what was done). The
third round read the size rule and shared addresses among the rest. No independent
person or firm has audited it.

## Licence

MIT, as the Go program is: see `LICENSE`. The RandomX crate is ported from
`go-randomx` and carries that project's licence in its own folder.
