// What the screen asks the program. The first seven are the calls the Go
// program's window makes (`app.go`), under the names the screen already
// uses, so `App.svelte` is the Go program's screen with one line changed.
// Each goes to the function of the same name in `src-tauri/src/main.rs`.
import { invoke } from '@tauri-apps/api/core';

export function GetLocalNodeTelemetry() {
  return invoke('get_local_node_telemetry');
}

export function FetchWalletBalanceQuery(address) {
  return invoke('fetch_wallet_balance_query', { address });
}

export function BroadcastLocalTransactionSubmit(recipient, amount, fee, key) {
  return invoke('broadcast_local_transaction_submit', { recipient, amount, fee, key });
}

export function SendWithGiftSubmit(recipient, amount, fee, giftTo, gift, key) {
  return invoke('send_with_gift_submit', { recipient, amount, fee, giftTo, gift, key });
}

export function GiftPreview(recipient, amount, fee, giftTo, gift) {
  return invoke('gift_preview', { recipient, amount, fee, giftTo, gift });
}

export function RenewCoinsSubmit(fee, key, mode) {
  return invoke('renew_coins_submit', { fee, key, mode });
}

export function CombineCoinsSubmit(fee, key) {
  return invoke('combine_coins_submit', { fee, key });
}

// The six that follow are the Rust program's own: what three holders of a
// shared address do. The Go program's window has none of them.
export function SharedAddressesHere() {
  return invoke('shared_addresses_here');
}

export function SharedPublicKey(key) {
  return invoke('shared_public_key', { key });
}

export function SharedAddressMake(first, second, third) {
  return invoke('shared_address_make', { first, second, third });
}

export function SharedTransferBegin(keys, recipient, amount, fee, giftTo, gift, key) {
  return invoke('shared_transfer_begin', { keys, recipient, amount, fee, giftTo, gift, key });
}

export function SharedTransferToItself(keys, fee, what, key) {
  return invoke('shared_transfer_to_itself', { keys, fee, what, key });
}

export function SharedTransferPreview(transfer) {
  return invoke('shared_transfer_preview', { transfer });
}

export function SharedTransferSignAndSend(transfer, key) {
  return invoke('shared_transfer_sign_and_send', { transfer, key });
}
