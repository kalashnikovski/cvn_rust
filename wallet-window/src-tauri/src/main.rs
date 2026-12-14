//! The Covenant Standard (CVN) wallet in a window.
//!
//! A program of its own. It never opens the chain file and never mines:
//! everything it shows comes from a node over HTTP, the node on this
//! machine first and then the public seeds, so it can run beside the miner.
//!
//! The screen came from the Go program (`frontend/src/App.svelte` there)
//! and makes the same seven calls, and six of its own for an address three
//! keys share. Since 10 December 2026 it differs from
//! that file in more than where the calls come from: it reads a success
//! by the answer's first word in all three places, and clears the key
//! typed once it has been used (number 135 in `PARITY.md`). What answers
//! the calls is `cvn_wallet::window`,
//! the Go program's `app.go` call for call. This file only hands each call
//! on and opens the window, as `wails_desktop.go` does in the Go program.

// A program with a window opens no terminal beside it.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod machine;
mod not_opened;
#[cfg(test)]
mod wiring;

use std::sync::Arc;

use cvn_node::MachineClock;
use cvn_node::start::wallet::OverHttp;
use cvn_wallet::window::WindowWallet;
use tauri::State;

use machine::{Machine, OneAtATime, STILL_ASKING};

/// Has the wallet answer away from the thread the window is drawn on: an
/// answer may wait on several nodes in turn, and the screen asks for the
/// newest block again every second and a half. What comes back as a fault
/// is shown by the screen where it shows that a call failed.
async fn answered<T: Send + 'static>(
    machine: &Arc<Machine>,
    question: impl FnOnce(&WindowWallet) -> T + Send + 'static,
) -> Result<T, String> {
    let machine = Arc::clone(machine);
    tauri::async_runtime::spawn_blocking(move || machine.ask(question))
        .await
        .map_err(|fault| fault.to_string())
}

/// As [`answered`], for what the screen asks again and again by itself:
/// an asking that comes while the last of its kind is still going is not
/// begun, and the screen is told so (see `Machine::ask_if_none_is_going`).
async fn answered_if_none_is_going<T: Send + 'static>(
    machine: &Arc<Machine>,
    kind: fn(&Machine) -> &OneAtATime,
    question: impl FnOnce(&WindowWallet) -> T + Send + 'static,
) -> Result<T, String> {
    let machine = Arc::clone(machine);
    tauri::async_runtime::spawn_blocking(move || {
        machine.ask_if_none_is_going(kind(&machine), question)
    })
    .await
    .map_err(|fault| fault.to_string())?
    .ok_or_else(|| STILL_ASKING.to_string())
}

#[tauri::command]
async fn get_local_node_telemetry(machine: State<'_, Arc<Machine>>) -> Result<String, String> {
    answered_if_none_is_going(
        &machine,
        |machine| &machine.newest_block_asked,
        |wallet| wallet.telemetry(),
    )
    .await
}

#[tauri::command]
async fn fetch_wallet_balance_query(
    machine: State<'_, Arc<Machine>>,
    address: String,
) -> Result<f64, String> {
    answered_if_none_is_going(
        &machine,
        |machine| &machine.balance_asked,
        move |wallet| wallet.balance(&address),
    )
    .await
}

#[tauri::command]
async fn broadcast_local_transaction_submit(
    machine: State<'_, Arc<Machine>>,
    recipient: String,
    amount: String,
    fee: String,
    key: String,
) -> Result<String, String> {
    // Wiped when this is done with it (the third round of outside
    // review, part R10, F-04).
    let key = zeroize::Zeroizing::new(key);
    answered(&machine, move |wallet| {
        wallet.send(&recipient, &amount, &fee, &key)
    })
    .await
}

#[tauri::command]
async fn send_with_gift_submit(
    machine: State<'_, Arc<Machine>>,
    recipient: String,
    amount: String,
    fee: String,
    gift_to: String,
    gift: String,
    key: String,
) -> Result<String, String> {
    // Wiped when this is done with it (the third round of outside
    // review, part R10, F-04).
    let key = zeroize::Zeroizing::new(key);
    answered(&machine, move |wallet| {
        wallet.send_with_gift(&recipient, &amount, &fee, &gift_to, &gift, &key)
    })
    .await
}

#[tauri::command]
async fn gift_preview(
    machine: State<'_, Arc<Machine>>,
    recipient: String,
    amount: String,
    fee: String,
    gift_to: String,
    gift: String,
) -> Result<String, String> {
    answered(&machine, move |wallet| {
        wallet.gift_preview(&recipient, &amount, &fee, &gift_to, &gift)
    })
    .await
}

#[tauri::command]
async fn renew_coins_submit(
    machine: State<'_, Arc<Machine>>,
    fee: String,
    key: String,
    mode: String,
) -> Result<String, String> {
    // Wiped when this is done with it (the third round of outside
    // review, part R10, F-04).
    let key = zeroize::Zeroizing::new(key);
    answered(&machine, move |wallet| wallet.renew(&fee, &key, &mode)).await
}

