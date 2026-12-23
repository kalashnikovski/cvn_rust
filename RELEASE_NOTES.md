Release candidate 25a. **A REHEARSAL, NOT A RELEASE. Do not take it unless you were asked to.** It is release candidate 25 with one difference: its CVN Testnet starts from Bitcoin block 981,390, expected on 24 December 2026, and not from block 982,000. It is here to rehearse the start, and its chain is thrown away afterwards. A node of it cannot join the CVN Testnet that starts on 28 December, and it keeps its chain in the same file (`cvn_testnet.db`), so run it in a folder of its own and delete that folder afterwards. The CVN Testnet itself is release candidate 25. What follows is release candidate 25's notes, unchanged.

Release candidate 25. A test release: the CVN Testnet starts from Bitcoin block 982,000, expected on 28 December 2026, and coins on any CVN test network have no value and carry over to nothing.

**This release changes the Windows packages and nothing in the programs' rules.** There are now two Windows packages, one with the fast miner and one without, and the launcher files are for the CVN Testnet alone. **Nobody who runs release candidate 24 must take it.** Everyone who means to be on the CVN Testnet needs release candidate 24 or this one: release candidate 23 and earlier say there that the network has not been scheduled, and stop. On the development network a machine on release candidate 18 to 24 may stay there, and a node of this release agrees with it on every block; **on Windows this package has no launcher file for the development network** (below). Release candidate 17 and earlier are left behind at block 4,000, which the development network passed on 16 December 2026.

**A pool's server should skip release candidate 20.** It checked an ordinary share sooner, but worked out the proof of a block it found twice, so a share that found a block was answered later than in release candidate 19. Every other machine may run either.

