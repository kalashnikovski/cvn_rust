<script>
	import { onMount } from 'svelte';
	import { GetLocalNodeTelemetry, FetchWalletBalanceQuery, BroadcastLocalTransactionSubmit, CombineCoinsSubmit, RenewCoinsSubmit, SendWithGiftSubmit, GiftPreview } from './calls.js';

	let localHeight = $state(0);
	let globalTip = $state(0); 
	let blockHash = $state("Waiting for a node...");
	let activeWallet = $state("SECURE_IDENTITY_PROFILE_UNTETHERED");
	let walletBalance = $state(0.00);

	let txRecipient = $state("");
	let txAmount = $state("");
	let txFee = $state("0");
	// Giving: an address and an amount (or a share such as 10%) the sender
	// may fill in to give something in the same transfer. Both are empty
	// unless the sender types them, and both are cleared after sending.
	let txGiftTo = $state("");
	let txGiftAmount = $state("");
	let txPrivateKey = $state("");
	let txStatusMessage = $state("");
	// Combining and renewing send coins back to their own wallet. They are
	// sent with no fee unless this is ticked: a fifth of every block is kept
	// for transfers that pay none.
	let payFeeOnOwnCoins = $state(false);

	let syncPercentage = $derived(
		globalTip > 0 ? Math.min(100, Math.floor((localHeight / globalTip) * 100)) : 0
	);
	let isSynced = $derived(globalTip > 0 && localHeight >= globalTip);

	async function updateNodeTelemetry() {
		try {
			const telemetryDataString = await GetLocalNodeTelemetry();
			if (telemetryDataString) {
				const nodeData = JSON.parse(telemetryDataString);
				
				localHeight = nodeData.current_height;
				blockHash = nodeData.block_hash;
				activeWallet = nodeData.miner_address;
				
				if (nodeData.current_height > globalTip) {
					globalTip = nodeData.current_height;
				}
			}

			if (activeWallet && activeWallet !== "SECURE_IDENTITY_PROFILE_UNTETHERED") {
				const currentBalance = await FetchWalletBalanceQuery(activeWallet);
				walletBalance = currentBalance;
			}
		} catch (error) {
			console.error("Matrix telemetry interface link offline:", error);
		}
	}

	onMount(() => {
		updateNodeTelemetry();
		const loopInterval = setInterval(updateNodeTelemetry, 1500);
		return () => clearInterval(loopInterval);
	});

	async function handleSendTransaction(e) {
		e.preventDefault();
		if (!txRecipient || !txAmount) {
			txStatusMessage = "❌ ERROR: Enter the recipient's address and an amount.";
			return;
		}
		if (!txPrivateKey) {
			txStatusMessage = "❌ ERROR: Enter the private key of the wallet you are sending from.";
			return;
		}
		
		// A gift needs both its address and its amount. With only one of
		// them typed nothing is sent, so that no gift is made or missed by
		// accident.
		const giftTo = String(txGiftTo ?? "").trim();
		const giftAmount = String(txGiftAmount ?? "").trim();
		if ((giftTo === "") !== (giftAmount === "")) {
			txStatusMessage = "❌ ERROR: To give something, fill in both the address to give to and the amount. To give nothing, leave both empty.";
			return;
		}
		// The figures of a gift (what a share such as 10% comes to in CVN,
		// and everything that leaves the wallet) are worked out by the
		// program itself, by the same code that builds the transfer, and
		// shown before the sender agrees. Nothing is worked out here.
		let giftInWords = "";
		if (giftTo !== "") {
			let preview = "";
			try {
				preview = await GiftPreview(String(txRecipient).trim(), String(txAmount), String(txFee ?? ""), giftTo, giftAmount);
			} catch (error) {
				txStatusMessage = `❌ The wallet could not work out the gift, so nothing was sent: ${error?.message ?? error}`;
				return;
			}
			if (!preview.startsWith("GIFT: ")) {
				txStatusMessage = `🚨 ${preview}`;
				return;
			}
			giftInWords = `\n\n${preview.slice("GIFT: ".length)}\n`;
		}

		// A transfer cannot be undone, so the user sees exactly what will be
		// sent, to whom and at what fee, and has to agree to it.
		if (!window.confirm(`Send ${String(txAmount)} CVN\nto ${String(txRecipient).trim()}${giftInWords}\nwith a fee of ${String(txFee || "0")} CVN?\n\nThis cannot be undone.`)) {
			txStatusMessage = "Nothing was sent.";
			return;
		}

		txStatusMessage = "⏳ Signing and sending...";

		// The key is taken out of its field once it has been handed to the
		// wallet, whatever came of it: after a refusal it used to stay.
		try {
			const resultMessage = giftTo === ""
				? await BroadcastLocalTransactionSubmit(
					String(txRecipient).trim(),
					String(txAmount),
					String(txFee ?? ""),
					String(txPrivateKey).trim()
				)
				: await SendWithGiftSubmit(
					String(txRecipient).trim(),
					String(txAmount),
					String(txFee ?? ""),
					giftTo,
					giftAmount,
					String(txPrivateKey).trim()
				);

			// Only an answer that begins with the word is a success: a
			// refusal may repeat text from elsewhere that happens to hold it.
			if (resultMessage.startsWith("SUCCESS")) {
				txStatusMessage = `✅ ${resultMessage}`;
				txRecipient = "";
				txAmount = "";
				txGiftTo = "";
				txGiftAmount = "";
				updateNodeTelemetry();
			} else {
				txStatusMessage = `🚨 ${resultMessage}`;
			}
		} catch (error) {
			txStatusMessage = `❌ The wallet could not send the transfer: ${error?.message ?? error}`;
		} finally {
			txPrivateKey = "";
		}
	}

	// The fee for combining and renewing: none, unless the box is ticked,
	// and then the fee typed in the form.
	function feeOnOwnCoins() {
		return payFeeOnOwnCoins ? String(txFee ?? "") : "";
	}
	function feeOnOwnCoinsInWords(times) {
		return payFeeOnOwnCoins
			? `The fee above (${String(txFee || "0")} CVN) is paid for EACH transfer, ${times}.`
			: "They are sent with no fee.";
	}

	// Merges the wallet's many coins into a few large ones. It uses the
	// private key typed in the form; the recipient and amount are not
	// needed, because the coins go back to their own address.
	async function handleCombineCoins() {
		if (!txPrivateKey) {
			txStatusMessage = "❌ ERROR: Enter the private key of the wallet whose coins you want to combine.";
			return;
		}
		if (!window.confirm(`Combine the coins of this wallet into a few large ones?\n\nThey are sent back to the wallet's own address in up to 25 transfers. ${feeOnOwnCoinsInWords("so up to 25 times")}`)) {
			txStatusMessage = "Nothing was sent.";
			return;
		}
		txStatusMessage = "⏳ Combining coins...";
		try {
			const resultMessage = await CombineCoinsSubmit(feeOnOwnCoins(), String(txPrivateKey).trim());
			// Only an answer that begins with the word is a success.
			if (resultMessage.startsWith("SUCCESS")) {
				txStatusMessage = `✅ ${resultMessage}`;
				updateNodeTelemetry();
			} else {
				txStatusMessage = `🚨 ${resultMessage}`;
			}
		} catch (error) {
			txStatusMessage = `❌ The wallet could not combine the coins: ${error?.message ?? error}`;
		} finally {
			txPrivateKey = "";
		}
	}

	// Gives the coins that are within a year of their seven-year date a new
	// seven-year count, and takes back anything set aside on a coin at such
	// a date, by sending them back to their own address. It uses the private
	// key typed in the form. If no coin needs it, it says when the earliest
	// date is and offers to renew everything.
	async function handleRenewCoins() {
		if (!txPrivateKey) {
			txStatusMessage = "❌ ERROR: Enter the private key of the wallet whose coins you want to renew.";
			return;
		}
		if (!window.confirm(`Renew the coins of this wallet that are within a year of their seven-year date, or have something set aside?\n\nThey are sent back to the wallet's own address, which gives each a new seven-year count and takes back anything set aside. ${feeOnOwnCoinsInWords("up to 25")}`)) {
			txStatusMessage = "Nothing was sent.";
			return;
		}
		txStatusMessage = "⏳ Renewing coins...";
		try {
			let resultMessage = await RenewCoinsSubmit(feeOnOwnCoins(), String(txPrivateKey).trim(), "");
			// A renewal sent with no fee some days ago that has not gone
			// through: the wallet says so and asks whether to send it again
			// with a small fee. If not, it goes on to renew as usual.
			if (resultMessage.startsWith("NOT THROUGH")) {
				const question = resultMessage.replace("NOT THROUGH: ", "");
				if (window.confirm(question)) {
					resultMessage = await RenewCoinsSubmit("", String(txPrivateKey).trim(), "again");
				} else {
					resultMessage = await RenewCoinsSubmit(feeOnOwnCoins(), String(txPrivateKey).trim(), "skip");
				}
			}
			if (resultMessage.startsWith("NOTHING DUE")) {
				const explanation = resultMessage.replace("NOTHING DUE: ", "");
				if (!window.confirm(`${explanation}.\n\nRenew every coin anyway?`)) {
					txStatusMessage = `ℹ️ ${explanation}. Nothing was sent.`;
					return;
				}
				resultMessage = await RenewCoinsSubmit(feeOnOwnCoins(), String(txPrivateKey).trim(), "all");
			}
			// Only an answer that begins with the word is a success.
			if (resultMessage.startsWith("SUCCESS")) {
				txStatusMessage = `✅ ${resultMessage}`;
				updateNodeTelemetry();
			} else {
				txStatusMessage = `🚨 ${resultMessage}`;
			}
		} catch (error) {
			txStatusMessage = `❌ The wallet could not renew the coins: ${error?.message ?? error}`;
		} finally {
			txPrivateKey = "";
		}
	}

	function copyAddressToClipboard() {
		navigator.clipboard.writeText(activeWallet);
		txStatusMessage = "📋 Address copied.";
	}
