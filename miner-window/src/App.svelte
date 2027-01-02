<script>
	// The miner's window: an address, where to mine and with which miner,
	// a button, how the mining goes, and what the miner says. Everything shown comes from the program
	// (`calls.js`), which reads it from the miner; nothing is worked out
	// here but how a figure is written.
	import { onMount } from 'svelte';
	import { WindowSettings, StartMiner, StopMiner, MinerNow, CheckPoolPort } from './calls.js';

	let settings = $state(null);
	let address = $state('');
	let threads = $state(0);
	// 'alone', 'node' (through a trusted public node), 'pool' (at a pool),
	// or 'run_pool' (run a pool on this machine).
	let where = $state('alone');
	let pool = $state('');
	let trustedNode = $state('');
	let poolFeePercent = $state(0);
	let miner = $state('');
	let fastMinerPath = $state('');
	// Pool operator tools: port reachability check and server install command.
	let checkHost = $state('');
	let checkBusy = $state(false);
	let checkResult = $state(null);
	let serverTag = $state('v5.0.0-rc26');
	let serverPayHours = $state(5);
	let copiedCmd = $state(false);
	// A node elsewhere that is trusted, followed for the network's figures.
	let follow = $state('');
	let seedPick = $state('');
	const TESTNET_SEEDS = [
		['Singapore', 'singapore.covenantstandard.online'],
		['Atlanta', 'atlanta.covenantstandard.online'],
		['Los Angeles', 'losangeles.covenantstandard.online'],
		['Toronto', 'toronto.covenantstandard.online'],
		['Amsterdam', 'amsterdam.covenantstandard.online'],
		['Mumbai', 'mumbai.covenantstandard.online'],
	];
	function pickSeed() {
		if (seedPick) {
			follow = seedPick;
			seedPick = '';
		}
	}
	let now = $state(null);
	let lines = $state([]);
	let refusal = $state('');
	let busy = $state(false);
	let copied = $state(false);
	let next = 0;
	let logBox;

	const KEPT = 400;

	// Whole numbers with thin gaps, as the site writes them.
	function count(number) {
		return typeof number === 'number' ? number.toLocaleString('en-US') : '—';
	}

	function speed(hashes) {
		if (typeof hashes !== 'number') return '—';
		if (hashes >= 1e6) return `${(hashes / 1e6).toFixed(2)} MH/s`;
		if (hashes >= 1e4) return `${(hashes / 1e3).toFixed(2)} kH/s`;
		return `${Math.round(hashes)} H/s`;
	}

	// One sentence for where things stand, and whether it is good news.
	let standing = $derived.by(() => {
		if (!now) return { words: 'Asking…', kind: 'quiet' };
		if (now.running && now.running_pool) {
			return {
				words: now.pool_fee_percent > 0
					? `Running a pool (${now.pool_fee_percent}% fee)`
					: 'Running a pool (0% fee)',
				kind: 'good',
			};
		}
		if (now.running && now.pool) return { words: `Mining at the pool ${now.pool}`, kind: 'good' };
		if (now.running && now.trusted_node) return { words: `Mining through the trusted node ${now.trusted_node}`, kind: 'good' };
		if (!now.node && now.running) return { words: 'Starting: the miner is not answering yet', kind: 'wait' };
		if (!now.node) return { words: 'Not running', kind: 'quiet' };
		const whose = now.running ? '' : ' (started outside this window)';
		if (!now.tells_speed) return { words: `Running${whose}`, kind: 'good' };
		if (now.mining) return { words: `Mining${whose}`, kind: 'good' };
		return { words: `${now.state || 'Waiting'}${whose}`, kind: 'wait' };
	});
	// A miner this window did not start can be watched and not stopped here.
	// What a followed node said, where it answered for this network.
	let told = $derived(now && now.followed && now.followed.answered && !now.followed.problem ? now.followed : null);
	// The network's figures: this machine's own node's first, and with no
	// node here the followed node's, said to be its word.
	let net = $derived.by(() => {
		if (now && now.node) return { from: '', height: now.height, difficulty: now.difficulty, speed: now.network_speed };
		if (told) return { from: `As ${told.of} says`, height: told.height, difficulty: told.difficulty, speed: told.network_speed };
		return null;
	});
	let balance = $derived.by(() => {
		if (now && now.node) {
			return now.balance !== null && now.balance !== undefined ? { amount: now.balance, from: "As this machine's node counts it" } : null;
		}
		if (told && told.balance !== null && told.balance !== undefined && told.balance_of === address.trim()) {
			return { amount: told.balance, from: `As ${told.of} says` };
		}
		return null;
	});
	let outside = $derived(Boolean(now && now.node && !now.running));
	// While a miner runs, of this window or not, nothing is chosen anew.
	let fixed = $derived(Boolean(now && (now.running || now.node)));
	let atPool = $derived(where === 'pool');
	let atNode = $derived(where === 'node');
	let runPool = $derived(where === 'run_pool');
	let remote = $derived(atPool || atNode);
	// Only the fast miner mines at a pool or through a trusted node.
	let minerAsked = $derived(remote && miner === 'builtin' ? '' : miner);
	let serverCommand = $derived.by(() => {
		const netName = settings ? settings.network : 'cvn_testnet';
		const tag = serverTag.trim() || 'v5.0.0-rc26';
		const addr = address.trim() || 'CVN_YOUR_POOL_ADDRESS';
		const hours = Math.min(24, Math.max(1, Number(serverPayHours) || 5));
		const envPrefix = hours !== 5 ? `CVN_POOL_PAY_HOURS=${hours} ` : '';
		const base = `${envPrefix}bash install_pool.sh ${netName} ${tag} ${addr}`;
		return netName === 'devnet' ? `${base} BITCOIN_HEIGHT SEED1,SEED2` : base;
	});
	let canStart = $derived(Boolean(settings && !settings.problem && now && !now.running && !now.node && !busy));

	async function ask() {
		try {
			const answer = JSON.parse(await MinerNow(address, follow, next));
			if (answer.lines.length > 0) {
				const stick = logBox && logBox.scrollHeight - logBox.scrollTop - logBox.clientHeight < 40;
				lines = [...lines, ...answer.lines].slice(-KEPT);
				if (stick) queueMicrotask(() => { if (logBox) logBox.scrollTop = logBox.scrollHeight; });
			}
			next = answer.next;
			now = answer;
		} catch {
			// An asking that came while the last was going: the figures stay.
		}
	}

	async function start() {
		refusal = '';
		busy = true;
		try {
			await StartMiner(
				address,
				Number(threads),
				atPool ? pool : '',
				atNode ? trustedNode : '',
				runPool,
				runPool ? Math.min(100, Math.max(0, Math.round(Number(poolFeePercent) || 0))) : 0,
				minerAsked,
				fastMinerPath,
			);
		} catch (why) {
			refusal = String(why);
		}
		busy = false;
		ask();
	}

	async function stop() {
		refusal = '';
		busy = true;
		try {
			await StopMiner();
		} catch (why) {
			refusal = String(why);
		}
		busy = false;
		ask();
	}

	async function copyLines() {
		try {
			await navigator.clipboard.writeText(lines.join('\n'));
			copied = true;
			setTimeout(() => { copied = false; }, 1500);
		} catch {
			copied = false;
		}
	}

	async function testPort() {
		checkResult = null;
		checkBusy = true;
		try {
			const msg = await CheckPoolPort(checkHost);
			checkResult = { ok: true, text: msg };
		} catch (why) {
			checkResult = { ok: false, text: String(why) };
		}
		checkBusy = false;
	}

	async function copyServerCommand() {
		try {
			await navigator.clipboard.writeText(serverCommand);
			copiedCmd = true;
			setTimeout(() => { copiedCmd = false; }, 1500);
		} catch {
			copiedCmd = false;
		}
	}

	onMount(() => {
		let again;
		let gone = false;
		WindowSettings().then((text) => {
			if (gone) return;
			settings = JSON.parse(text);
			address = settings.address;
			threads = settings.threads;
			pool = settings.pool;
			trustedNode = settings.trusted_node;
			poolFeePercent = settings.pool_fee_percent ?? 0;
			where = settings.run_pool ? 'run_pool' : settings.pool ? 'pool' : settings.trusted_node ? 'node' : 'alone';
			miner = settings.miner;
			fastMinerPath = settings.fast_miner_path;
			follow = settings.follow;
			ask();
			again = setInterval(ask, 1500);
		});
		return () => {
			gone = true;
			clearInterval(again);
		};
	});
