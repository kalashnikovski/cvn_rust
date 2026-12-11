# The restart of the development network: the day

The development network is begun afresh from Bitcoin block **979721**, with release candidate 16 of the Rust program on every machine. This page is for whoever runs the six seeds and the pool. People who only mine need `RELEASE_NOTES.md`.

Written on 12 December 2026, before the day. Nothing on this page has been done yet, and the commands for a server have been run only in part: on Atlanta, with release candidate 15, on the old chain. Where a step has never been tried, it says so.

## What changes, in one paragraph

Every machine stops the program it runs (the Go program on five seeds and Chicago, release candidate 15 on Atlanta) and starts release candidate 16 in an empty data folder, with `CVN_DEVNET_ANCHOR_HEIGHT=979721`. Nothing of the old chain is carried over: no chain file, no anchor file, no pool record. A node started before Bitcoin has mined block 979721 waits for it and starts by itself, so the machines can be made ready ahead of the hour. The old files are kept, not deleted, until the new network has run for some days.

## The machines

| Machine | Address | Runs today | Service today |
|---|---|---|---|
| Seed | 207.148.67.11 | Go | `cvn-seed-devnet` |
| Seed, Atlanta (one processor) | 64.177.44.185 | Rust, release candidate 15 | `cvn-seed-devnet-rust` (the Go one is disabled) |
| Seed | 149.28.69.173 | Go | `cvn-seed-devnet` |
| Seed | 149.248.54.9 | Go | `cvn-seed-devnet` |
| Seed | 95.179.179.191 | Go | `cvn-seed-devnet` |
| Seed | 65.20.67.25 | Go | `cvn-seed-devnet` |
| Pool, Chicago | 173.199.93.189 | Go | `cvn-pool-devnet`, and the timer `cvn-pool-pay-devnet` |

## Before the day

