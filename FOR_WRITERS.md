# For people who write or make videos about CVN

This page is for anyone making a guide, an article or a video about Covenant Standard. It gives the facts in one place, plain steps to start mining, how to work out what a machine earns, and the mistakes that are easiest to make. Use any of it, in your own words or these.

Nobody has to ask before writing about the project, and the project asks to see nothing before you publish.

**Status. Please say this plainly in whatever you make.** CVN has not launched. Its rules run today on a development network. Since 11 December 2026 that network is run by the Rust writing of CVN (https://github.com/kalashnikovski/cvn_rust), a second program made to do what the first, written in Go, does, and which has taken its place; a node of the Go program cannot join it, and the Go program's repository is archived. A public test, the CVN Testnet, comes next: it starts from Bitcoin block 982,000, expected on 28 December 2026. Its coins will have no value and carry over to nothing. The main network starts later, from zero for everyone. Until then nobody can mine a CVN coin that is worth anything, and there is no price.

## 1. In one paragraph

Covenant Standard (CVN) is a coin with its own chain, written from scratch, that ordinary people can mine on ordinary computers. Nothing was set aside for anyone: the first block pays nobody, and every coin is paid by the rules to whoever mines a block. The start is tied to a Bitcoin block that does not exist yet when the start is announced, so nobody can begin early. It has no smart contracts, no staking, no treasury and no vote.

## 2. The facts

| | |
|---|---|
| Name | Covenant Standard |
| Ticker | CVN |
| Kind | A proof-of-work coin with a chain of its own. It is not a token and has no contract address on any other chain |
| Mined with | RandomX, on processors. Graphics cards do not help |
| A block | every 45 seconds: 1,920 a day |
| Reward | 50 CVN a block for the first seven years, then halved every seven years, seven periods in all |
| Supply | 486,727,500 CVN, exactly, and no more after about 49 years |
| Set aside for founders, investors or a foundation | nothing |
| Sold in advance | nothing |
| Fees | The sender chooses, and a fee of zero is allowed. A fifth of every block is kept for transfers that pay nothing |
| Smallest unit | 0.00000001 CVN. The smallest coin that can be sent or held is 0.0001 CVN |
| Unmoved coins | A coin not moved for seven years has a fifth set aside. Its owner has seven more years to take it back. After that it goes, slowly, to the miners. A coin too small to lose a fifth, under about 0.000125 CVN, has all of it set aside on the same terms |
| Programs | Windows and Linux. One program is the node, the miner and a wallet. On Windows a desktop wallet comes with it |
| Source code | Open, MIT licence, written in Rust: https://github.com/kalashnikovski/cvn_rust. The first program, written in Go, is kept as it stood at https://github.com/kalashnikovski/cvn_node |
| Site | https://covenantstandard.online |
| The project's accounts | [@CVNStandard on X](https://x.com/CVNStandard), its [Discord server](https://discord.gg/7YZwyjnAvF) and its [Telegram group](https://t.me/+l8vOa5OJzi43ZjRl). There are no others |

Every rule is in the [design paper](WHITEPAPER.md), stated plainly. What is built, what is tested and what is missing is in the [roadmap](ROADMAP.md).

## 3. How to start mining, in three steps

These are the steps on Windows for a public network. They will work as written once the CVN Testnet has started. Before that, a double-click waits for a network that has not begun.

1. **Download.** From https://github.com/kalashnikovski/cvn_rust/releases take a Windows package from the newest release. There are two: `cvn_rust_windows.zip` holds the fast miner, mines faster and can mine at a pool, and antivirus programs object to it, so its folder is excluded from Windows Defender before it is unpacked ([Installation_Guide.md](Installation_Guide.md) gives the steps); `cvn_rust_windows_no_fast_miner.zip` holds nothing an antivirus program objects to, and mines a little slower. Unpack it. Nothing is installed anywhere else on the computer.
2. **Start.** In the unpacked folder, double-click `LaunchMiner.bat`. The first time, it offers to create a wallet.
3. **Write down the 24 words and the private key.** The wallet shows 24 recovery words and the private key, 64 characters, once and saves them nowhere. Write both on paper, the words in order: they are the same key written two ways, and either one opens the wallet. Then press a key, and the machine is mining.

Things worth telling your audience:

- **The 24 words and the private key are the wallet**, one key written two ways. Whoever has either has the coins, and without them nobody does, the owner included. Nobody from the project will ever ask for them.
- **Windows may say "Windows protected your PC"** the first time, because the programs are not signed by a company. "More info", then "Run anyway".
- **Antivirus programs often flag mining software.** Download only from the project's page.
- **If the miner shows a mining address that is not yours, choose "Create a new wallet".** Otherwise everything mined is paid to someone else.
- **A home miner is private.** Nothing has to be opened on the router.
- **About 2.3 GB of free memory** is needed to mine at full speed.

Every step, for Windows and Linux, is in the [Installation Guide](Installation_Guide.md). Mining faster, and mining at a pool, are in the [Mining Guide](MINING_GUIDE.md).

## 4. How much a machine earns

In coins, not money. There is no price.

For the first seven years the network pays 96,000 CVN a day in all: 1,920 blocks of 50. A machine's share is its share of the network's mining speed:

    coins a day  =  your speed  ÷  the network's speed  ×  96,000

Both speeds are in hashes a second. The miner's dashboard shows yours. The network's speed is its difficulty divided by 45.

An example with a made-up network. A machine that does 10,000 hashes a second, on a network that does 1,000,000 in all, has a hundredth of the speed and earns about 960 CVN a day.

What to keep in mind when you say a figure:

- **It is an average.** A machine mining by itself is paid a whole block when it finds one and nothing in between. A small machine on a busy network can wait days. A pool evens that out and pays the same over time.
- **It falls as others join.** The same machine earns half as much when the network's speed doubles.
- **Measure, do not quote.** Speeds differ a great deal between machines and settings. The only processor the project has measured itself is one 16-core desktop (a Ryzen 9 7950X3D, 32 threads): about 15,400 hashes a second with the miner built into the program and about 18,000 with the faster one. The [Mining Guide](MINING_GUIDE.md) has its other figures for that machine. Show your own dashboard.
- **Coins on a test network have no value,** however many there are.

## 5. A three-minute script

Change it as you like. It says only what is true once the CVN Testnet runs.

> This is Covenant Standard, CVN. It is a coin you mine with an ordinary computer's processor. No graphics card is needed, and nobody was given coins before the start.
>
> Today I am mining on its test network. These test coins are worth nothing and never will be. This is for learning how it works before the real network starts.
>
> Step one. Go to the project's page on GitHub, open Releases, and download the Windows zip from the newest one. Unpack it anywhere.
>
> Step two. Open the folder and double-click LaunchMiner. It offers to make a wallet. Say yes.
>
> Step three. It now shows 24 words and a private key. This is the only time you will see them. Write both on paper, the words in order. Whoever has either has your coins. I am not showing mine, and you should never show yours.
>
> Press a key. It downloads the chain, and then it starts mining. This number is my speed. This is the network's height. When my machine finds a block, the whole block is paid to my address.
>
> One machine finds a block rarely. If you would rather be paid a little, often, you can mine at a pool. The mining guide says how.
>
> Everything I used is linked below: the download, the installation guide and the design paper. The real network has not started. When it does, it starts from zero for everyone, at a Bitcoin block nobody can know in advance.

## 6. Mistakes that are easy to make

- **"CVN is a token."** It is a coin with its own chain. A token called "CVN" or "Covenant" on Ethereum, Solana or anywhere else is not this project.
- **"You can mine it with XMRig."** Only with the CVN edition of XMRig, from https://github.com/kalashnikovski/cvn-xmrig. The standard one computes a different RandomX. The miner built into the program needs nothing else.
- **"Mine it with your graphics card."** It is mined on the processor.
- **"It has launched."** See the status at the top. Check the site on the day you publish.
- **A price, or what a machine earns in money.** There is no market and no price.
- **The address `covenantstandard.com`.** It belongs to someone else. The project's addresses all end in `covenantstandard.online`.
- **"The team."** The project has one maintainer. It says so itself.

## 7. Name and logo

Write the name as "Covenant Standard" and the ticker as "CVN". The logo in use today is at https://covenantstandard.online/logo.png and may be replaced by another. You may use it to show what you are writing about.

## 8. What the project cannot do for you

No coin was set aside for anyone, so there are none to give to writers, and nobody from the project will offer you coins for coverage. The project makes no promise about price or listings.

## 9. Where to check a fact

- Every rule: [WHITEPAPER.md](WHITEPAPER.md)
- What is built and what is missing: [ROADMAP.md](ROADMAP.md)
- How anyone can check that the start is fair: [FAIR_LAUNCH.md](FAIR_LAUNCH.md)
- Mining: [MINING_GUIDE.md](MINING_GUIDE.md)
- Who runs the seed nodes, and what they can and cannot do: [SEED_HOSTS.md](SEED_HOSTS.md)
- How a change to the rules would be announced: [UPGRADES.md](UPGRADES.md)
- The questions a sceptic would ask, and who is behind the project: [HARD_QUESTIONS.md](HARD_QUESTIONS.md)
- A question none of these answers: the project's [Discord server](https://discord.gg/7YZwyjnAvF)