</script>

<main>
	<header>
		<div>
			<h1>Covenant Standard <span>(CVN)</span> Miner</h1>
			<p class="quiet">{runPool
				? 'Running a pool: this machine accepts miners, counts their work, and pays them straight in each block.'
				: atPool
					? 'Mining at a pool: this machine works for the pool and is paid its part of every block the pool finds.'
					: atNode
						? 'Mining through a trusted node: this machine keeps no chain and every block it finds pays your address directly.'
						: 'Mining alone: this machine runs its own node and keeps every block it finds.'}</p>
		</div>
		{#if settings}<span class="pill">{settings.network}</span>{/if}
	</header>

	{#if settings && settings.problem}
		<p class="notice bad">{settings.problem}</p>
	{:else if settings && !settings.miner_found}
		<p class="notice bad">{settings.miner_name} was not found beside this program. Keep the two in one folder, as the release package holds them.</p>
	{/if}

	<section class="card">
		<label for="address">{runPool ? "The pool's CVN address" : 'The CVN address to mine to'}</label>
		<input id="address" type="text" spellcheck="false" autocomplete="off" placeholder="CVN_…"
			bind:value={address} disabled={fixed} />
		<p class="quiet">{runPool
			? 'Small miner parts that do not fit in a block, plus any pool fee, go to this address. Payouts from it are run separately with --pool-pay.'
			: atPool
				? 'The pool sends what it owes this machine to this address.'
				: 'Every block this machine finds pays this address.'} Use one whose private key you have written down: the wallet makes one. This window never asks for a key.</p>

		<fieldset disabled={fixed}>
			<legend>Where to mine</legend>
			<label class="choice"><input type="radio" name="where" value="alone" bind:group={where} /> Alone</label>
			<label class="choice"><input type="radio" name="where" value="node" bind:group={where} /> Through a trusted node</label>
			<label class="choice"><input type="radio" name="where" value="pool" bind:group={where} /> At a pool</label>
			<label class="choice"><input type="radio" name="where" value="run_pool" bind:group={where} /> Run a pool</label>
		</fieldset>
		{#if runPool}
			<div class="row">
				<label for="pool-fee">Pool fee (%)</label>
				<input id="pool-fee" type="number" min="0" max="100" step="1" style="width: 96px"
					bind:value={poolFeePercent} disabled={fixed} />
				<span class="quiet">Default 0%. Published on /pool.json and shown once when a miner joins.</span>
			</div>
		{/if}
		{#if atNode}
			<label for="trusted-node" class="spaced">The trusted node's address</label>
			<input id="trusted-node" type="text" spellcheck="false" autocomplete="off" placeholder="node.example"
				bind:value={trustedNode} disabled={fixed} />
			<p class="quiet">The name or the number of a public node you trust, with or without a port. This machine runs no node and keeps no copy of the chain; every block you find pays your address directly.</p>
		{/if}
		{#if atPool}
			<label for="pool" class="spaced">The pool's address</label>
			<input id="pool" type="text" spellcheck="false" autocomplete="off" placeholder="pool.example"
				bind:value={pool} disabled={fixed} />
			<p class="quiet">The name or the number of the pool's machine, as the pool gives it. At a pool this machine runs no node and keeps no copy of the chain.</p>
		{/if}

		{#if !runPool}
			<div class="row">
				<label for="miner">Miner</label>
				<select id="miner" bind:value={miner} disabled={fixed}>
					<option value="">{remote ? 'Fast (the CVN edition of XMRig)' : 'As the miner chooses'}</option>
					{#if !remote}
						<option value="builtin">Built-in</option>
						<option value="xmrig">Fast (the CVN edition of XMRig)</option>
					{/if}
				</select>
				{#if settings}
					<span class="quiet">{settings.fast_miner_found
						? 'The fast miner was found in the folder xmrig-cvn.'
						: 'No fast miner was found in a folder xmrig-cvn beside the miner.'}</span>
				{/if}
			</div>
			{#if remote || miner !== 'builtin'}
				<label for="fast" class="spaced">The fast miner's file, if it is somewhere else</label>
				<input id="fast" type="text" spellcheck="false" autocomplete="off"
					placeholder="Empty: looked for in the folder xmrig-cvn"
					bind:value={fastMinerPath} disabled={fixed} />
			{/if}
		{/if}

		<div class="row">
			{#if !runPool}
				<label for="threads">Threads</label>
				<select id="threads" bind:value={threads} disabled={fixed}>
					<option value={0}>As the miner chooses</option>
					{#if settings}
						{#each Array(settings.cores) as _, index}
							<option value={index + 1}>{index + 1}</option>
						{/each}
					{/if}
				</select>
			{/if}
			<span class="grow"></span>
			{#if now && now.running}
				<button class="stop" onclick={stop} disabled={busy}>{busy ? 'Stopping…' : now.running_pool ? 'Stop pool' : 'Stop mining'}</button>
			{:else}
				<button class="start" onclick={start} disabled={!canStart}>{busy ? 'Starting…' : runPool ? 'Start pool' : 'Start mining'}</button>
			{/if}
		</div>
		{#if refusal}<p class="notice bad" role="alert">{refusal}</p>{/if}
		{#if outside}
			<p class="notice">A miner is running on this machine that this window did not start. Its figures are shown below. Stop it where it was started to start one here.</p>
		{/if}
	</section>

	{#if runPool}
		<section class="card">
			<h2>Pool operator tools</h2>
			<label for="check-host" class="spaced">Check that port {settings ? settings.work_port : 18083} can be reached from outside</label>
			<div class="row" style="margin-top: 0">
				<input id="check-host" type="text" spellcheck="false" autocomplete="off"
					placeholder="Your public IP or domain name" bind:value={checkHost} />
				<button class="plain" onclick={testPort} disabled={checkBusy || !checkHost.trim()}>
					{checkBusy ? 'Checking…' : `Test port ${settings ? settings.work_port : 18083}`}
				</button>
			</div>
			{#if checkResult}
				<p class={checkResult.ok ? 'notice' : 'notice bad'}>{checkResult.text}</p>
			{/if}

			<label for="server-tag" class="spaced">Install command for a Linux server (this app never logs in to servers)</label>
			<div class="row" style="margin-top: 0">
				<input id="server-tag" type="text" spellcheck="false" autocomplete="off"
					placeholder="Release tag (e.g. v5.0.0-rc26)" bind:value={serverTag} />
				<label for="pay-hours" style="white-space: nowrap">Pay every (h)</label>
				<input id="pay-hours" type="number" min="1" max="24" step="1" style="width: 78px"
					bind:value={serverPayHours} />
				<button class="plain" onclick={copyServerCommand}>{copiedCmd ? 'Copied' : 'Copy'}</button>
			</div>
			<pre style="height: auto; min-height: 44px; margin-top: 10px">{serverCommand}</pre>
			{#if poolFeePercent > 0}
				<p class="quiet">Add <code>--pool-fee {poolFeePercent}</code> to the server's pool service if you want it to keep {poolFeePercent}% of each block.</p>
			{/if}
		</section>
	{/if}

	<section class="card">
		<label for="follow">A node to follow, if you trust one</label>
		<div class="row" style="margin-top: 0">
			<input id="follow" type="text" spellcheck="false" autocomplete="off" placeholder="Empty: no node elsewhere is asked"
				bind:value={follow} />
			{#if settings && settings.network === 'cvn_testnet'}
				<select aria-label="Pick a CVN seed" bind:value={seedPick} onchange={pickSeed}>
					<option value="">Pick a CVN seed…</option>
					{#each TESTNET_SEEDS as [label, host]}
						<option value={host}>{label}</option>
					{/each}
				</select>
			{/if}
		</div>
		<p class="quiet">The name of a public node's machine. While no node runs on this machine, the height, the difficulty, the network's speed and your balance are shown as that node says them: its word, not this machine's own checking. It is asked four times a minute, and it sees which address you ask about.</p>
		{#if now && now.followed && now.followed.problem}
			<p class="notice bad" role="alert">{now.followed.problem}</p>
		{:else if now && now.followed && now.followed.answered === false}
			<p class="notice bad">{now.followed.of} did not answer as a node does.</p>
		{:else if told && now.node}
			<p class="notice">A node runs on this machine, so its own figures are shown and not those of {told.of}.</p>
		{/if}
	</section>

	<section class="tiles" aria-live="polite">
		<div class="tile wide">
			<small>State</small>
			<strong class={standing.kind}>{standing.words}</strong>
			{#if now && now.node && now.mining_to}<span class="quiet mono">to {now.mining_to}</span>{/if}
		</div>
		<div class="tile">
			<small>This machine's speed</small>
			<strong>{now && now.tells_speed && now.speed !== null && now.speed !== undefined ? speed(now.speed) : '—'}</strong>
			{#if now && now.node && !now.tells_speed}<span class="quiet">Not told by this release of the miner</span>{/if}
		</div>
		<div class="tile">
			<small>Balance</small>
			<strong>{balance ? `${balance.amount} CVN` : '—'}</strong>
			<span class="quiet">{now && now.running && now.pool && !balance
				? 'The pool keeps the account: the lines below say what it owes'
				: now && now.running && now.trusted_node && !balance
					? 'Name a node to follow above to see this address\'s balance'
					: balance ? balance.from : "As this machine's node counts it"}</span>
		</div>
		<div class="tile">
			<small>Block height</small>
			<strong>{net ? count(net.height) : '—'}</strong>
			{#if net && net.from}<span class="quiet">{net.from}</span>{/if}
		</div>
		<div class="tile">
			<small>Network difficulty</small>
			<strong>{net ? count(net.difficulty) : '—'}</strong>
			{#if net && net.from}<span class="quiet">{net.from}</span>{/if}
		</div>
		<div class="tile">
			<small>Network speed</small>
			<strong>{net ? speed(net.speed) : '—'}</strong>
			{#if net && net.from}<span class="quiet">{net.from}</span>{/if}
		</div>
	</section>

	<section class="card log">
		<div class="row">
			<h2>What the miner says</h2>
			<span class="grow"></span>
			<button class="plain" onclick={copyLines} disabled={lines.length === 0}>{copied ? 'Copied' : 'Copy'}</button>
		</div>
		<pre bind:this={logBox}>{lines.length > 0 ? lines.join('\n') : 'Nothing yet. The lines of a miner started here appear as it says them.'}</pre>
	</section>
</main>

<style>
	:global(body) {
		margin: 0;
		background: #050718;
		color: #ece9f5;
		font-family: 'Segoe UI', system-ui, -apple-system, sans-serif;
		font-size: 15px;
		line-height: 1.5;
	}
	main { max-width: 920px; margin: 0 auto; padding: 22px 24px 28px; display: flex; flex-direction: column; gap: 16px; }
	header { display: flex; align-items: flex-start; justify-content: space-between; gap: 16px; }
	h1 { margin: 0; font-size: 1.45rem; font-weight: 650; letter-spacing: 0.01em; }
	h1 span { color: #b481ff; }
	h2 { margin: 0; font-size: 1rem; font-weight: 600; }
	p { margin: 6px 0 0; }
	.quiet { color: #9a93ad; font-size: 0.86rem; }
	.mono { font-family: Consolas, 'Cascadia Mono', monospace; word-break: break-all; }
	.pill { border: 1px solid rgba(180, 129, 255, 0.45); color: #c9a4ff; border-radius: 999px; padding: 3px 12px; font-size: 0.8rem; white-space: nowrap; }
	.card { background: #0d1030; border: 1px solid #23274f; border-radius: 12px; padding: 16px 18px; }
	label { display: block; font-size: 0.86rem; color: #c3bdd6; margin-bottom: 6px; }
	input, select {
		background: #070a22; color: #ece9f5; border: 1px solid #2f3566; border-radius: 8px;
		padding: 10px 12px; font-size: 0.95rem; font-family: Consolas, 'Cascadia Mono', monospace;
	}
	input { width: 100%; box-sizing: border-box; }
	input:focus-visible, select:focus-visible, button:focus-visible { outline: 2px solid #b481ff; outline-offset: 2px; }
	input:disabled, select:disabled { opacity: 0.6; }
	.row { display: flex; align-items: center; gap: 12px; margin-top: 14px; }
	.row label { margin: 0; }
	fieldset { border: 0; padding: 0; margin: 14px 0 0; display: flex; align-items: center; gap: 18px; }
	legend { float: left; padding: 0; margin-right: 6px; font-size: 0.86rem; color: #c3bdd6; }
	.choice { display: inline-flex; align-items: center; gap: 6px; margin: 0; color: #ece9f5; font-size: 0.95rem; cursor: pointer; }
	.choice input { width: auto; accent-color: #8c35fc; }
	.spaced { margin-top: 14px; }
	.log .row { margin-top: 0; }
	.grow { flex: 1; }
	button { border: 0; border-radius: 8px; padding: 10px 22px; font-size: 0.95rem; font-weight: 600; cursor: pointer; color: #fff; }
	button:disabled { opacity: 0.45; cursor: default; }
	.start { background: #8c35fc; }
	.stop { background: #b33a4f; }
	.plain { background: transparent; border: 1px solid #2f3566; color: #c3bdd6; padding: 6px 14px; font-weight: 500; }
	.notice { border: 1px solid rgba(180, 129, 255, 0.35); background: rgba(140, 53, 252, 0.08); border-radius: 8px; padding: 10px 12px; margin: 12px 0 0; font-size: 0.9rem; }
	main > .notice { margin: 0; }
	.notice.bad { border-color: rgba(255, 120, 140, 0.5); background: rgba(179, 58, 79, 0.14); }
	.tiles { display: grid; grid-template-columns: repeat(3, 1fr); gap: 12px; }
	.tile { background: #0d1030; border: 1px solid #23274f; border-radius: 12px; padding: 14px 16px; display: flex; flex-direction: column; gap: 2px; min-width: 0; }
	.tile.wide { grid-column: 1 / -1; }
	.tile small { color: #9a93ad; font-size: 0.74rem; text-transform: uppercase; letter-spacing: 0.08em; }
	.tile strong { font-size: 1.3rem; font-weight: 650; font-variant-numeric: tabular-nums; overflow-wrap: anywhere; }
	.good { color: #7ce0b3; }
	.wait { color: #f0c36d; }
	pre {
		margin: 12px 0 0; height: 220px; overflow: auto; background: #070a22; border: 1px solid #23274f; border-radius: 8px;
		padding: 10px 12px; font-family: Consolas, 'Cascadia Mono', monospace; font-size: 0.82rem; line-height: 1.45;
		white-space: pre-wrap; word-break: break-word; color: #cfc9e2;
	}
	@media (max-width: 720px) { .tiles { grid-template-columns: repeat(2, 1fr); } }
</style>