- [ ] `RELEASE_NOTES.md` and this page committed and pushed to `main`, on Nikola's word.
- [ ] The tag `v5.0.0-rc16` pushed, on Nikola's word. GitHub then builds the packages, each program twice.
- [ ] The release is there with six files: three packages and three `SHA256SUMS` files. If the Windows package is missing, read the Windows log: the build stops if GitHub's machine no longer has the Windows SDK 10.0.26100.0.
- [ ] On the project's machine: `python tools/build_release.py` gives the `cvn_miner.exe` of `SHA256SUMS_windows.txt`.
- [ ] Unpack the Windows package into an empty folder and start `LaunchMinerDevnet.bat`. Before the block it should wait for Bitcoin block 979721 and say so. This is the first run of the real program with the new launcher.
- [ ] Tell the miners the hour, and that they need release candidate 16. What the Go pool owes on the old chain is not paid on the new one (Nikola's decision): say so in the same message.
- [ ] Find the hour. Bitcoin's height is on any block explorer; a block comes about every ten minutes, so a day ahead the hour can be told to within an hour or two and no closer. A node that is waiting says in its log how many blocks are to go and roughly how many minutes.

## Each seed

Do **one seed first**, and Atlanta is the one to choose: it has the Rust program already and is the smallest machine. Look at it for a few minutes (the last step below) before doing the other five.

As root on the seed:

- [ ] **Get the package and check it.**

  ```sh
  mkdir -p /opt/cvn_rust/rc16 && cd /opt/cvn_rust/rc16
  curl -LO https://github.com/kalashnikovski/cvn_rust/releases/download/v5.0.0-rc16/cvn_rust_linux_amd64.tar.gz
  curl -LO https://github.com/kalashnikovski/cvn_rust/releases/download/v5.0.0-rc16/SHA256SUMS_linux_amd64.txt
  sha256sum -c --ignore-missing SHA256SUMS_linux_amd64.txt
  tar -xzf cvn_rust_linux_amd64.tar.gz
  ```

  `sha256sum` must say `OK` for the package. The program is then `/opt/cvn_rust/rc16/cvn_rust_linux_amd64/cvn_miner`.

- [ ] **Make an empty data folder**, apart from the Go seed's (`/var/lib/cvn_seed/devnet`) and from Atlanta's trial (`/var/lib/cvn_seed/devnet_rust`), which both hold the old chain.

  ```sh
  install -d -o cvn-seed -g cvn-seed /var/lib/cvn_seed/devnet_979721
  ```

- [ ] **Write the service.** One file, `/etc/systemd/system/cvn-seed-devnet-rust.service`. On Atlanta it exists: change `ExecStart`, `WorkingDirectory`, `ReadWritePaths` and the height in it to what is below.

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

- [ ] **Stop the old program and start the new one.** The two use the same ports, so the old one goes first.

  ```sh
  systemctl disable --now cvn-seed-devnet
  systemctl daemon-reload
  systemctl enable cvn-seed-devnet-rust
  systemctl restart cvn-seed-devnet-rust
  ```

- [ ] **Look.**

  ```sh
  journalctl -u cvn-seed-devnet-rust -n 30 --no-pager
  systemctl show cvn-seed-devnet-rust -p MemoryCurrent
  curl -m 10 http://127.0.0.1:28081/tip
  ```

  Before the block the log says `Waiting for Bitcoin block 979721`, with the blocks to go. When Bitcoin reaches it, the node waits until two block explorers agree on its header, then names the block it started from, and `/tip` answers.

The Go program's folder (`/opt/cvn_node`), its data folder and its service file are left as they are.

## Chicago, the pool

A pool of this program has never run on a server. This is its first run, and the steps below are put together from the Go installer and this program's options, not from a trial.

- [ ] **Stop the Go pool and its timer.**

  ```sh
  systemctl disable --now cvn-pool-pay-devnet.timer
  systemctl disable --now cvn-pool-devnet
  ```

- [ ] **Get the package and check it**, as on a seed.
- [ ] **Make an empty data folder** for the pool's user. The `User=` line of `/etc/systemd/system/cvn-pool-devnet.service` names the user and its `WorkingDirectory=` line the old folder. The Go pool's record `pool_devnet.db` and its `backups` stay in the old folder. This program refuses a record that is not its own kind, so the new folder must hold none.
- [ ] **Write the service** `cvn-pool-devnet-rust.service`: copy `cvn-pool-devnet.service` and change four lines. `ExecStart` becomes the new program with the same options (`--network devnet --pool THE_SAME_ADDRESS --seeds ...`); `WorkingDirectory` and `ReadWritePaths` become the new folder; the height becomes `Environment=CVN_DEVNET_ANCHOR_HEIGHT=979721`.
- [ ] **Write the paying service** `cvn-pool-pay-devnet-rust.service` and its timer: copy the two Go ones, and change `ExecStart` to the new program (`cvn_miner --network devnet --pool-pay --password-file /root/cvn_pool_keys/devnet/password`) and `After=` to the new pool service. The saved key and its password file stay where they are, in `/root/cvn_pool_keys/devnet`: this program reads the Go program's saved key.
- [ ] **Start the pool**, then read its log and its page, `http://173.199.93.189:28081/pool`. Its record begins empty.
- [ ] **Leave the paying timer off until the pool has found a block and that block is a hundred deep.** Then run the paying service once by hand and read its log before enabling the timer:

  ```sh
  systemctl start cvn-pool-pay-devnet-rust; journalctl -u cvn-pool-pay-devnet-rust -n 30 --no-pager
  ```

- [ ] Miners change nothing but their program: the port (28083) and the login are the same.

## At the hour

- [ ] Bitcoin block 979721 is mined, and each machine's log names it. Atlanta found its block in about two seconds, but that block was weeks old; how long a node takes to hear of a block just mined has not been timed.
- [ ] **All seven machines started from the same block.** A node compares its first block with the seeds' every five minutes and says so in its log, plainly and repeatedly, if they differ. Read each log for it.
- [ ] Block 1 of the new chain is mined (by the pool, or by anyone mining alone) and `/tip` on every seed shows it.
- [ ] **Until the Bitcoin block is six deep, about an hour, the first block is not settled.** Once in a few hundred times Bitcoin replaces a block moments after it appears. A node watches for that and says how to move over; blocks mined from the replaced one are void. Do not announce that the network is up until Bitcoin is at 979727.
- [ ] Start a miner on the project's Windows machine from the package with `LaunchMinerDevnet.bat`, alone and then at the pool.
- [ ] Open the wallet in a window with `LaunchWalletDevnet.bat` and read a balance.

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
- **Bitcoin replaced block 979721.** The nodes say so and say how to move over. Do as the message says, on every machine.

## Afterwards

- [ ] Write what happened into `PORTING.md` (follow-ups 34 and 36) and `UPGRADES.md`, "Not checked".
- [ ] Atlanta's old trial folder (`/var/lib/cvn_seed/devnet_rust`) and release candidate 15 in `/opt/cvn_rust` can go once the new network has run some days. So can the Go folders, on Nikola's word.
- [ ] The Chainquiry listing and the Discord announcement say Rust and the new network.
- [ ] This page is deleted or moved once the day is past; it describes one day.
