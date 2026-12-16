<script>
	import { onMount } from 'svelte';
	import { GetLocalNodeTelemetry, FetchWalletBalanceQuery, BroadcastLocalTransactionSubmit, CombineCoinsSubmit, RenewCoinsSubmit, SendWithGiftSubmit, GiftPreview, SharedAddressesHere, SharedPublicKey, SharedAddressMake, SharedTransferBegin, SharedTransferToItself, SharedTransferPreview, SharedTransferSignAndSend } from './calls.js';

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

	// An address three keys share, of which any two spend. The panel is
	// shown only on a network that has such addresses.
	let sharedHere = $state(false);
	let sharedKey = $state("");
	let sharedPublicKey = $state("");
	let sharedKeyOne = $state("");
	let sharedKeyTwo = $state("");
	let sharedKeyThree = $state("");
	let sharedAddress = $state("");
	let sharedKeysLine = $state("");
	let sharedRecipient = $state("");
	let sharedAmount = $state("");
	let sharedFee = $state("0");
	let sharedGiftTo = $state("");
	let sharedGift = $state("");
	let sharedBegun = $state("");
	let sharedReceived = $state("");
	let sharedPreviewed = $state("");
	let sharedPreview = $state("");
	let sharedStatus = $state("");

	// Steps 3 and 4 sign with the key typed in the field at the top of the
	// panel, far above them. Say so, and put the cursor there (tried on 17
	// December 2026: a refusal that named no field left a holder asking where).
	function askForTheSharedKey() {
		sharedStatus = "❌ ERROR: Enter the private key you are signing with in the field at the top of this panel (YOUR PRIVATE KEY, 24 RECOVERY WORDS, OR SAVED-KEY PASSWORD), then press the button again. It is cleared after each use.";
		document.getElementById("sharedKeyInput")?.focus();
	}

	// What follows the word and the colon in an answer.
	function afterTheWord(resultMessage) {
		return resultMessage.slice(resultMessage.indexOf(":") + 1).trim();
	}

	async function handleSharedPublicKey() {
		if (!sharedKey) {
			sharedStatus = "❌ ERROR: Enter your private key, 24 words or saved-key password to show its public key.";
			return;
		}
		try {
			const resultMessage = await SharedPublicKey(String(sharedKey).trim());
			if (resultMessage.startsWith("SUCCESS")) {
				sharedPublicKey = afterTheWord(resultMessage);
				sharedStatus = "✅ Your public key is shown below. It is safe to give to the other holders; it spends nothing.";
			} else {
				sharedStatus = `🚨 ${resultMessage}`;
			}
		} catch (error) {
			sharedStatus = `❌ The wallet could not show the public key: ${error?.message ?? error}`;
		} finally {
			sharedKey = "";
		}
	}

	async function handleSharedAddress() {
		try {
			const resultMessage = await SharedAddressMake(String(sharedKeyOne).trim(), String(sharedKeyTwo).trim(), String(sharedKeyThree).trim());
			if (resultMessage.startsWith("SUCCESS")) {
				const lines = afterTheWord(resultMessage).split("\n");
				sharedAddress = lines[0];
				sharedKeysLine = lines[1] ?? "";
				sharedStatus = "✅ The shared address and its keys line are shown below. Every holder must keep the keys line: the coins cannot be spent without it.";
			} else {
				sharedStatus = `🚨 ${resultMessage}`;
			}
		} catch (error) {
			sharedStatus = `❌ The wallet could not make the address: ${error?.message ?? error}`;
		}
	}

	async function handleSharedBegin() {
		if (!sharedKeysLine || !sharedRecipient || !sharedAmount) {
			sharedStatus = "❌ ERROR: Enter the keys line of the shared address, a recipient address and an amount.";
			return;
		}
		if (!sharedKey) {
			askForTheSharedKey();
			return;
		}
		// A gift needs both its address and its amount, and its figures
		// (what a share such as 10% comes to in CVN, and everything that
		// leaves the shared address) are worked out by the program and
		// shown before the holder agrees, as for a transfer of one's own.
		const giftTo = String(sharedGiftTo ?? "").trim();
		const giftAmount = String(sharedGift ?? "").trim();
		if ((giftTo === "") !== (giftAmount === "")) {
			sharedStatus = "❌ ERROR: To give something, fill in both the address to give to and the amount. To give nothing, leave both empty.";
			return;
		}
		let giftInWords = "";
		if (giftTo !== "") {
			let preview = "";
			try {
				preview = await GiftPreview(String(sharedRecipient).trim(), String(sharedAmount).trim(), String(sharedFee).trim(), giftTo, giftAmount);
			} catch (error) {
				sharedStatus = `❌ The wallet could not work out the gift, so nothing was signed: ${error?.message ?? error}`;
				return;
			}
			if (!preview.startsWith("GIFT: ")) {
				sharedStatus = `🚨 ${preview.replace("Nothing was sent.", "Nothing was signed.")}`;
				return;
			}
			giftInWords = `\n\n${preview.slice("GIFT: ".length).replaceAll("this wallet", "the shared address")}`;
		}
		if (!window.confirm(`Sign this transfer as the first of two holders?\n\nTo: ${String(sharedRecipient).trim()}\nAmount: ${String(sharedAmount).trim()} CVN\nFee: ${String(sharedFee).trim() || "0"} CVN${giftInWords}\n\nNothing is sent until a second holder signs it.`)) {
			sharedStatus = "Nothing was signed.";
			return;
		}
		sharedStatus = "⏳ Signing...";
		try {
			const resultMessage = await SharedTransferBegin(String(sharedKeysLine).trim(), String(sharedRecipient).trim(), String(sharedAmount).trim(), String(sharedFee).trim(), String(sharedGiftTo).trim(), String(sharedGift).trim(), String(sharedKey).trim());
			if (resultMessage.startsWith("SUCCESS")) {
				const at = resultMessage.indexOf("\n");
				sharedBegun = resultMessage.slice(at + 1);
				sharedStatus = `✅ ${afterTheWord(resultMessage.slice(0, at))}`;
			} else {
				sharedStatus = `🚨 ${resultMessage}`;
			}
		} catch (error) {
			sharedStatus = `❌ The wallet could not sign the transfer: ${error?.message ?? error}`;
		} finally {
			sharedKey = "";
		}
	}

	async function handleSharedToItself(what) {
		if (!sharedKeysLine) {
			sharedStatus = "❌ ERROR: Enter the keys line of the shared address.";
			return;
		}
		// A renewal begun again is signed only with a fee that was typed.
		// With none typed the wallet is asked, with no key, what it
		// proposes, and says so: nothing is signed.
		if (what === "again" && !(Number(String(sharedFee).trim()) > 0)) {
			try {
				const told = await SharedTransferToItself(String(sharedKeysLine).trim(), "", "again", "");
				sharedStatus = `🚨 ${told}`;
			} catch (error) {
				sharedStatus = `❌ The wallet could not ask for the fee: ${error?.message ?? error}`;
			}
			return;
		}
		if (!sharedKey) {
			askForTheSharedKey();
			return;
		}
		const doing = what === "again" ? "renews again, with the fee below, the coins of a renewal this wallet sent that no miner has taken in three days" : what === "combine" ? "combines the smallest coins of the shared address (200 at most) into one" : what === "all" ? "renews every coin of the shared address" : "renews the coins of the shared address that are within a year of their date";
		if (!window.confirm(`Sign, as the first of two holders, a transfer that ${doing}?\n\nIt pays nobody: the coins come back to the shared address as one new coin.\nFee: ${String(sharedFee).trim() || "0"} CVN\n\nNothing is sent until a second holder signs it.`)) {
			sharedStatus = "Nothing was signed.";
			return;
		}
		sharedStatus = "⏳ Signing...";
		try {
			const resultMessage = await SharedTransferToItself(String(sharedKeysLine).trim(), String(sharedFee).trim(), what, String(sharedKey).trim());
			if (resultMessage.startsWith("SUCCESS")) {
				const at = resultMessage.indexOf("\n");
				sharedBegun = resultMessage.slice(at + 1);
				sharedStatus = `✅ ${afterTheWord(resultMessage.slice(0, at))}`;
			} else {
				sharedStatus = `🚨 ${resultMessage}`;
			}
		} catch (error) {
			sharedStatus = `❌ The wallet could not sign the transfer: ${error?.message ?? error}`;
		} finally {
			sharedKey = "";
		}
	}

	async function handleSharedPreview() {
		sharedPreview = "";
		sharedPreviewed = "";
		if (!sharedReceived) {
			sharedStatus = "❌ ERROR: Paste the transfer the other holder gave you.";
			return;
		}
		try {
			const resultMessage = await SharedTransferPreview(String(sharedReceived));
			if (resultMessage.startsWith("SUCCESS")) {
				sharedPreview = afterTheWord(resultMessage);
				sharedPreviewed = String(sharedReceived);
				sharedStatus = "Check the address and the amount below with the holder who began it, by voice or in person, before you sign.";
			} else {
				sharedStatus = `🚨 ${resultMessage}`;
			}
		} catch (error) {
			sharedStatus = `❌ The wallet could not read the transfer: ${error?.message ?? error}`;
		}
	}

	async function handleSharedSend() {
		// Only the transfer that was shown is signed.
		if (!sharedPreview || sharedPreviewed !== String(sharedReceived)) {
			sharedStatus = "❌ ERROR: Press \"Show what it pays\" first, and read it.";
			return;
		}
		if (!sharedKey) {
			askForTheSharedKey();
			return;
		}
		if (!window.confirm(`Sign and send this transfer? It cannot be undone.\n\n${sharedPreview}`)) {
			sharedStatus = "Nothing was sent.";
			return;
		}
		sharedStatus = "⏳ Signing and sending...";
		try {
			const resultMessage = await SharedTransferSignAndSend(sharedPreviewed, String(sharedKey).trim());
			if (resultMessage.startsWith("SUCCESS")) {
				sharedStatus = `✅ ${resultMessage}`;
				sharedReceived = "";
				sharedPreview = "";
				sharedPreviewed = "";
			} else {
				sharedStatus = `🚨 ${resultMessage}`;
			}
		} catch (error) {
			sharedStatus = `❌ The wallet could not send the transfer: ${error?.message ?? error}`;
		} finally {
			sharedKey = "";
		}
	}

	onMount(() => {
		SharedAddressesHere().then((here) => { sharedHere = here === true; }).catch(() => {});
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

		{#if sharedHere}
		<!-- An address three keys share -->
		<div style="border: 1px solid #e6c229; padding: 1.5rem; border-radius: 4px; background: #0e0e18; box-shadow: 0 0 15px rgba(230,194,41,0.1); display: flex; flex-direction: column; gap: 1rem;">
			<div>
				<h2 style="color: #e6c229; margin-top: 0;">🔑🔑 SHARED ADDRESS</h2>
				<p style="color: #8a8a9e; font-size: 0.85rem; margin: 0;">A shared address belongs to three keys. Any two of them together can spend its coins; no one of them can alone, and losing one key loses nothing. Each holder keeps their own private key to themselves.</p>
			</div>

			<div style="display: flex; flex-direction: column; gap: 0.3rem; border-top: 1px solid #222; padding-top: 1rem;">
				<label for="sharedKeyInput" style="color: #8a8a9e; font-size: 0.8rem;">YOUR PRIVATE KEY, 24 RECOVERY WORDS, OR SAVED-KEY PASSWORD (for STEPS 1, 3 AND 4: used on this computer for the step you press, never sent, and cleared after each use, so type it again before each step)</label>
				<input id="sharedKeyInput" type="password" autocomplete="off" bind:value={sharedKey} style="background: #06060a; border: 1px solid #333; color: #fff; padding: 0.6rem; font-family: monospace; border-radius: 3px; color: #e6c229;" />
			</div>

			<div style="display: flex; flex-direction: column; gap: 0.5rem; border-top: 1px solid #222; padding-top: 1rem;">
				<span style="color: #e6c229;">1. SHOW MY PUBLIC KEY, TO GIVE TO THE OTHER TWO HOLDERS</span>
				<button type="button" onclick={handleSharedPublicKey} style="background: #161624; color: #e6c229; border: 1px solid #e6c229; padding: 0.6rem; font-weight: bold; font-family: monospace; cursor: pointer; border-radius: 3px; text-transform: uppercase; letter-spacing: 1px;">Show my public key</button>
				{#if sharedPublicKey}<div style="background: #06060a; border: 1px dashed #333; color: #00ff66; padding: 0.6rem; font-family: monospace; font-size: 0.75rem; border-radius: 3px; word-break: break-all; white-space: pre-wrap;">{sharedPublicKey}</div>{/if}
			</div>

			<div style="display: flex; flex-direction: column; gap: 0.5rem; border-top: 1px solid #222; padding-top: 1rem;">
				<span style="color: #e6c229;">2. MAKE THE SHARED ADDRESS FROM THE THREE PUBLIC KEYS</span>
				<input type="text" autocomplete="off" bind:value={sharedKeyOne} placeholder="First holder's public key" style="background: #06060a; border: 1px solid #333; color: #fff; padding: 0.6rem; font-family: monospace; border-radius: 3px;" />
				<input type="text" autocomplete="off" bind:value={sharedKeyTwo} placeholder="Second holder's public key" style="background: #06060a; border: 1px solid #333; color: #fff; padding: 0.6rem; font-family: monospace; border-radius: 3px;" />
				<input type="text" autocomplete="off" bind:value={sharedKeyThree} placeholder="Third holder's public key" style="background: #06060a; border: 1px solid #333; color: #fff; padding: 0.6rem; font-family: monospace; border-radius: 3px;" />
				<button type="button" onclick={handleSharedAddress} style="background: #161624; color: #e6c229; border: 1px solid #e6c229; padding: 0.6rem; font-weight: bold; font-family: monospace; cursor: pointer; border-radius: 3px; text-transform: uppercase; letter-spacing: 1px;">Make the shared address</button>
				{#if sharedAddress}
					<span style="color: #8a8a9e; font-size: 0.8rem;">THE SHARED ADDRESS. COINS ARE SENT TO IT LIKE TO ANY OTHER. EACH HOLDER SHOULD MAKE IT ON THEIR OWN COMPUTER AND SEE THAT IT IS THIS ONE.</span>
					<div style="background: #06060a; border: 1px dashed #333; color: #00ff66; padding: 0.6rem; font-family: monospace; font-size: 0.75rem; border-radius: 3px; word-break: break-all; white-space: pre-wrap;">{sharedAddress}</div>
				{/if}
			</div>

			<div style="display: flex; flex-direction: column; gap: 0.5rem; border-top: 1px solid #222; padding-top: 1rem;">
				<span style="color: #e6c229;">3. BEGIN A TRANSFER FROM THE SHARED ADDRESS (FIRST SIGNATURE)</span>
				<span style="color: #8a8a9e; font-size: 0.8rem;">SIGNS WITH THE FIRST HOLDER'S KEY IN THE FIELD AT THE TOP OF THIS PANEL. TYPE OR PASTE IT THERE JUST BEFORE YOU PRESS THE BUTTON.</span>
				<label for="sharedKeysLineInput" style="color: #8a8a9e; font-size: 0.8rem;">THE KEYS LINE OF THE SHARED ADDRESS (made in step 2; every holder keeps a copy; it is not secret)</label>
				<textarea id="sharedKeysLineInput" rows="3" bind:value={sharedKeysLine} style="background: #06060a; border: 1px solid #333; color: #fff; padding: 0.6rem; font-family: monospace; border-radius: 3px; font-size: 0.75rem;"></textarea>
				<input type="text" autocomplete="off" bind:value={sharedRecipient} placeholder="The recipient's CVN address..." style="background: #06060a; border: 1px solid #333; color: #fff; padding: 0.6rem; font-family: monospace; border-radius: 3px;" />
				<div style="display: grid; grid-template-columns: 1fr 1fr; gap: 1rem;">
					<input type="number" step="any" bind:value={sharedAmount} placeholder="Amount" style="background: #06060a; border: 1px solid #333; color: #fff; padding: 0.6rem; font-family: monospace; border-radius: 3px; color: #00ff66; font-weight: bold;" />
					<input type="text" bind:value={sharedFee} placeholder="Voluntary fee" style="background: #06060a; border: 1px solid #333; color: #fff; padding: 0.6rem; font-family: monospace; border-radius: 3px; color: #00ffff;" />
				</div>
				<div style="display: grid; grid-template-columns: 2fr 1fr; gap: 1rem;">
					<input type="text" autocomplete="off" bind:value={sharedGiftTo} placeholder="Optional: an address to give to as well" style="background: #06060a; border: 1px solid #333; color: #fff; padding: 0.6rem; font-family: monospace; border-radius: 3px;" />
					<input type="text" autocomplete="off" bind:value={sharedGift} placeholder="Gift: CVN or 10%" style="background: #06060a; border: 1px solid #333; color: #fff; padding: 0.6rem; font-family: monospace; border-radius: 3px;" />
				</div>
				<button type="button" onclick={handleSharedBegin} style="background: #161624; color: #e6c229; border: 1px solid #e6c229; padding: 0.6rem; font-weight: bold; font-family: monospace; cursor: pointer; border-radius: 3px; text-transform: uppercase; letter-spacing: 1px;">Sign as the first holder (nothing is sent yet)</button>
				<span style="color: #8a8a9e; font-size: 0.8rem;">OR A TRANSFER THAT PAYS NOBODY: THE ADDRESS'S OWN COINS COME BACK TO IT AS ONE NEW COIN. IT USES THE KEYS LINE AND THE FEE ABOVE, AND A SECOND HOLDER SIGNS AND SENDS IT LIKE ANY OTHER.</span>
				<div style="display: grid; grid-template-columns: 1fr 1fr 1fr; gap: 0.5rem;">
					<button type="button" onclick={() => handleSharedToItself("combine")} style="background: #161624; color: #e6c229; border: 1px solid #e6c229; padding: 0.6rem; font-weight: bold; font-family: monospace; cursor: pointer; border-radius: 3px; text-transform: uppercase; letter-spacing: 1px;">Combine its coins</button>
					<button type="button" onclick={() => handleSharedToItself("renew")} style="background: #161624; color: #e6c229; border: 1px solid #e6c229; padding: 0.6rem; font-weight: bold; font-family: monospace; cursor: pointer; border-radius: 3px; text-transform: uppercase; letter-spacing: 1px;">Renew coins near their date</button>
					<button type="button" onclick={() => handleSharedToItself("all")} style="background: #161624; color: #e6c229; border: 1px solid #e6c229; padding: 0.6rem; font-weight: bold; font-family: monospace; cursor: pointer; border-radius: 3px; text-transform: uppercase; letter-spacing: 1px;">Renew every coin</button>
				</div>
				<button type="button" onclick={() => handleSharedToItself("again")} style="background: #161624; color: #e6c229; border: 1px solid #e6c229; padding: 0.6rem; font-weight: bold; font-family: monospace; cursor: pointer; border-radius: 3px; text-transform: uppercase; letter-spacing: 1px;">Begin again, with a fee, a renewal no miner took</button>
				{#if sharedBegun}
					<span style="color: #8a8a9e; font-size: 0.8rem;">THE TRANSFER, SIGNED BY ONE KEY. GIVE ALL OF IT TO ANOTHER HOLDER. IT HOLDS NO PRIVATE KEY.</span>
					<textarea readonly rows="5" value={sharedBegun} style="background: #06060a; border: 1px solid #333; color: #fff; padding: 0.6rem; font-family: monospace; border-radius: 3px; font-size: 0.7rem; color: #00ff66;"></textarea>
					<button type="button" onclick={() => { navigator.clipboard.writeText(sharedBegun); sharedStatus = "📋 Transfer copied."; }} style="background: #161624; color: #e6c229; border: 1px solid #e6c229; padding: 0.6rem; font-weight: bold; font-family: monospace; cursor: pointer; border-radius: 3px; text-transform: uppercase; letter-spacing: 1px;">📋 Copy the transfer</button>
				{/if}
			</div>

			<div style="display: flex; flex-direction: column; gap: 0.5rem; border-top: 1px solid #222; padding-top: 1rem;">
				<span style="color: #e6c229;">4. SIGN A TRANSFER ANOTHER HOLDER BEGAN, AND SEND IT (SECOND SIGNATURE)</span>
				<span style="color: #8a8a9e; font-size: 0.8rem;">SIGNS WITH THE SECOND HOLDER'S KEY IN THE FIELD AT THE TOP OF THIS PANEL. TYPE OR PASTE IT THERE JUST BEFORE YOU PRESS THE BUTTON.</span>
				<textarea rows="5" bind:value={sharedReceived} placeholder="Paste the transfer the other holder gave you..." style="background: #06060a; border: 1px solid #333; color: #fff; padding: 0.6rem; font-family: monospace; border-radius: 3px; font-size: 0.7rem;"></textarea>
				<button type="button" onclick={handleSharedPreview} style="background: #161624; color: #e6c229; border: 1px solid #e6c229; padding: 0.6rem; font-weight: bold; font-family: monospace; cursor: pointer; border-radius: 3px; text-transform: uppercase; letter-spacing: 1px;">Show what it pays</button>
				{#if sharedPreview}
					<div style="background: #06060a; border: 1px dashed #333; color: #00ff66; padding: 0.6rem; font-family: monospace; font-size: 0.75rem; border-radius: 3px; word-break: break-all; white-space: pre-wrap; color: #fff; font-size: 0.8rem;">{sharedPreview}</div>
					<button type="button" onclick={handleSharedSend} style="background: #161624; color: #e6c229; border: 1px solid #e6c229; padding: 0.6rem; font-weight: bold; font-family: monospace; cursor: pointer; border-radius: 3px; text-transform: uppercase; letter-spacing: 1px; background: #e6c229; color: #000;">🚀 Sign as the second holder and send</button>
				{/if}
			</div>

			{#if sharedStatus}
				<div style="background: #06060a; padding: 0.8rem; border-radius: 3px; font-size: 0.85rem; text-align: center; border: 1px dashed #333; color: #e6c229;">
					{sharedStatus}
				</div>
			{/if}
		</div>
		{/if}
	</div>
</main>