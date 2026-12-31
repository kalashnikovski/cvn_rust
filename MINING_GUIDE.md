# Mining guide

Mining with the Rust writing of Covenant Standard (CVN): what the program mines with, the work server that miners of other makes connect to, and what is not ported.

> **Both miners mine at a useful speed.** Since 11 December 2026 the miner inside this program runs RandomX programs as the processor's own code on x86-64 machines (ordinary Intel and AMD processors). On the project's machine of 32 threads it makes about 15,400 hashes a second, where the CVN edition of XMRig made about 18,000. The program still starts that fast miner by itself when it is unpacked beside it ("Choosing a miner", below). Mining at a pool is in this program since 12 December 2026 (`--pool-mine HOST`, section 4); the fuller guide to it is still the [Go MINING_GUIDE.md](https://github.com/kalashnikovski/cvn_node/blob/main/MINING_GUIDE.md). How to build and start this program is in [Installation_Guide.md](Installation_Guide.md).

Coins on a test network have no value.

## 1. What is here, and what is not

| | In this program | Not in this program |
|---|---|---|
| Mining by yourself, with the miner built into the node | Yes (about 15,400 hashes a second on a machine of 32 threads). Large pages where the system gives them, and on x86-64 programs turned into machine code, since 11 December 2026 | Machine code on other processors (ARM): there it is about ten times slower |
| A work server, for mining software of another make to connect to | Yes (`--work-server` opens it without running the built-in miner or allocating the 2.5 GB dataset) | |
| Mining alone through a trusted public node, `--node-mine HOST` | Yes. Needs the fast miner, starts no local node, and pays your address directly | |
| The standalone mining app in a window (`cvn_miner_window.exe`) | Yes, on Windows: solo mining, pool mining, trusted public node following and mining, and pool operator tools | Linux and macOS builds come later |
| The fast miner (the CVN edition of XMRig, started by the program) | Yes, since 7 December 2026 | A release package holds it already, in the folder `xmrig-cvn`. A build from the source does not: download it from https://github.com/kalashnikovski/cvn-xmrig/releases and unpack it beside the program |
| Large pages, and processor tuning for the fast miner | They are XMRig's own, and what it says of them is shown | "Large pages on Linux", in section 2, says how to set them aside there. For Windows the Go guide says how |
| The speed test, `--randomx-bench` | Yes. It measures the miner built into the program and says which mode it ran in | |
| Mining at a pool, `--pool-mine HOST` or `"mine_at_pool"` in `miner_config.json` | Yes, since 12 December 2026. It needs the fast miner, and starts no node | Nothing. What the pool's page says of the pool is printed before mining begins, and each minute's line says what the pool has recorded for your address. An address where no pool can be (this machine's own link, 169.254.0.0/16 or fe80::/10, no address at all, one many machines listen on together, or 255.255.255.255), or a name that stands for one, is refused before anything starts. A name that also stands for an address a pool can be at is not refused for an IPv6 link-local one (fe80::), which a machine on your own network may give beside its other address; a pool on this computer or on your own network is mined at, and the program says so in one line |
| Running a pool, `--pool`, optional `--pool-fee N`, `--pool-pay` | Yes, since 12 December 2026, with its pages `/pool` and `/pool.json`, and `/pool/stats.json` for sites that list pools. Default pool fee is 0% | A pool of this program begins a record of its own: it cannot read a Go pool's |

How to run a pool is in [POOL_GUIDE.md](POOL_GUIDE.md), with the script that sets one up on a Linux server, `deploy/install_pool.sh` ([deploy/README.md](deploy/README.md)). The options are the Go program's. Two things differ from a Go pool. Nobody logs in at a pool of this program with the pool's own address, and its `--pool-pay` speaks only to a pool of this program.

---

## 2. Mining by yourself with the built-in miner

It starts with the node. There is nothing to install.

Windows:

```powershell
.\cvn_miner.exe --miner-address CVN_your_address
```

Linux:

```sh
./cvn_miner --miner-address CVN_your_address
```

Both are typed in the folder that holds the program ([Installation_Guide.md](Installation_Guide.md), section 3). Below, where only the Windows line is shown, on Linux write `./cvn_miner` in place of `.\cvn_miner.exe`.

**On Windows, by double-clicking.** The easiest way is **`cvn_miner_window.exe`**, the standalone mining app in a window: paste your `CVN_...` address, choose **Alone**, **Through a trusted node**, **At a pool**, or **Run a pool**, choose between the built-in miner and the fast miner, and click **Start mining** (it never asks for a private key). For terminal windows instead, `LaunchMiner.bat` starts the same node and offers to make a wallet the first time, `LaunchMinerPublic.bat` starts it as a public node, and `LaunchMinerPool.bat` mines at a pool (needs the fast miner, in `cvn_rust_windows.zip`). All are on the CVN Testnet. Options go after the launcher's name, for example `LaunchMiner.bat --threads 8` or `LaunchMiner.bat --miner-address CVN_your_address`. [Installation_Guide.md](Installation_Guide.md), section 5, says more about each.

With no `--miner-address`, the address saved in `miner_config.json` is used. The program refuses an address that is not a CVN address, because coins mined to an address nobody holds a key for could never be spent. It also refuses an address written the older way, without the 8 check characters, unless the program wrote it itself. Make a wallet with `.\cvn_miner.exe --generate-wallet` first if you have none.

What to know:

- **It is close to the fast miner in speed.** It hashes over the whole RandomX dataset, as the Go program's built-in miner does, where the machine has about 2.3 GB of memory free (since 10 December 2026; the speed test calls that `full-memory`), and on x86-64 it turns each RandomX program into the processor's own code before running it (since 11 December 2026). On the project's machine, a Ryzen 9 7950X3D, that makes about 15,400 hashes a second with all 32 threads and about 690 with one. The Go program's built-in miner made about 13,800 and 700 there, and the fast miner about 18,000 with all threads. Nothing about a hash changed, and the node checks every hash its miner finds the slow, plain way before it makes a block of it. To measure yours: `.\cvn_miner.exe --randomx-bench --seconds 20`. For the last of the speed, unpack the CVN edition of XMRig into a folder `xmrig-cvn` beside the program: the program then starts it by itself and shows it in this same window (see "Choosing a miner" below).
- **When it is slower than that.** With less than about 2.3 GB of memory free, or with the environment variable `CVN_RANDOMX_LIGHT` set, it uses 256 MiB and is very much slower: 89 hashes a second on that machine when it was last measured, on 10 December 2026. On a processor that is not x86-64, on a machine that will not let a program run code it has written, or with `CVN_NO_JIT` set, it carries each program out an instruction at a time, which made about 1,500 hashes a second on that machine. Where the machine refuses, the program says so in one line that begins "[RANDOMX] This machine gave no memory to run mining programs in", and goes on mining.
- **The memory its code runs in can never be both written and run.** The program writes the code at one address and runs it at another. Set `CVN_NO_JIT` (to anything) if you would sooner it made no code at all. Since release candidate 17 that holds for the node too, which otherwise works out the proofs of blocks it downloads with code of its own; with the setting it works them out the plain way, more slowly.
- **It uses all your processor threads** unless you add `--threads N`. `N` must be at least 1 and less than the number your machine has, or all are used.
- **It waits while the node catches up.** A node checks every five seconds whether it is level with the network, and holds back while it is not, or while other nodes say they are ahead. The window shows `WAITING` and the reason.
- **A machine with little memory should not mine.** Run it as a node that does not mine:

  ```powershell
  .\cvn_miner.exe --no-mining
  ```

  That needs no wallet. (`CVN_NO_MINING`, or `"mining": "off"` or `"mining": false` in `miner_config.json`, does the same. A setting there that takes a text and holds something else, a number or a list, is not read, and the program says so when it starts.) A node that does not mine does not start the work server in section 3.
- **Large pages are used where the system gives them**, and the mode is then named "full memory, large pages". There is nothing you have to set: without them the miner uses ordinary memory, and on the project's machine they made little difference. On Windows the system gives them only to an account that an administrator has given the right "Lock pages in memory"; on Linux only where huge pages have been set aside. `CVN_NO_LARGE_PAGES` has the miner not ask. Each mining thread is also tied to one processor thread; `CVN_NO_PINNING` turns that off.
- **Mining stops when you close the program.** Press `Ctrl+C` or close the window.

### Choosing a miner

The option `--miner`, the environment variable `CVN_MINER` and the setting `"miner"` in `miner_config.json` are read, in that order. The values are:

| Value | Means |
|---|---|
| `builtin` (or `cvn`) | The miner inside this program |
| `xmrig` (or `xmrig-cvn`, or `fast`) | The CVN edition of XMRig, which the program starts and stops itself and shows in its own window |

Any other value is refused.

### Using the fast miner

**How to get it.** A release package for Windows or for Linux on Intel and AMD holds it already, in the folder `xmrig-cvn` beside the program. For a build from the source, or if the folder has gone, download the CVN edition of XMRig from https://github.com/kalashnikovski/cvn-xmrig/releases and unpack it beside the program, so that the folder `xmrig-cvn` holds `xmrig` (`xmrig.exe` on Windows). There is none for ARM.

**Nobody has to choose.** If a folder `xmrig-cvn` holding `xmrig` (`xmrig.exe` on Windows) sits beside the program and you chose nothing, the fast miner is used. It is also found one folder further down (`xmrig-cvn\xmrig-cvn`, where it lands when the download is unpacked into a folder you made first) and beside the program itself. Add `--miner builtin` to mine with the built-in miner all the same. A fast miner kept somewhere else is pointed to with `--xmrig-path FILE` (or the folder it is in), or with `"xmrig_path"` in `miner_config.json`. The program only looks beside its own file, never in the folder you started it from. `miner_config.json` is read from the folder you start the program in, and what it says is taken as yours: the program runs the file `"xmrig_path"` names, to ask it which edition it is, before it knows anything else of it. So keep that folder and that file to yourself, and write the miner's whole path there, such as `C:\cvn\xmrig-cvn\xmrig.exe` or `/opt/cvn/xmrig-cvn/xmrig`. A path from the folder you started in, a shared folder of another machine (`\\host\share\...`) and a device's name (`\\?\...`, `\\.\...`) are refused there, with a message: a node then mines with the built-in miner, and a machine mining at a pool stops. `--xmrig-path` on the command line takes any path, as before.

**What happens then.** The program asks the file which edition it is (`--version`) and starts it only if it is the CVN edition: the standard XMRig computes a different RandomX and every result it sent would be refused. It says "Starting the fast miner:" with the file's place, the built-in miner stands by, and the window goes on as before, now with the fast miner's speed. What XMRig prints does not reach the screen; the few lines worth seeing (large pages, the dataset, processor tuning, errors, refusals) appear in the window's list under `[FAST MINER]`. The fast miner is stopped when the program ends, however it ends.

**If it cannot run.** A fast miner that is not found, cannot be started or is not the CVN edition is said so in one line that ends "Mining with the built-in miner." One that stops is started again after five seconds. After three failed starts in a row, or five stops in ten minutes, the program says "The built-in miner is taking over." and mines by itself, so the machine never sits idle because of this choice.

`--threads N` limits either miner to N processor threads.

### Large pages on Linux

Both miners are faster where the system gives them large pages of memory, and on Linux it gives them only where some have been set aside. 1,280 pages of 2 MB cover the dataset and the working memory of the mining threads, about 2.5 GB:

```sh
sudo sysctl -w vm.nr_hugepages=1280
```

To keep the setting when the machine is restarted:

```sh
echo "vm.nr_hugepages=1280" | sudo tee -a /etc/sysctl.conf
```

**How to tell it worked.** When mining starts, the window's list shows one of these. The fast miner:

```
[FAST MINER] randomx allocated 2336 MB (2080+256) huge pages 100% 1168/1168
```

The built-in miner names its mode "full memory, large pages".

If the fast miner shows `huge pages 0%`, or the built-in miner says "full memory" and no more, the pages were not given. The usual reasons: the machine has run for a long time and its free memory is in small scattered pieces (restart it, set the pages aside again, and start the miner soon after), or less than about 3 GB is free.

The fast miner also tries a tuning of the processor (a line about `msr`). Only root may apply it on Linux, and only an administrator on Windows. Without it the fast miner says so, on Windows in capitals (`FAILED TO APPLY MSR MOD, HASHRATE WILL BE LOW`), and mines at its ordinary speed; that is not a fault, and there is no need to run the miner as root or as administrator.

This is the set-up the Go program's guide gives, and the fast miner's line above is as that guide shows it. The project has not run the fast miner from this program on a Linux machine.

---

## 3. The work server: mining software of another make

On a network mined with RandomX, a node that mines also offers work over a small text protocol of the kind RandomX mining software, XMRig for one, speaks. A miner connects, is given a mining blob, a target and a key, and sends back any nonce that meets the target. The node puts the block together and checks it exactly as it checks every other block, so the miner is never trusted.

This is the Go program's `stratum.go` as a node that mines for itself runs it. What a pool adds to it (a miner's own difficulty, shares, the reward divided in the block) is there since 12 December 2026, for a node started with `--pool`.

**Where it listens.**

| | CVN Testnet | Development network |
|---|---|---|
| Port | 18083 | 28083 |

By default it listens on **this machine only** (`127.0.0.1`), for a miner running beside the node. The node says so when it starts: "External miners can connect to ADDRESS."

To let miners on other machines connect, name the address to listen on:

```powershell
.\cvn_miner.exe --mining-listen 0.0.0.0
```

Given an empty address it opens on every address of the machine, as Go's library reads it. Only the form with a space is read, not `--mining-listen=ADDRESS`. Open that port to others only on a machine you can protect. The conversation is plain text on an ordinary connection. It is not encrypted.

**What a miner must send and what it gets.**

- It connects and sends a line of JSON with the method `login` within 30 seconds. The `login` field is **the CVN address to pay**. Anything after a dot or a plus sign in it is dropped, because mining software often adds a name for the rig after one. A login that is not an address is refused with "log in with a CVN wallet address".
- **The block's reward goes to the address the miner logged in as**, not to the node's own address.
- The answer holds the work: `"algo":"rx/0"`, the `blob`, the `height`, a `job_id`, the key as `seed_hash`, and a `target`. New work is pushed when the node's newest block changes, and at least every 15 seconds so that its date stays current.
- The other methods are `submit` (with `job_id` and `nonce`), `keepalived` and `getjob`. A `submit` or a `getjob` before a login is refused with "log in first". Fresh work is built for one miner at most once a second. Anything else is answered "unknown method".
- One connection works for one address. To mine for another address, connect again.
- The nonce is four bytes in hex, in the order they sit in the blob.
- If the node is catching up, or holds back, or its newest block is dated ahead of the clock, it gives no work: "the node is not ready to hand out work yet" (or "no work available"). That ends by itself.

**While a miner is connected, the built-in miner stands by**, so that the two do not compete for the processor. The node says "External miner connected from ADDRESS, paying CVN_... The built-in miner is paused.", and, when the last one leaves, "No external miner is connected any more. The built-in miner takes over." A block a miner finds is shown as "External miner solved valid block".

**Limits.** Miners on this machine are not limited. Miners on other machines are held to these:

| Limit | Figure |
|---|---|
| Connections from one address | 32 |
| Connections in all | 2,000 |
| Time to log in, from the connection opening | 30 seconds |
| Silence allowed after logging in | 10 minutes |
| The longest line a miner may send | 16 KiB |
| Answers without the work, from one address, in 10 minutes, before it is refused for 10 minutes | 100 |

Any miner, near or far, is also disconnected after 30 answers on one connection that do not carry the work ("low difficulty share").

**Which mining software.** The software has to compute RandomX as CVN does. The standard XMRig computes a different one; the one that matches is the **CVN edition of XMRig**, from https://github.com/kalashnikovski/cvn-xmrig/releases (the Go guide says to take it from there). The work server names the algorithm `rx/0`, which is Monero's name. CVN's hashes are not Monero's, so do not go by the name. [MINING_SOFTWARE.md](MINING_SOFTWARE.md) gives the exact settings and the values to test against, and tests hold its values to this program. It was written for the Go program, and the Rust work server is held to the Go one's answers: 760 answers of the Go program were put to it, and none differed ([PORTING.md](PORTING.md), "The work server: how it was checked").

**What has been tried, and what has not.** On 6 December 2026 the CVN edition of XMRig (6.26.0) was run against the Rust work server on a chain of its own: started as `xmrig -o 127.0.0.1:28083 -u YOUR_CVN_ADDRESS -a rx/0`, it logged in, was handed work, and found blocks that the node checked and stored, with none refused. The same day a Rust node mined twenty blocks on the development network with its built-in miner, and the Go nodes took each. Not tried: more than one miner at once, a miner on another machine, and a run of hours. [PORTING.md](PORTING.md) has the figures. If you try more, do it on a test network, and tell the project what happened.

---

## 4. Not ported

Each of these is missing in part or in whole; what is there is said with it.

- **The rig packages for HiveOS and mmpOS**, and this guide has no chapter of its own on the large-pages setting and the processor tuning: they are settings of the system and of XMRig, and the Go guide covers them (sections 2 and 3 there).

---

## 5. Where a mined coin shows up

The address you mine to is in `miner_config.json`, and the window shows its balance. A block pays its reward to that address. To look at your balance, or to send coins, use the wallet: `.\cvn_miner.exe --wallet` (`./cvn_miner --wallet` on Linux), or the wallet in a window (`LaunchWallet.bat`) ([Installation_Guide.md](Installation_Guide.md), section 8). The pages a node answers over HTTP are in [EXCHANGE_GUIDE.md](EXCHANGE_GUIDE.md).
