# Testing CVN on the CVN Testnet

Thank you for helping. This page is for someone who wants to mine on Covenant Standard's public test network, the CVN Testnet, and say what happened. It takes about twenty minutes to set up, and then the computer does the work.

**The coins are worth nothing, and always will be.** The CVN Testnet is a test. Its coins carry over to nothing, are never sold, and the network may be begun afresh. Nothing here is an investment.

**What is being tested.** Until the CVN Testnet started, on 28 December 2026, the program ran on the development network: on the project's own machines, and since 16 December 2026 with two testers from outside mining at the project's pool beside them. On the CVN Testnet these are tried for the first time:

1. a network of this program begun by many machines at once, each waiting for the same Bitcoin block;
2. a block's reward divided among more than two miners, paid to each in the block itself;
3. the pool paying out small amounts that a block could not, every five hours;
4. the program on computers that are not the developer's: the download, the warnings, the first catch-up, the speed.

## The CVN Testnet starts on 28 December 2026

It started from **Bitcoin block 982,000** on 28 December 2026: that block is dated 12:37:56 UTC, and the CVN Testnet's first block 43 seconds later. Nobody could know that block beforehand, so nobody could mine before anyone else. Bitcoin's blocks come about ten minutes apart and not to the minute: on 20 December 2026, when the height was named, the block was expected on 28 December, most likely between 00:00 and 05:00 UTC, and some hours either side would be no surprise.

- **To be there at the start**, start the program at any time before (sections 1 and 2). It says it is waiting for Bitcoin block 982,000, and starts by itself when that block is mined. It needs release candidate 24 or later: an earlier release says the network has not been scheduled.
- **The project's pool moves to the CVN Testnet at the start**, at the address 173.199.93.189. It takes no miners before the block is mined (section 3).
- **The development network will be stopped on the project's machines when the CVN Testnet starts.** Its coins stay behind, as they were always going to. Since release candidate 25 a package holds no launcher file for it; [Installation_Guide.md](Installation_Guide.md), "Joining the development network", gives the commands to type until then.

## What you need

- A computer with Windows 10 or 11 (64-bit), or Linux on an Intel or AMD processor. An ARM processor works, about ten times slower.
- About 2.5 GB of free memory while mining, and 1 GB of disk.
- A folder of its own for the program. It keeps everything in that folder and installs nothing elsewhere.

## 1. Choose a package, download and check (Windows)

**There are two packages for Windows.** The programs in them are the same files.

| Package | Take it when | What it costs |
|---|---|---|
| `cvn_rust_windows.zip`, **with the fast miner** | you want the most speed, or you want to mine at the pool, which only the fast miner can | Windows Defender and other antivirus programs object to the fast miner, as they do to all mining software. You tell Defender to leave one folder alone **before** you unpack into it |
| `cvn_rust_windows_no_fast_miner.zip`, **without it** | you would rather not tell your antivirus to leave anything alone | The miner built into the program is used, a little slower, and it **cannot mine at the pool** |

1. From https://github.com/kalashnikovski/cvn_rust/releases/tag/v5.0.0-rc26 download the package you chose and `SHA256SUMS_windows.txt`.
2. Check that the zip is the file the project published. In PowerShell, in the folder you downloaded to (with the name of the package you took, twice):

   ```powershell
   (Get-FileHash .\cvn_rust_windows.zip -Algorithm SHA256).Hash.ToLower(); Get-Content .\SHA256SUMS_windows.txt | Select-String cvn_rust_windows.zip
   ```

   The first line must be the same 64 characters as the ones in front of the package's name on the line that names it. If they differ, delete the zip and tell us.
3. Make a folder of its own for it, for example `C:\cvn_testnet`.
4. **With the fast miner only: tell Windows Defender to leave that folder alone, before you unpack.** Open **Windows Security**, then **Virus & threat protection**, **Manage settings**, **Add or remove exclusions**, **Add an exclusion**, **Folder**, and choose the folder you made. Defender then looks at nothing in that one folder, so put nothing else in it. Unpacked without this, Defender warns about the fast miner's files (`xmrig.exe`, `WinRing0x64.sys`) and may remove them. [Installation_Guide.md](Installation_Guide.md), "Windows Defender and the fast miner", says why and what you give up.
5. Unpack the zip into that folder.

On Linux, follow "The quick way, on Linux" in [Installation_Guide.md](Installation_Guide.md), steps 1 to 6: it downloads, checks, makes a wallet and starts the node on the CVN Testnet. Then go on at section 3 below; to mine at the pool, start the program with `--pool-mine 173.199.93.189` in place of the command of step 5.

**Warnings you may see on Windows.** Write down which you saw: that is part of the test.

- "Windows protected your PC": the programs are not signed by a company. Choose "More info", then "Run anyway".
- Your antivirus stopping or removing the fast miner all the same. Tell us its name and what it said.

## 2. Start, and make a wallet (Windows)

