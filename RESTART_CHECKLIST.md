# The restart of the development network: the day

The development network is begun afresh from Bitcoin block **979721**, with release candidate 16 of the Rust program on every machine. This page is for whoever runs the six seeds and the pool. People who only mine need `RELEASE_NOTES.md`.

Written on 12 December 2026 and changed the same day, when it was found that Bitcoin block 979721 had already been mined (11 December 2026, 20:54 UTC; the height had been taken to be a day and a half off). So no machine waits for anything: a node of release candidate 16 is on the new network the moment it starts, and the network begins in earnest when the seeds and the pool have moved. The block was more than six deep when this was written, so the first block is settled.

**Done, all seven machines, on 11 December 2026 (UTC).** Atlanta at 22:58 by the steps under "Each seed"; the other five seeds by the same steps as one pasted script; Chicago at 23:41 by the steps under "Chicago, the pool", its two service files made from the Go ones with `sed`. The Go pool owed nobody anything when it was stopped: nobody had mined at it. At 23:39 the six seeds gave the same block 0 (`55fe6b93...`) and the same height, and at 23:43 Chicago gave the same block 0, the network's height, and its pool page. Blocks Nikola mined on Windows with release candidate 16 were taken by all of them.

Since 12 December 2026 the developer's machine mines at the pool, and by 13 December the pool had found 721 blocks, none lost; each pays the miner in the block itself, so nothing has been owed. Still open from this page: the pool's paying timer is off (written as `cvn-pool-pay-devnet-rust.timer`, not enabled) until a block of its own is a hundred deep and one run by hand reads well. Seen on the way: for the first seconds, while a pool is catching up, `/pool.json` answers "this node is not a pool".

## What changes, in one paragraph

Every machine stops the program it runs (the Go program on five seeds and Chicago; Atlanta ran release candidate 15 and has moved) and starts release candidate 16 in an empty data folder, with `CVN_DEVNET_ANCHOR_HEIGHT=979721`. Nothing of the old chain is carried over: no chain file, no anchor file, no pool record. Until all have moved there are two networks under one name: the moved machines on the new chain, the others on the old. They tell each other apart by the first block, say so in their logs, and exchange nothing. So the other five seeds and Chicago are best moved together, within the hour. The old files are kept, not deleted, until the new network has run for some days.

## The machines

| Machine | Address | Runs now | Service now | Was |
|---|---|---|---|---|
| Seed | 207.148.67.11 | Release candidate 16, new chain | `cvn-seed-devnet-rust` | Go, `cvn-seed-devnet`, disabled |
| Seed, Atlanta (one processor) | 64.177.44.185 | Release candidate 16, new chain | `cvn-seed-devnet-rust` | Release candidate 15 on the old chain; Go disabled before that |
| Seed | 149.28.69.173 | Release candidate 16, new chain | `cvn-seed-devnet-rust` | Go, `cvn-seed-devnet`, disabled |
| Seed | 149.248.54.9 | Release candidate 16, new chain | `cvn-seed-devnet-rust` | Go, `cvn-seed-devnet`, disabled |
| Seed | 95.179.179.191 | Release candidate 16, new chain | `cvn-seed-devnet-rust` | Go, `cvn-seed-devnet`, disabled |
| Seed | 65.20.67.25 | Release candidate 16, new chain | `cvn-seed-devnet-rust` | Go, `cvn-seed-devnet`, disabled |
| Pool, Chicago | 173.199.93.189 | Release candidate 16, new chain, a pool | `cvn-pool-devnet-rust`; `cvn-pool-pay-devnet-rust` and its timer are written and **not enabled** | Go, `cvn-pool-devnet` and its timer, disabled |

## Before the other machines move

- [x] `RELEASE_NOTES.md` and this page committed and pushed to `main`, on Nikola's word.
- [x] The tag `v5.0.0-rc16` pushed, on Nikola's word. GitHub then builds the packages, each program twice.
- [x] The release is there with six files: three packages and three `SHA256SUMS` files. If the Windows package is missing, read the Windows log: the build stops if GitHub's machine no longer has the Windows SDK 10.0.26100.0.
- [x] Same sum, `76bb911c...`. On the project's machine: `python tools/build_release.py` gives the `cvn_miner.exe` of `SHA256SUMS_windows.txt`.
- [x] Nikola mined from Windows with release candidate 16 and the seeds took his blocks; whether from the unpacked package and this launcher was not asked. Unpack the Windows package into an empty folder and start `LaunchMinerDevnet.bat`. It should start from Bitcoin block 979721 at once and find Atlanta. This is the first run of the real program with the new launcher.
- [ ] Tell the miners that they need release candidate 16. The Go pool owed nobody anything: nobody ever mined at it (Nikola, 12 December 2026). So nothing is left unpaid on the old chain, and the message need say nothing of it.
- [x] Done by moving them: all seven within an hour of Atlanta. Choose the hour yourself: Bitcoin no longer sets it. Anyone who starts release candidate 16 before then mines on the new network with Atlanta as its only seed, and the other seeds take those blocks from it when they move.