**This is the twelfth package of the Rust program.** Release candidates 2 to 13 were the Go program, in [its own repository](https://github.com/kalashnikovski/cvn_node/releases); 14 and 15 were this one, on the chain the Go program began; 16 began the development network afresh, and it is run by this program alone; 17 added no rule; 18 added shared addresses from block 4,000; 19 to 23 added none; 24 named the CVN Testnet's start; this one adds none.

All of it was written with AI and read by AI reviewers and by nobody else. "What is known and not done", at the end, is the part to read before relying on any of it.

## What to do if you run release candidate 16 to 24

1. Stop the program.
2. Unpack this package over the old one, or beside it and move your folder's files across: the chain file (`cvn_devnet.db`), `genesis_anchor_devnet.txt`, `miner_config.json`, `wallet_key.json` and `pool_mine_at.txt` are read as they are.
3. Start it as before. Nothing is downloaded again.

A machine of release candidate 16 or 17 on the development network stopped at block 4,000; once it runs this release it takes the blocks it missed. A pool's server on release candidate 18 to 24 needs nothing more than the new programs: run the pool's install script of this release again (`deploy/install_pool.sh`) to put them in place.

**On Windows, if you mine on the development network:** this package has no `LaunchMinerDevnet.bat` and no `LaunchWalletDevnet.bat`. Unpacked over an older folder, the old files stay and go on working. In a new folder, type the commands of `Installation_Guide.md`, "Joining the development network", or stay on release candidate 24 until the CVN Testnet starts. `LaunchMinerPool.bat` goes on mining at the pool and network it has kept in `pool_mine_at.txt`.

If you ran release candidate 15 or earlier, or the Go program, on the development network, your old chain is not this network's: the notes of release candidate 16 say how to start afresh.

## What is new since release candidate 24

- **Two Windows packages, to choose between.** The fast miner is mining software, and Windows Defender and other antivirus programs object to it wherever they meet it: unpacking release candidate 24 into an ordinary folder brought Defender's warning about it. The programs are the same files in both packages.
  - **`cvn_rust_windows.zip`, with the fast miner.** The faster of the two (about 18,000 hashes a second on the project's machine against about 15,400), and the only one that can mine at a pool. **Tell Windows Defender to leave its folder alone before you unpack into it**: `Installation_Guide.md`, "The quick way, on Windows", gives the steps, and says what excluding a folder gives up.
  - **`cvn_rust_windows_no_fast_miner.zip`, without it.** Nothing in it that an antivirus program objects to as mining software, and nothing to exclude. It mines with the miner built into the program, a little slower, and cannot mine at a pool. "Windows protected your PC" may still be shown: the programs are not signed by a company.
- **The launcher files are for the CVN Testnet alone.** `LaunchMinerDevnet.bat` and `LaunchWalletDevnet.bat` are gone. `LaunchMinerPool.bat` no longer asks which network a pool is on: it is the CVN Testnet, unless `--network` is given after its name or an earlier release kept another in `pool_mine_at.txt`.
- **`Check.bat` looks at the CVN Testnet**: its six seeds on port 18080, whose addresses it now holds itself, and whether a node listens on that port already. **Before 28 December 2026 no seed answers, the network not having started, and it says so in a note and counts it as no problem.** From that day on, no seed answering is a problem again. It ends by naming `LaunchMiner.bat`.
- **`TESTERS.md` is about the CVN Testnet**: which package to take, the steps, and what to report.

## What release candidate 24 brought

- **The CVN Testnet starts from Bitcoin block 982,000.** Nobody can know that block beforehand, so nobody can mine before anyone else. Bitcoin's blocks come about ten minutes apart and not to the minute: on 20 December 2026, when the height was named, Bitcoin was at block 980,867 and block 982,000 was expected on 28 December 2026, most likely between 00:00 and 05:00 UTC; some hours either side would be no surprise.
  - **A node started on the CVN Testnet before then waits.** It follows Bitcoin's own headers to that block, checking each one, and starts by itself when the block is mined, at the same time as everyone else who is waiting. With no network named the program is on the CVN Testnet: `LaunchMiner.bat` on Windows, `./cvn_miner` on Linux. Before release candidate 24 it stopped there and said the network had not been scheduled.
  - **The first block is dated two hours before that Bitcoin block**, as on every network that starts from one.
  - **A Bitcoin block dated before 20 December 2026, 00:00 UTC, cannot start it.** That is the day the height was named, and not the day the block is looked for, on purpose: a header with an earlier date is refused for good, so a date close to the start would have left the network with no start had Bitcoin run ahead.
  - **Its rules are as release candidate 18 set them**: shared addresses, sizes written plainly, the published RandomX and the root of a block's transactions, all from its first block. Its ports are 18080 for other nodes, 18081 for its pages and 18083 for miners at a pool.
  - **The Go program never named a start**, and no Go node can be on this network.

## What release candidate 23 brought

- **A pool loses fewer of the blocks its miners find.** Release candidate 22 checks a block the plain way before it places it (below). On the project's pool, a server of one core with two miners, that took about 1.4 seconds, and where another of the pool's blocks took the place meanwhile the block was let go: in nine hours on 17 December 2026, 51 blocks beside 896 placed, about one in twenty. On release candidate 21 it was 2 beside about 1,380. No miner was paid wrongly, since the share counts and every block placed pays in full; but the work is lost, and on a network with other miners their blocks would win in that time. Two things are changed:
  - One found block is checked at a time, and one whose place is taken by then is let go without a check. Before, two found together were checked side by side, and each took twice as long.
  - The plain check takes a little over half the time: about 200 ms and not 350 on the project's Windows machine. It gives the same hashes, and still makes no code while it runs.

  **Some blocks are still lost this way**, since the check still takes time. On the project's pool, in the first 5 hours 50 minutes of release candidate 23 on 18 December 2026: 5 beside 580 placed, under one in a hundred, where release candidate 22 lost 56 beside 1,007.

## What release candidate 22 brought

None of the faults named in this part had been seen to happen. The first three need the key's programs, made into the processor's own code, to give a wrong hash, which they never have.

- **A pool places a block only when the plain way confirms it.** Release candidate 21 placed a block on the quick answer its share was taken on. Had that answer been wrong, the pool would have placed a block without the work, been refused by every other node, and paid out of it. The block is now checked the plain way first, beside the miner's answer: the miner is answered at once and its next shares do not wait. The block goes out later by that one check, about 1.4 seconds on a server of one core by what the plain way took there before; on the pool's server that cost blocks, which release candidate 23 mended in part (above). A block that is not confirmed is not placed, and the pool's log says so.
- **Only the plain way refuses a share, in every case.** The quick answer could still refuse one that answered older, easier work. It cannot now.
- **A block the quick way misses is looked for.** Mining software sends the hash it found with each answer. Where that hash makes a block and the quick answer does not, the pool checks the plain way. A block can still be missed if the quick answer is wrong and the miner sends no hash, or a wrong one.
- **Answers without the work cost a pool less.** It checks no more shares at once than it may use cores, and the addresses that wait take turns. An address refused for too many such answers is now refused on the connections it has open as well, for ten minutes: **one faulty miner so stops every miner behind the same internet address for that time.** Where no code can be made (`CVN_NO_JIT`, or another kind of processor), such an answer is worked out once and not twice. Somebody with very many addresses can still keep a pool of one core busy.
- **The wallet in a window says where a shared address's key goes.** Steps 3 and 4 of its shared-address panel sign with the key typed in the field at the top, and did not say so.

## What release candidate 21 brought

- **A share that finds a block is answered as soon as any other.** Release candidate 20 checked a share quickly (below), but then worked out the proof of a block the share found again, the plain way: on the project's pool, a server of one core, 1.4 seconds more, and every share the miner sent meanwhile came too late. In release candidate 21 the quick answer the share was taken on was kept for the block (changed in release candidate 22, above), and only where it meets the block's difficulty: as with the proofs of a download, such an answer can only let a block in, and a block is refused for its proof by the plain way alone. On release candidate 19 the project's miner, alone at the pool, had 6.4% of its shares come too late, about 2.3 seconds after each block; most of that was the pool checking the share that found it.

## What release candidate 20 brought

- **A pool checks a share about six times sooner.** On the project's pool, a server of one core, a share took about 1.4 seconds to check, and a miner waited about 1.6 seconds for the answer: the time went on the one RandomX hash that checks it, made the plain way. A share is now checked first with the key's programs made into the processor's own code, which the program already used for the proofs of a download: on the project's machine 60 ms a share against 372 ms, with the same hash. A share is taken on that answer where it carries the work. Only the plain way refuses one: a share the quick answer finds short is checked again the plain way. A block, whether a miner of the pool found it or it came from the network, is judged the plain way as before. `CVN_NO_JIT` gives the plain way throughout.
- **The guides say to keep the private key as well as the 24 words**: they are one key written two ways, and either opens the wallet.

## What release candidate 19 brought

- **A machine mining at a pool on Windows counts its shares.** In release candidate 18 its line said `Accepted Shares 0` for hours while the pool took every share: on Windows the fast miner ends each line it writes into a pipe with two carriage returns, and the program took off only one, so no share's line was read as one. Only what the line showed was wrong. The pool's own record, its page and what it paid never depended on it.
- **A machine mining at a pool is not told the network has no seeds.** It starts no node, so the advice to start every machine with `--seeds` could only mislead.
- **The tester's page is in both packages**: `TESTERS.md`, for those invited to mine on the development network: download and check, a wallet, mining at the pool, and what to report.
- **The guides say the fast miner's warning about the processor is no fault.** On Windows it says `FAILED TO APPLY MSR MOD, HASHRATE WILL BE LOW` in capitals unless run as administrator; it mines all the same, a little slower.
- **The guides from the Go repository are here, brought up to date**: `UPGRADES.md`, `EXCHANGE_GUIDE.md`, `FAIR_LAUNCH.md`, `HARD_QUESTIONS.md`, `FOR_WRITERS.md`, `MINING_SOFTWARE.md`, `SEED_HOSTS.md` and `POOL_GUIDE.md`, and the roadmap carries the Go repository's plan for the chain. Private reports of a fault go to this repository, the Go one being archived.
- **The first transfer from a shared address on a public network**: on 16 December 2026, signed by two of its three keys, mined in block 4,037 and held by every seed and the pool.

## What release candidate 18 brought

- **An address three keys share, spent by any two of them.** `cvn_sign shared-address` makes the address from three public keys; it looks like any other address and is paid like one. A transfer from it is begun by one holder (`cvn_sign build-shared`) and made sound by a second (`sign-shared`), and the wallets show such addresses where a network has them. **The development network takes such transfers from block 4,000**, and the CVN Testnet from its first block. The Go program does not have this rule and never will. It has been tried on a private development network and in this repository's tests, not yet on a public one.
- **The CVN Testnet's rules are set**: shared addresses, sizes written plainly, the published RandomX and the root of a block's transactions, all from its first block. It had no start height then; release candidate 24 names it (above).
- **`cvn_sign` builds and signs a transfer without a connection**, as the Go repository's example script does, and never shows a key. It is in every package, beside the node.
- **A node answers `/supply` and `/network`**, the figures trackers and exchanges ask for, and shows that a transfer is in a block (`/proof`).
- **The paying command and the pool's node prove their messages to each other.** The node makes a key beside its record (`pay_port.key`), and every request and answer on the pay port carries a proof made with it. A request is taken within 60 seconds of being sent and only once. A program that holds the port while the node is stopped is given nothing signed. Run by the timer, the command says when something other than the node holds the port. The pool's install script hands the key to the paying service.
- **On systemd 247 and later the pool's paying service runs as a user made for each run** (`DynamicUser=yes`), and systemd hands it the saved key, its password and the pay key (`LoadCredential=`). On an older systemd it runs as root, as before. An upgrade that changes the form leaves the paying timer stopped and says in capitals to run the paying service once by hand first.
- **A machine mining at a pool refuses an address where no pool can be**: the machine's own link (169.254.x.x, fe80::), no address, one many machines listen on together, or 255.255.255.255, and a name that stands only for such addresses. A pool on this computer or on your own network is mined at, and named so in one line. The program ends with 3, and `LaunchMinerPool.bat` forgets the address. A port the network keeps for something else is refused as a pool's mining port.
- **The Windows programs need nothing installed.** The Visual C++ runtime is linked into them, and the tool that builds a release stops if a program still asks for it. Tried on the project's machine alone, not yet on a Windows machine that has never had the runtime.
- **`Check.bat` says whether the miner can start**, on Windows: the Windows version, the files, room on the drive, memory, whether the programs start, whether port 28080 is free, whether the six seeds answer and whether the clock is right. It installs and changes nothing.
- **A miner that a seed has no room to push blocks to is told so, and keeps up anyway**: it says so in one line, asks again every 15 seconds and looks for newer blocks every 5 seconds meanwhile. Both ends must run this release. A miner past the 600th connection is still hung up on with nothing said, and looks for newer blocks every 5 seconds after that.
- **Two rounds of outside review, mended.** The third round (parts R9 to R13) read the wallet, the pool, its paying command and pages, the connections, the install scripts, the RandomX engine, the built-in miner and the rest of the node; the fourth (R14 to R16) read what was changed for the third. Among the mends: the built-in miner no longer throws its blocks away when the newest block gives way to a lower one; a key's programs made into code are held where they can only be run; the router is given its ports back in six more cases; a pool writes the shares of one second together; a restore keeps the old chain until the new one is in place; and the release's packages are the same each time they are built. `PORTING.md`, follow-ups 59 and 60, lists every finding and what was done.

## What is in the packages

| Package | What it holds |
|---|---|
| `cvn_rust_windows.zip` | `cvn_miner.exe` (the node, the miner, the pool and the text wallet), `cvn_wallet.exe` (the wallet in a window), `cvn_sign.exe` (builds and signs transfers without a connection), four launcher files and `Check.bat`, the fast miner in its folder `xmrig-cvn`, the explorer's page and the guides |
| `cvn_rust_windows_no_fast_miner.zip` | The same, without the fast miner: no folder `xmrig-cvn` |
| `cvn_rust_linux_amd64.tar.gz` | `cvn_miner`, `cvn_sign`, the fast miner in its folder `xmrig-cvn`, the explorer's page and the guides |
| `cvn_rust_linux_arm64.tar.gz` | `cvn_miner`, `cvn_sign`, the explorer's page and the guides. There is no fast miner for ARM |

The wallet in a window is not built for Linux yet.

**The fast miner is in every package but two** (the Windows package without it, and the one for ARM), in the folder `xmrig-cvn` beside the program, so the program starts it by itself and nothing has to be downloaded or unpacked for it. It is the CVN edition of XMRig, release `cvn-6.26.0-2`, put in exactly as it was published at https://github.com/kalashnikovski/cvn-xmrig/releases and held to its SHA-256 when the package is built. It is another program, under another licence (GPL-3.0, in its folder), and its source is at that address. To mine with the built-in miner all the same, add `--miner builtin`.

On Windows the folder holds `WinRing0x64.sys`, a driver XMRig uses to tune the processor. Windows Defender and other antivirus programs warn about that file and about mining software wherever they meet them, and may remove files from the folder as you unpack it. `Installation_Guide.md`, "Windows Defender and the fast miner", says what to do and what each choice gives up. XMRig mines without the driver, a little slower, if you delete it.

## Checking a download

Each package comes with its SHA-256 sums, for the package and for each program in it, and GitHub signs a statement that each file was built by this repository's workflow at this tag: `gh attestation verify FILE --repo kalashnikovski/cvn_rust`.

To build the programs yourself and compare, get the source at the tag and run `python tools/build_release.py` (add `--window` for the wallet in a window); it prints the sums in the form of the `SHA256SUMS` files. `Installation_Guide.md`, section 3, gives the commands.

**What it shows.** That the same sources give the same programs in two folders on one machine: every release is built twice, in two folders, and published only if the two builds are the same files. And, once, across two machines: release candidate 15's `cvn_miner.exe` was built on the project's Windows machine to the file GitHub published, when linked with the same Windows SDK.

**What it does not show.** That your machine gives the same file as GitHub's. The compiler, the libraries and on Windows the SDK are pinned. On Windows, Visual Studio's linker is not; it happened to be the same version on both machines. On Linux the distribution's linker and libraries are not pinned, and nobody has compared a Linux build made elsewhere with a published one. Nor has the wallet in a window been compared between two machines. A sum that differs is a reason to look, not proof of tampering. On Windows the script stops if the SDK it names is not installed; `--any-sdk` builds with whatever the machine has, and may give another file.

## Starting

- **Windows:** unpack the package (the one with the fast miner into a folder Windows Defender has been told to leave alone) and double-click `LaunchMiner.bat`: a private node on the CVN Testnet, which offers to make a wallet the first time and, until Bitcoin block 982,000 is mined, waits for it. `LaunchMinerPublic.bat` starts a public node, `LaunchMinerPool.bat` mines at a pool, `LaunchWallet.bat` opens the wallet in a window, and `Check.bat` says whether anything is in the way.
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

All of that still holds for the rules as the Go program has them, and the tests still run against them: the old network is kept in the code for it. **The three rules of the new network, and shared addresses from its block 4,000, are this program's alone.** No second program checks them. They are held by this repository's own tests, and by the known hashes of published RandomX. `PARITY.md` says what must match and what may differ. `PORTING.md` says how each part was checked and what the checks do not show.

The tests run on GitHub on every change, on Windows and on Linux, and RandomX's known hashes are worked out on an ARM machine too.

## Where it does not do as the Go program does, on purpose

Apart from the rules of the development network (three from its first block, shared addresses from block 4,000), nothing here changes which blocks are valid. `PARITY.md` lists every difference, by number; the ones a person may notice:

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

- **No independent person or firm has audited this program.** It has been read by AI reviewers, five rounds from outside, the fifth on a pool's quick share check alone. A few of the second review's findings were mended in part or left as they are, each on purpose; `PORTING.md` says which and why. One of them: thirty addresses working together can still take every place a public node keeps for callers from outside.
- **Shared addresses have run on one public network, a little.** On the development network from block 4,000: the first transfer from a shared address, signed by two of its three keys, was mined in block 4,037 and held by every seed and the pool. It paid the shared address itself. On 17 December 2026 a second, begun by the third key and signed by the first, paid 5 CVN to another address in block 5,348, held by every seed and the pool. No block has tried to break the rule on a network, and no other program checks it.
- **The three rules have run on a network for a week, with one miner and then two.** Before the development network was begun afresh they were tried in this repository's tests only. They have had no review round of their own from outside, no block has tried to break one of them on the network, and no other program checks a block under them.
- **The new network is the project's own machines and one tester's**: six seeds and a pool's server on Linux, the tester's miner, and the project's miner on Windows, whose wallet in a window showed its balance there. It has passed one change of the mining key.
- **Two miners have mined at the pool, the project's own and one tester's.** By block 4,280 of the development network, on 16 December 2026, the pool had found 2,020 blocks with the project's miner's work: 1,920 were a hundred blocks deep and counted, 100 were still waiting, and none was lost. A pool of this program pays each miner in the block itself, so the miner's address held its 96,000 CVN without the pool sending anything. Since that evening a tester from outside mines there too: of 1,375 blocks read on 17 December, each paid exactly 50 CVN and to those two alone, 1,219 of them to both. **What has not been seen:** a reward divided among more than two miners, the command that pays what a block could not (`--pool-pay`), which has had nothing to pay, and a pool with hundreds of miners.
- **Several things in this release are new and little tried.** The proofs on the pay port have answered no payment on a server, there having been nothing to pay. The proofs worked out by the processor's own code run on Linux for the pool's shares, on one server, and how a pool shares its checks among many addresses has been tried in this repository's tests alone. Giving the ports back has not been tried against a real router. `LaunchMinerPool.bat` has been started against the pool on the project's machine alone, and as it is in this release, without its question about the network, not at all. `Check.bat` as it is in this release was run once, on the project's machine, before the network had started. The package without the fast miner has been unpacked and run by nobody. The asking for a newer release has been tried once against GitHub, and not for a day or through a proxy. `CVN_NO_JIT` switches the first off, `CVN_NO_RELEASE_CHECK` the last, and `CVN_DISABLE_UPNP` keeps a node from asking a router anything. Each is set to anything.
- **No machine runs the CVN Testnet yet, and a node waiting for a Bitcoin block has been seen in this repository's tests alone.** That a node of this program waits on a server and starts by itself when the block comes has not been seen; neither has a network of this program begun by many machines at once.
- **The six seeds run release candidate 21 and the pool's server release candidate 23, on Linux**, the seeds put there on 17 December 2026 and the pool on 18 December with the install scripts; none runs release candidate 24 or this one yet. The pool's paying service ran there once by hand, as a user made for each run, and ended well with nothing to pay; its timer was then turned on. The mend of release candidate 16 for a seed of one processor, which did not answer its pages while it downloaded, has not been measured on a seed.
- **A node checks a proof of work slowly**, except a pool checking a share (above): about a fifth of a second each on the project's machine, eight side by side about 130 ms each as measured on 18 December 2026, and less in a download on Intel and AMD, where the processor's own code is used. A first download of a long chain was about three times slower than the Go program's when it was last measured, early in December 2026. The new network begins short.
- **The wallet in a window has been run on Windows 11 alone.**
- **On ARM the built-in miner is about ten times slower** than on Intel and AMD, and there is no fast miner for ARM.
- **A Linux build made on another machine has not been compared with a published one**, nor the wallet in a window between two machines, and Visual Studio's linker is not pinned (see "Checking a download").
- **A request on the pay port caught by a program that holds the port can be given to the node once within its 60 seconds**, and a `pay_port.key` made on Windows by an earlier release keeps the rights it took from its folder.
