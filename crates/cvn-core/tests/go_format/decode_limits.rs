//! The Go program's tests of the limits on what is read (decode_limits_test.go),
//! translated.

use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;

use crate::common::network;
use cvn_core::wire::{decode_block_from_peer, decode_transfer_from_peer, list_items};

/// The largest message a node will send or read, in bytes (Go:
/// `MaxPayloadFrameSize`, which belongs to the node's networking and so is
/// not in the Rust code; the figure is copied).
pub const MAX_PAYLOAD_FRAME_SIZE: usize = 2048 * 1024;

thread_local! {
    /// What this thread has asked the allocator for so far.
    static ALLOCATED: Cell<u64> = const { Cell::new(0) };
}

/// Counts what each thread asks for, so that a test can say how much memory
/// a step used (Go: `runtime.MemStats.TotalAlloc`). Every request is passed
/// on to the system's allocator unchanged.
struct CountingAllocator;

fn note(bytes: usize) {
    // `try_with`, so that a request made while a thread is ending is passed
    // on and not counted.
    let _ = ALLOCATED.try_with(|total| total.set(total.get() + bytes as u64));
}

// SAFETY: every method does what `System` does, after counting the request.
unsafe impl GlobalAlloc for CountingAllocator {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        note(layout.size());
        unsafe { System.alloc(layout) }
    }
    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        note(layout.size());
        unsafe { System.alloc_zeroed(layout) }
    }
    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        unsafe { System.dealloc(ptr, layout) }
    }
    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        note(new_size);
        unsafe { System.realloc(ptr, layout, new_size) }
    }
}

#[global_allocator]
static COUNTING: CountingAllocator = CountingAllocator;

/// How many bytes were allocated while `f` ran, and what it gave back (Go:
/// `allocatedWhile`; only this thread's requests are counted).
fn allocated_while<T>(f: impl FnOnce() -> T) -> (u64, T) {
    let before = ALLOCATED.with(Cell::get);
    let result = f();
    (ALLOCATED.with(Cell::get) - before, result)
}

/// `n` list items of the given text, separated by commas (Go: `emptyItems`).
fn empty_items(item: &str, n: usize) -> String {
    vec![item; n].join(",")
}

/// Go: TestJsonListItemsCountsEveryListItem
#[test]
fn json_list_items_counts_every_list_item() {
    let cases = [
        (r#"[]"#, 0),
        (r#"[ ]"#, 0),
        (r#"[1]"#, 1),
        (r#"[1,2,[3,4]]"#, 5),
        ("[\n1 , 2 ]", 2),
        (r#"{"a":[{},{}],"b":"[,,]"}"#, 2),
        (r#"["a,b","[x]",""]"#, 3),
        (r#"{"s":"\"[1,2]\"","t":[null,null]}"#, 2),
        (r#"{"a":{"b":{"c":[[],[],[]]}}}"#, 3),
    ];
    for (text, want) in cases {
        let got = list_items(text.as_bytes());
        assert_eq!(got, want, "{text}: counted {got} items, want {want}");
    }
}

/// A block message made of empty transfers decoded to 699,037 transactions
/// and held 369 MB, on seeds with a memory cap of 800 MB. It, and the same
/// trick with nulls, numbers or padded items, must be refused before
/// decoding, and refusing it must cost next to nothing.
///
/// Go: TestABlockOfEmptyTransfersIsRefusedBeforeDecoding
#[test]
fn a_block_of_empty_transfers_is_refused_before_decoding() {
    let network = network("devnet");
    let room = MAX_PAYLOAD_FRAME_SIZE - "BLOCK_BROADCAST:".len() - 40;
    for item in [
        "{}",
        "null",
        "0",
        r#"{"zzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzz":0}"#,
    ] {
        let payload = format!(
            r#"{{"transactions":[{}]}}"#,
            empty_items(item, room / (item.len() + 1))
        );
        let (used, result) =
            allocated_while(|| decode_block_from_peer(payload.as_bytes(), &network));
        assert!(
            result.is_err(),
            "a {}-byte block of {item:?} items was decoded",
            payload.len()
        );
        assert!(
            used <= 4 << 20,
            "refusing a block of {item:?} items allocated {} MB",
            used >> 20
        );
    }

    // A transfer can have at most 200 inputs and 50 outputs.
    let payload = format!(r#"{{"inputs":[{}]}}"#, empty_items("{}", room / 3));
    assert!(
        decode_transfer_from_peer(payload.as_bytes()).is_err(),
        "a transfer of hundreds of thousands of empty inputs was decoded"
    );
}
