# Testing CVN on the development network

Thank you for helping. This page is for someone invited to mine on Covenant Standard's development network for a few days and say what happened. It takes about twenty minutes to start, and then the computer does the work.

**The coins are worth nothing, and always will be.** The development network is a test. Its coins carry over to nothing, are never sold, and the network may be begun afresh at any time. Nothing here is an investment.

**What is being tested.** The project's own machines have run this program for days, and since 16 December 2026 one tester from outside has mined at the project's pool beside them. With you and others there, three things are tried that were new or still are:

1. a block's reward divided among two miners or more, paid to each of you in the block itself;
2. the pool paying out small amounts that a block could not, every five hours;
3. the program on a computer that is not the developer's: the download, the warnings, the first catch-up, the speed.

## The CVN Testnet starts on 28 December 2026

The public test network, the CVN Testnet, starts from **Bitcoin block 982,000**. Nobody can know that block beforehand, so nobody can mine before anyone else. Bitcoin's blocks come about ten minutes apart and not to the minute: on 20 December 2026, when the height was named, the block was expected on 28 December, most likely between 00:00 and 05:00 UTC, and some hours either side would be no surprise.

- **Until then this page is as it was**: the development network runs, and everything below is about it.
- **To be there at the start**, start the program on the CVN Testnet at any time before: on Windows double-click `LaunchMiner.bat` (with no network named, the program is on the CVN Testnet), on Linux `./cvn_miner`. It says it is waiting for Bitcoin block 982,000, and starts by itself when that block is mined. It needs release candidate 24 or later: an earlier release says the network has not been scheduled.
- **The development network will be stopped on the project's machines when the CVN Testnet starts.** Its coins stay behind, as they were always going to.
- **The project's pool moves to the CVN Testnet at the start**, at the same address, 173.199.93.189. It takes no miners before the block is mined. After it, `LaunchMinerPool.bat` with that address and network `2`, or `--pool-mine 173.199.93.189` with no network named; its page will be http://173.199.93.189:18081/pool.

Testnet coins are worth nothing either, and carry over to nothing.

## What you need

- A computer with Windows 10 or 11 (64-bit), or Linux on an Intel or AMD processor. An ARM processor works, about ten times slower.
- About 2.5 GB of free memory while mining, and 1 GB of disk.
- A folder of its own for the program. It keeps everything in that folder and installs nothing elsewhere.

## 1. Download and check (Windows)

1. From https://github.com/kalashnikovski/cvn_rust/releases/tag/v5.0.0-rc24 download `cvn_rust_windows.zip` and `SHA256SUMS_windows.txt`.
2. Check that the zip is the file the project published. In PowerShell, in the folder you downloaded to:

   ```powershell
   (Get-FileHash .\cvn_rust_windows.zip -Algorithm SHA256).Hash.ToLower(); Get-Content .\SHA256SUMS_windows.txt | Select-String cvn_rust_windows.zip
   ```

   The first line must be the same 64 characters as the ones in front of `cvn_rust_windows.zip` on the second. If they differ, delete the zip and tell us.
3. Unpack the zip into a folder of its own, for example `C:\cvn_test`.

On Linux, follow "The quick way, on Linux" in [Installation_Guide.md](Installation_Guide.md), steps 1 to 6: it downloads, checks, makes a wallet and starts the node on the development network. Then go on at section 3 below; to mine at the pool, start the program with `--network devnet --pool-mine 173.199.93.189` in place of the command of step 5.

**Two warnings you will probably see on Windows.** Write down which you saw: that is part of the test.

- "Windows protected your PC": the programs are not signed by a company. Choose "More info", then "Run anyway".
- Your antivirus may stop or remove the fast miner (`xmrig-cvn\xmrig.exe`), because it is mining software. Tell us its name and what it said. [Installation_Guide.md](Installation_Guide.md), "Windows Defender and the fast miner", says how to let it run if you choose to.