1. Double-click **`Check.bat`**. It changes nothing: it looks at the computer and says whether the miner can start there and reach the network, marking each line `[OK]`, `[NOTE]` or `[PROBLEM]`. Keep what it prints.
2. **Make a wallet (first time):** Double-click **`LaunchWallet.bat`** (or **`LaunchMiner.bat`**, which offers to make one the first time).
3. **Write down the 24 words it shows, on paper, and the private key with them**: the 64 characters shown beside the words. They are the same key written two ways, and either one opens the wallet. They are shown once. Test coins are worthless, but treat them as you would real ones: it is the habit the test is for.
4. **Start mining:**
   - **With the mining app (easiest):** Double-click **`cvn_miner_window.exe`**, paste your public `CVN_...` address, choose **Alone** (or **At a pool** / **Through a trusted node**), and click **Start mining**. It shows your live hashrate, height, difficulty, balance, and every block you solve.
   - **With the terminal launcher:** Double-click **`LaunchMiner.bat`**. It downloads the chain from the project's seeds and then mines by itself. The explorer is at http://207.148.67.11:18081/.

Note whether it started by itself at the block, how long a download took, and the speed the window shows once mining (hashes a second).

## 3. Mine at the pool

Mining alone, a small computer may wait a long time for a whole block. At the pool, every block pays everyone who did the work, in the block itself. It needs the package with the fast miner, and the pool takes miners only once the network has started.

1. **With the mining app (`cvn_miner_window.exe`):** Stop mining if it is running, choose **Where to mine: At a pool**, type `173.199.93.189` as the pool's address, and click **Start mining**. (You can also set a trusted public node to follow for live height, difficulty, and your balance.)
2. **Or with the terminal launcher:** Close the miner's window (Ctrl+C, or close it) and double-click **`LaunchMinerPool.bat`**. The first time it asks for the pool's address: type `173.199.93.189`. It keeps it, and asks nothing the next time. It mines to the address of the wallet you made in section 2.
3. Leave it running, day and night if you can, for three days or more. Each minute the window says what the pool has recorded for your address.

   When it starts, the fast miner may say `msr to access MSR registers Administrator privileges required` and `FAILED TO APPLY MSR MOD, HASHRATE WILL BE LOW`. That is not a fault: it is a tuning of the processor that only an administrator may apply, and without it the miner mines a little slower. There is no need to run it as administrator.

   Each minute's line begins with your speed and `Accepted Shares`, the work the pool has taken from this machine since it started. If it stays at 0 for more than a few minutes, tell us.

The pool's page shows every miner, every block and every payment: http://173.199.93.189:18081/pool. Your address is listed there once you have sent work.

## 4. Look at what you have

- **Your balance:** double-click `LaunchWallet.bat` and choose to see your balance. It opens beside the miner and does not stop it.
- **The pool's view of you:** your address on http://173.199.93.189:18081/pool: what the blocks paid you, and what you are owed.
- **The chain:** any block or address on http://207.148.67.11:18081/.

What to expect: each block the pool finds while you mine pays you a share in the block itself, if your share is 0.01 CVN or more. Smaller shares are owed and paid every five hours, once they add up to 0.002 CVN or more.

## 5. What to tell us

Send this on the project's [Discord server](https://discord.gg/7YZwyjnAvF), or as an issue at https://github.com/kalashnikovski/cvn_rust/issues. Copy it and fill it in:

```
System: Windows 10 / Windows 11 / Linux (which), processor, memory
Package: with the fast miner / without it
Check.bat: anything marked NOTE or PROBLEM
Warnings: "Windows protected your PC"? Antivirus (name) and what it did?
Was the miner waiting at the start, and did it start by itself?
First download: how long, and did it finish by itself?
Speed while mining alone: ___ hashes a second (fast miner or built-in?)
Speed at the pool: ___ hashes a second
Your CVN address (it is public): CVN_...
Hours mined at the pool:
Did a block pay you in the block itself? (the pool page or your balance)
Were you paid by the pool's payment run? When, and how much?
Anything that stopped, crashed, or said something you did not understand
(copy the window's last lines)
```

**Never send your 24 words or a private key**, to us or anyone. Nobody from the project will ask for them. Your address is public and safe to share.

## 6. What the project's machines see

You mine privately: your router is asked to open nothing, and your computer is told to no other node. The six seeds and the pool are run by the project's maintainer. They see your internet address, and, once you mine, which CVN address you mine to. [SEED_HOSTS.md](SEED_HOSTS.md) says what a seed sees and what it is trusted with.

## 7. Stopping

Close the window. Everything is in the folder you unpacked into: to remove the program, delete that folder, and take the folder off Defender's list of exclusions if you put it there. Keep the 24 words and the private key if you may test again.

## If something goes wrong

- **"the cvn_testnet network has not been scheduled yet"**: the program is release candidate 23 or earlier. Download this release.
- **It still says it is waiting for Bitcoin block 982,000** long after others have started: tell us what its last lines say. It follows Bitcoin's own headers, and needs to reach the internet for that.
- **"DIFFERENT CHAIN"**: you are on another chain than the seeds. Tell us what it printed.
- **"NOT MINING YET"**: no seed answered. It keeps asking; check your internet connection, and tell us if it lasts more than a few minutes.
- **The pool window says it cannot reach the pool**: before the start that is as it should be. After, tell us the time: the pool may be restarting.
- **The fast miner's folder `xmrig-cvn` is empty or gone**: your antivirus removed it. Exclude the folder as in section 1, step 4, and unpack again, or use the package without the fast miner.
- Anything else: [Installation_Guide.md](Installation_Guide.md), section 10, then ask.
