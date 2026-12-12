Release candidate 16. A test release: the CVN Testnet has not started, and coins on any CVN test network have no value and carry over to nothing.

**The development network is begun afresh with this release, and an earlier program cannot join it.** Its new first block is made from Bitcoin block 979721. Every block of the new network follows three rules that no network followed before, so a node of release candidate 15 or earlier, and every node of the Go program, takes none of its blocks. The old chain of the development network is left behind: its blocks and its coins are not carried over. (Nobody had mined at the Go pool, so it owed nothing.) A wallet, its recovery words, its address and its saved key work as before, and hold nothing on the new network until something is mined or sent to them there.

Bitcoin block 979721 was mined on 11 December 2026 at 20:54 UTC, so a node of this release starts on the new network at once and waits for nothing. By 12 December 2026 all six seeds and the pool's server ran this release and held the same first block. In the network's first day the project's one miner mined some 130 blocks: the first came seconds apart, difficulty rose from 5,000 to about 730,000, and blocks then came about 44 seconds apart. Nobody outside the project had reported joining when these notes were last changed.

**This is the third package of the Rust program.** Release candidates 2 to 13 were the Go program, in [its own repository](https://github.com/kalashnikovski/cvn_node/releases); 14 and 15 were this one, on the chain the Go program began. From this release the development network is run by this program alone.

All of it was written with AI and read by AI reviewers and by nobody else. "What is known and not done", at the end, is the part to read before relying on any of it.

## What to do if you ran an earlier release on the development network

1. Stop the old program, the Go one or release candidate 15.
2. Unpack this package. On Windows, double-click `LaunchMinerDevnet.bat`. It holds the height 979721 and the six seeds and asks for nothing. Where the folder holds a chain from before, it offers to set that chain aside under another name; choose that. Nothing is deleted.
3. On Linux, or typing the command yourself: start in a folder without the old chain file (`cvn_devnet.db`) and the old `genesis_anchor_devnet.txt`, with `CVN_DEVNET_ANCHOR_HEIGHT=979721`. `Installation_Guide.md` gives the command.
4. Until every seed has moved over, a node of this release finds seeds that are still on the old chain. It says, loudly, that they started from a different first block, and takes nothing from them. That is the old network and the new one meeting, and it stops when the seeds have moved.

If you mine at the development network's pool, nothing changes on your side once the pool is up again: the port and the login are the same.

## What is new since release candidate 15

- **The development network follows three rules from its first mined block.** They were written in December 2026 and switched off until now. A block is refused if a transfer in it came with its size written in any but the plain way. A block's proof of work is worked out with the key's programs made as published RandomX makes them. The digest of a block's transactions in its header is made from the root of a tree of them. `UPGRADES.md` and `PARITY.md` describe each. They hold on the development network alone: the CVN Testnet has not started and has been given none of them.
- **`LaunchMinerDevnet.bat` holds the network's Bitcoin height** and no longer asks for it. It remembers the height a folder last started from, and offers to set an old chain aside where the height is another.
- **A node on a machine of one processor no longer goes deaf while it downloads the chain.** Such a node used to work out every proof of work of a downloaded batch with the chain held still, and its pages (`/tip` and the rest) did not answer meanwhile. This was found on the first seed that ran this program, a Linux server of one processor. It now works the proofs out ahead, eight side by side, as a machine of several processors does, and holds the chain still only to store them. On the project's machine that makes a proof about 83 ms a block where it was 229. It has not yet been measured on a seed.
- **The node built on the project's machine is the file GitHub published.** Release candidate 15's `cvn_miner.exe` from GitHub was not, at first, the file built here from the same tag: the two were linked with different Windows SDKs. Linked with the same one, they are the same file, sum for sum. The build script now names the SDK (10.0.26100.0) and stops if the machine does not have it.
- **The wallet in a window can be built again in any folder.** It is now a member of the node's workspace, with one lock file for both, and its program no longer follows the name of the folder its sources are in. What release candidate 15's notes said of the one folder no longer holds.
- **A test that failed once on Linux is mended.** It named ports in the range Linux hands out by itself. Nothing in the program changed.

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

**What it shows.** That the same sources give the same programs in two folders on one machine: every release is built twice, in two folders, and published only if the two builds are the same files. And, once, across two machines: release candidate 15's `cvn_miner.exe` was built on the project's Windows machine to the file GitHub published, when linked with the same Windows SDK.

**What it does not show.** That your machine gives the same file as GitHub's. The compiler, the libraries and on Windows the SDK are pinned. On Windows, Visual Studio's linker is not; it happened to be the same version on both machines. On Linux the distribution's linker and libraries are not pinned, and nobody has compared a Linux build made elsewhere with a published one. Nor has the wallet in a window been compared between two machines. A sum that differs is a reason to look, not proof of tampering. On Windows the script stops if the SDK it names is not installed; `--any-sdk` builds with whatever the machine has, and may give another file.

## Starting

- **Windows, the development network:** unpack the package and double-click `LaunchMinerDevnet.bat`. It names the six seeds and the height itself, and offers to make a wallet the first time. `LaunchWalletDevnet.bat` opens the wallet in a window on the same network.
- **Windows, otherwise:** `LaunchMiner.bat` (a private node), `LaunchMinerPublic.bat` (a public node), `LaunchWallet.bat` (the wallet in a window).
- **Linux, and anything typed:** `Installation_Guide.md` gives each command as it is typed, for both systems.

**Coming from the Go program.** Stop the Go program first: the two use the same ports, and only one can run on a machine. Your chain file is not carried over. Your `miner_config.json` and your saved key (`wallet_key.json`) are read as they are. A Go pool's record of shares is not read by this program.

## What is in the program

- **The node.** It keeps the chain, checks every block, passes blocks and transfers on, answers the same pages over HTTP as the Go node, makes and checks backups of its chain (one a day, seven kept, unless told otherwise), and can be private or public.
- **Mining alone.** With the fast miner beside it, the program starts it, shows its speed in its own window, and takes over with the built-in miner if the fast miner fails. The built-in miner hashes over the whole RandomX dataset where the machine has about 2.3 GB of memory free. With less it uses 256 MiB and is very much slower (89 hashes a second on the project's machine), and on a processor that is not x86-64 it carries each program out an instruction at a time, about ten times slower.
- **The pool**, both sides: running one and paying out from it, and mining at one.
- **The work server**, for mining software of another make.
- **The text wallet** (`cvn_miner --wallet`), question for question as the Go program's: balance, send, send with a gift, combine, renew, make a wallet, recovery words, a saved key.
- **The wallet in a window**, on Windows.

## How it is held to the Go program

Two programs that disagree about one block split a chain. So the Go program was asked thousands of questions and its answers written down, and the Rust program must give the same answers; the Go program's own tests are translated where the part they test exists here; and each part was broken on purpose, many ways, to see that the tests notice. The Rust program went through the old development network's first 9,231 blocks and judged each as the Go program did, and ran on that network from 6 December 2026, where blocks it mined were taken by the Go nodes.

All of that still holds for the rules as the Go program has them, and the tests still run against them: the old network is kept in the code for it. **The three rules of the new network are this program's alone.** No second program checks them. They are held by this repository's own tests, and by the known hashes of published RandomX. `PARITY.md` says what must match and what may differ. `PORTING.md` says how each part was checked and what the checks do not show.

The tests run on GitHub on every change, on Windows and on Linux, and RandomX's known hashes are worked out on an ARM machine too.

## Where it does not do as the Go program does, on purpose

Apart from the three rules of the development network, nothing here changes which blocks are valid. `PARITY.md` lists every difference, by number; the ones a person may notice:

- **The pool keeps its record in a file of its own kind**, which the Go program cannot read, as this one cannot read the Go pool's. The messages between a pool and the command that pays out are this program's own too, so a pool is paid out by the program that runs it. What a miner sees is the same: the port, the login, and the pages `/pool` and `/pool.json`.
- **The pool's pages are mended in five places** where the Go pool's were odd (numbers 157 to 161): an empty list is written `[]`; an address asked for by itself gets the time of its newest share; the page tells the pool's own depth for blocks still waiting; and a miner does not believe a page with figures no pool could have.
- **The wallet signs what it showed.** When combining, renewing or sending a renewal again, the Go wallet asks the node for the coins a second time after you say yes, and signs by the second answer. A node that lies the second time could have you sign up to 25 transfers, each with the fee, where one was shown. This wallet signs by the answer it showed you, and it does not believe a list of coins that no chain could hold.
- **Putting a backup back keeps the chain file until the copy is whole.** The Go program moves the chain file away first and copies after; ended during the copy, it leaves no chain file. Here the copy is made and checked first. A backup that would be written over by the restore itself is refused.
- **Several saved keys.** The text wallet can save up to sixteen keys, each under its own password. The Go wallet reads only the first key of such a file.
- **A node that serves a web page holds a caller to limits**, so that one caller cannot take every connection.
- **A router that does not answer UPnP is also asked by PCP and NAT-PMP.**
- **A node of one processor works proofs out ahead** (number 162), where the Go program does so only with two or more.
- **The text wallet closes when what is typed runs out**, where the Go program shows its menu without end.
- **The miner's window does not blink.** It is cleared by the program itself, where the Go program starts a system command each time.

## What is known and not done

- **No independent person or firm has audited this program.** It has been read by AI reviewers, twice from outside. A few of the second review's findings were mended in part or left as they are, each on purpose; `PORTING.md` says which and why. One of them: thirty addresses working together can still take every place a public node keeps for callers from outside.
- **The three rules have run on a network for one day, with one miner.** Before the development network was begun afresh they were tried in this repository's tests only. They have had no review round of their own from outside, no block has tried to break one of them on the network, and no other program checks a block under them.
- **The new network is the project's own machines so far**: six seeds and a pool's server on Linux, and one miner on Windows, whose wallet in a window showed its balance there. It has not yet run across a change of the mining key. The launcher's new part was tried with a stand-in for the program.
- **Nobody has mined at the pool.** A pool of this program runs on the development network since 12 December 2026 and follows the chain. It has taken no share, found no block and paid nobody, no fast miner has mined at one for an hour, and none has had hundreds of miners. While a pool is still catching up with the network its page says "this node is not a pool"; that is mended for the next release.
- **The block explorer's page is not in this release's packages.** A node of this release shows a single line at `/` unless `explorer.html` is put beside the program, from this repository. The next release's packages hold it.
- **One node of this program has run on Linux, as a seed of the old network**, from 11 December 2026 on release candidate 15. It started, found its Bitcoin block, and was taken as a peer by the Go seeds; it downloaded slowly and did not answer its pages meanwhile. The mend for that is in this release and has not been seen on a seed.
- **A node checks a proof of work slowly**: about a quarter of a second each on the project's machine, eight side by side about 74 ms each. A first download of a long chain was about three times slower than the Go program's when it was last measured, early in December 2026. The new network begins short.
- **The wallet in a window has been run on Windows 11 alone.**
- **On ARM the built-in miner is about ten times slower** than on Intel and AMD, and there is no fast miner for ARM.
- **A Linux build made on another machine has not been compared with a published one**, nor the wallet in a window between two machines, and Visual Studio's linker is not pinned (see "Checking a download").
- **A transfer has one signature.** Nothing on this network needs two people to sign.
