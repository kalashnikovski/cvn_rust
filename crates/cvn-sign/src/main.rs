//! `cvn_sign`: see the crate's `Cargo.toml`.

fn main() {
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    let now = || {
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |since| i64::try_from(since.as_secs()).unwrap_or(0))
    };
    let random_bytes = || {
        let mut bytes = [0u8; 32];
        getrandom::fill(&mut bytes).ok().map(|()| bytes)
    };
    let outside = cvn_sign::Outside {
        now: &now,
        random_bytes: &random_bytes,
    };
    let answer = cvn_sign::run(
        &arguments,
        &outside,
        &mut std::io::stdout(),
        &mut std::io::stderr(),
    );
    std::process::exit(answer);
}
