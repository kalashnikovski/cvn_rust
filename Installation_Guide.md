# Installation guide

How to get and run the Rust writing of Covenant Standard (CVN), from a release package or from its source, on Windows and Linux: the node that mines (`cvn_miner`), the standalone mining app in a window (`cvn_miner_window`), the text wallet inside `cvn_miner`, and the wallet in a window (`cvn_wallet`).

> **This is a test release.** The packages of this program are at https://github.com/kalashnikovski/cvn_rust/releases; release candidate 14 was the first, since release candidate 15 it runs a pool and mines at one, since release candidate 16 the development network is run by this program alone, and release candidate 25, of 20 December 2026, is the newest. It is a second writing of the Go program, made to do what the Go program does. The Go program's guide is [Installation_Guide.md in the Go repository](https://github.com/kalashnikovski/cvn_node/blob/main/Installation_Guide.md), and its releases are at https://github.com/kalashnikovski/cvn_node/releases. There are no installers: a package is unpacked, and that is all. Two scripts for setting up a seed or a pool on a Linux server are in [deploy](deploy/README.md). [README.md](README.md) says what is here, and [PORTING.md](PORTING.md) says what has been ported, what has not, and how each part was checked.

Coins on a test network have no value and carry over to nothing.

## The quick way, on Windows (recommended)

This joins the CVN Testnet and mines on it, with nothing built and nothing typed. The CVN Testnet has run since 28 December 2026, when Bitcoin block 982,000 was mined.

**First choose a package.** There are two for Windows since release candidate 25:

| Package | Take it when | What it costs |
|---|---|---|
| `cvn_rust_windows.zip`, **with the fast miner** | you want the most speed, or you want to mine at a pool, which only the fast miner can | Windows Defender and other antivirus programs object to the fast miner, as they do to all mining software. You tell Defender to leave one folder alone **before** you unpack into it |
| `cvn_rust_windows_no_fast_miner.zip`, **without it** | you would rather not tell your antivirus to leave anything alone | The miner built into the program is used, a little slower (about 15,400 hashes a second on the project's machine, where the fast miner made about 18,000), and it **cannot mine at a pool** |

Everything else is the same in both: the same `cvn_miner.exe`, `cvn_miner_window.exe`, wallet and launcher files, with the same sums.

1. **Download** the package you chose from https://github.com/kalashnikovski/cvn_rust/releases (the newest release, at the top; open "Assets").
2. **Check the download**, so that you know it is the file the project published. In PowerShell, in the folder you downloaded to (with the name of the package you took):

   ```powershell
   Get-FileHash -Algorithm SHA256 cvn_rust_windows.zip
   ```

   The long number it prints must be the one beside that package's name in `SHA256SUMS_windows.txt`, on the same page. If it is not, delete the file and do not go on.
3. **Make a folder for it**, for example `C:\cvn`.
   - **With the fast miner: tell Windows Defender to leave that one folder alone now, before you unpack anything into it.** Open **Windows Security**, then **Virus & threat protection**, **Manage settings**, **Add or remove exclusions**, **Add an exclusion**, **Folder**, and choose the folder you made. Unpacked first, Defender warns about the fast miner's files and may remove them. "Windows Defender and the fast miner", just below, says why and what you give up.
   - **Without the fast miner:** nothing to do here.
4. **Unpack the zip into that folder.** You get a folder `cvn_rust` inside it, with the programs, the launcher files and the guides, and in the package with the fast miner the folder `xmrig-cvn`.
5. **Double-click `Check.bat`** if you want to see first whether anything on this computer is in the way: it only looks and reports, and changes nothing (section 5).
6. **Make a wallet (first time) and start mining:**
   - **Using the mining app (`cvn_miner_window.exe`, easiest):** First open `LaunchWallet.bat` (or run `.\cvn_miner.exe --generate-wallet`) to create a wallet, **write down the 24 recovery words and the 64-character private key on paper**, and copy your public `CVN_...` address. Then double-click **`cvn_miner_window.exe`**, paste your `CVN_...` address, choose **Alone**, **Through a trusted node**, **At a pool**, or **Run a pool**, and click **Start mining**. The mining app never asks for your private key.
   - **Using the terminal launchers:** Double-click **`LaunchMiner.bat`** and make a wallet when it offers to, the first time (writing down the 24 recovery words and the 64-character private key on paper). To mine at a pool from a terminal, double-click `LaunchMinerPool.bat` (package with the fast miner only).
7. **Leave the window open.** The node downloads the chain from the network's six seeds, which the program names by itself, and when it is level with them it mines: with the fast miner if the package held it, and the window then shows its speed and each block it solves.

To see your coins or send CVN, double-click `LaunchWallet.bat`: it opens the wallet in a window on the CVN Testnet. The text wallet is `.\cvn_miner.exe --wallet`. The rest of this guide explains each piece, the other launchers, Linux, and building from the source.

The development network has no launcher files since release candidate 25; "Joining the development network", in section 5, gives the commands to type.

### Windows Defender and the fast miner

Windows Defender, and most antivirus programs, object to mining software wherever they meet it, because malware abuses the same software. With the package that holds the fast miner it happens at two moments if the folder is not excluded:

- **When you unpack the zip.** Defender may remove `xmrig.exe` or `WinRing0x64.sys` from the folder `xmrig-cvn`, or ask you about them.
- **When the node has caught up and starts the fast miner.** The fast miner loads `WinRing0x64.sys`, a driver it uses to change a few processor settings that make RandomX faster. Defender may stop that. The window then says the fast miner could not apply its tuning (a line about `msr`), and it mines more slowly.

If you were asked and chose **Allow on device** only after one of these, close the window and start `LaunchMiner.bat` again: the fast miner applies its tuning when it starts, and says so in the window under `[FAST MINER]`. The tuning also needs the launcher to be run as an administrator (right-click, **Run as administrator**); without that the fast miner still mines, a little slower.

**What excluding the folder means.** Defender no longer looks at anything in that one folder. So exclude only a folder you made for this, put nothing else in it, and unpack into it only a download whose SHA-256 you checked in step 2. `WinRing0x64.sys` is an old driver that lets a program with administrator rights reach the processor directly; that is what the tuning needs, and it is also why Defender distrusts it.

**If you would rather not exclude anything**, take the package without the fast miner, `cvn_rust_windows_no_fast_miner.zip`: it holds none of the files Defender objects to. With the other package already unpacked, you have two ways, both slower:

- Delete `WinRing0x64.sys` from `xmrig-cvn`. The fast miner runs without its processor tuning. Defender may still object to `xmrig.exe`.
- Delete the whole folder `xmrig-cvn`, or start with `LaunchMiner.bat --miner builtin`. The miner built into the program is used, as in the package without the fast miner. Defender has not objected to it on the project's machine, and it is a little slower (about 15,400 hashes a second there, where the fast miner made about 18,000). It cannot mine at a pool.

---

**What you can run today**

| What | How you get it |
|---|---|
| A node that keeps the chain, checks every block and passes blocks on. It can also mine, run a pool, or serve work | `cvn_miner` |
| The standalone mining app in a window (Windows only so far): solo, pool, trusted public node, and pool operator tools | `cvn_miner_window`, a program of its own |
| The text wallet | `cvn_miner --wallet` |
| The wallet in a window (Windows only so far) | `cvn_wallet`, a program of its own |

**The pool is in this program** since 12 December 2026: it runs one (`--pool`, paid out with `--pool-pay`) and mines at one (`--pool-mine HOST`). [MINING_GUIDE.md](MINING_GUIDE.md), section 1, says how to mine at one, and [PORTING.md](PORTING.md) says how one is run and where it differs from the Go program's, whose record of shares it cannot read. The fuller guides are still the Go program's: the [Go MINING_GUIDE.md](https://github.com/kalashnikovski/cvn_node/blob/main/MINING_GUIDE.md) and the [Go POOL_GUIDE.md](https://github.com/kalashnikovski/cvn_node/blob/main/POOL_GUIDE.md). On Windows four launcher files start the programs by double-clicking (section 5); everywhere else you type the commands below.

---

## The quick way, on Linux

This joins the CVN Testnet and mines on it with the fast miner, from a release package, with nothing built. The CVN Testnet has run since 28 December 2026, when Bitcoin block 982,000 was mined. It is for a machine with an Intel or AMD processor (x86-64). The package for ARM, `cvn_rust_linux_arm64.tar.gz`, holds no fast miner: there the built-in miner runs, about ten times slower, and steps 2 and 3 fall away.

1. **Download the package and check it**, so that you know it is the file the project published. The address below is release candidate 25's; for a newer release, put its tag in place of `v5.0.0-rc25`.

   ```sh
   mkdir -p ~/cvn && cd ~/cvn
   curl -fLO https://github.com/kalashnikovski/cvn_rust/releases/download/v5.0.0-rc25/cvn_rust_linux_amd64.tar.gz
   curl -fLO https://github.com/kalashnikovski/cvn_rust/releases/download/v5.0.0-rc25/SHA256SUMS_linux_amd64.txt
   sha256sum -c --ignore-missing SHA256SUMS_linux_amd64.txt
   ```

   It must say `cvn_rust_linux_amd64.tar.gz: OK`. If it does not, delete the file and do not go on.
2. **Unpack it.** The fast miner is in the package already, in the folder `xmrig-cvn` beside the program, which is where the program looks for it. Nothing has to be downloaded or moved for it.

   ```sh
   tar -xzf cvn_rust_linux_amd64.tar.gz
   cd cvn_rust_linux_amd64
   ls xmrig-cvn/xmrig
   ```

   The last line prints `xmrig-cvn/xmrig` if the fast miner is there.
3. **Set large pages aside**, which makes RandomX faster. This reserves about 2.5 GB of memory for mining, so the machine wants 4 GB or more. It is best done soon after the machine has started.

   ```sh
   sudo sysctl -w vm.nr_hugepages=1280
   ```

   That lasts until the machine is restarted. To keep it:

   ```sh
   echo "vm.nr_hugepages=1280" | sudo tee -a /etc/sysctl.conf
   ```

   Mining works without this step, a little slower. [MINING_GUIDE.md](MINING_GUIDE.md), "Large pages on Linux", says how to tell whether it worked.
4. **Make a wallet.**

   ```sh
   ./cvn_miner --generate-wallet
   ```

   It prints your address, your private key and the 24 recovery words, and saves the address as this machine's mining address. **Write the 24 words down on paper, and the private key with them.** Copy the private key too, the 64 characters shown with them, and keep it with the words: they are the same key written two ways, and either one opens the wallet, so a mistake in one can be made good from the other. They are shown once and saved nowhere, and they are the only way to spend what you mine.
5. **Start the node.** With no network named it is on the CVN Testnet, whose six seeds the program names by itself.

   ```sh
   ./cvn_miner
   ```

   Before the network has started it says it is waiting for Bitcoin block 982,000. After, it downloads the chain, and when it is level with the seeds it says "Starting the fast miner:" and the window shows the fast miner's speed. Leave it running; `Ctrl+C` stops it.
6. **Always start it from this folder.** The chain and the mining address are kept in the folder the program is started in.

A line in the window about `msr` is not a fault: the fast miner tries a tuning of the processor that only root may apply, and mines at its ordinary speed without it. To use fewer processor threads, add `--threads 8` (or another number) to the command in step 5. To mine at a pool, add `--pool-mine HOST` ([MINING_GUIDE.md](MINING_GUIDE.md), section 1, says what mining at a pool there is).

**Tried once, by a tester, on the development network:** the fast miner started by this program on a Linux machine. Since 20 December 2026 one tester mines at the project's pool there that way, with the commands this section then gave; whether large pages were given there is not known. The project's own seeds and pool run this package on Linux with mining switched off, and the project has run the fast miner on Windows alone. The large-page set-up is the Go program's guide's, where a tester ran it with the Go program.

## 1. Before you start

- A 64-bit computer running Windows 10 or 11, or Linux. The project's own miner runs on Windows; its six seeds and its pool run on Linux servers, and one tester mines on Linux at the pool. On Linux the tests are run and the program is built on every change, on GitHub's machines. A node that mines by itself on Linux has still been run by nobody the project knows of, so on Linux expect to meet a fault the project has not seen, and tell the project if you do.
- Rust, through `rustup`. The file `rust-toolchain.toml` names the one compiler the project builds with (1.100.1), and `rustup` fetches it by itself the first time cargo is run in the folder.
- A few gigabytes of free disk space for the build, and about 1 GB for a chain. A running node held about 550 MB of memory in the project's one real run ([PORTING.md](PORTING.md), "A real run on the development network").
- An internet connection, for the build (it fetches the libraries named in `Cargo.lock`) and for the node.
- **Your private key is your wallet.** It is shown once, when the wallet is created, and saved nowhere. Anyone who has it can spend your coins, and without it nobody can, including you. It is shown as 64 characters and as **24 recovery words**, which are the same key written another way. Write the 24 words down on paper, in order, and the 64 characters with them: either opens the wallet, and two copies are harder to lose than one.

---

## 2. Get the program

**From a release package (the short way).** Download the package for your system from https://github.com/kalashnikovski/cvn_rust/releases and unpack it. The folder you get holds the program, and on Windows the launcher files and the fast miner too. Use that folder as your own folder: skip to section 4, or on Windows double-click a launcher (section 5).

**From the source.** The rest of this section and section 3.

### Get Rust

Go to https://rustup.rs and follow what it says for your system. That installs `rustup`, which installs Rust and `cargo`, the program that builds it. On Windows the page also tells you which build tools Windows needs; do what it says.

Then open a new terminal and check:

```
rustc --version
cargo --version
```

Inside the source folder (section 3) `rustc --version` says 1.100.1, whatever it says elsewhere: the file `rust-toolchain.toml` there names the compiler the project builds with, and `rustup` fetches that one the first time it is needed.

---

## 3. Get the source and build the node

Get the source in either way:

```
git clone https://github.com/kalashnikovski/cvn_rust
```

or on https://github.com/kalashnikovski/cvn_rust click **Code**, then **Download ZIP**, and unpack it. The folder you get is called the **source folder** below.

Build the program, from inside the source folder:

```
cargo build --release -p cvn-miner
```

The first build takes a few minutes. It makes one program, named `cvn_miner`:

- Windows: `target\release\cvn_miner.exe`
- Linux: `target/release/cvn_miner`

(The package is `cvn-miner`, with a hyphen, and the program it builds is `cvn_miner`, with an underscore.)

To run the project's tests as well, `cargo test` in the source folder. They take a while, and you do not need them to run the program.

### Building a release again, to check a download

Since release candidate 15 the programs of a release are built by one script, `tools/build_release.py`, and by nothing else. With the same sources, the same compiler (`rust-toolchain.toml`) and the same libraries (`Cargo.lock`) it is meant to make the same programs byte for byte, whatever folder the sources are in. To check a download, get the source at the release's tag and run it (it needs Python 3):

```
git clone --branch v5.0.0-rc25 https://github.com/kalashnikovski/cvn_rust
cd cvn_rust
python tools/build_release.py
```

On Windows give `git -c core.autocrlf=false clone ...`, as the release is built: some text files are built into the program, and their line endings count. Add `--window` for the wallet in a window. The script prints the SHA-256 of each program it built, in the form of the release's `SHA256SUMS` files, to compare with them. `--check` builds a second time from a copy of the sources in another folder and stops if the two differ; every release is built that way, and so is every push to `main`.

**The wallet in a window, in release candidate 15 alone, is an exception.** There it was a package apart from the node's, and cargo marked what it built with a figure worked out from the full name of the folder the sources were in, so the `cvn_wallet.exe` of that release comes out the same only in a folder of the same full name as on GitHub's machine (the log of that release's build says it, in the step that builds the programs). Since 12 December 2026 the window is a member of the node's workspace, with one `Cargo.lock` for both, and its file is the same from any folder, as the node's is; every push and every release builds both in two folders and compares.

**What this shows and what it does not.** That two folders on one machine give the same programs is shown on every build. That two machines do was tried once, on 12 December 2026, with release candidate 15's `cvn_miner.exe`: the project's Windows machine gave another file than GitHub's, by 446 bytes, none of them code, and the whole of it came from the Windows SDK the linker took, which was a newer one. Linked with the same SDK it gave GitHub's file, sum for sum. So the script now pins that too, as `WINDOWS_SDK` at its top (10.0.26100.0), and stops if it is not installed; Visual Studio's installer offers it by that number, and `--any-sdk` links with the machine's own instead. Since 13 December 2026 the Visual C++ runtime is linked into the Windows programs, so that they start on a machine that has no `vcruntime140.dll`; that code comes from the Visual C++ build tools of the machine that builds, and no second machine has been tried since. What is still not pinned: the version of Visual Studio's linker and build tools on Windows, and the distribution's linker and libraries on Linux, where no second machine has been tried. A sum that differs is therefore a reason to look, not proof of tampering. GitHub's signed statement (`gh attestation verify FILE --repo kalashnikovski/cvn_rust`) says independently that a file was built by the project's workflow at the tag.

**Give the program a folder of its own.** The program keeps its files in the folder you start it in (see section 7). Make a folder, for example `cvn_run`, and copy the program into it. On Windows copy the four launcher files too (`LaunchMiner.bat`, `LaunchMinerPublic.bat`, `LaunchMinerPool.bat`, `LaunchWallet.bat`), if you want to start by double-clicking, and `Check.bat` if you want it.

PowerShell, on Windows, from inside the source folder:

```powershell
mkdir C:\cvn_run
copy target\release\cvn_miner.exe C:\cvn_run
copy Launch*.bat C:\cvn_run
cd C:\cvn_run
```

sh, on Linux, from inside the source folder:

```sh
mkdir ~/cvn_run
cp target/release/cvn_miner ~/cvn_run
cd ~/cvn_run
```

**How the commands below are written.** Each is typed in that folder, and each is written twice where the two systems differ: `.\cvn_miner.exe` for Windows (PowerShell or Command Prompt) and `./cvn_miner` for Linux. Where only the Windows line is shown, on Linux write `./cvn_miner` in place of `.\cvn_miner.exe`; what follows the name is the same.

---

## 4. Make a wallet

Windows:

```powershell
.\cvn_miner.exe --generate-wallet
```

Linux:

```sh
./cvn_miner --generate-wallet
```

It prints your address, your public key, your private key and the 24 recovery words, and saves the address in `miner_config.json` in the folder you are in, as this machine's mining address. **Write the 24 words down on paper, and the private key with them.** Copy the private key too, the 64 characters shown with them, and keep it with the words: they are the same key written two ways, and either one opens the wallet, so a mistake in one can be made good from the other. They are shown this once and saved nowhere. If `miner_config.json` already holds a mistake, the program keeps a copy of it beside the new one, with the date in its name, and tells you where.

To use a wallet you already have, give its address when you start the node (section 5) instead.

The text wallet (section 8) can also make a wallet.

---

## 5. Start a node

Windows:

```powershell
.\cvn_miner.exe
```

Linux:

```sh
./cvn_miner
```

With no options it starts a **private** node on the **CVN Testnet** and mines to the address saved in `miner_config.json`. If there is no address it stops and says so; give one with `--miner-address CVN_your_address`, or make a wallet first.

**Mining.** Since 11 December 2026 the miner inside this program is close to mining software made for speed: on the project's machine of 32 threads it makes about 15,400 hashes a second, where the fast miner made about 18,000 ([MINING_GUIDE.md](MINING_GUIDE.md), section 2). For the last of the speed, unpack the CVN edition of XMRig into a folder `xmrig-cvn` beside the program: the program then starts it by itself and shows it in its own window ([MINING_GUIDE.md](MINING_GUIDE.md), "Choosing a miner"). To run it as a node that does not mine, add `--no-mining`; it then needs no wallet and no mining address:

```powershell
.\cvn_miner.exe --no-mining
```

[MINING_GUIDE.md](MINING_GUIDE.md) says what mining there is.

### On Windows, by double-clicking

Four files in the source folder start the programs with nothing typed, all on the CVN Testnet. Until release candidate 24 there were two more, for the development network; "Joining the development network", below, gives what they typed. Each looks for the program beside itself first, and then where a build from the source leaves it, so they work both in the source folder and in a folder you copied them and the program into. Whatever you add after a launcher's name is passed on to the program, for example `LaunchMiner.bat --threads 8`.

- `LaunchMiner.bat` starts a private node that mines, on the CVN Testnet. The first time it offers to make a wallet, and it asks before mining to a saved address it has not been told is yours. Before the network has started, the node waits for Bitcoin block 982,000.
- `LaunchMinerPublic.bat` does the same for a public node ("Private or public", below).
- `LaunchMinerPool.bat` mines at a pool on the CVN Testnet, and starts no node. The first time it asks for the pool's address and keeps it in `pool_mine_at.txt`; from then on it asks for nothing. (Until release candidate 24 it asked for the network too; a network an earlier release kept in that file is still used.) Give the address without a port unless the pool's page names one: the port in the address of the pool's page (18081 on the CVN Testnet) is not the port for mining (18083), and the program refuses it and says so. To mine at another pool, delete that file and start the launcher again. It needs the fast miner (the folder `xmrig-cvn`), so it is of use in the package with the fast miner only, and it starts `LaunchMiner.bat`, so that file must be in the same folder.
- `LaunchWallet.bat` opens the wallet in a window, on the CVN Testnet.

A fifth file, `Check.bat`, starts nothing. It looks at the computer and the folder and says whether the miner can start there and reach the CVN Testnet, marking each thing `[OK]`, `[NOTE]` or `[PROBLEM]`, with what to do about a problem. It looks at: that Windows is 64-bit and Windows 10 or later; that `cvn_miner.exe` and the two files that start the miner are in the folder, and whether the fast miner is (its absence is a note, and no fault in the package without it); that the folder can be written in and the drive has room; that `cvn_miner.exe` and the fast miner start; that about 2.3 GB of memory is free; that no node is listening already; that the six seeds of the CVN Testnet, whose addresses it holds, answer on port 18080; and that the clock is within 100 seconds of time.windows.com. **Before 28 December 2026 no seed answers, the network not having started, and it says so in a note and counts it as no problem**; from that day on, no seed answering is a problem, and it says the network may not have started yet. It installs nothing, downloads nothing and changes no setting: the one file it writes, to see that the folder can be written in, it removes again. It does not look at a pool, and it cannot tell whether an antivirus program will remove a file later. `Check.bat --no-pause` does not wait for a key at the end, and it answers 0 when nothing is in the way and 1 when something is. As it is since release candidate 25 it was tried on 20 December 2026 on the project's machine only, in a folder without the fast miner; **it has not been run on a machine fresh from Windows' installer, nor on Windows 10, nor against seeds that answer on the CVN Testnet.**

The node keeps its files in the folder the launcher is in ("Where the program keeps its files"). To use the fast miner with a launcher, put the folder `xmrig-cvn` beside `cvn_miner.exe`, wherever that is.

### Which network

| Network | How to choose it | What it is |
|---|---|---|
| `cvn_testnet` | nothing; it is the default | The CVN Testnet, the public test of the launch rules. Its coins have no value |
| `devnet` | `--network devnet`, or the environment variable `CVN_NETWORK=devnet` | The development network. It may be wiped at any time. It has no seeds in the program. Since it was begun afresh in December 2026 it needs release candidate 16 or later, and no Go node can follow it ([UPGRADES.md](UPGRADES.md)) |

The program refuses a network name it does not know, and it refuses a command that names two different networks. There is no network called `mainnet` or `testnet`. Each network keeps its own chain file and uses its own ports, and each has its own wallet file, so give `--network` every time, including when you make a wallet.

**The CVN Testnet started from Bitcoin block 982,000**, named in release candidate 24 on 20 December 2026. Bitcoin's blocks come about ten minutes apart and not to the minute, so the hour could not be known beforehand: on the day the height was named, that block was expected on 28 December 2026, most likely between 00:00 and 05:00 UTC, and it came that day at 12:37:56 UTC by its own date. A node started on the CVN Testnet before that block was mined said so, waited, and started by itself when the block was known; a node started now follows Bitcoin's own headers to that height, takes nobody's word for which block stands there, and then joins the chain. A node of release candidate 23 or earlier stops with "the cvn_testnet network has not been scheduled yet": it needs this release. The development network's ports are 28080, 28081 and 28083 and the CVN Testnet's 18080, 18081 and 18083, so the two do not meet.

### Joining the development network

The development network is run by invitation. Whoever runs it gives you two things:

- **the Bitcoin block it started from**, a number of six digits. Below it is written `HEIGHT`. Since the network was begun afresh in December 2026 it is 979721;
- **the addresses of its seeds**, the machines a new node asks for the chain. Below they are written `SEEDS`. Give them as numbers and dots with commas between them and nothing else: no spaces, no port numbers, no `http://`. For example `203.0.113.5,203.0.113.9`.

**On Windows there is no launcher file for it since release candidate 25.** Until release candidate 24 `LaunchMinerDevnet.bat` held the height and the six seeds' addresses; now the commands below are typed.

To type it yourself, with the six seeds of the development network as they stood on 10 December 2026 (put the height in place of `HEIGHT`: 979721):

PowerShell, on Windows:

```powershell
$env:CVN_DEVNET_ANCHOR_HEIGHT="HEIGHT"
.\cvn_miner.exe --network devnet --seeds 207.148.67.11,64.177.44.185,149.28.69.173,149.248.54.9,95.179.179.191,65.20.67.25
```

Command Prompt, on Windows:

```
set CVN_DEVNET_ANCHOR_HEIGHT=HEIGHT
.\cvn_miner.exe --network devnet --seeds 207.148.67.11,64.177.44.185,149.28.69.173,149.248.54.9,95.179.179.191,65.20.67.25
```

sh, on Linux:

```sh
CVN_DEVNET_ANCHOR_HEIGHT=HEIGHT ./cvn_miner --network devnet --seeds 207.148.67.11,64.177.44.185,149.28.69.173,149.248.54.9,95.179.179.191,65.20.67.25
```

Use the same lines every time you start. The height is forgotten when the window is closed. `--seeds` can also be given as `CVN_SEEDS`. A network that has seeds of its own ignores `--seeds`, and says so.

If the nodes you named are on another chain, the program says "The other machines are on a DIFFERENT CHAIN" and stops, and lists three things to check: the network name, the Bitcoin block height, and that you run the release they run. If none of them answers, it says "NOT MINING YET", waits, and asks again. To start a chain of your own on purpose, add `--start-alone`.

The development network and the CVN Testnet use the same ports in the Rust program as in the Go program. **Run only one of the two programs at a time on a machine**, and each in a folder of its own, as the project did when it compared them.

### Private or public

A node is one of two things, chosen each time it starts.

| | Private | Public |
|---|---|---|
| How you start it | `.\cvn_miner.exe` (nothing added), or `LaunchMiner.bat` | `.\cvn_miner.exe --public`, or `LaunchMinerPublic.bat` |
| Who is told your internet address | The seed nodes you connect to | The seeds, and every node that asks one of them for other nodes |
| Your router | Is not asked to open anything | Is asked to open the network's two node ports |
| Other nodes connecting to you | No | Yes |

A node started with `--no-mining` serves the network and so is **public** unless you add `--private`. Giving both `--public` and `--private` is refused. A public node asks your router to open the two node ports by UPnP, and, where the router does not answer that, by PCP and NAT-PMP. The Go program stops at UPnP: the other two are added here ([README.md](README.md), "What is here and not in the Go program"). To stop the asking, set the environment variable `CVN_DISABLE_UPNP` to anything. When you stop such a node (Ctrl-C, closing its window, or stopping its service) it asks the router to close the two ports again, and says so in one line if the router agreed; for that the program may take a few seconds to end. The Go program leaves the ports to the router, which closes them within the hour or, on some routers, later. A node that is ended by force asks nothing.

A node, and a machine mining at a pool, asks GitHub three minutes after it starts and once a day after that which releases of this program are out, and tells you in one line when one is newer than the one you run. It downloads and installs nothing: getting the newer release is still yours to do. GitHub sees that your machine asked, and nothing about your node. To stop the asking, set the environment variable `CVN_NO_RELEASE_CHECK` to anything but `0`, `false`, `no` or `off` (in capitals or not): those four, like an empty value, leave the asking on. A private node never asks, since GitHub would see its address, and says so in one line when it starts.

### The other options

| Option | What it does |
|---|---|
| `--miner-address CVN_...` | Mine to this address. The environment variable `CVN_MINER_ADDRESS` does the same and wins over the option |
| `--threads N` | Use at most N processor threads for mining and for checking proofs of work (default: all of them) |
| `--no-mining` | Do not mine. The environment variable `CVN_NO_MINING`, or `"mining": "off"` (or `false`) in `miner_config.json`, does the same |
| `--connect HOST` or `--connect HOST,HOST,...` | Also ask these nodes, beside the seeds |
| `--start-alone` | Start without first checking that the other machines are on this chain |
| `--show-genesis` | Print the network's first block and the Bitcoin block it started from, then stop |
| `--genesis-anchor HEADER` | Give a launch network's Bitcoin header yourself (160 hex digits). Or put it in a file named `genesis_anchor_NETWORK.txt` in your folder |
| `--no-anchor-lookup` | Ask nobody, on the internet, for that header |
| `--backup-hours N`, `--backup-keep N`, `--no-backups` | See section 9 |

A value can be written `--option value` or `--option=value`.

### Stopping

Press `Ctrl+C` or close the window. The program has no shutdown step of its own. In the project's real run it was ended without warning and, started again on the same folder, went on from where its file had got to.

---

## 6. Ports

| | CVN Testnet | Development network |
|---|---|---|
| Node to node | 18080 | 28080 |
| HTTP: blocks, coins, handing in transfers (also the second port it tries on Windows if the first is taken) | 18081 (19091) | 28081 (29091) |
| HTTP: the small status page | 18082 | 28082 |
| Work for mining software of other makes ([MINING_GUIDE.md](MINING_GUIDE.md)); this machine only unless you say otherwise | 18083 | 28083 |

The two HTTP ports and the node port are opened on **every address of the machine**, not only on this machine. If the machine has an internet address of its own, close them in its firewall unless you mean the world to reach them. The status page names your mining address only to a program on the machine itself. A node asks nothing of your router if it is private.

---

## 7. Where the program keeps its files

All of these are in the folder you started the program in, except the program itself.

| File | What it is |
|---|---|
| `miner_config.json` | Your settings: the mining address, and optionally `miner`, `mining` and a list of nodes under `static_mesh_seeds`, each written `HOST:PORT` (an IPv6 number in brackets, `[2001:db8::5]:28080`), 64 at most. If you edit it by hand and leave out a comma, or list a node without its port, the program refuses to start and says what to look at; if it is changed so while the node runs, the node keeps the nodes it had and says so |
| `cvn_testnet.db`, `cvn_devnet.db` | The chain, one file for each network |
| `peers_testnet.json`, `peers_devnet.json` | The nodes this node remembers. Beside each are two more files with `_refused` and `_good` before `.json`: the addresses it shuts out and the ones it trusts |
| `backups` | A folder of checked copies of the chain (section 9) |
| `genesis_anchor_NETWORK.txt` | A launch network's Bitcoin header, written by the program once it is known, or put there by you |
| `wallet_key.json` | The keys you chose to save, each under a password of its own (text wallet). One key or several |
| `wallet_renewals.json` | The wallet's note of each renewal sent with no fee. An address and the names of coins, nothing secret |
| `explorer.html` | If this file is in your folder, or beside the program, a browser asking `http://localhost:18081/` is shown it: a block explorer that shows what this node holds. It is in this repository and, from the release after release candidate 16, in every package beside the program. Without it that page is one line that gives the height |

Your wallet is not in the chain file. Deleting a chain file does not touch your keys.

---

## 8. The wallets

### The text wallet

Windows:

```powershell
.\cvn_miner.exe --wallet
```

Linux:

```sh
./cvn_miner --wallet
```

Add `--network devnet` for the development network. It opens in the terminal and never starts a node, so it can run beside one. It asks the node on this machine first (at the usual HTTP port, then at the second one) and then the seeds. The transfer is signed on your own computer, and the key is used for that one transfer. It does what the Go program's text wallet does, question for question ([PORTING.md](PORTING.md), "The text wallet"): show a balance, send (with an optional gift to a second address), combine coins, renew coins, make a wallet, show recovery words, and save or remove a key locked with a password. (An address that three keys share is the Rust program's own, and is described at the end of this section.) One thing the Go wallet does not do: you may save more than one key, for instance when you have mined to more than one address. Choose 6 and then c once for each key, and give each a different password. From then on, where the wallet asks for a key, the password you type picks the address; typing a private key or its 24 words works as it always did. Up to sixteen keys can be saved. The Go wallet reads only the first key of such a file, and if you save or remove a key with the Go wallet the others are taken out of the file, so keep the words of every key on paper. The Go guide's section 4, "Using the wallet", explains each of the others in plain words, and holds here: [Go Installation_Guide.md](https://github.com/kalashnikovski/cvn_node/blob/main/Installation_Guide.md).

One transfer made by the Rust text wallet has been handed to a real node: 1.5 CVN on the development network on 6 December 2026, which was mined and which Go nodes took ([PORTING.md](PORTING.md), follow-up 19). That is one transfer. Try it with small amounts on a test network.

### The wallet in a window

It is a program of its own, `cvn_wallet`, built with Tauri, and has a folder, a workspace and a lock file of its own so that nothing a window needs enters the node's. It never opens the chain file and never mines: it asks a node over HTTP, the node on this machine first and then the seeds.

Build it, from inside the source folder:

```
cargo build --release -p cvn-wallet-window
```

The program is then `target\release\cvn_wallet.exe` (Windows), beside `cvn_miner.exe`. (Until 12 December 2026 it was built from `wallet-window/src-tauri` and left there; a folder `target` still there is an old build and can be deleted.) Copy it into your own folder, beside `cvn_miner.exe`, and start it there:

```powershell
.\cvn_wallet.exe --network devnet
```

or double-click `LaunchWallet.bat`, which opens it on the CVN Testnet, as the program does without `--network`.

It takes the same `--network` and `--seeds` as the node, and reads `miner_config.json`, `wallet_key.json` and `wallet_renewals.json` from the folder you start it in. If it cannot open (a network it does not know, a settings file with a mistake in it), a small window says why.

- Its screen is kept built in `wallet-window/dist`, so `cargo` alone builds the program. You need Node.js only if you change the screen: in `wallet-window`, `npm install --legacy-peer-deps`, then `npm run build`.
- The window uses the system's web view. On Windows that is Microsoft's WebView2, which Windows 11 already has; the Go guide says where to get it for Windows 10.
- **It has been built and started on Windows 11 alone.** On Linux, Tauri draws with another web view, and the project built it on no Linux machine. Tauri's own page, https://v2.tauri.app/start/prerequisites/, lists what a Linux machine needs.
- No transfer was sent from the window to a real node when [PORTING.md](PORTING.md) was written.

### A shared address: three keys, any two sign

**On the CVN Testnet from its first block, and not on the development network.** A network has the rule only from a block height it names. The CVN Testnet names its first block (decided 14 December 2026), so it will have shared addresses for as long as it runs; it started from Bitcoin block 982,000 on 28 December 2026. The development network has them from block 4,000 (decided 16 December 2026, so that the rule is tried there before the CVN Testnet): the wallets show shared addresses and `cvn_sign` builds such a transfer, and a node puts one in no block below 4,000. Every machine on the development network needs release candidate 18 or later before block 4,000: an earlier release refuses the first block that holds such a transfer. The rule is first in release candidate 18. It was tried on 14 December 2026 on a private development network that named a height: an address was made and paid, and transfers from it were begun, signed by a second key, sent and mined, with `cvn_sign` and with the text wallet. The wallet in a window was not part of that trial, and no public network has run it.

A shared address belongs to three keys. Any two of them together can spend its coins. No one of them can alone, so one stolen key takes nothing; and losing one key loses nothing, because the other two still spend. It is for coins that should not hang on one key: a church's or a family's funds held by three people, or your own savings with one key at home, one elsewhere and one with someone you trust.

Where a network has such addresses, the text wallet's menu has a line for them, "Shared address (three keys, any two sign)", and the wallet in a window has a panel. Both do the same things.

1. **Show my public key.** Each of the three holders does this with their own wallet and gives the public key to the other two. A public key is safe to give away: it spends nothing. Nobody ever gives anyone their private key, their 24 words or their password.
2. **Make the shared address** from the three public keys, in any order. The wallet shows the address, and under it the *keys line*: the three public keys as the address is made from them. **Every holder must keep a copy of the keys line**, on paper or in a file. The coins cannot be spent without it, and the address alone does not tell it. It is not secret. Each holder should make the address on their own machine and see that it is the same one before any coins are sent there.
3. **Begin a transfer.** One holder gives the keys line, the recipient, the amount and an optional fee, and signs with their own key. As with a transfer of your own, you may give something to another address in the same transfer, an amount or a share such as 10%, in addition to the amount; the second holder is shown it as a second payment. Nothing is sent. The wallet writes the half-signed transfer to a file named `shared_transfer_` and twelve characters, `.json`, in the folder it was started in; the window also shows it as text to copy. Give it to another holder by any means. It holds no private key.
4. **Sign a transfer another holder began, and send it.** The second holder gives the file (in the window, pastes the text). The wallet shows who is paid, how much, what comes back to the shared address as change, and the fee. **Check the address and the amount with the holder who began it, by voice or in person, before you sign**: your signature is your agreement to exactly what is shown. Then the wallet asks for your key, signs, and sends.

The wallet refuses a file that was changed on its way, and the holder who began a transfer cannot also be the second to sign it. Coins are sent to a shared address like to any other, and its balance is shown like any other's (choose "Show a balance" and give the address).

5. **Combine or renew its coins.** The coins of a shared address have a seven-year date like all others, and many small coins make a transfer large. The menu has a line for each, "Combine the coins of a shared address into one" and "Renew the coins of a shared address"; the window has three buttons under step 3. Each begins a transfer that pays nobody: the coins come back to the shared address as one new coin with a new seven-year count. Combining takes the smallest coins, 200 at most. Renewing takes those within a year of their date, or every coin if you ask. It is only begun, like any transfer from the address: another holder signs and sends it with step 4, where the wallet says "Pays nobody" and how much comes back. **The coins are renewed only once that is done and the transfer is in a block.** The wallet of the holder who *sends* a renewal keeps a note of it. If no miner has taken it after three days, that wallet says so the next time you choose to renew the shared address's coins, and offers to begin it again with a small fee; that too goes to another holder to sign and send. The holder who only began one has no such reminder, and nobody is reminded of one left half-signed, so do not leave it to the last days.

If two of the three keys are lost, the coins are lost. If the keys line is lost by all three holders but the three public keys can be shown again (step 1), the address and its keys line can be made again (step 2).

---

## 9. Backups of the chain

The chain is one file. A node that loses it downloads the chain again from other nodes, so a backup mostly saves time. It matters when there are no others to ask.

**The node makes its own.** Two minutes after it starts, and then whenever one is due (it looks every ten minutes), it saves a checked copy of the chain in the folder `backups`, and says so. It keeps the newest seven and removes older ones.

| Option | What it does |
|---|---|
| `--backup-hours 6` | A backup every 6 hours (the default is 24) |
| `--backup-keep 30` | Keep the newest 30 (the default is 7) |
| `--no-backups` | Make none |

Do not back up by copying the chain file while the node runs: copy the files in `backups` instead.

These three commands read or change a chain file and then stop. Stop the node before `--restore-backup`. Give `--network` if the network is not the CVN Testnet, and on a development network set `CVN_DEVNET_ANCHOR_HEIGHT` as you do for the node.

Windows (the name of a backup is like `cvn_devnet_block00015622_20261210-052000.db`; put yours in place of `FILE.db`):

```powershell
$env:CVN_DEVNET_ANCHOR_HEIGHT="HEIGHT"
.\cvn_miner.exe --network devnet --check-backup backups\FILE.db
.\cvn_miner.exe --network devnet --check-backup-fully backups\FILE.db
.\cvn_miner.exe --network devnet --restore-backup backups\FILE.db
```

Linux:

```sh
export CVN_DEVNET_ANCHOR_HEIGHT=HEIGHT
./cvn_miner --network devnet --check-backup backups/FILE.db
./cvn_miner --network devnet --check-backup-fully backups/FILE.db
./cvn_miner --network devnet --restore-backup backups/FILE.db
```

`--check-backup` reads the file and adds it up. `--check-backup-fully` works every block out again from the first, which takes as long as the chain is long. `--restore-backup` does the full check first and, only if it passes, puts the backup in place of the chain file; the file it replaces is kept beside it with `.replaced-` and the time in its name. Do not give it a backup that is itself named `.restoring` or is the chain file: it refuses those.

---

## 10. If something goes wrong

| What you see | What to do |
|---|---|
| "this machine has no mining address" | Make a wallet (`--generate-wallet`), or start with `--miner-address CVN_...`, or start with `--no-mining` |
| "These addresses given with --seeds ... could not be read" | Give the addresses alone, with commas between them: no spaces, no port numbers, no `http://` |
| "NOT MINING YET: none of the other machines answered" | The program was given seeds and none replied, so it waits. Check the addresses, that the computer is online, and that its firewall allows the program to connect. It carries on by itself when one answers |
| "The other machines are on a DIFFERENT CHAIN" | See "Joining the development network" above |
| "This node cannot use port ..." | Another copy of the node, or another program, holds the port. Close it and start again |
| "DATABASE DAMAGED" | The node read its chain file and found something it cannot trust, and will not start on it. Move the chain file out of your folder, then put back a backup (`--restore-backup`) or start again and let the node download the chain. Your wallet is not in that file |
| "The chain file ... is held by another program" | Most likely another copy of the node in this folder. This one waits for it to be let go |
| "miner_config.json is not written correctly" | The file has a mistake, most often a missing comma. The message names the line. Fix it, or delete the file |
| "miner_config.json could not be read" | The file is there and the program may not read it (for instance it belongs to another user, or another program holds it), so it does not start. The message says what the system answered. Let your user read the file, or move it away |
| Windows Defender removes a file from `xmrig-cvn`, or the window says the fast miner could not apply its `msr` tuning | See "Windows Defender and the fast miner" near the top: exclude the folder, or allow the file, then close the window and start the launcher again |
| "Mining with the built-in miner." after a line about the fast miner | The fast miner was not found, was removed by an antivirus program, or is not the CVN edition. Unpack the package again into an excluded folder |
| The wallet window shows no balance | Check that a node is running and that both were started on the same network |

To report a problem, open an issue at https://github.com/kalashnikovski/cvn_rust. If it could let someone take or create coins, do not describe it in a public issue: report it privately on this repository's Security tab (https://github.com/kalashnikovski/cvn_rust/security). The Go repository is archived and takes no reports.
