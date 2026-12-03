//! From `audit_fairlaunch_test.go`: `TestConnectTakesSeveralNodes`.

use cvn_net::sync::operator_sources_from;

use crate::common::sync_url_of;

/// --connect takes one node or several.
///
/// Go: `TestConnectTakesSeveralNodes`.
#[test]
fn connect_takes_several_nodes() {
    let got = operator_sources_from(
        " 10.0.0.5, http://example.org:9000/ ,,bad host, 10.0.0.6:1234 ",
        cvn_net::params::NetParams::devnet().sync_port,
    );
    let want = vec![
        sync_url_of("10.0.0.5"),
        "http://example.org:9000".to_string(),
        "http://10.0.0.6:1234".to_string(),
    ];
    assert_eq!(got.join(" "), want.join(" "), "got {got:?}, want {want:?}");
}