## Each seed

Atlanta was done first and is the pattern. Its service file existed already; on the other five it is new.

As root on the seed:

- [x] All six. **Get the package and check it.**

  ```sh
  mkdir -p /opt/cvn_rust/rc16 && cd /opt/cvn_rust/rc16
  curl -LO https://github.com/kalashnikovski/cvn_rust/releases/download/v5.0.0-rc16/cvn_rust_linux_amd64.tar.gz
  curl -LO https://github.com/kalashnikovski/cvn_rust/releases/download/v5.0.0-rc16/SHA256SUMS_linux_amd64.txt
  sha256sum -c --ignore-missing SHA256SUMS_linux_amd64.txt
  tar -xzf cvn_rust_linux_amd64.tar.gz
  ```

  `sha256sum` must say `OK` for the package. The program is then `/opt/cvn_rust/rc16/cvn_rust_linux_amd64/cvn_miner`.

- [x] In the script the five ran; on Atlanta the command was given, and whether it was run was not read back. **Put the explorer's page beside the program.** The package of release candidate 16 does not hold `explorer.html` (later ones do; the page was brought into this repository on 12 December 2026). It is the Go repository's, and a seed set up by the Go installer has it in `/opt/cvn_node`. Without it the seed's front page says only its height and that the page "is not beside the program" (seen on Atlanta). The node reads the file at every call, so this needs no restart.

  ```sh
  install -m 644 /opt/cvn_node/explorer.html /opt/cvn_rust/rc16/cvn_rust_linux_amd64/explorer.html
  ```

- [x] All six. **Make an empty data folder**, apart from the Go seed's (`/var/lib/cvn_seed/devnet`) and from Atlanta's trial (`/var/lib/cvn_seed/devnet_rust`), which both hold the old chain.

  ```sh
  install -d -o cvn-seed -g cvn-seed /var/lib/cvn_seed/devnet_979721
  ```

- [x] All six. **Write the service.** One file, `/etc/systemd/system/cvn-seed-devnet-rust.service`. On Atlanta it exists: change `ExecStart`, `WorkingDirectory`, `ReadWritePaths` and the height in it to what is below.

  ```ini
  [Unit]
  Description=Covenant Standard (CVN) seed node, devnet, Rust
  After=network-online.target
  Wants=network-online.target

  [Service]
  User=cvn-seed
  Group=cvn-seed
  WorkingDirectory=/var/lib/cvn_seed/devnet_979721
  ExecStart=/opt/cvn_rust/rc16/cvn_rust_linux_amd64/cvn_miner --network devnet --no-mining --seeds 207.148.67.11,64.177.44.185,149.28.69.173,149.248.54.9,95.179.179.191,65.20.67.25
  Environment=CVN_DEVNET_ANCHOR_HEIGHT=979721
  Restart=always
  RestartSec=10
  MemoryMax=800M
  LimitNOFILE=65536
  NoNewPrivileges=true
  ProtectSystem=strict
  ReadWritePaths=/var/lib/cvn_seed/devnet_979721
  ProtectHome=true
  PrivateTmp=true

  [Install]
  WantedBy=multi-user.target
  ```

  A seed's own address in `--seeds` did no harm on Atlanta. The firewall needs nothing: the ports are the Go seed's, 28080 and 28081.

- [x] All six. **Stop the old program and start the new one.** The two use the same ports, so the old one goes first.

  ```sh
  systemctl disable --now cvn-seed-devnet
  systemctl daemon-reload
  systemctl enable cvn-seed-devnet-rust
  systemctl restart cvn-seed-devnet-rust
  ```

- [x] Read from outside: all six gave block 0 `55fe6b93...` and one height. Memory after some minutes was not read. **Look.**

  ```sh
  journalctl -u cvn-seed-devnet-rust -n 30 --no-pager
  systemctl show cvn-seed-devnet-rust -p MemoryCurrent
  curl -m 10 http://127.0.0.1:28081/tip
  ```

  The log says `Starting at block #0` (or the block the new chain has reached) and that mining is switched off. The first block is `55fe6b93bffb6840243b3975d393e7bc2287aecda2a93acc32e0664853e875ef`, Atlanta's: a `[FIRST BLOCK]` warning names this node's and the others'. While other machines are still on the old chain the log is loud with `shares no block with our chain, not even the first` and that warning. Both are right, and both stop when every machine has moved. Read the memory again after some minutes: at the moment of starting it says nothing (9 MB on Atlanta).

The Go program's folder (`/opt/cvn_node`), its data folder and its service file are left as they are.

## Chicago, the pool

Until 11 December 2026 a pool of this program had never run on a server. The steps below were put together from the Go installer and this program's options and then run on Chicago, where they held. What has still not run anywhere: a miner at such a pool, and the paying command.