## 2. Start, and make a wallet (Windows)

1. Double-click **`Check.bat`**. It changes nothing: it looks at the computer and says whether the miner can start there and reach the network, marking each line `[OK]`, `[NOTE]` or `[PROBLEM]`. Keep what it prints.
2. Double-click **`LaunchMinerDevnet.bat`**. The first time it offers to make a wallet: say yes.
3. **Write down the 24 words it shows, on paper, and the private key with them**: the 64 characters shown beside the words. They are the same key written two ways, and either one opens the wallet. They are shown once. Test coins are worthless, but treat them as you would real ones: it is the habit the test is for.
4. The window downloads the chain from the project's seeds (about 13,000 blocks on 20 December 2026, some minutes) and then mines by itself. It shows the height it has reached. Leave it until the height matches the one on the explorer, http://207.148.67.11:28081/, then let it mine for a while.

Note how long the download took, and the speed the window shows once mining (hashes a second).

## 3. Mine at the pool

Mining alone, a small computer may wait a long time for a whole block. At the pool, every block pays everyone who did the work, in the block itself.

1. Close the devnet miner's window (Ctrl+C, or close it).
2. Double-click **`LaunchMinerPool.bat`**. The first time it asks two things:
   - the pool's address: type `173.199.93.189`
   - the network: choose `1`, the development network.

   It keeps both, and asks nothing the next time. It mines to the address of the wallet you made in section 2.
3. Leave it running, day and night if you can, for three days or more. Each minute the window says what the pool has recorded for your address.

   When it starts, the fast miner may say `msr to access MSR registers Administrator privileges required` and `FAILED TO APPLY MSR MOD, HASHRATE WILL BE LOW`. That is not a fault: it is a tuning of the processor that only an administrator may apply, and without it the miner mines a little slower. There is no need to run it as administrator.

   Each minute's line begins with your speed and `Accepted Shares`, the work the pool has taken from this machine since it started. Release candidate 18 left that count at 0 on Windows even while the pool took every share; this release counts them. If it stays at 0 for more than a few minutes, tell us.

The pool's page shows every miner, every block and every payment: http://173.199.93.189:28081/pool. Your address is listed there once you have sent work.

## 4. Look at what you have

- **Your balance:** double-click `LaunchWalletDevnet.bat` and choose to see your balance. It opens beside the miner and does not stop it.
- **The pool's view of you:** your address on http://173.199.93.189:28081/pool: what the blocks paid you, and what you are owed.
- **The chain:** any block or address on http://207.148.67.11:28081/.

What to expect: each block the pool finds while you mine pays you a share in the block itself, if your share is 0.01 CVN or more. Smaller shares are owed and paid every five hours, once they add up to 0.002 CVN or more.

## 5. What to tell us

Send this on the project's [Discord server](https://discord.gg/7YZwyjnAvF), or as an issue at https://github.com/kalashnikovski/cvn_rust/issues. Copy it and fill it in:

```
System: Windows 10 / Windows 11 / Linux (which), processor, memory
Check.bat: anything marked NOTE or PROBLEM
Warnings: "Windows protected your PC"? Antivirus (name) and what it did?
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

Close the window. Everything is in the folder you unpacked into: to remove the program, delete that folder. Keep the 24 words and the private key if you may test again: the same wallet can be opened on the CVN Testnet's day, though its coins will be different ones.

## If something goes wrong

- **"DIFFERENT CHAIN"** when the devnet miner starts: you are on another chain than the seeds. Check that you started `LaunchMinerDevnet.bat` (not `LaunchMiner.bat`) and that you run release candidate 21 to 24. Tell us what it printed.
- **"NOT MINING YET"**: no seed answered. It keeps asking; check your internet connection, and tell us if it lasts more than a few minutes.
- **The pool window says it cannot reach the pool**: tell us the time. The pool may be restarting.
- Anything else: [Installation_Guide.md](Installation_Guide.md), section 10, then ask.