#[tauri::command]
async fn combine_coins_submit(
    machine: State<'_, Arc<Machine>>,
    fee: String,
    key: String,
) -> Result<String, String> {
    // Wiped when this is done with it (the third round of outside
    // review, part R10, F-04).
    let key = zeroize::Zeroizing::new(key);
    answered(&machine, move |wallet| wallet.combine(&fee, &key)).await
}

// The seven calls that follow are the Rust program's own: what three
// holders of a shared address do (`WindowWallet`, "shared"). The Go
// program's window has none of them.

#[tauri::command]
async fn shared_addresses_here(machine: State<'_, Arc<Machine>>) -> Result<bool, String> {
    answered(&machine, |wallet| wallet.shared_here()).await
}

#[tauri::command]
async fn shared_public_key(
    machine: State<'_, Arc<Machine>>,
    key: String,
) -> Result<String, String> {
    // Wiped when this is done with it (the third round of outside
    // review, part R10, F-04).
    let key = zeroize::Zeroizing::new(key);
    answered(&machine, move |wallet| wallet.shared_public_key(&key)).await
}

#[tauri::command]
async fn shared_address_make(
    machine: State<'_, Arc<Machine>>,
    first: String,
    second: String,
    third: String,
) -> Result<String, String> {
    answered(&machine, move |wallet| {
        wallet.shared_address(&first, &second, &third)
    })
    .await
}

// One argument for each field of the page's step, and the machine.
#[allow(clippy::too_many_arguments)]
#[tauri::command]
async fn shared_transfer_begin(
    machine: State<'_, Arc<Machine>>,
    keys: String,
    recipient: String,
    amount: String,
    fee: String,
    gift_to: String,
    gift: String,
    key: String,
) -> Result<String, String> {
    // Wiped when this is done with it (the third round of outside
    // review, part R10, F-04).
    let key = zeroize::Zeroizing::new(key);
    answered(&machine, move |wallet| {
        wallet.shared_begin(&keys, &recipient, &amount, &fee, &gift_to, &gift, &key)
    })
    .await
}

#[tauri::command]
async fn shared_transfer_to_itself(
    machine: State<'_, Arc<Machine>>,
    keys: String,
    fee: String,
    what: String,
    key: String,
) -> Result<String, String> {
    // Wiped when this is done with it (the third round of outside
    // review, part R10, F-04).
    let key = zeroize::Zeroizing::new(key);
    answered(&machine, move |wallet| {
        wallet.shared_to_itself(&keys, &fee, &what, &key)
    })
    .await
}

#[tauri::command]
async fn shared_transfer_preview(
    machine: State<'_, Arc<Machine>>,
    transfer: String,
) -> Result<String, String> {
    answered(&machine, move |wallet| wallet.shared_preview(&transfer)).await
}

#[tauri::command]
async fn shared_transfer_sign_and_send(
    machine: State<'_, Arc<Machine>>,
    transfer: String,
    key: String,
) -> Result<String, String> {
    // Wiped when this is done with it (the third round of outside
    // review, part R10, F-04).
    let key = zeroize::Zeroizing::new(key);
    answered(&machine, move |wallet| {
        wallet.shared_sign_and_send(&transfer, &key)
    })
    .await
}

/// Puts the machine and the fourteen calls into a window's program. The program
/// and its tests both build it here, so that what the tests call is what the
/// screen calls.
fn wired<R: tauri::Runtime>(
    builder: tauri::Builder<R>,
    machine: Arc<Machine>,
) -> tauri::Builder<R> {
    builder
        .manage(machine)
        .invoke_handler(tauri::generate_handler![
            get_local_node_telemetry,
            fetch_wallet_balance_query,
            broadcast_local_transaction_submit,
            send_with_gift_submit,
            gift_preview,
            renew_coins_submit,
            combine_coins_submit,
            shared_addresses_here,
            shared_public_key,
            shared_address_make,
            shared_transfer_begin,
            shared_transfer_to_itself,
            shared_transfer_preview,
            shared_transfer_sign_and_send,
        ])
}

fn main() {
    let args: Vec<String> = std::env::args_os()
        .map(|arg| arg.to_string_lossy().into_owned())
        .collect();
    let getenv = |name: &str| {
        std::env::var_os(name)
            .map(|value| value.to_string_lossy().into_owned())
            .unwrap_or_default()
    };
    let folder = std::env::current_dir().unwrap_or_default();
    let (said, chosen) = machine::start(&args, &getenv, &folder);
    for line in &said {
        println!("{line}");
    }
    let Some(chosen) = chosen else {
        // A build for release has no terminal, and the lines above are read
        // by nobody: the reason is told in a small window (number 113 in
        // `PARITY.md`).
        not_opened::tell(&said);
        std::process::exit(1);
    };
    let machine = Arc::new(Machine {
        args,
        chosen,
        folder,
        web: Arc::new(OverHttp),
        clock: Arc::new(MachineClock),
        east_of_utc: Arc::new(machine::machine_east_of_utc),
        asked_again: Default::default(),
        newest_block_asked: Default::default(),
        balance_asked: Default::default(),
    });
    let opened = wired(tauri::Builder::default(), machine).run(tauri::generate_context!());
    if let Err(why) = opened {
        let line = format!("The wallet window could not be opened: {why}");
        eprintln!("{line}");
        not_opened::tell(&[line]);
        std::process::exit(1);
    }
}
