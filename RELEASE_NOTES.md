Release candidate 15. A test release: the CVN Testnet has not started, and coins on any CVN test network have no value and carry over to nothing.

**This is the second package of the Rust program.** Release candidates 2 to 13 were the Go program, in [its own repository](https://github.com/kalashnikovski/cvn_node/releases), and release candidate 14 was the first of this one. It is the same chain written a second time, in Rust, to do what the Go program does. **No rule of the chain has changed since release candidate 13.** A node of this release, a node of release candidate 14 and a node of release candidate 13 share one chain: each takes every block the others make. Nothing is started afresh, and no chain file has to be deleted. A wallet, its address and its key work as before.

All of it was written with AI and read by AI reviewers and by nobody else. "What is known and not done", at the end, is the part to read before relying on any of it.

## What is new since release candidate 14

- **The pool is in.** The program runs a pool (`--pool CVN_ADDRESS`, paid out with `--pool-pay`) and mines at one (`--pool-mine HOST`, or `"mine_at_pool"` in `miner_config.json`). A pool shows its figures on `/pool` and `/pool.json`, and a miner reads them before it starts and tells what it is owed. A machine that joins a pool mines for the pool alone; a machine told nothing mines alone, as before. `MINING_GUIDE.md`, section 4, says how.
- **The built-in miner is no longer about thirty times slower than the fast miner.** On ordinary Intel and AMD processors it now turns each RandomX program into the processor's own code and asks the system for large pages. On the project's machine of 32 threads it makes about 15,400 hashes a second, where it made 587 in release candidate 14 and where the fast miner makes about 18,000. No hash has changed, and the node still checks every hash its miner finds the slow, plain way before it makes a block of it.
- **A release can be built again and compared.** The programs are built by one script, `tools/build_release.py`, with one compiler (`rust-toolchain.toml` names it: Rust 1.100.1) and the libraries of `Cargo.lock`. The names of the folders on the machine that built them are no longer inside the programs, and on Windows the linker's date is left out. Each release is built twice and published only if the two builds are the same file: the node in two folders, the wallet in a window twice in one. See "Checking a download", below, for what that shows and what it does not.
- **The second outside AI review has been acted on.** What it found about the saved key file, wiping keys from memory, the settings file, the third-party notices, the wallet window's reading of an answer, and putting a backup back is mended, each with a test that failed first. `PORTING.md` has a row for every finding, with what was left as it is and why.
- **A node no longer begins a new chain where a restore was cut off**, and it clears away the copies a check left behind.
- **On Windows the file of saved keys is its owner's alone**, and Ctrl-C at a password prompt leaves typing shown.
- **`LaunchWalletDevnet.bat`** opens the wallet in a window on the development network, and `Installation_Guide.md` begins with the quick way from this package and says what Windows Defender does with the fast miner.

## What is in the packages

| Package | What it holds |
|---|---|
| `cvn_rust_windows.zip` | `cvn_miner.exe` (the node, the miner, the pool and the text wallet), `cvn_wallet.exe` (the wallet in a window), five launcher files, the fast miner in its folder `xmrig-cvn`, and the guides |
| `cvn_rust_linux_amd64.tar.gz` | `cvn_miner`, the fast miner in its folder `xmrig-cvn`, and the guides |
| `cvn_rust_linux_arm64.tar.gz` | `cvn_miner` and the guides. There is no fast miner for ARM |

The wallet in a window is not built for Linux yet.

**The fast miner is in the package**, in the folder `xmrig-cvn` beside the program, so the program starts it by itself and nothing has to be downloaded or unpacked for it. It is the CVN edition of XMRig, release `cvn-6.26.0-2`, put in exactly as it was published at https://github.com/kalashnikovski/cvn-xmrig/releases and held to its SHA-256 when the package is built. It is another program, under another licence (GPL-3.0, in its folder), and its source is at that address. To mine with the built-in miner all the same, add `--miner builtin`.

On Windows the folder holds `WinRing0x64.sys`, a driver XMRig uses to tune the processor. Windows Defender and other antivirus programs warn about that file and about mining software wherever they meet them, and may remove files from the folder as you unpack it. `Installation_Guide.md`, "Windows Defender and the fast miner", says what to do and what each choice gives up. XMRig mines without the driver, a little slower, if you delete it.

## Checking a download

Each package comes with its SHA-256 sums, for the package and for each program in it, and GitHub signs a statement that each file was built by this repository's workflow at this tag: `gh attestation verify FILE --repo kalashnikovski/cvn_rust`.

To build the programs yourself and compare, get the source at the tag and run `python tools/build_release.py` (add `--window` for the wallet in a window); it prints the sums in the form of the `SHA256SUMS` files. `Installation_Guide.md`, section 3, gives the commands.

**What it shows.** That the same sources give the same `cvn_miner` in two folders on one machine: every release is built twice and compared before it is published. **The wallet in a window is the exception.** It is a package apart from the node's and uses the node's crates from outside its own folder, and cargo then marks what it builds with a figure worked out from the full name of the folder the sources are in. So `cvn_wallet.exe` comes out the same only where the sources are in a folder of the same full name as on GitHub's machine. That is expected to be `D:\a\cvn_rust\cvn_rust`; the log of the release's build says it, in the step that builds the programs. It is built twice in that one folder before a release, which shows that nothing in it depends on the time or on chance, and nothing more. **What it does not show.** That your machine gives the same file as GitHub's. The compiler and the libraries are pinned; the linker and the system's own libraries are not the project's to pin (Visual Studio's build tools on Windows, the distribution's on Linux), and another version of either can give another file from the same sources. A sum that differs is a reason to look, not proof of tampering. Nobody has yet compared a build made elsewhere with a published one.

## Starting

- **Windows, the development network:** unpack the package, double-click `LaunchMinerDevnet.bat`, and type the Bitcoin block height the network started from when it asks. It asks once, names the six seeds itself, and offers to make a wallet the first time. `LaunchWalletDevnet.bat` opens the wallet in a window on the same network.
- **Windows, otherwise:** `LaunchMiner.bat` (a private node), `LaunchMinerPublic.bat` (a public node), `LaunchWallet.bat` (the wallet in a window).
- **Linux, and anything typed:** `Installation_Guide.md` gives each command as it is typed, for both systems.

**Coming from the Go program.** Stop the Go program first: the two use the same ports, and only one can run on a machine. Your chain file is not carried over, because the two programs keep the chain in different kinds of file; this program downloads the chain again from the network. Your `miner_config.json` and your saved key (`wallet_key.json`) are read as they are. **A Go pool's record of shares is not read by this program.** Pay out everything the Go pool owes before changing a pool over; `PORTING.md` gives the order, under "The Chicago pool's change-over".

## What is in the program

- **The node.** It keeps the chain, checks every block, passes blocks and transfers on, answers the same pages over HTTP as the Go node, makes and checks backups of its chain, and can be private or public.
- **Mining alone.** With the fast miner beside it, the program starts it, shows its speed in its own window, and takes over with the built-in miner if the fast miner fails. The built-in miner hashes over the whole RandomX dataset where the machine has about 2.3 GB of memory free. With less it uses 256 MiB and is very much slower (89 hashes a second on the project's machine), and on a processor that is not x86-64 it carries each program out an instruction at a time, about ten times slower.
- **The pool**, both sides: running one and paying out from it, and mining at one.
- **The work server**, for mining software of another make.
- **The text wallet** (`cvn_miner --wallet`), question for question as the Go program's: balance, send, send with a gift, combine, renew, make a wallet, recovery words, a saved key.
- **The wallet in a window**, on Windows.

## How it is held to the Go program

Two programs that disagree about one block split a chain. So the Go program was asked thousands of questions and its answers written down, and the Rust program must give the same answers; the Go program's own tests are translated where the part they test exists here; and each part was broken on purpose, many ways, to see that the tests notice. The Rust program has gone through the development network's first 9,231 blocks and judged each as the Go program did. It has run on the development network since 6 December 2026, and blocks it mined were taken by the Go nodes. `PARITY.md` says what must match and what may differ. `PORTING.md` says how each part was checked and what the checks do not show.

The tests run on GitHub on every change, on Windows and on Linux, and RandomX's known hashes are worked out on an ARM machine too.

## Where it does not do as the Go program does, on purpose

Nothing here changes which blocks are valid. `PARITY.md` lists every one, by number; the ones a person may notice:

- **The pool keeps its record in a file of its own kind**, which the Go program cannot read, as this one cannot read the Go pool's. The messages between a pool and the command that pays out are this program's own too, so a pool is paid out by the program that runs it. What a miner sees is the same: the port, the login, and the pages `/pool` and `/pool.json`.
- **The pool's pages are mended in five places** where the Go pool's were odd (numbers 157 to 161): an empty list is written `[]`; an address asked for by itself gets the time of its newest share; the page tells the pool's own depth for blocks still waiting; and a miner does not believe a page with figures no pool could have.
- **The wallet signs what it showed.** When combining, renewing or sending a renewal again, the Go wallet asks the node for the coins a second time after you say yes, and signs by the second answer. A node that lies the second time could have you sign up to 25 transfers, each with the fee, where one was shown. This wallet signs by the answer it showed you, and it does not believe a list of coins that no chain could hold.
- **Putting a backup back keeps the chain file until the copy is whole.** The Go program moves the chain file away first and copies after; ended during the copy, it leaves no chain file. Here the copy is made and checked first. A backup that would be written over by the restore itself is refused.
- **Several saved keys.** The text wallet can save up to sixteen keys, each under its own password. The Go wallet reads only the first key of such a file.
- **A node that serves a web page holds a caller to limits**, so that one caller cannot take every connection.
- **A router that does not answer UPnP is also asked by PCP and NAT-PMP.**
- **The text wallet closes when what is typed runs out**, where the Go program shows its menu without end.
- **The miner's window does not blink.** It is cleared by the program itself, where the Go program starts a system command each time.

## What is known and not done

- **No independent person or firm has audited this program.** It has been read by AI reviewers, twice from outside. A few of the second review's findings were mended in part or left as they are, each on purpose; `PORTING.md` says which and why. One of them: thirty addresses working together can still take every place a public node keeps for callers from outside.
- **The pool has been run in tests only.** No pool of this program has run on a network, no fast miner has mined at one for an hour, none has had hundreds of miners, and this program's miner has not read a real Go pool's page over the network. The pool of the development network still runs the Go program.
- **Nobody on the project has run a node of this program on Linux.** The tests pass there and the program is built there, on GitHub's machines.
- **The wallet in a window has been run on Windows 11 alone.**
- **On ARM the built-in miner is about ten times slower** than on Intel and AMD, and there is no fast miner for ARM.
- **A first download of a long chain was about three times slower than the Go program's** when it was last measured, early in December 2026. Checking a proof of work has been made faster since, and the download has not been measured again.
- **A build made on another machine has not been compared with a published one**, and the wallet in a window can be built again to the same file only in a folder of one name (see "Checking a download").
- **Three rules are written and switched off**, each behind a block height that no network names. `UPGRADES.md` says what must happen before one is switched on.
- **The seeds and the pool of the development network run the Go program.**
