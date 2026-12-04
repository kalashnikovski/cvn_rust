//! Which proxy a web address is asked through, held to Go's own rule.
//!
//! `vectors/proxy.json` is what Go's web client (`http.ProxyFromEnvironment`)
//! answers for a table of settings of `HTTP_PROXY`, `HTTPS_PROXY` and
//! `NO_PROXY`, and of addresses. It was written by
//! `node/answer_key_proxy_test.go` in the Go project. The Rust rule
//! (`cvn_net::proxy::ProxySettings`) must give the same proxy for each.

use cvn_net::proxy::ProxySettings;
use serde_json::Value;

fn text<'a>(value: &'a Value, name: &str) -> &'a str {
    value[name]
        .as_str()
        .unwrap_or_else(|| panic!("no text called {name}"))
}

#[test]
fn an_address_is_asked_through_the_proxy_go_would_ask_it_through() {
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../vectors/proxy.json");
    let file: Value = serde_json::from_str(&std::fs::read_to_string(path).expect("the file"))
        .expect("the answers are JSON");
    let answers = file["answers"].as_array().expect("the answers");
    let (mut differing, mut through) = (Vec::new(), 0);
    for answer in answers {
        assert_eq!(text(answer, "error"), "", "Go gave an error");
        let settings = ProxySettings {
            http: text(answer, "http_proxy").to_string(),
            https: text(answer, "https_proxy").to_string(),
            no_proxy: text(answer, "no_proxy").to_string(),
        };
        let got = settings
            .proxy_for(text(answer, "address"))
            .unwrap_or_default();
        through += usize::from(!got.is_empty());
        if got != text(answer, "proxy") {
            differing.push(format!(
                "HTTP_PROXY={:?} HTTPS_PROXY={:?} NO_PROXY={:?} {}: Go {:?}, Rust {got:?}",
                settings.http,
                settings.https,
                settings.no_proxy,
                text(answer, "address"),
                text(answer, "proxy")
            ));
        }
    }
    assert!(
        differing.is_empty(),
        "{} of {} differ:{}",
        differing.len(),
        answers.len(),
        differing
            .iter()
            .map(|line| format!("  {line}"))
            .collect::<Vec<_>>()
            .join(";")
    );
    assert_eq!(answers.len(), 608, "how many answers were compared");
    assert_eq!(through, 330, "how many go through a proxy");
}
