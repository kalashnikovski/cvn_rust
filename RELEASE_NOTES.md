Release candidate 14. A test release: the CVN Testnet has not started, and coins on any CVN test network have no value and carry over to nothing.

**This is the first package of the Rust program.** Release candidates 2 to 13 were the Go program, in [its own repository](https://github.com/kalashnikovski/cvn_node/releases). This one is the same chain written a second time, in Rust, to do what the Go program does. **No rule of the chain has changed since release candidate 13.** A node of this release and a node of release candidate 13 share one chain: each takes every block the other makes. Nothing is started afresh, and no chain file has to be deleted. A wallet, its address and its key work as before.

All of it was written with AI and read by AI reviewers and by nobody else. "What is known and not done", at the end, is the part to read before relying on any of it.

## What is in the packages

| Package | What it holds |
|---|---|
| `cvn_rust_windows.zip` | `cvn_miner.exe` (the node, the miner and the text wallet), `cvn_wallet.exe` (the wallet in a window), four launcher files, the fast miner in its folder `xmrig-cvn`, and the guides |
| `cvn_rust_linux_amd64.tar.gz` | `cvn_miner`, the fast miner in its folder `xmrig-cvn`, and the guides |
| `cvn_rust_linux_arm64.tar.gz` | `cvn_miner` and the guides. There is no fast miner for ARM |

The wallet in a window is not built for Linux yet.

Each package comes with its SHA-256 sums, and GitHub signs a statement that each file was built by this repository's workflow at this tag: `gh attestation verify FILE --repo kalashnikovski/cvn_rust`.

**The fast miner is in the package**, in the folder `xmrig-cvn` beside the program, so the program starts it by itself and nothing has to be downloaded or unpacked for it. It is the CVN edition of XMRig, release `cvn-6.26.0-2`, put in exactly as it was published at https://github.com/kalashnikovski/cvn-xmrig/releases and held to its SHA-256 when the package is built. It is another program, under another licence (GPL-3.0, in its folder), and its source is at that address. To mine with the built-in miner all the same, add `--miner builtin`.

On Windows the folder holds `WinRing0x64.sys`, a driver XMRig uses to tune the processor. Some antivirus programs warn about that file wherever they meet it, and may warn about this package because of it. XMRig mines without it, a little slower, if you delete it.

## Starting

- **Windows, the development network:** unpack the package, double-click `LaunchMinerDevnet.bat`, and type the Bitcoin block height the network started from when it asks. It asks once, names the six seeds itself, and offers to make a wallet the first time.
- **Windows, otherwise:** `LaunchMiner.bat` (a private node), `LaunchMinerPublic.bat` (a public node), `LaunchWallet.bat` (the wallet in a window).
- **Linux, and anything typed:** `Installation_Guide.md` gives each command as it is typed, for both systems.

**Coming from the Go program.** Stop the Go program first: the two use the same ports, and only one can run on a machine. Your chain file is not carried over, because the two programs keep the chain in different kinds of file; this program downloads the chain again from the network. Your `miner_config.json` and your saved key (`wallet_key.json`) are read as they are.

## What is in the program

- **The node.** It keeps the chain, checks every block, passes blocks and transfers on, answers the same pages over HTTP as the Go node, makes and checks backups of its chain, and can be private or public.
- **Mining alone.** With the fast miner beside it, the program starts it, shows its speed in its own window, and takes over with the built-in miner if the fast miner fails. The built-in miner hashes over the whole RandomX dataset where the machine has about 2.3 GB of memory free: 587 hashes a second on the project's machine of 32 threads, where the fast miner makes about 18,000.
- **The work server**, for mining software of another make.
- **The text wallet** (`cvn_miner --wallet`), question for question as the Go program's: balance, send, send with a gift, combine, renew, make a wallet, recovery words, a saved key.
- **The wallet in a window**, on Windows.

## How it is held to the Go program

Two programs that disagree about one block split a chain. So the Go program was asked thousands of questions and its answers written down, and the Rust program must give the same answers; the Go program's own tests are translated where the part they test exists here; and each part was broken on purpose, many ways, to see that the tests notice. The Rust program has gone through the development network's first 9,231 blocks and judged each as the Go program did. It has run on the development network since 6 December 2026, and blocks it mined were taken by the Go nodes. `PARITY.md` says what must match and what may differ. `PORTING.md` says how each part was checked and what the checks do not show.

The tests run on GitHub on every change, on Windows and on Linux, and RandomX's known hashes are worked out on an ARM machine too.

## Where it does not do as the Go program does, on purpose

Nothing here changes which blocks are valid. `PARITY.md` lists every one, by number; the ones a person may notice:

- **The wallet signs what it showed.** When combining, renewing or sending a renewal again, the Go wallet asks the node for the coins a second time after you say yes, and signs by the second answer. A node that lies the second time could have you sign up to 25 transfers, each with the fee, where one was shown. This wallet signs by the answer it showed you, and it does not believe a list of coins that no chain could hold.
- **Putting a backup back keeps the chain file until the copy is whole.** The Go program moves the chain file away first and copies after; ended during the copy, it leaves no chain file. Here the copy is made and checked first. A backup that would be written over by the restore itself is refused.
- **Several saved keys.** The text wallet can save up to sixteen keys, each under its own password. The Go wallet reads only the first key of such a file.
- **A node that serves a web page holds a caller to limits**, so that one caller cannot take every connection.
- **A router that does not answer UPnP is also asked by PCP and NAT-PMP.**
- **The text wallet closes when what is typed runs out**, where the Go program shows its menu without end.
- **The miner's window does not blink.** It is cleared by the program itself, where the Go program starts a system command each time.

## What is known and not done

- **No independent person or firm has audited this program.** It has been read by AI reviewers. The second outside AI review, of December 2026, is not finished being acted on: its findings on consensus, the miner, the web server, the wallet against a lying node and putting a backup back are mended, and its findings on how the saved key file is read and written, on wiping secrets from memory, on the settings file and on the third-party notices are not.
- **The pool is not in this program**: neither running one nor mining at one. The program refuses each in one sentence. Use the Go program, release candidate 13, for both.
- **The wallet window takes an answer that holds the word SUCCESS anywhere as a success**, when combining and renewing. A node that lies could make a failure look like a success. The Go program's window does the same.
- **Nobody on the project has run a node of this program on Linux.** The tests pass there and the program is built there, on GitHub's machines.
- **The wallet in a window has been run on Windows 11 alone.**
- **The built-in miner is about thirty times slower than the fast miner.** It does not use large pages and does not turn RandomX programs into machine code.
- **A first download of a long chain is slower than the Go program's**, because checking a proof of work is slower here.
- **Three rules are written and switched off**, each behind a block height that no network names. `UPGRADES.md` says what must happen before one is switched on.
- **The seeds and the pool of the development network run the Go program.**
