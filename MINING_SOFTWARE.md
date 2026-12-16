# For authors of mining software

This page is for someone adding Covenant Standard (CVN) to a mining program or a pool. It says exactly how CVN's proof of work differs from standard RandomX, what a miner is sent and what it sends back, and gives values to test against.

Every value on this page is worked out again by the project's automatic tests on each change (`crates/cvn-core/tests/mining_software_page.rs` and `crates/cvn-randomx/tests/mining_software_page.rs`, translated from the Go program's tests of the same page). If the program and this page disagreed, those tests would fail.

**Status.** CVN has not launched. Its rules run today on a development network. Since 11 December 2026 that network is run by this program, the Rust writing of CVN, which took the place of the first program, written in Go (https://github.com/kalashnikovski/cvn_node, archived). On the development network, and on the CVN Testnet from its first block, a key's programs are made as published RandomX makes them; the Go program's engine differed from published RandomX for a few rare keys, and this program works out a block's proof that way only on a network that names no height for the change (`published_randomx_from`, [UPGRADES.md](UPGRADES.md)). A public test network, the CVN Testnet, comes next, and its coins will have no value. The proof of work is the same on every CVN network, so support written for one serves the others.

## 1. In short

- RandomX, with two settings changed. Nothing else in the algorithm differs.
- The key (the "seed hash") is 32 bytes and changes every 1,920 blocks, about once a day.
- What is hashed is 43 bytes. The nonce is 4 bytes at offset 39, where Monero's is.
- The node's work server speaks the stratum that XMRig speaks.
- A reference miner exists: XMRig 6.26.0 with the two settings changed, at https://github.com/kalashnikovski/cvn-xmrig.

## 2. The two settings

| Setting | Standard RandomX | CVN |
|---|---|---|
| `RANDOMX_ARGON_SALT` | `RandomX\x03` (8 bytes, hex `52616e646f6d5803`) | `RandomCVN\x01` (10 bytes, hex `52616e646f6d43564e01`) |
| `RANDOMX_DATASET_EXTRA_SIZE` | 33,554,368 | 33,424,704 |

The extra size is the standard one less 2,026 items of 64 bytes. The dataset therefore holds 34,076,693 items (2,180,908,352 bytes), where the standard one holds 34,078,719. It is smaller than the standard dataset and never larger, so memory reserved for standard RandomX is enough.

What each setting changes:

- The salt goes into the Argon2d step that fills the cache. Every cache block differs from the standard one, and so does every dataset item.
- The extra size sets how many items the dataset has, and the range from which each program's starting place in the dataset is drawn (`entropy[13] % (extra items + 1)`).

Everything else is RandomX as published, version 1:

| Setting | Value |
|---|---|
| `RANDOMX_ARGON_MEMORY` | 262,144 |
| `RANDOMX_ARGON_ITERATIONS` | 3 |
| `RANDOMX_ARGON_LANES` | 1 |
| `RANDOMX_CACHE_ACCESSES` | 8 |
| `RANDOMX_SUPERSCALAR_LATENCY` | 170 |
| `RANDOMX_DATASET_BASE_SIZE` | 2,147,483,648 |
| `RANDOMX_PROGRAM_SIZE` | 256 |
| `RANDOMX_PROGRAM_ITERATIONS` | 2,048 |
| `RANDOMX_PROGRAM_COUNT` | 8 |
| `RANDOMX_SCRATCHPAD_L3`, `L2`, `L1` | 2,097,152, 262,144, 16,384 |
| `RANDOMX_JUMP_BITS`, `RANDOMX_JUMP_OFFSET` | 8, 8 |
| Instruction frequencies | as published |

In the project's own engine the two settings are the whole of one function, `Settings::cvn` in `crates/cvn-randomx/src/lib.rs`.

## 3. The key

The RandomX key is the identifier of an earlier block of the same chain: 32 bytes.

For a block at height *h*, the key is the identifier of the block at height ⌊(h − 101) ÷ 1,920⌋ × 1,920. For every height up to 2,020 that is the first block of the chain, height 0. The key first changes at height 2,021, and then every 1,920 blocks.

A miner does not need this rule. Each job carries the key as `seed_hash`. The rule is here for a pool, or for anything else that checks blocks itself.

<!-- values: key heights -->
```text
height  1        key_block  0
height  101      key_block  0
height  2020     key_block  0
height  2021     key_block  1920
height  3940     key_block  1920
height  3941     key_block  3840
height  5861     key_block  5760
height  100000   key_block  99840
```

The height of each change is known in advance, and the block that becomes the key is by then more than 100 blocks old, about 75 minutes. A job names only the key in use. It does not announce the next one.

## 4. What is hashed

RandomX is given 43 bytes:

| Bytes | Content |
|---|---|
| 0 | `0x01` |
| 1 to 6 | zero |
| 7 to 38 | the block's identifier, worked out with its nonce set to zero (32 bytes) |
| 39 to 42 | the nonce, lowest byte first |

A job's `blob` is these 43 bytes with the nonce at zero. A miner changes bytes 39 to 42 and nothing else. There is no second nonce and no part of the blob that a miner or pool may fill in.

<!-- values: blobs -->
```text
identifier  0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef
nonce       0
blob        010000000000000123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef00000000

identifier  0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef
nonce       1
blob        010000000000000123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef01000000

identifier  0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef
nonce       16909060
blob        010000000000000123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef04030201

identifier  0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef
nonce       4294967295
blob        010000000000000123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdefffffffff
```

## 5. When a hash is good enough

Read the 32 bytes of the RandomX hash as one number, with the last byte the most significant. Call it the work value. A block is valid when

    work value ≤ (2^256 − 1) ÷ difficulty        (division rounded down)

That is the rule every node applies, on all 256 bits.

A job's `target` is the short form XMRig expects: 8 bytes, lowest first, holding (2^64 − 1) ÷ difficulty rounded down. A miner compares it with the last 8 bytes of the hash, read lowest first. A hash whose 8 bytes are below the target always passes the node's full rule. One whose 8 bytes equal the target may not.

<!-- values: targets -->
```text
difficulty  1
target      ffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffff
job_target  ffffffffffffffff

difficulty  100
target      028f5c28f5c28f5c28f5c28f5c28f5c28f5c28f5c28f5c28f5c28f5c28f5c28f
job_target  5c8fc2f5285c8f02

difficulty  5000
target      000d1b71758e219652bd3c36113404ea4a8c154c985f06f694467381d7dbf487
job_target  96218e75711b0d00

difficulty  2500000
target      000006b5fca6af2bd215e1e99483b02348da64650466970dce1edc6419850c43
job_target  2bafa6fcb5060000
```

## 6. The work server

A CVN node hands out work on its own port, in the JSON lines that XMRig sends and expects. One message to a line, each ending in a newline. A line from a miner may be at most 16 KB.

| Network | Port |
|---|---|
| CVN Testnet | 18083 |
| Development network | 28083 |
| Main network | not set yet |

A node that mines for itself listens on `127.0.0.1`, unless it is started with `--mining-listen ADDRESS`, for example `0.0.0.0` to serve other machines. A pool listens for miners elsewhere. The pool is part of the node; see [POOL_GUIDE.md](POOL_GUIDE.md).

A miner on another machine, at a pool or at a node that serves other machines, is held to limits. One internet address may hold 32 connections, and there may be 2,000 in all. An address that sends 100 answers without the work within ten minutes, over all its connections, is refused for ten minutes.

### Logging in

The `login` is the CVN address to pay. Anything after a `.` or a `+` in it is dropped, so a worker name may follow the address. Other fields are not read. A login that is not a CVN address is refused and the connection closed. One connection mines for one address.

A node that is still catching up with the network has no work to give. It answers a login with `the node is not ready to hand out work yet` and closes the connection. Wait a little and connect again.

```json
{"id":1,"jsonrpc":"2.0","method":"login","params":{"login":"CVN_ADDRESS","pass":"x","agent":"your-miner/1.0"}}
```

The answer carries the first job:

<!-- values: job -->
```json
{"id":1,"jsonrpc":"2.0","error":null,"result":{"id":"2","job":{"blob":"010000000000000123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef00000000","job_id":"1","target":"5c8fc2f5285c8f02","algo":"rx/0","height":1,"seed_hash":"f06f41b64ea81648531dd486e85dca97bf56df4b3463822e93e406c0ed5f8936"},"extensions":["algo"],"status":"OK"}}
```

| Field | Meaning |
|---|---|
| `blob` | the 43 bytes of section 4, nonce at zero, as hex |
| `job_id` | names the job in a submission |
| `target` | the 8-byte target of section 5. On a pool it is the miner's own share difficulty, not the network's |
| `algo` | see "The algorithm's name" below |
| `height` | the height of the block being mined |
| `seed_hash` | the RandomX key, 32 bytes as hex |

The job above is an example for testing and not one a real network would send: difficulty 100 is far below any network's.

### New work

The node sends a new job when the chain's newest block changes, and at least every 15 seconds so that the block's date stays current:

```json
{"jsonrpc":"2.0","method":"job","params":{"blob":"...","job_id":"3","target":"...","algo":"rx/0","height":2,"seed_hash":"..."}}
```

While the node is catching up with the network, or its newest block is dated ahead of its clock, it can build no work and sends none.

A miner may also ask with the method `getjob`. Asked more than once a second, the node answers with the job it sent last. The last eight jobs sent on a connection can still be answered, unless the chain has moved on.

### Handing in an answer

The `nonce` is 8 hex digits: the four bytes as they sit in the blob, lowest first. Nonce 51 is `33000000`. The node works the hash out again itself, so `result` is not read.

```json
{"id":2,"jsonrpc":"2.0","method":"submit","params":{"id":"2","job_id":"1","nonce":"33000000","result":"167d8e6267477edd82bd69c5e51750381639bda9e79f572638eb9f4760efdf00"}}
```

Accepted:

```json
{"id":2,"jsonrpc":"2.0","error":null,"result":{"status":"OK"}}
```

Refused:

```json
{"id":2,"jsonrpc":"2.0","error":{"code":-1,"message":"low difficulty share"},"result":null}
```

The messages a refusal can carry:

| Message | Meaning |
|---|---|
| `low difficulty share` | the hash does not meet the target. Thirty of these on one connection and it is closed |
| `unknown or expired job` | the job is not one of the last eight |
| `malformed nonce` | the nonce is not 8 hex digits |
| `stale job: ...` | the chain moved on, or the node is catching up with the network |
| `block rejected` | the block met the target and was still not valid |
| `log in with a CVN wallet address: ...` | the login is not a CVN address. The connection is closed |
| `the node is not ready to hand out work yet` | the node cannot build work yet. The connection is closed |
| `this connection is already logged in as ...` | a second login named another address. Connect again to mine for it |
| `log in first` | an answer came before a login. The connection is closed |
| `no work available` | `getjob` was asked while the node could build no work |
| `unknown method` | the method is not `login`, `submit`, `getjob` or `keepalived` |

A pool checks an answer in a different order, and has messages of its own:

| Message | Meaning |
|---|---|
| `stale job: the pool is waiting for the network` | the pool has fallen behind the network and takes no answers until it has caught up |
| `stale job: the pool's division has changed` | the job was made when the pool held nobody else's shares. Take the newest job |
| `duplicate share` | this nonce was already handed in for this job. It counts with `low difficulty share` toward the thirty |
| `malformed job` | the pool's own fault: the job could not be put together again |
| `the pool could not check this share` | the pool's own fault: it could not work out the hash |
| `the pool could not record this share` | the pool's own fault: the share was good and was not written down |

On a pool, an answer to work the chain has left behind is told `stale job: the chain has moved on` before its hash is checked, so it never counts against the miner. A node that mines for itself checks the hash first. And a pool answers `OK` to every share that meets the miner's own target, including one that would have been a block and was then refused.

### Staying connected

A connection that says nothing for ten minutes is closed. A slow miner should send `keepalived` now and then; the answer is `{"status":"KEEPALIVED"}`. A connection must log in within 30 seconds of opening.

### The algorithm's name

The node sends `"algo":"rx/0"` today. That is the name of Monero's settings, and CVN's hashes are not Monero's. The CVN edition of XMRig is built with CVN's settings and nothing else, so for it the name causes no confusion.

A program that mines several coins cannot go by this name. Choose CVN's settings by the coin or pool the user picked, not by `algo`. The name may be replaced by one of CVN's own. If it is, this page will say so.

## 7. Test values

All values are hex unless they are plain numbers.

### The engine

A key, an input, and the hash it must give with CVN's settings. The last line of each is what standard RandomX gives for the same key and input: these five are RandomX's own published tests, so an engine can be checked with the standard settings first and then with CVN's.

The keys are the text `test key 000` and `test key 001`. The first three inputs are the text `This is a test`, `Lorem ipsum dolor sit amet` and `sed do eiusmod tempor incididunt ut labore et dolore magna aliqua`.

<!-- values: engine -->
```text
key       74657374206b657920303030
input     5468697320697320612074657374
cvn       d2db24590cf1c6bcf9ae6f70a4ae604e4d05c5e875ef03548762156536396b6b
standard  639183aae1bf4c9a35884cb46b09cad9175f04efd7684e7262a0ac1c2f0b4e3f

key       74657374206b657920303030
input     4c6f72656d20697073756d20646f6c6f722073697420616d6574
cvn       5991812fdef620e334156c618a4acc305fab85b5aa0051649cdef9d108d9c1b9
standard  300a0adb47603dedb42228ccb2b211104f4da45af709cd7547cd049e9489c969

key       74657374206b657920303030
input     73656420646f20656975736d6f642074656d706f7220696e6369646964756e74207574206c61626f726520657420646f6c6f7265206d61676e6120616c69717561
cvn       c989087991f2b5237b3a8c501a9e1f696abbace7b73067414dbf5a6d044f281d
standard  c36d4ed4191e617309867ed66a443be4075014e2b061bcdaf9ce7b721d2b77a8

key       74657374206b657920303031
input     73656420646f20656975736d6f642074656d706f7220696e6369646964756e74207574206c61626f726520657420646f6c6f7265206d61676e6120616c69717561
cvn       73ac1e70b6cf0f67b28daf1453c6dd769fe6288661f828179f13724a788c5c0b
standard  e9ff4503201c0c2cca26d285c93ae883f9b1d30c9eb240b820756f2d5a7905fc

key       74657374206b657920303031
input     0b0b98bea7e805e0010a2126d287a2a0cc833d312cb786385a7c2f9de69d25537f584a9bc9977b00000000666fd8753bf61a8631f12984e3fd44f4014eca629276817b56f32e9b68bd82f416
cvn       05ae369a490f0879965eab449a6407af05fd7a504fbc4600008ce30a7777a659
standard  c56414121acda1713c2f2a819d8ae38aed7c80c35c2a769298d34f03833cd5f1
```

### Mining blobs

A 32-byte key, a 43-byte blob, the hash CVN's RandomX gives, and the work value: the same 32 bytes in the opposite order, which is the number section 5 compares.

<!-- values: proofs -->
```text
key   f06f41b64ea81648531dd486e85dca97bf56df4b3463822e93e406c0ed5f8936
blob  010000000000000123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef00000000
hash  6e90b1067bdb8a1c8dbf639a15cba8cf1a45c3b58cea586506417fe12e9ff7b3
work  b3f79f2ee17f41066558ea8cb5c3451acfa8cb159a63bf8d1c8adb7b06b1906e

key   f06f41b64ea81648531dd486e85dca97bf56df4b3463822e93e406c0ed5f8936
blob  010000000000000123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdefffffffff
hash  f5b01839efdf8e5683822b0f58e4a11583e27147cf929dd63247a22ada8a5fce
work  ce5f8ada2aa24732d69d92cf4771e28315a1e4580f2b8283568edfef3918b0f5

key   0ee487bf90a02da064c25a914bee20ddfe5f3584d9d6989e9b908496cb83f185
blob  010000000000000123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef00000000
hash  049366764a0a4e85195d98c933ec8eb3f6c917fca8fb313a8b31be3a195c22b9
work  b9225c193abe318b3a31fba8fc17c9f6b38eec33c9985d19854e0a4a76669304

key   0ee487bf90a02da064c25a914bee20ddfe5f3584d9d6989e9b908496cb83f185
blob  010000000000000123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef01000000
hash  c38c647db872ae7046849f5e3dbc0adb9825d23119b849937984cc9bba350d41
work  410d35ba9bcc84799349b81931d22598db0abc3d5e9f844670ae72b87d648cc3
```

### One job, start to finish

This is the job of section 6: the key and identifier above, at difficulty 100. Counting up from zero, nonce 51 is the first that meets the target. Nonce 0 does not.

<!-- values: worked -->
```text
key         f06f41b64ea81648531dd486e85dca97bf56df4b3463822e93e406c0ed5f8936
identifier  0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef
difficulty  100
nonce       51
submitted   33000000
blob        010000000000000123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef33000000
hash        167d8e6267477edd82bd69c5e51750381639bda9e79f572638eb9f4760efdf00
work        00dfef60479feb3826579fe7a9bd3916385017e5c569bd82dd7e4767628e7d16
target      028f5c28f5c28f5c28f5c28f5c28f5c28f5c28f5c28f5c28f5c28f5c28f5c28f
good        yes

key         f06f41b64ea81648531dd486e85dca97bf56df4b3463822e93e406c0ed5f8936
identifier  0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef
difficulty  100
nonce       0
submitted   00000000
blob        010000000000000123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef00000000
hash        6e90b1067bdb8a1c8dbf639a15cba8cf1a45c3b58cea586506417fe12e9ff7b3
work        b3f79f2ee17f41066558ea8cb5c3451acfa8cb159a63bf8d1c8adb7b06b1906e
target      028f5c28f5c28f5c28f5c28f5c28f5c28f5c28f5c28f5c28f5c28f5c28f5c28f
good        no
```

## 8. Speed and memory

The work for each hash is the same as in standard RandomX, and the dataset is 129,664 bytes smaller. A processor's speed on CVN should therefore match its speed on `rx/0`. The project has not measured the two side by side.

Mining at full speed needs about 2.3 GB of free memory, as for any RandomX coin. On one 16-core desktop processor with large pages on, the CVN edition of XMRig ran at about 17,900 hashes a second; [MINING_GUIDE.md](MINING_GUIDE.md) gives what this program's own miner makes.

## 9. Where to look

- The reference miner, with Windows and Linux builds: https://github.com/kalashnikovski/cvn-xmrig/releases
- The project's engine: [crates/cvn-randomx](crates/cvn-randomx), and its two settings in `Settings::cvn`, [crates/cvn-randomx/src/lib.rs](crates/cvn-randomx/src/lib.rs)
- The key, the blob and the check of a block's work: [crates/cvn-core/src/pow.rs](crates/cvn-core/src/pow.rs)
- The work server: [crates/cvn-node/src/work_server.rs](crates/cvn-node/src/work_server.rs)
- The rules in words: [WHITEPAPER.md](WHITEPAPER.md), section 9
- Mining at a pool, and running one: [MINING_GUIDE.md](MINING_GUIDE.md), section 1, and [POOL_GUIDE.md](POOL_GUIDE.md)
- Questions: the project's [Discord server](https://discord.gg/7YZwyjnAvF), or an issue at https://github.com/kalashnikovski/cvn_rust/issues

## Not checked

- The values on this page come from the project's own engine: first the Go program's, and since then this program's, which gives the same values (the tests named at the top). The CVN edition of XMRig is a different engine, and the blocks it finds are accepted by nodes that check them with the project's own: by Go nodes until 11 December 2026, and by Rust nodes since, on the development network's pool among others. The values on this page were not themselves run through XMRig.
- No mining program other than the two the project publishes has mined CVN.
- Speed against `rx/0` on the same machine was not measured.