</script>

<main style="background: #06060a; color: #ffffff; min-height: 100vh; font-family: monospace; padding: 2rem;">
	<div style="max-width: 900px; margin: 0 auto; display: flex; flex-direction: column; gap: 1.5rem;">
		
		<!-- Sync Progress Visualization Panel -->
		<div style="border: 1px solid {isSynced ? '#00ff66' : '#00ffff'}; padding: 1rem 1.5rem; border-radius: 4px; background: #0e0e18; box-shadow: 0 0 10px rgba(0,255,255,0.05);">
			<div style="display: flex; justify-content: space-between; margin-bottom: 0.5rem; font-size: 0.9rem;">
				<span style="color: #8a8a9e;">NETWORK LIFELINE BLOCK SYNCHRONIZATION PROGRESS:</span>
				<span style="color: {isSynced ? '#00ff66' : '#00ffff'}; font-weight: bold;">
					{isSynced ? "✨ 100% SYNCHRONIZED" : `📡 CATCHING UP: ${syncPercentage}%`}
				</span>
			</div>
			
			<div style="width: 100%; background: #161624; height: 10px; border-radius: 5px; overflow: hidden; border: 1px solid #222;">
				<div style="width: {syncPercentage || 100}%; background: linear-gradient(90deg, #00ffff, #00ff66); height: 100%; transition: width 0.3s ease-out;"></div>
			</div>
			
			<div style="display: flex; justify-content: space-between; font-size: 0.75rem; margin-top: 0.4rem; color: #8a8a9e;">
				<span>Local Height: #{localHeight}</span>
				<span>Network Tip: #{globalTip || localHeight}</span>
			</div>
		</div>

		<!-- UI Grid System Layer -->
		<div style="display: grid; grid-template-columns: 1fr 1fr; gap: 2rem;">
			
			<!-- Left Side Status Matrix -->
			<div style="border: 1px solid #00ff66; padding: 1.5rem; border-radius: 4px; background: #0e0e18; box-shadow: 0 0 15px rgba(0,255,102,0.1);">
				<h2 style="color: #00ff66; margin-top: 0;">💎 CVN WALLET</h2>
				<p style="color: #8a8a9e; font-size: 0.85rem; margin-bottom: 1.5rem;">Covenant Standard desktop wallet</p>
				
				<div style="display: flex; flex-direction: column; gap: 1rem; border-top: 1px solid #222; padding-top: 1.5rem;">
					<div>
						<span style="color: #00ffff;">[NODE]</span> 
						<span style="color: {isSynced ? '#00ff66' : '#00ffff'}; font-weight: bold; background: rgba(0,255,102,0.05); padding: 0.2rem 0.5rem; border-radius: 3px;">
							{isSynced ? "UP TO DATE" : "CATCHING UP"}
						</span>
					</div>
					<div>
						<span style="color: #00ffff;">[BALANCE]</span> 
						<span style="font-weight: bold; font-size: 1.3rem; color: #00ff66;">
							<!-- 👑 THE DYNAMIC COMPONENT REPAIR: Robust fallback ensures 0 syntax exceptions during early loading phases -->
							{(Number(walletBalance) || 0).toFixed(2)} CVN
						</span>
					</div>
					<div>
						<span style="color: #00ffff;">[YOUR ADDRESS]</span>
						<div style="display: flex; gap: 0.5rem; margin-top: 0.3rem;">
							<input type="text" readonly value={activeWallet} style="background: #06060a; border: 1px solid #333; color: #e6c229; padding: 0.5rem; font-family: monospace; font-size: 0.75rem; flex: 1; border-radius: 3px;" />
							<button onclick={copyAddressToClipboard} style="background: #222; border: 1px solid #444; color: #fff; padding: 0.5rem; cursor: pointer; border-radius: 3px;">📋</button>
						</div>
					</div>
					<div style="word-break: break-all; font-size: 0.8rem; color: #8a8a9e; line-height: 1.3;">
						<span style="color: #00ffff;">[NEWEST BLOCK]</span> <br/>{blockHash}
					</div>
				</div>
			</div>

			<!-- Right Side Transfer Core -->
			<div style="border: 1px solid #00ffff; padding: 1.5rem; border-radius: 4px; background: #0e0e18; box-shadow: 0 0 15px rgba(0,255,255,0.1);">
				<h2 style="color: #00ffff; margin-top: 0;">📦 SEND CVN</h2>
				<p style="color: #8a8a9e; font-size: 0.85rem; margin-bottom: 1.5rem;">SEND CVN TO ANOTHER ADDRESS</p>
				
				<form onsubmit={handleSendTransaction} style="display: flex; flex-direction: column; gap: 1rem; border-top: 1px solid #222; padding-top: 1.5rem;">
					<div style="display: flex; flex-direction: column; gap: 0.3rem;">
						<label for="txRecipientInput" style="color: #8a8a9e; font-size: 0.8rem;">RECIPIENT DESTINATION ADDRESS</label>
						<input id="txRecipientInput" type="text" bind:value={txRecipient} placeholder="The recipient's CVN address..." style="background: #06060a; border: 1px solid #333; color: #fff; padding: 0.6rem; font-family: monospace; border-radius: 3px;" />
					</div>

					<div style="display: grid; grid-template-columns: 1fr 1fr; gap: 1rem;">
						<div style="display: flex; flex-direction: column; gap: 0.3rem;">
							<label for="txAmountInput" style="color: #8a8a9e; font-size: 0.8rem;">TRANSFER AMOUNT</label>
							<input id="txAmountInput" type="number" step="any" bind:value={txAmount} placeholder="0.00" style="background: #06060a; border: 1px solid #333; color: #00ff66; font-weight: bold; padding: 0.6rem; font-family: monospace; border-radius: 3px;" />
						</div>
						<div style="display: flex; flex-direction: column; gap: 0.3rem;">
							<label for="txFeeInput" style="color: #8a8a9e; font-size: 0.8rem;">VOLUNTARY PRIORITY FEE</label>
							<input id="txFeeInput" type="text" bind:value={txFee} style="background: #06060a; border: 1px solid #333; color: #00ffff; padding: 0.6rem; font-family: monospace; border-radius: 3px;" />
						</div>
					</div>

					<div style="display: grid; grid-template-columns: 2fr 1fr; gap: 1rem;">
						<div style="display: flex; flex-direction: column; gap: 0.3rem;">
							<label for="txGiftToInput" style="color: #8a8a9e; font-size: 0.8rem;">GIVE SOMETHING AS WELL, TO THIS ADDRESS (optional; leave empty to give nothing)</label>
							<input id="txGiftToInput" type="text" autocomplete="off" bind:value={txGiftTo} placeholder="An address of your choosing: a church, a charity, a friend..." style="background: #06060a; border: 1px solid #333; color: #fff; padding: 0.6rem; font-family: monospace; border-radius: 3px;" />
						</div>
						<div style="display: flex; flex-direction: column; gap: 0.3rem;">
							<label for="txGiftAmountInput" style="color: #8a8a9e; font-size: 0.8rem;">HOW MUCH TO GIVE (CVN, or 10%)</label>
							<input id="txGiftAmountInput" type="text" autocomplete="off" bind:value={txGiftAmount} placeholder="" style="background: #06060a; border: 1px solid #333; color: #00ff66; padding: 0.6rem; font-family: monospace; border-radius: 3px;" />
						</div>
					</div>

					<div style="display: flex; flex-direction: column; gap: 0.3rem;">
						<label for="txPrivateKeyInput" style="color: #8a8a9e; font-size: 0.8rem;">YOUR PRIVATE KEY, 24 RECOVERY WORDS, OR SAVED-KEY PASSWORD (used to sign on this computer, never sent)</label>
						<input id="txPrivateKeyInput" type="password" autocomplete="off" bind:value={txPrivateKey} placeholder="Private key, or the 24 words, or your saved key's password..." style="background: #06060a; border: 1px solid #333; color: #e6c229; padding: 0.6rem; font-family: monospace; border-radius: 3px;" />
					</div>

					<button type="submit" style="background: #00ffff; color: #000; border: none; padding: 0.8rem; font-weight: bold; font-family: monospace; cursor: pointer; border-radius: 3px; margin-top: 0.5rem; text-transform: uppercase; letter-spacing: 1px;">
						🚀 Sign and Broadcast Transaction
					</button>

					<button type="button" onclick={handleCombineCoins} title="A miner receives one coin per block won, and one transfer can spend at most 200 coins. This sends your coins back to your own address as a few large coins. It needs only your private key. No fee is needed." style="background: #161624; color: #00ff66; border: 1px solid #00ff66; padding: 0.6rem; font-weight: bold; font-family: monospace; cursor: pointer; border-radius: 3px; text-transform: uppercase; letter-spacing: 1px;">
						🧩 Combine My Coins
					</button>
					<div style="color: #8a8a9e; font-size: 0.72rem; line-height: 1.3;">
						Combine merges many small coins (one per block mined) into a few large ones in your own wallet. It uses the private key above and is sent with no fee; your balance stays the same.
					</div>
					<button type="button" onclick={handleRenewCoins} title="A coin that has not been spent for seven years has a fifth of its value set aside, or all of it if it is too small to lose a fifth. What is set aside stays yours for seven more years and then goes to the vault. This sends the coins that are within a year of their date, and those with something set aside, back to your own address: each gets a new seven-year count and anything set aside is taken back. It needs only your private key. No fee is needed." style="background: #161624; color: #00ff66; border: 1px solid #00ff66; padding: 0.6rem; font-weight: bold; font-family: monospace; cursor: pointer; border-radius: 3px; text-transform: uppercase; letter-spacing: 1px;">
						♻️ Renew My Coins
					</button>
					<div style="color: #8a8a9e; font-size: 0.72rem; line-height: 1.3;">
						Renew gives coins that are within a year of their seven-year date a new seven-year count, and takes back what was set aside on a coin at such a date (a fifth of it, or all of a coin too small to lose a fifth), by sending them back to your own wallet. It uses the private key above and is sent with no fee; your balance stays the same.
					</div>
					<label style="color: #8a8a9e; font-size: 0.72rem; line-height: 1.3; display: flex; gap: 0.4rem; align-items: flex-start;">
						<input type="checkbox" bind:checked={payFeeOnOwnCoins} />
						<span>Pay the fee above on each Combine and Renew transfer too. Leave this unticked to send them free: they cost nothing, and one fifth of the space in every block is reserved for free transfers, so they are still confirmed.</span>
					</label>

					{#if txStatusMessage}
						<div style="background: #06060a; padding: 0.8rem; border-radius: 3px; font-size: 0.85rem; text-align: center; border: 1px dashed #333; color: #00ffff; margin-top: 0.5rem;">
							{txStatusMessage}
						</div>
					{/if}
				</form>
			</div>

		</div>
	</div>
</main>