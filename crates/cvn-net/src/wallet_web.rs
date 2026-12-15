//! What a wallet asks a node over HTTP.
//!
//! The Go wallet asks with Go's own web client, with nothing set but how
//! long it waits. So it reads `HTTP_PROXY` and `NO_PROXY` from the
//! environment, and an owner who sends the wallet's questions through a
//! proxy, so that the seeds do not learn which machine asks about which
//! address, relies on that. The same rule is used here (`proxy.rs`), and a
//! proxy that is named and cannot be used gives no answer at all: such an
//! owner would rather have none than be asked for straight. The node on
//! this machine is never asked through a proxy, in either program.
//!
//! A seed's address is a plain one, and of a web proxy Go's client asks
//! such a page outright, with no tunnel. That request is written by hand
//! here (`web_proxy.rs`), since the web library only tunnels and many
//! proxies give no tunnel to a seed's port. A SOCKS proxy, and a proxy
//! that is itself reached over TLS, are left to the library.

use std::io::Read;
use std::sync::OnceLock;
use std::time::{Duration, Instant};

use crate::proxy::ProxySettings;
use crate::web_proxy;

/// How many times an answer that sends the wallet elsewhere is followed
/// (Go's client: the tenth is refused).
const SENT_ON_AT_MOST: u32 = 9;

/// What the environment says about proxies, read once, as Go's client
/// reads it once.
fn proxies() -> &'static ProxySettings {
    static PROXIES: OnceLock<ProxySettings> = OnceLock::new();
    PROXIES.get_or_init(ProxySettings::from_environment)
}

/// The web library's client for one question, asked straight or through
/// the proxy given. Nothing when that proxy cannot be used.
fn client(through: Option<&str>, within: Duration, sent_on_at_most: u32) -> Option<ureq::Agent> {
    let through = match through {
        Some(proxy) => Some(ureq::Proxy::new(proxy).ok()?),
        None => None,
    };
    Some(
        ureq::Agent::config_builder()
            .timeout_global(Some(within))
            .http_status_as_error(false)
            // Set by hand in either case: left alone, the library would
            // read the environment by rules of its own.
            .proxy(through)
            .max_redirects(sent_on_at_most)
            .max_redirects_will_error(sent_on_at_most > 0)
            .build()
            .into(),
    )
}

/// What came back: the status, as much of the body as was asked for, and
/// whether the body was read without a fault.
pub type Answer = (u16, Vec<u8>, bool);

fn read(mut response: ureq::http::Response<ureq::Body>, at_most: u64) -> Answer {
    let status = response.status().as_u16();
    let mut body = Vec::new();
    let whole = response
        .body_mut()
        .as_reader()
        .take(at_most)
        .read_to_end(&mut body)
        .is_ok();
    (status, body, whole)
}

/// Asks for a page within the time given, and reads at most `at_most`
/// bytes of the answer, whatever its status. Nothing if the node could not
/// be reached or did not answer in time. An answer that sends the wallet
/// elsewhere is followed nine times and no further, as Go's client does.
pub fn get(url: &str, within: Duration, at_most: u64) -> Option<Answer> {
    get_with(proxies(), url, within, at_most)
}

/// Asks for a page where it is and nowhere it points to: an answer that
/// sends the asker elsewhere is no answer. A miner asks a pool's page so
/// (Go: `poolMinerPages`, whose `CheckRedirect` follows nothing).
pub fn get_where_asked(url: &str, within: Duration, at_most: u64) -> Option<Answer> {
    get_following(proxies(), url, within, at_most, 0)
}

/// [`get`], with what the environment says about proxies handed in.
pub fn get_with(
    proxies: &ProxySettings,
    url: &str,
    within: Duration,
    at_most: u64,
) -> Option<Answer> {
    get_following(proxies, url, within, at_most, SENT_ON_AT_MOST)
}