- [x] **Stop the Go pool and its timer.**

  ```sh
  systemctl disable --now cvn-pool-pay-devnet.timer
  systemctl disable --now cvn-pool-devnet
  ```

- [x] **Get the package and check it**, as on a seed.
- [x] `/var/lib/cvn_pool/devnet_979721`, user `cvnpool`. **Make an empty data folder** for the pool's user. The `User=` line of `/etc/systemd/system/cvn-pool-devnet.service` names the user and its `WorkingDirectory=` line the old folder. The Go pool's record `pool_devnet.db` and its `backups` stay in the old folder. This program refuses a record that is not its own kind, so the new folder must hold none.
- [x] **Write the service** `cvn-pool-devnet-rust.service`: copy `cvn-pool-devnet.service` and change four lines. `ExecStart` becomes the new program with the same options (`--network devnet --pool THE_SAME_ADDRESS --seeds ...`); `WorkingDirectory` and `ReadWritePaths` become the new folder; the height becomes `Environment=CVN_DEVNET_ANCHOR_HEIGHT=979721`.
- [x] Written, never run. **Write the paying service** `cvn-pool-pay-devnet-rust.service` and its timer: copy the two Go ones, and change `ExecStart` to the new program (`cvn_miner --network devnet --pool-pay --password-file /root/cvn_pool_keys/devnet/password`) and `After=` to the new pool service. The saved key and its password file stay where they are, in `/root/cvn_pool_keys/devnet`: this program reads the Go program's saved key.
- [x] Its page answers: no miners, no blocks, nothing owed. **Start the pool**, then read its log and its page, `http://173.199.93.189:28081/pool`. Its record begins empty.
- [ ] **Leave the paying timer off until the pool has found a block and that block is a hundred deep.** Then run the paying service once by hand and read its log before enabling the timer:

  ```sh
  systemctl start cvn-pool-pay-devnet-rust; journalctl -u cvn-pool-pay-devnet-rust -n 30 --no-pager
  ```

- [ ] Miners change nothing but their program: the port (28083) and the login are the same.

## When all have moved

- [x] Block 0 asked of each from outside; the logs were not read for the warnings. **All seven machines started from the same block**, `55fe6b93...`. A node compares its first block with the seeds' every five minutes and says so in its log, plainly and repeatedly, if they differ. The `[FIRST BLOCK]` warnings have stopped on every machine.
- [x] Block 1 of the new chain is mined (by the pool, or by anyone mining alone) and `/tip` on every seed shows it.
- [ ] Then announce that the network is up. Bitcoin block 979721 is long settled, so there is nothing to wait for on Bitcoin's side.
- [x] Start a miner on the project's Windows machine, alone.
- [ ] Mine at the pool. Nobody has yet.
- [x] Open the wallet in a window with `LaunchWalletDevnet.bat` and read a balance. Nikola, 12 December 2026: synchronized at block 112 of 112, 5,600 CVN at `CVN_227ed289...`, which is 112 blocks of 50, every block the chain then had.

## What to watch in the first day

- **Atlanta's memory**, against its limit of 800 MB. The trial stood at about 276 MB, before the change that works eight proofs out side by side; that change has not been measured on a seed.
- **Atlanta's pages while it downloads.** The mend for a machine of one processor is in this release, and no test shows a page answering during a download. On a chain a few blocks long there is nothing to see; look again after a restart in an empty folder some days in.
- **The pool:** its page's figures against a miner's own, the first block it finds, the first payment.
- **A key change of RandomX**, when the chain reaches one: every seed takes the first block after it.
- **The backups:** one a day in each data folder's `backups`, seven kept. The pool's record is copied every hour, 48 kept.

## Going back

There is no going back to the old chain as a network once the miners have moved: the Go program and release candidate 15 cannot join the new one. What can be done:

- **One seed misbehaves on the new program.** Stop it (`systemctl disable --now cvn-seed-devnet-rust`) and leave it down; five seeds carry the network. Keep its log.
- **The new network must be given up within the first hours** (a fault in one of the three rules, say). On every machine stop the Rust service and `systemctl enable --now cvn-seed-devnet` (on Chicago `cvn-pool-devnet` and its timer). The old chain is still in the old folders, at the block it had when it was stopped, with the old pool's record. Tell the miners to start their old program again.

## Afterwards

- [ ] Write what happened into `PORTING.md` (follow-ups 34 and 36) and `UPGRADES.md`, "Not checked".
- [ ] Atlanta's old trial folder (`/var/lib/cvn_seed/devnet_rust`) and release candidate 15 in `/opt/cvn_rust` can go once the new network has run some days. So can the Go folders, on Nikola's word.
- [ ] The Chainquiry listing and the Discord announcement say Rust and the new network.
- [ ] This page is deleted or moved once the day is past; it describes one day.
