# Setting up a server

Two scripts set up a Linux server to run this program as a service: one for a seed, one for a pool. They do what was done by hand on 11 December 2026 and written down in `RESTART_CHECKLIST.md` ("Each seed" and "Chicago, the pool"), for any release and either network.

Read "Not tried" at the end before you use them.

Neither script builds anything. Each fetches a release's package from GitHub, checks its SHA-256 sum against the release's own list, and stops, with nothing changed, unless the check says `OK` for the package. That list comes from the same place as the package, so the check shows only that the download was not damaged: see "A sum from somewhere else" below, which is how to hold the package to more than that.

## A seed: `install_seed.sh`

A seed keeps the chain, checks every block and passes blocks on. It does not mine and needs no wallet.

Copy the script to the server and run it as root:

```sh
bash install_seed.sh devnet v5.0.0-rc16 979721 207.148.67.11,64.177.44.185,149.28.69.173,149.248.54.9,95.179.179.191,65.20.67.25
```

The words are: the network, the release's tag, the Bitcoin height the development network starts from, and the machines' addresses with commas between them (no spaces, no port numbers, no IPv6 address written with colons: the program reads none of these; and none that begins with a dash). Every machine must be given the same height. For the CVN Testnet, which has its first block and its seeds in the program, the network and the tag are enough:

```sh
bash install_seed.sh cvn_testnet TAG
```

What it does, in order:

1. Looks whether the Go program's seed, `cvn-seed-NETWORK`, is enabled or at work (`systemctl is-active` says `active`, `activating`, which is also a seed waiting to be started again after it stopped, `deactivating` or `reloading`; until the evening of 15 December 2026 only `active` counted), and if it is, says so in its first lines, before the download and before anything is changed: `== A SEED OF THE GO PROGRAM IS ON THIS SERVER: cvn-seed-NETWORK. This run will stop and disable it (it uses the same ports); its folder and chain are kept.`, with the command to go back. It asks nothing: the run goes on, and the seed is stopped at step 9. To keep a Go seed running instead, give `CVN_KEEP_GO_SEED=1`: where there is one, the run then stops here with nothing changed and says how to go on (run it again without the variable, or stop the Go seed yourself first). Any other value of the variable than `1` is refused. A trial run says what it would look at.
2. Installs `curl` if it is missing. It does not install a firewall.
3. Fetches the package and its list of sums over HTTPS and nothing else (TLS 1.2 or newer; it gives up on a server that does not answer within half a minute and on a download not done in fifteen), checks the sum, and unpacks under `/opt/cvn_rust/TAG`, the whole tag: `v5.0.0-rc16` gives `/opt/cvn_rust/v5.0.0-rc16`. The program is then `/opt/cvn_rust/v5.0.0-rc16/cvn_rust_linux_amd64/cvn_miner` (`arm64` on such a server). A tag is refused if it is empty, does not begin with `v`, has two dots together, or holds anything but letters, digits, dots, dashes and underscores. If the service is there already and runs another program, the script says which: that is the release it replaces.
4. Puts `explorer.html` beside the program if the package does not hold it (release candidate 16's does not) and `/opt/cvn_node/explorer.html` is there. If neither has it, it says plainly that the seed's front page will show one line.
5. Makes the user `cvn-seed` if there is none, and the data folder: `/var/lib/cvn_seed/devnet_HEIGHT` on the development network, `/var/lib/cvn_seed/cvn_testnet_rust` on the CVN Testnet.
6. Where `ufw` is turned on already, allows the network's ports in it (28080 and 28081 on the development network, 18080 and 18081 on the CVN Testnet). Where `ufw` is off or not installed, it changes nothing, prints the rules that would be needed, and goes on. **It never turns the firewall on and never adds a rule for remote login.** The Go installer did both, and so did this script until 15 December 2026: under `sudo` it could not see which port the login came in by, and on a server whose firewall was off and whose login was not on port 22 that would have locked its owner out and cut off whatever else the server does. If you turn `ufw` on yourself, allow your own login port first.
7. Looks at the Go program's seed again, as at step 1: the download may have taken up to fifteen minutes. If the answer is not the one of step 1 (a Go seed that came on meanwhile, of which nobody was told; or one that went off), it stops there, says which, and changes no service: the release stays unpacked and ready, and a second run looks afresh. Since the evening of 15 December 2026; before, the Go seed was looked at once.
8. Writes `/etc/systemd/system/cvn-seed-NETWORK-rust.service`.
9. Stops and disables the Go program's seed, `cvn-seed-NETWORK`, if steps 1 and 7 found it enabled or at work, and says so: the two use the same ports.
10. Enables and starts the new service, and prints what to look at.
11. If the seed is not running five seconds after that, and its service file said something else before the run, puts the earlier file back from its dated copy, starts the seed from it, and says so in capitals: a seed that ran before the run is not left starting over and over on a release that does not start. What the run wrote is kept beside it as `NAME.service.set-aside-DATE-TIME-NUMBER`. Where there was no earlier file, or it said the same, there is nothing to go back to and the script says that. Either way it ends with an error.

## A pool: `install_pool.sh`

A pool is a node that takes miners in, counts their work and records what each is owed. Its blocks pay the miners themselves; only parts too small for a block go to the pool's own address. Make that wallet on a computer of your own and give the script its address.

Copy the script to the server and run it as root:

```sh
bash install_pool.sh devnet v5.0.0-rc16 CVN_POOL_ADDRESS 979721 207.148.67.11,64.177.44.185,149.28.69.173,149.248.54.9,95.179.179.191,65.20.67.25
```

```sh
bash install_pool.sh cvn_testnet TAG CVN_POOL_ADDRESS
```

It does what the seed's script does, with these differences:

- The user is `cvnpool`, the data folder `/var/lib/cvn_pool/devnet_HEIGHT` (or `/var/lib/cvn_pool/cvn_testnet_rust`), the service `cvn-pool-NETWORK-rust`. The data folder is the pool's user's, with nothing for anyone else (`cvnpool:cvnpool`, 750). The folder above it, `/var/lib/cvn_pool`, is made root's (`root:root`, 755) where there is none, as the seed's is. Where it is there already it is left exactly as it is and the script says whose it is: until 15 December 2026 this script gave it to `cvnpool` with 750 at every run, a Go pool's folder included, so a server set up before then keeps `cvnpool:cvnpool` 750. To make such a server like a new one, when you choose to: `chown root:root /var/lib/cvn_pool; chmod 755 /var/lib/cvn_pool`. The port for miners is allowed too, where `ufw` is on: 28083 on the development network, 18083 on the CVN Testnet.
- It stops and disables the Go pool's paying timer (`cvn-pool-pay-NETWORK.timer`) and the Go pool (`cvn-pool-NETWORK`) if they are enabled or running, and says so.
- **It never restarts the pool under a paying run**, the Go pool's or this program's: such a run may be half-way through sending coins. It looks more than once. At the very beginning, where a paying run under way stops it with nothing changed. Again once the package is unpacked: there it stops both paying timers, so that no run can begin by itself, and looks once more for one that began in the moment between; a paying run found at either look stops the script with no service changed and the pool running as it did. And a last time just before the restart, where only a run started by hand could be found: then the service files it has written are put back and nothing is restarted. When the pool is up again, this program's timer is started again **only if it was enabled before** (`systemctl is-enabled` says exactly `enabled`: a timer that says `static`, one with no `[Install]` section, or `enabled-runtime` and the like, is not taken for one its owner enabled); so is it if the script stops on the way. **It is not started again where the paying service ran as root before the run** (its file had no `DynamicUser=yes`) **and now runs as a passing user**: that form has never run on the server, and one that systemd cannot set up would end every run by the timer with an error and pay nothing. The timer is left stopped (still enabled, so it starts again when the server next boots), and the script says in capitals to run the paying service once by hand and read its log first, with the commands to start the timer after that or to keep it off until then. A timer found running without being enabled is stopped, left stopped, and the script says so in capitals with the command to turn it on. Stopping a timer does not stop a paying run that has begun.
- **Where a Go pool is enabled or running, it asks first.** Before anything on the server is changed it says what stopping the Go pool leaves behind (what that pool still owes its miners, which is not carried over) and waits for the word `YES`, typed on the terminal. Anything else, or no terminal to ask on, stops the run with nothing changed. The answer is read from the terminal itself (`/dev/tty`), so the script can be pasted. For a run with no terminal, give the answer beforehand: `CVN_INSTALL_YES=1 bash install_pool.sh ...`. A server whose Go pool is already disabled and stopped is asked nothing.
- If the pool is not running eight seconds after it was started, and its service file said something else before the run, the files the run wrote over (the pool's service, the paying service, the timer) are put back from their dated copies and the pool is started from them, as for a seed. A Go pool that the run stopped is not started again by the script: it prints the command.
- It writes the paying service, `cvn-pool-pay-NETWORK-rust.service`, and its timer, `cvn-pool-pay-NETWORK-rust.timer`. **The timer is written and not enabled.** Wait until a block of the pool's own is a hundred deep. Then run the paying service once by hand and read its log:

  ```sh
  systemctl start cvn-pool-pay-devnet-rust; journalctl -u cvn-pool-pay-devnet-rust -n 30 --no-pager
  ```

  Only if that reads well, let it pay by itself (every five hours, or the number of hours given in `CVN_POOL_PAY_HOURS` when the script was run):

  ```sh
  systemctl enable --now cvn-pool-pay-devnet-rust.timer
  ```

  The script's last lines say which of three the timer is: on (enabled and running, and not left stopped by the run: only then do they say that payments go out by themselves), enabled and not running (with why, where the run left it stopped: the key for the paying command did not come, it could not be started again, or the paying service is in a form that has never run on the server; and the commands to run the service once by hand and start the timer), or not enabled.

- **The hours between payments are kept from one run to the next.** A run with `CVN_POOL_PAY_HOURS=N` (1 to 24) writes a timer of N hours. A run without it takes the hours from the timer that is on the server, and writes five only where there is no timer yet; it prints which it did. Until 15 December 2026 a run without the variable put every pool back to five. The hours are read only from a timer whose schedule is the one the script writes, line for line: `OnBootSec=15min` and `OnUnitActiveSec=Nh`, N a whole number from 1 to 24, and no other line of schedule. The lines of schedule are the six that tell a timer when to run, `OnActiveSec`, `OnBootSec`, `OnStartupSec`, `OnUnitActiveSec`, `OnUnitInactiveSec` and `OnCalendar`, and they are read only in the timer's `[Timer]` section (since the evening of 15 December 2026; before, any line that began with `On`, anywhere in the file, counted, an `OnFailure=` in `[Unit]` among them). **A timer with any other schedule is kept as it is** (since 15 December 2026; before, the run stopped): `OnCalendar=`, two lines of hours, more than 24 hours, hours in minutes, and the like were written or changed by hand. The script says so in capitals and shows the lines of its schedule, does not write the timer afresh and so keeps no copy of it, and goes on; the timer is stopped and started again around the restart as any timer is, and the last lines say that it pays on its own schedule. To have the script write it afresh, give `CVN_POOL_PAY_HOURS`. A timer file that is a link, or is there and is not a file, stops the run before anything is changed.
- The saved key and its password file are looked for where the Go installer keeps them, `/root/cvn_pool_keys/NETWORK` (`wallet_key.json` and `password`). This program reads the Go program's saved key, so one that is there is used as it is. If there is none, the script does not make one: it prints the two steps to save the key with this program's wallet, as the Go installer does. Until they are done the paying service does nothing.

**Before moving a Go pool:** this program does not read a Go pool's record. What the Go pool still owes its miners is not carried over. The script says so and asks for `YES` before it stops a Go pool, but it cannot see what is owed: see to that first. The Go pool's record stays in its own folder.

## What the services are held to

A seed and a pool listen to strangers. Each runs as a user of its own, may write in its data folder and nowhere else (`ProtectSystem=strict`, `ReadWritePaths`, `ProtectHome=true`, `PrivateTmp=true`), and can never become another user (`NoNewPrivileges=true`). Since 15 December 2026 the service files also say (the seed's memory limit was there before):

| Line | What it takes away | Why the node does not miss it |
|---|---|---|
| `MemoryMax=800M` (seed), `MemoryMax=2G` (pool) | memory beyond the limit: systemd stops the node and starts it again | see below |
| `CapabilityBoundingSet=` (empty) | every power of root | it runs as its own user on ports above 1024 |
| `RestrictAddressFamilies=AF_INET AF_INET6 AF_UNIX AF_NETLINK` | raw packets and every other kind of socket | it speaks IPv4 and IPv6; it finds the machine's address and its router through `AF_NETLINK` when it asks the router to open a port; the system's lookup of names may use `AF_UNIX` |
| `PrivateDevices=true` | every device but `/dev/null`, `/dev/urandom` and their like | it opens no other |
| `ProtectKernelTunables=true`, `ProtectKernelModules=true`, `ProtectKernelLogs=true` | changing the kernel's settings, loading modules, reading the kernel's log | it reads `/proc` and `/sys` and changes nothing there |
| `LockPersonality=true` | changing the kind of system it runs as | it never does |

The pool had no memory limit before. **2G is not a measurement.** What a pool uses has not been measured anywhere. A seed is held to 800M and stood at about 276 MB on Atlanta (`RESTART_CHECKLIST.md`); a pool is that node with miners' work to check and a record to keep, and it does not mine. 2G is two and a half times the seed's limit, chosen so that a pool at work is not stopped by it while a fault still ends somewhere. Read `systemctl show cvn-pool-NETWORK-rust -p MemoryCurrent` after some hours with miners on it, and set the figure nearer in the script if you run it on a small server.

Left out on purpose:

- `RestrictAddressFamilies=AF_INET AF_INET6` alone, as a review asked for. The program finds its own address and its router's with netlink (`cvn-net`, through the `netdev` crate), so without `AF_NETLINK` asking a router to open a port (UPnP, NAT-PMP, PCP) would stop working unless it is switched off with `CVN_DISABLE_UPNP`.
- `MemoryDenyWriteExecute=true`. The node checks proofs of work with code it writes as it runs; this line forbids exactly that.
- `SystemCallFilter`, `ProtectProc`, `ProcSubset`, `RestrictNamespaces` and the rest of systemd's list. Each would have to be tried against a running node first; the node reads `/proc/meminfo`, for one.

A systemd too old to know one of these lines writes a warning in its log and goes on; it does not refuse the service. If a node does not come up with the new file all the same, the script puts the earlier file back (see above).

### The paying service

The paying service holds the pool's key while it runs. Until 15 December 2026 its file held it to nothing at all, and until the evening of that day it ran as root. Since then, on a server whose systemd is version 247 or later, it runs as a **passing user** that systemd makes for each run and takes away after it (`DynamicUser=yes`), and systemd hands it the three files it reads (`LoadCredential=`):

| Line | What it does |
|---|---|
| `DynamicUser=yes` | the run is a user of its own, made for it alone, never root |
| `LoadCredential=wallet_key.json:/root/cvn_pool_keys/NETWORK/wallet_key.json`, `LoadCredential=password:/root/cvn_pool_keys/NETWORK/password`, `LoadCredential=pay_port.key:/var/lib/cvn_pool/.../pay_port.key` | systemd, which is root, reads the saved key, its password and the pool's key for its port where they lie, and hands the run copies that it alone may read, in a folder of their own that is gone when the run ends. The paying command finds that folder in `CREDENTIALS_DIRECTORY` and reads the three files there, with no `--password-file` or `--pay-key-file`. A password read from there is a run by the timer, as one read from `--password-file` is, and is held to the same checks (a file, at most 4,096 bytes), but for who may read it: see below the table. A flag still names another file in place of the one handed, and a file so named is its owner's alone, as before |
| `WorkingDirectory=/` | it starts in a folder it cannot write in, and needs no other |
| `ProtectSystem=strict`, `ProtectHome=true` | it may write nowhere on the server, and `/root` and `/home` are hidden from it |
| `CapabilityBoundingSet=` (empty) | none of root's powers |
| `PrivateTmp=true`, `PrivateDevices=true` | a `/tmp` of its own; no device but `/dev/null` and its like |
| `ProtectKernelTunables=true`, `ProtectKernelModules=true`, `ProtectKernelLogs=true` | it cannot change the kernel's settings, load a module or read the kernel's log |
| `NoNewPrivileges=true` | nothing it starts can gain a power it has not |
| `MemoryMax=1G` | it reads an answer of at most 32 MiB from the pool, unlocks one key and signs: a gigabyte cannot stop a paying run half-way, and a fault still ends |
| `TimeoutStartSec=30min` (since the evening of 15 December 2026, in the root form too) | a run that has not ended after half an hour is stopped. systemd sets no limit on a service that runs once unless told one, and a run that never ends would hold back every later run of the timer and every later run of the script (which stops while a paying service is at work). `pay_port.key` is read as root (by systemd in this form, by the command in the root form) in the pool's folder, where the pool's user may write: a pipe put in its place would have the reading wait for ever. A paying run talks to the pool's node on the same server; half an hour is far more than one needs |

The key and its password stay where the Go installer keeps them, `/root/cvn_pool_keys/NETWORK`, root's alone, and `pay_port.key` stays in the pool's folder, the pool user's alone: no file is moved, copied or given to another owner, and going back to the Go pool finds the key where it was. The two `ConditionPathExists=` lines are kept, so nothing is tried until the key and its password are saved. **The script stops before changing anything if `/root/cvn_pool_keys/NETWORK/password` is there and is a link, is not a file, is not root's, or may be read or written by anyone but root** (since the evening of 15 December 2026), as it does for `pay_port.key`: the paying command sees only the copy systemd hands it, never the permissions of the file it was made from, so a password file open to every user of the server would otherwise pass every run without a word. The cure it prints is `chmod 600` (or `chown root:root`). The paying command writes no file (read from its source: it reads the three files, the settings file and the anchor file if they are there, talks to the pool's port and prints), so a run that may write nowhere misses nothing.

**Who may read the files systemd hands it.** systemd gives the passing user its copies through an ACL where the folder allows one (it does on the `tmpfs` that newer versions make), and the permissions of a file with an ACL show the ACL's mask where its group's are written: such a file reads `0440` though nobody but the passing user may read it. So for the files it takes from that folder by default (`password` and `pay_port.key`) the paying command lets the group read, and nothing more, **only where the folder is one systemd made**: its path, with every link followed, is under `/run/credentials/`, and it gives nothing to other users. A file there that others may read, write or run, or that its group may write, is refused all the same, and the command says which. In any other folder, one named in `CREDENTIALS_DIRECTORY` by hand say, a file is its owner's alone, as before, and the command says the folder is not one systemd made. The folder is judged by its path with every link followed, and since the evening of 15 December 2026 the three files are read through that same path, not through the name `CREDENTIALS_DIRECTORY` gives: a name turned to another folder after the judging is not read through. What the command says still names the folder as given. A file named by `--password-file` or `--pay-key-file` is its owner's alone wherever it is. `wallet_key.json` is not looked at for who may read it, here or anywhere (it is locked with the password). Decided by Nikola on 15 December 2026.

**On a systemd older than 247**, which knows no `LoadCredential=`, the script writes the paying service as it was before, run as root, and says so in capitals: `WorkingDirectory=` and `ReadWritePaths=` the key's folder, `--password-file` and `--pay-key-file`, `ProtectHome=read-only` (the key is under `/root`), and no `CapabilityBoundingSet=` (without root's powers root reads only files that are root's own, and whose the key files are on a server set up by hand the script cannot know). The number is asked of the systemd that is running, which is the one that runs the paying service: `systemctl show --property=Version --value` (`252.22-1~deb12u1`), whose first figures are taken. The `systemctl` program on disk may be newer than the systemd running, after an upgrade not yet followed by a reboot; until the evening of 15 December 2026 the script asked it alone. Where the running systemd gives no number first, the number is read from the first line of `systemctl --version` (`systemd 252 (...)`), as before. It writes the root form where the number cannot be read either way. A trial run does not look, says what it would look at, and prints the new form.

The paying service has never run in either form, on any server. Run it once by hand after the first run of the new script and read its log before trusting the timer to it:

```sh
systemctl start cvn-pool-pay-devnet-rust; journalctl -u cvn-pool-pay-devnet-rust -n 30 --no-pager
```

A line in that log that ends `status=226/NAMESPACE` means systemd could not set the service's folders up as the file asks, and nothing was paid or signed. One that ends `status=243/CREDENTIALS` means systemd could not hand the run one of its three files, and the paying command never started: most often `pay_port.key` is not in the pool's folder (the pool makes it when it starts). There is no `ConditionPathExists=` for that file, so that a missing key is seen in the log rather than passed over in silence; but in this form the words are systemd's, not the command's. In the root form the command itself starts, signs nothing, and says that there is no such file.

**The key between the pool and its paying command.** The paying command reaches the pool's node on a port of the server itself (the port for miners plus one). Until 15 December 2026 it believed whatever answered there: with the pool stopped, any program on the server could take the port and answer with payments to addresses of its own, and a run by the timer signed them; and any user of the server could have the pool prepare payments or give them back. Now the pool's node makes a key the first time it starts, `pay_port.key` beside its record (in `/var/lib/cvn_pool/...`, the pool user's alone: the pool's service has `UMask=0077`), and keeps it. The paying service is handed it by systemd, or given it with `--pay-key-file` on a systemd older than 247. Every request carries a proof made with it, and the node answers no other; every answer carries the node's proof, and without it the command signs nothing and says that what answers on the port is not the pool's node. The script stops before changing anything if the file is there and is a link, is not a file, is not the pool user's, or may be read or written by anyone else. After the restart it waits up to 30 seconds for the key before it starts the paying timer again; if the key does not come, it says so and leaves the timer stopped. A key file that is lost is made anew at the pool's next start. No user is given the right to read it where it lies: systemd, as root, hands each paying run a copy (`LoadCredential=pay_port.key:...`, above), and on a systemd older than 247 the paying service reads it as root.

## A sum from somewhere else

The package and its list of sums are fetched from the same release on GitHub. Whoever could put another package there could put another list beside it, and the script would unpack the result and run it. So the list shows that the download was not damaged on the way, and nothing more. No release is signed with a key of the project's own, and the scripts hold no key.

Both scripts take the package's SHA-256 from you instead, in `CVN_PACKAGE_SHA256`: 64 digits and letters from `a` to `f`.

```sh
CVN_PACKAGE_SHA256=0123...cdef bash install_seed.sh devnet TAG 979721 HOST,HOST,...
```

With it, the package must have exactly that sum, or the script stops before anything is unpacked and with nothing changed. (The release's list is checked as well.) Without it the script goes on as before and says, in capitals, that no sum was given and what the list does and does not show. Every run prints the sum of the package it fetched.

The sum is only worth as much as the place you had it from. It must not be read from the list the script fetches. Places that are not that list:

- **The release's notes**, where they give the package's sum, read on a machine of your own. They are on GitHub too, so this guards against a file swapped under a release and not against someone who holds the project's account. The `RELEASE_NOTES.md` inside a package cannot give the sum of the package it is in.
- **A build of your own.** `python tools/build_release.py`, run on the sources at the tag, prints the sum of each program as a release's list gives it. That is the sum of the program `cvn_miner`, not of the package: the package also holds the fast miner and the guides, and the times they were packed. So, on a machine of your own, fetch the package, unpack it, and compare the program in it with your build; if they agree, the package's own sum is the figure to give:

  ```sh
  tar -xzf cvn_rust_linux_amd64.tar.gz
  sha256sum cvn_rust_linux_amd64/cvn_miner      # the line your build printed for cvn_miner
  sha256sum cvn_rust_linux_amd64.tar.gz         # give this one in CVN_PACKAGE_SHA256
  ```

  The program's sum says nothing of the other files in the package. Of those a seed or a pool uses only `explorer.html`, the page it shows.
- **GitHub's signed statement** that the file was built by this repository's workflow at the tag, checked on a machine of your own (`RELEASE_NOTES.md` names the command, `gh attestation verify FILE --repo kalashnikovski/cvn_rust`), and then `sha256sum` of that same file.

## What they leave alone

- The Go program's folder (`/opt/cvn_node`), its data folders, its pool's record and its service files. Its services are stopped and disabled, never removed. To go back: `systemctl disable --now cvn-seed-NETWORK-rust; systemctl enable --now cvn-seed-NETWORK` (for a pool, `cvn-pool-NETWORK` and `cvn-pool-pay-NETWORK.timer`).
- `/var/lib/cvn_pool` where it exists: its owner and permissions are not changed.
- Any data folder that exists. A chain file already in the new folder is kept, the scripts say so, and the node goes on from it. Another height's folder is never touched.
- A program already unpacked under `/opt/cvn_rust`. If it is the program of the package it is kept. If it is not, the script stops and changes nothing.
- A folder named the older way. Until 15 December 2026 the scripts named a release's folder after the end of its tag alone, `/opt/cvn_rust/rc16`, which `v5.0.0-rc16` and `v5.0.1-rc16` would have shared. Such a folder is not written to again and not removed, the script says that it is there, and the release before is found in it all the same: it is read from the service file, whatever its folder is called. Running the script again with a tag that is already in a folder of the older name unpacks that release a second time, under its whole name, and points the service there.
- The saved key and password in `/root/cvn_pool_keys`.
- A paying timer that its owner has enabled: a later run stops it while the pool is restarted and starts it again, and it stays enabled throughout. The one exception is the first run that writes the paying service as a passing user over one that ran as root: there the timer is left stopped until the service has been run once by hand (see above).

The one thing they delete is the folder they make for the download, `/opt/cvn_rust/TAG/.getting.XXXXXX`. A service file of the same name that said something else is kept beside the new one as `NAME.service.before-DATE-TIME-NUMBER`. So are the pool's paying service and its timer (`NAME.timer.before-...`), which until 15 December 2026 were written over with no copy kept. systemd reads none of these copies. They are never removed: clear old ones away yourself when you no longer want them.

Running a script again with the same words is safe. To move to a newer release, run it again with the new tag: the new program is unpacked beside the old one and the service is pointed at it.

## A trial run

To see every command a script would run and every file it would write, without doing any of it, on any machine with `bash` and without being root:

```sh
CVN_INSTALL_DRY_RUN=1 bash install_seed.sh devnet v5.0.0-rc16 979721 207.148.67.11,64.177.44.185
```

A trial run does not look at the server, but for the kind of processor, which names the package. Where the real run decides by what it finds (is there a Go seed, is the user there, is the page there, does the data folder hold a chain), the trial says what it would look at.

## Not tried

- **Neither script has been run on a server.** They were written on 12 December 2026 from `RESTART_CHECKLIST.md` and the Go program's installers, and run only as trial runs (`CVN_INSTALL_DRY_RUN=1`) on a Windows machine, under Git Bash. No command in them that changes a server has ever run.
- What the trial run showed: both scripts pass `bash -n`. The seed's service file for the development network at height 979721 with the six seeds was the checklist's, line for line, until 15 December 2026; it now has the folder of the whole tag in `ExecStart` and seven lines more, those of "What the services are held to". `shellcheck` was not on the machine and was not run.
- **No service has been started with the new lines.** That each of them leaves the node what it needs is reasoned from the program's source (what sockets it opens, what it reads, how it writes its code), not seen on a server. `MemoryMax=2G` for a pool is not a measurement.
- The download, the check of the sum, the unpacking, and what happens when the sum is wrong have not run at all: a trial run only prints them. The comparison with `CVN_PACKAGE_SHA256` was tried by itself on a made-up file (the right sum, the right sum in capitals, a wrong one, one too short, one with another letter in it), not on a package.
- Nothing has been tried on the CVN Testnet with this program. The folder names there (`cvn_testnet_rust`) are this page's choice, made to keep apart from the Go program's folders; the checklist covers the development network only.
- The pool's service file was made on Chicago with `sed` from the Go one. The script writes its own, which has not been compared with Chicago's.
- The paying service has never run, here or on Chicago, with or without the lines that now hold it in. On the development network the script gives it `CVN_DEVNET_ANCHOR_HEIGHT`, the same as the pool's, so that both reckon with the same network; the one written by hand on Chicago has no such line.
- Unpacking as root with `--no-same-owner --no-same-permissions`, and the refusal of a package whose folder is a link: on Windows `tar` took the two options, but a link could not be made there and permissions mean nothing, so neither was shown.
- Running a script a second time on a real server, and an `arm64` server.
- The pool's key for its paying command (15 December 2026): the look at `pay_port.key` before anything is changed (a link, not a file, not the pool user's, open to others) and the wait of up to 30 seconds for it after the restart have run only in trial runs, which print them. That `UMask=0077` leaves the node all it needs, and that the paying service, as root under its lines, can read the key in the pool's folder, is reasoned, not tried.
- Stopping the paying timers and looking for a paying run. Tried by itself with a made-up `systemctl` (a timer enabled and running, one never enabled, one running without being enabled, a paying service at work, a paying run that begins as the timer is stopped), not with a real systemd. Two things rest on reading and not on trial: that a paying service, which runs once and ends, shows as `activating` while it runs (the script counts `active`, `activating`, `deactivating` and `reloading` as at work), and what a timer does when it is started again. If systemd has forgotten when the timer last ran, starting it again more than fifteen minutes after the server started sets off a paying run at once, as `systemctl enable --now` does on any day; the paying command then finds a pool that has just started and, run by the timer, says it will try again.
- The question before a Go pool is stopped, and putting the earlier service files back after a start that failed. Each was tried by itself with a made-up `systemctl` and made-up files (a file standing in for the terminal that says `YES`, `yes`, `YES please`, or nothing; no terminal at all; `CVN_INSTALL_YES=1`; an earlier program that comes up again and one that does not). Neither has met a real terminal or a real systemd.
- Taking the hours from the timer on the server, keeping a timer written by hand, and keeping copies of the paying service and timer: each was tried by itself, cut from the script, on made-up files (timers of 2 and 24 hours as the script writes them are read and written afresh; 25 hours, minutes, `OnCalendar` alone, `OnCalendar` beside the hours, two lines of hours, `05h`, `OnActiveSec` alone and a timer with no line beginning with `On` are kept, with their lines shown and no copy made; `CVN_POOL_PAY_HOURS` writes afresh over an `OnCalendar` timer; a folder in the timer's place stops the run), not on a server. A link in the timer's place could not be made on the Windows machine, so that stop is read and not tried.
- The paying service as a passing user, handed its files by systemd (15 December 2026): none of it has run on a server. The service file was printed by trial runs; the choice between it and the root form was tried by itself, cut from the script, with a made-up `systemctl --version` (247, 252, 255 and the like give the new form; 246, 237, a line that is not systemd's, and nothing give the root form and say so), and since the evening of 15 December 2026 with a made-up `systemctl show --property=Version --value` beside it (`252.22-1~deb12u1`, `255.4-1ubuntu8.4`, `256.11-1.fc41` and `247` give the new form; `246.6-1` and `237` give the root form whatever `systemctl --version` says; nothing, an error, `v256-rc1`, `0252` and seven figures fall back on `systemctl --version`). That `DynamicUser=yes` and `LoadCredential=` behave as written, what `systemctl show --property=Version --value` prints on each distribution, and which version each of the project's servers has, are read from systemd's documentation and not tried. The program's side (reading the three files from `CREDENTIALS_DIRECTORY`, a flag in their place, a password file there open to others refused) is tested on made-up folders. That a handed file reads `0440` under an ACL, and that the command then takes it in a folder under `/run/credentials/`, is reasoned from systemd's source and not seen; the rule itself is tested on made-up paths and permissions, and the refusals through the command on Linux and macOS only (the test of them does not run on Windows, and was not run here). So is reading through the path judged: a test turns the name to another folder the moment the command has looked at it, and the command must still pay from the folder it judged; it too runs on Linux and macOS only and was written on Windows, where it was neither compiled nor run. Run the paying service once by hand, as above, and read its log before the timer is enabled.
- The seed script's early word on a Go seed and `CVN_KEEP_GO_SEED` (15 December 2026): tried by themselves, cut from the script, with a made-up `systemctl` (a Go seed enabled, running, both, neither; with and without `CVN_KEEP_GO_SEED=1`), and in trial runs; `CVN_KEEP_GO_SEED=yes` is refused. Not on a server. The second look (step 7) was tried the same way: a seed `activating`, `deactivating` or `reloading` counts as at work and `failed` or `inactive` does not; one on at both looks, or off at both, lets the run go on; one that came on or went off between them stops it with the reason said.
- The pool script's changes of the evening of 15 December 2026 (the fourth round of outside review, part R16): the paying timer left stopped where the paying service changes from the root form to the passing user, the last lines' three states of the timer, a timer counted as enabled only where `systemctl is-enabled` says exactly `enabled`, a kept timer's schedule read only from the six lines of schedule in `[Timer]`, `TimeoutStartSec=30min`, and the look at the password file. Each was tried by itself, cut from the script, with a made-up `systemctl` and `stat` and made-up files: a paying service file with and without `DynamicUser=yes`, and one put back in the root form by a run that backed out; a timer `enabled`, `static`, `enabled-runtime`, `alias`, `disabled` and `masked`, running or not, left stopped for each of the three reasons or not; timers with `OnFailure=` and `OnSuccess=` in `[Unit]`, `OnStartupSec`, `OnUnitInactiveSec` or `OnCalendar` beside the hours, `OnClockChange=` (which is not counted), a line of schedule in `[Install]`, lines set in with spaces and tabs, and a file with no `[Timer]` line; a password file root's at 600, 400 and 4600 (taken), at 640, 604 and 644, another user's, and a folder in its place (each refused). Both forms of the paying service were printed from the script and compared with those of the script before: the one line `TimeoutStartSec=30min` is all that differs. Not on a server. A link in place of the password file could not be made on the Windows machine, so that stop is read and not tried. That a passing-form unit fails with `243/CREDENTIALS` when `pay_port.key` is missing is read from systemd's documentation and not seen.
- The firewall step. Whether `ufw` is on is read from the first line of `ufw status` (`Status: active`), which was tried only on made-up answers. A server with another firewall, or with its host's firewall in front of it, is told which ports to open and nothing is done for it.