/// [`get_with`], following an answer that sends the asker elsewhere
/// `sent_on_at_most` times and no further.
fn get_following(
    proxies: &ProxySettings,
    url: &str,
    within: Duration,
    at_most: u64,
    sent_on_at_most: u32,
) -> Option<Answer> {
    let until = Instant::now() + within;
    let mut url = url.to_string();
    // Each address on the way is looked at afresh: one may be asked of the
    // proxy by hand and the next straight, as Go's client decides for each.
    for followed in 0..=sent_on_at_most {
        let through = proxies.proxy_for(&url);
        let Some(proxy) = through
            .as_deref()
            .filter(|proxy| web_proxy::asks_for_pages(proxy, &url))
        else {
            // The library follows what is left of the nine itself.
            let left = until.checked_duration_since(Instant::now())?;
            let may_follow = sent_on_at_most - followed;
            let response = client(through.as_deref(), left, may_follow)?
                .get(&url)
                .call()
                .ok()?;
            if may_follow == 0 && points_elsewhere(&response) {
                return None;
            }
            return Some(read(response, at_most));
        };
        let reply = web_proxy::ask(proxy, "GET", &url, None, until, at_most).ok()?;
        match reply.elsewhere {
            Some(elsewhere) => url = web_proxy::next_address(&url, &elsewhere)?,
            None => return Some((reply.status, reply.body, reply.whole)),
        }
    }
    None
}

/// Whether an answer of the library's sends the wallet elsewhere.
fn points_elsewhere(response: &ureq::http::Response<ureq::Body>) -> bool {
    matches!(response.status().as_u16(), 301 | 302 | 303 | 307 | 308)
        && response
            .headers()
            .get("location")
            .is_some_and(|place| !place.is_empty())
}

/// Hands a JSON text to a node within the time given, and reads at most
/// `at_most` bytes of the answer. If the node could not be reached, why.
///
/// An answer that sends the wallet elsewhere is not followed: it comes
/// back as the answer it is, which is no acceptance. (Go's client follows
/// one, and for most kinds asks the new address for a page without handing
/// the transfer in again. No node sends one.)
pub fn post_json(url: &str, body: &[u8], within: Duration, at_most: u64) -> Result<Answer, String> {
    post_json_with(proxies(), url, body, within, at_most)
}

/// Hands a JSON text with these headers to the node on this machine, within
/// the time given, and reads at most `at_most` bytes of the answer. It
/// gives the answer and the headers it came with. The paying command of a
/// pool asks its node so: straight, never through a proxy, and following
/// no answer that sends it elsewhere.
pub fn post_json_with_headers(
    url: &str,
    body: &[u8],
    headers: &[(&str, &str)],
    within: Duration,
    at_most: u64,
) -> Result<(Answer, Vec<(String, String)>), String> {
    let client = client(None, within, 0).ok_or("no way to the node could be made")?;
    let mut request = client.post(url).content_type("application/json");
    for (name, value) in headers {
        request = request.header(*name, *value);
    }
    let response = request.send(body).map_err(|why| why.to_string())?;
    let came_with = response
        .headers()
        .iter()
        .filter_map(|(name, value)| Some((name.to_string(), value.to_str().ok()?.to_string())))
        .collect();
    Ok((read(response, at_most), came_with))
}

/// [`post_json`], with what the environment says about proxies handed in.
pub fn post_json_with(
    proxies: &ProxySettings,
    url: &str,
    body: &[u8],
    within: Duration,
    at_most: u64,
) -> Result<Answer, String> {
    let through = proxies.proxy_for(url);
    if let Some(proxy) = through
        .as_deref()
        .filter(|proxy| web_proxy::asks_for_pages(proxy, url))
    {
        let until = Instant::now() + within;
        let reply = web_proxy::ask(proxy, "POST", url, Some(body), until, at_most)?;
        return Ok((reply.status, reply.body, reply.whole));
    }
    let client = client(through.as_deref(), within, 0)
        .ok_or("the proxy named in the environment cannot be used")?;
    let response = client
        .post(url)
        .content_type("application/json")
        .send(body)
        .map_err(|why| why.to_string())?;
    Ok(read(response, at_most))
}
