Release candidate 17. A test release: the CVN Testnet has not started, and coins on any CVN test network have no value and carry over to nothing.

**Nothing in this release changes which blocks are valid.** A node of release candidate 16 and a node of this one follow the same development network, the one begun afresh with release candidate 16 from Bitcoin block 979721. A node of release candidate 15 or earlier, and every node of the Go program, still takes none of its blocks. Your chain file, your wallet, its recovery words and your saved key are used as they are.

The development network was two days old when these notes were written. On 13 December 2026 it passed its first change of the mining key, at block 2021, and the six seeds, all on release candidate 16, held the same block seventeen blocks later. The project's one miner mines at the network's pool since 12 December 2026, and the pool finds blocks with its work: 721 by 13 December. Nobody outside the project had reported joining.

**This is the fourth package of the Rust program.** Release candidates 2 to 13 were the Go program, in [its own repository](https://github.com/kalashnikovski/cvn_node/releases); 14 and 15 were this one, on the chain the Go program began; 16 began the development network afresh, and it is run by this program alone.

All of it was written with AI and read by AI reviewers and by nobody else. "What is known and not done", at the end, is the part to read before relying on any of it.

## What to do if you run release candidate 16

1. Stop the program.
2. Unpack this package over the old one, or beside it and move your folder's files across: the chain file (`cvn_devnet.db`), `genesis_anchor_devnet.txt`, `miner_config.json` and `wallet_key.json` are read as they are.
3. Start it as before. Nothing is downloaded again.

If you ran release candidate 15 or earlier, or the Go program, on the development network, your old chain is not this network's: the notes of release candidate 16 say how to start afresh, and `LaunchMinerDevnet.bat` still offers to set an old chain aside.

## What is new since release candidate 16

- **A node downloads a chain faster.** While it downloads, a node works out the proofs of work of a batch of blocks ahead. On Intel and AMD processors it now does that with the key's eight programs written out as the processor's own code. On the project's machine a proof in a batch takes about 54 thousandths of a second where it took 131. The code is tried against the plain way each time it is made and is not used if it differs, and an answer worked out ahead that would refuse a block is thrown away and worked out again the plain way. A new block on top of the chain is judged the plain way, as before. Setting `CVN_NO_JIT` to anything has every proof worked out the plain way. All 514 blocks the network then had were worked out both ways and came out the same. **It has not run on Linux, where the seeds are, and no whole download has been timed with it.**
- **The built-in miner starts sooner.** Its 2 GiB table is filled with the same code: a stretch that took 82 thousandths of a second takes 27. `CVN_NO_JIT` leaves it the plain way too: with it set the program makes no code of its own at all, in the miner or in the node.
- **A node that is stopped asks the router to close its ports again.** A public node whose router opened the two ports for it (by UPnP, PCP or NAT-PMP) asks the router to close them when you press Ctrl-C, close its window or stop its service, and says so in one line if the router agreed. For that the program may take up to four and a half seconds to end. A node whose router forwards nothing ends as before, and a node ended by force asks nothing. **It has not been tried against a real router**, only against routers of the tests, and its Linux half has only been built on Windows.
- **The program tells you when a newer release is out.** A node, and a machine mining at a pool, asks GitHub three minutes after it starts and once a day after that which releases are out, and says one line, once, when one is newer than the one you run. It downloads and installs nothing. GitHub sees that your machine asked, and nothing about your node. Setting `CVN_NO_RELEASE_CHECK` to anything switches it off. Since release candidate 16 does not ask, this is the first release that can tell you of the next.
- **`LaunchMinerPool.bat` mines at a pool by double-clicking**, on Windows. It asks for the pool's address and the network the first time and keeps them in `pool_mine_at.txt`. It has been tried with a stand-in for the program and not yet against a pool.
- **A pool answers `/pool/stats.json`**, with its figures under the names that sites which list pools read (its speed, its miners, its fee, the least it pays, the network's difficulty and speed, the height). `/pool.json` is unchanged. No such site has been asked what it reads, and no running pool has served the page yet.
- **A machine mining at a pool counts its shares as accepted, stale and refused**, in the Go program's words.
- **A pool that is still catching up with the network says it is starting**, where its page used to say "this node is not a pool".
- **The block explorer's page is in the packages**, beside the program, so a node shows it at `/` without anything being fetched.
- **Two scripts set up a seed and a pool on a Linux server** (`deploy/` in the repository). Neither has been run on a server yet.
- **The guides give the quick way on Linux**, with the fast miner and large pages, and the mining guide has the part "Using the fast miner".

## What is in the repository since this release, and in no package yet

Written on 13 December 2026. None of this is in the packages of release candidate 17; it goes into the next one. None of it changes which blocks are valid.

- **The Windows programs need nothing installed.** `cvn_miner.exe` and `cvn_sign.exe` of release candidates 14 to 17 ask Windows for `vcruntime140.dll`, the Visual C++ runtime. Most machines have it because some other program brought it; one that does not shows "vcruntime140.dll was not found" and the miner does not start. If that happens to you with this release, install Microsoft's "Visual C++ Redistributable" for x64 and start again. The runtime is now linked into both programs, and the tool that builds a release stops if a program still asks for it. The fast miner in the package never needed it. Tried on the project's machine alone, by reading what each program asks for: not yet on a Windows machine that has never had the runtime.
- **`Check.bat` says whether the miner can start**, on Windows. Double-click it in the package's folder. It looks at the Windows version, the files, room on the drive, memory, whether the programs start, whether port 28080 is free, whether the six seeds answer and whether the clock is right, and marks each `[OK]`, `[NOTE]` or `[PROBLEM]`. It installs and changes nothing.
- **A miner that a seed has no room to push blocks to is told so, and keeps up anyway.** A node pushes new blocks to 256 others. A private miner that connected after those places were taken was answered like the rest and sent nothing: it wrote "Live block feed open" and learnt of new blocks once a minute. In a trial such a miner had 7 of 57 blocks on the seed's chain where a miner with a place had 31. Now the seed says it has no place, the miner tells its owner in one line, asks for a place again every 15 seconds, and looks for newer blocks every 5 seconds meanwhile: 30 of 63 in the same trial. The asking was measured against one node holding 600 stand-ins for miners and could not be told from no asking at all. **Both ends must run the new program**: the six seeds run release candidate 16, so nothing changes on the development network until they are updated. Tried on one Windows machine over loopback, not on a server or a real line.

- **The two limits on a seed stay as they are in the next release, decided on 14 December 2026.** A node pushes new blocks to 256 others and holds 600 connections from nodes that are not seeds. A private miner connects to every seed, so with six seeds and no other public node these are the whole network's figures, not one seed's: about 256 miners are pushed blocks, and about 600 can be connected at all. Miners 257 to 600 are told they have no place and keep up by looking every 5 seconds (the point above). **A miner past the 600th is still hung up on with nothing said**, by the seed to the miner or in the seed's log: it tries again, and learns of new blocks once a minute, the slow way the point above mended for the others. As far as the code was read, and this was not tried, the blocks it mines reach a full seed no better, since the call that carries them is hung up on too. That is left for the release after the next. The development network has one miner.

## What is in the packages

| Package | What it holds |
|---|---|
| `cvn_rust_windows.zip` | `cvn_miner.exe` (the node, the miner, the pool and the text wallet), `cvn_wallet.exe` (the wallet in a window), six launcher files, the fast miner in its folder `xmrig-cvn`, the explorer's page and the guides |
| `cvn_rust_linux_amd64.tar.gz` | `cvn_miner`, the fast miner in its folder `xmrig-cvn`, the explorer's page and the guides |
| `cvn_rust_linux_arm64.tar.gz` | `cvn_miner`, the explorer's page and the guides. There is no fast miner for ARM |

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
- **Windows, otherwise:** `LaunchMiner.bat` (a private node), `LaunchMinerPublic.bat` (a public node), `LaunchMinerPool.bat` (mining at a pool), `LaunchWallet.bat` (the wallet in a window).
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
- **A router that does not answer UPnP is also asked by PCP and NAT-PMP**, and a node that is stopped asks the router to close the ports again (number 166). The Go program leaves them to the router.
- **A node of one processor works proofs out ahead** (number 162), where the Go program does so only with two or more.
- **An answer worked out ahead never refuses a block** (number 164): one that falls short is worked out again by itself.
- **The program asks GitHub once a day whether a newer release is out** (number 167). The Go program asks nobody.
- **A pool answers `/pool/stats.json`**, which the Go pool does not have.
- **The text wallet closes when what is typed runs out**, where the Go program shows its menu without end.
- **The miner's window does not blink.** It is cleared by the program itself, where the Go program starts a system command each time.

## What is known and not done

- **No independent person or firm has audited this program.** It has been read by AI reviewers, twice from outside. A few of the second review's findings were mended in part or left as they are, each on purpose; `PORTING.md` says which and why. One of them: thirty addresses working together can still take every place a public node keeps for callers from outside.
- **The three rules have run on a network for two days, with one miner.** Before the development network was begun afresh they were tried in this repository's tests only. They have had no review round of their own from outside, no block has tried to break one of them on the network, and no other program checks a block under them.
- **The new network is the project's own machines so far**: six seeds and a pool's server on Linux, and one miner on Windows, whose wallet in a window showed its balance there. It has passed one change of the mining key.
- **One miner has mined at the pool, the project's own.** (Corrected on 13 December 2026, after this release came out: the notes said nothing here had seen the pool find a block or pay anybody.) By 13 December 2026 the pool had found 721 blocks with that miner's work: 620 were a hundred blocks deep and counted, 101 were still waiting, and none was lost. A pool of this program pays each miner in the block itself, so the miner's address held its 31,000 CVN without the pool sending anything. **What has not been seen:** a block's reward divided among two miners or more, the command that pays what a block could not (`--pool-pay`), which has had nothing to pay, and a pool with hundreds of miners.
- **Four things in this release are new and little tried.** The proofs worked out by the processor's own code have not run on Linux. Giving the ports back has not been tried against a real router. `LaunchMinerPool.bat` has not been started against a pool. The asking for a newer release has been tried once against GitHub, and not for a day or through a proxy. `CVN_NO_JIT` switches the first off, `CVN_NO_RELEASE_CHECK` the last, and `CVN_DISABLE_UPNP` keeps a node from asking a router anything. Each is set to anything.
- **The six seeds and the pool's server run release candidate 16 on Linux.** None runs this release yet. The mend of release candidate 16 for a seed of one processor, which did not answer its pages while it downloaded, has not been measured on a seed.
- **A node checks a proof of work slowly**: about a quarter of a second each on the project's machine, eight side by side about 74 ms each, and in a download, on Intel and AMD, about 54. A first download of a long chain was about three times slower than the Go program's when it was last measured, early in December 2026. The new network begins short.
- **The wallet in a window has been run on Windows 11 alone.**
- **On ARM the built-in miner is about ten times slower** than on Intel and AMD, and there is no fast miner for ARM.
- **A Linux build made on another machine has not been compared with a published one**, nor the wallet in a window between two machines, and Visual Studio's linker is not pinned (see "Checking a download").
- **A transfer has one signature.** Nothing on this network needs two people to sign.
