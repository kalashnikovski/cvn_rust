//! Helpers the translated tests share.

use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;
use std::io::{Cursor, Write};
use std::net::{Shutdown, TcpListener, TcpStream};
use std::thread::JoinHandle;
use std::time::Duration;

use cvn_net::params::NetParams;
use cvn_net::wire::{Frame, FrameError, MessageKey, read_frame, send_frame, write_frame};

/// The key the devnet signs with (Go: `getNetworkAuthSecret` on the devnet).
pub fn key() -> MessageKey {
    MessageKey::new(NetParams::devnet().auth_key.as_bytes())
}

/// Two ends of one connection, on the loopback address only. Go: `net.Pipe()`.
/// The first is the reading end, the second the one that sends.
pub fn pipe() -> (TcpStream, TcpStream) {
    let listener = TcpListener::bind("127.0.0.1:0").expect("a port on the loopback address");
    let address = listener.local_addr().expect("the listener's address");
    let client = TcpStream::connect(address).expect("a connection to the listener");
    let (server, _) = listener.accept().expect("the connection is accepted");
    (server, client)
}

/// Go: `server.SetReadDeadline(time.Now().Add(...))`.
pub fn read_within(stream: &TcpStream, seconds: u64) {
    stream
        .set_read_timeout(Some(Duration::from_secs(seconds)))
        .expect("a read timeout");
}

/// Writes the messages one after the other, in a thread of its own, and closes
/// the connection after the last unless told not to. The caller joins the
/// thread when it has read what it wants. Go: `sendFramesOn`.
pub fn send_frames_on(client: &TcpStream, close_after: bool, messages: &[&str]) -> JoinHandle<()> {
    let connection = client.try_clone().expect("a second handle on the stream");
    let messages: Vec<String> = messages.iter().map(|message| message.to_string()).collect();
    std::thread::spawn(move || {
        let key = key();
        for message in &messages {
            send_frame(&connection, &key, message.as_bytes());
        }
        if close_after {
            let _ = connection.shutdown(Shutdown::Both);
        }
    })
}

/// Hands data to `read_frame` over a connection as if a peer had sent it and
/// then closed it. Go: `readFrameFrom`.
pub fn read_frame_from(data: Vec<u8>) -> Result<Frame, FrameError> {
    let (mut far, near) = pipe();
    let writer = std::thread::spawn(move || {
        let mut near = near;
        let _ = near.write_all(&data);
        let _ = near.shutdown(Shutdown::Both);
    });
    read_within(&far, 5);
    let result = read_frame(&mut far);
    // Closing this end also frees the writer when `read_frame` stops early.
    drop(far);
    writer.join().expect("the writer ends");
    result
}

/// A frame as the program writes it, for a payload. Go: `writeFrame` into a
/// `bytes.Buffer`.
pub fn written(payload: &[u8]) -> Vec<u8> {
    let mut sent = Vec::new();
    write_frame(&mut sent, &key(), payload).expect("a payload within the limit is written");
    sent
}

/// What a reading gave, in a few words (a frame's whole payload would fill a
/// failure message).
pub fn describe(result: &Result<Frame, FrameError>) -> String {
    match result {
        Ok(frame) => format!(
            "a frame of {} bytes (held {})",
            frame.payload.len(),
            frame.held
        ),
        Err(error) => format!("the error {error:?}"),
    }
}

/// The bytes of a frame as a reader of memory, not of a connection.
pub fn in_memory(data: &[u8]) -> Cursor<&[u8]> {
    Cursor::new(data)
}

// What a piece of code allocates. Go: `allocatedWhile`, which reads
// `runtime.MemStats.TotalAlloc` (all the bytes ever allocated, not the bytes
// alive) before and after. Rust has no such figure, so the test program counts
// the bytes each allocation asks for, on the thread that asks. Counting on the
// thread keeps tests that run side by side out of one another's figures.

thread_local! {
    static ALLOCATED: Cell<u64> = const { Cell::new(0) };
}

fn count(bytes: usize) {
    let _ = ALLOCATED.try_with(|total| total.set(total.get() + bytes as u64));
}

struct Counting;

// SAFETY: every call is passed straight to the system allocator, whose own
// rules hold; the count beside it touches nothing the allocator owns.
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        count(layout.size());
        unsafe { System.alloc(layout) }
    }

    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        count(layout.size());
        unsafe { System.alloc_zeroed(layout) }
    }

    unsafe fn dealloc(&self, pointer: *mut u8, layout: Layout) {
        unsafe { System.dealloc(pointer, layout) }
    }

    unsafe fn realloc(&self, pointer: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        // A grown block is a new one, as the Go runtime counts it.
        count(new_size);
        unsafe { System.realloc(pointer, layout, new_size) }
    }
}

#[global_allocator]
static COUNTING: Counting = Counting;

/// How many bytes `work` allocated, in all, on this thread.
pub fn allocated_while(work: impl FnOnce()) -> u64 {
    let before = ALLOCATED.with(Cell::get);
    work();
    ALLOCATED.with(Cell::get) - before
}
