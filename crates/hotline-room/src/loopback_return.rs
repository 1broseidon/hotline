//! The return a browser sign-in waits for on a computer's own loopback: read
//! from the address the sign-in opens, and checked against the address the
//! browser was sent back to. The desk holds one for an agent signing in on it
//! (`hotline-core`'s `driver/acp/signin/browser.rs`) and the app one for the
//! computer the person is at (`hotline-app`'s `signin_return.rs`), so both
//! accept the same return and hand on the same four parts of it.

use crate::secret::same_secret;
use url::Url;

const SHORTEST_STATE: usize = 16;
/// Longer than any return.
const LONGEST_ADDRESS: usize = 8192;
/// The only parts of a return that are handed on, in this order.
const FORWARDED: [&str; 4] = ["code", "state", "iss", "error"];

/// The agents whose own login the app catches a return for, each with the
/// sites that login opens and the return it asks for, as measured. A desk
/// writes the address it hands over, so a catcher for any address would let
/// a compromised one have the person approve some other program's sign-in
/// and be sent what it returned. An agent not here has its return pasted.
struct AgentLogin {
    backend_id: &'static str,
    sites: &'static [&'static str],
    host: &'static str,
    /// The one port it uses, when it is always the same.
    port: Option<u16>,
    path: &'static str,
}

const AGENT_LOGINS: [AgentLogin; 2] = [
    // codex-acp 2.16.1, 2026-12-22.
    AgentLogin {
        backend_id: "codex-acp",
        sites: &["auth.openai.com"],
        host: "127.0.0.1",
        port: Some(1455),
        path: "/auth/callback",
    },
    // claude-agent-acp 0.119.0, 2026-12-22.
    AgentLogin {
        backend_id: "claude-acp",
        sites: &["claude.com", "claude.ai"],
        host: "localhost",
        port: None,
        path: "/callback",
    },
];

/// Not `Debug`: it holds the state.
#[derive(Clone)]
pub struct LoopbackReturn {
    /// `127.0.0.1` or `localhost`, as the sign-in wrote it.
    pub host: String,
    pub port: u16,
    pub path: String,
    redirect: String,
    state: String,
}

impl LoopbackReturn {
    /// The return `authorization_url` asks for: an https address with one
    /// `redirect_uri`, on this computer's loopback at an unprivileged port,
    /// and one `state` long enough to be a sign-in's own.
    pub fn asked_by(authorization_url: &str) -> Option<Self> {
        let authorization = Url::parse(authorization_url).ok()?;
        if authorization.scheme() != "https" || authorization.host().is_none() {
            return None;
        }
        let only = |name: &str| {
            let mut values = authorization
                .query_pairs()
                .filter(|(key, _)| key == name)
                .map(|(_, value)| value.into_owned());
            match (values.next(), values.next()) {
                (Some(value), None) => Some(value),
                _ => None,
            }
        };
        let state = only("state").filter(|state| state.chars().count() >= SHORTEST_STATE)?;
        let redirect_uri = only("redirect_uri")?;
        let redirect = Url::parse(&redirect_uri).ok()?;
        // As it was written, byte for byte: no other spelling of the host,
        // no default port dropped, nothing the parser had to tidy.
        let host = redirect.host_str().filter(|host| {
            redirect.as_str() == redirect_uri
                && redirect.scheme() == "http"
                && (*host == "127.0.0.1" || *host == "localhost")
                && redirect.username().is_empty()
                && redirect.password().is_none()
                && redirect.query().is_none()
                && redirect.fragment().is_none()
        })?;
        Some(Self {
            host: host.to_string(),
            port: redirect.port().filter(|port| *port >= 1024)?,
            path: redirect.path().to_string(),
            redirect: redirect_uri.clone(),
            state,
        })
    }

    /// [`Self::asked_by`], for `backend_id`'s own login and no other's.
    pub fn asked_by_agent(authorization_url: &str, backend_id: &str) -> Option<Self> {
        let login = AGENT_LOGINS
            .iter()
            .find(|login| login.backend_id == backend_id)?;
        let site = Url::parse(authorization_url).ok()?;
        let plain =
            site.username().is_empty() && site.password().is_none() && site.port().is_none();
        let asked = Self::asked_by(authorization_url)?;
        (plain
            && site
                .host_str()
                .is_some_and(|host| login.sites.contains(&host))
            && asked.host == login.host
            && login.port.is_none_or(|port| port == asked.port)
            && asked.path == login.path)
            .then_some(asked)
    }

    pub fn redirect(&self) -> &str {
        &self.redirect
    }

    /// The address to hand on when `path` and `query` are this sign-in's
    /// return: its path, its state, and a code or an error, each said once.
    /// Rebuilt from the four parts, so nothing else in it goes further.
    pub fn accept(&self, path: &str, query: &str) -> Option<String> {
        if !same_secret(path, &self.path) {
            return None;
        }
        let mut kept: Vec<(&str, String)> = Vec::new();
        for (key, value) in url::form_urlencoded::parse(query.as_bytes()) {
            let Some(name) = FORWARDED.iter().find(|name| **name == key) else {
                continue;
            };
            if kept.iter().any(|(seen, _)| seen == name) {
                return None;
            }
            kept.push((name, value.into_owned()));
        }
        let value = |name: &str| {
            kept.iter()
                .find(|(key, _)| *key == name)
                .map(|(_, value)| value.as_str())
        };
        if !value("state").is_some_and(|state| same_secret(state, &self.state)) {
            return None;
        }
        if value("code").is_none() && value("error").is_none() {
            return None;
        }
        let mut query = url::form_urlencoded::Serializer::new(String::new());
        for name in FORWARDED {
            if let Some(value) = value(name) {
                query.append_pair(name, value);
            }
        }
        Some(format!("{}?{}", self.redirect, query.finish()))
    }

    /// [`Self::accept`], of a whole address: what the app caught, or what the
    /// person pasted from their browser.
    pub fn accept_address(&self, address: &str) -> Option<String> {
        if address.len() > LONGEST_ADDRESS {
            return None;
        }
        let (redirect, query) = address.trim().split_once('?')?;
        let query = query.split_once('#').map_or(query, |(query, _)| query);
        (redirect == self.redirect)
            .then(|| self.accept(&self.path, query))
            .flatten()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const STATE: &str = "f057xH5Q4zUGcLwM2VehB89Czi7u2GkP";

    fn asking(redirect: &str, state: &str) -> String {
        Url::parse_with_params(
            "https://auth.example/oauth/authorize",
            [
                ("client_id", "agent"),
                ("redirect_uri", redirect),
                ("state", state),
            ],
        )
        .unwrap()
        .into()
    }

    /// The two shapes measured on 2026-12-22: Codex's and Claude Code's.
    #[test]
    fn an_agents_own_return_is_read_from_the_address_it_opens() {
        for (redirect, host, port, path) in [
            (
                "http://127.0.0.1:1455/auth/callback",
                "127.0.0.1",
                1455,
                "/auth/callback",
            ),
            (
                "http://localhost:33359/callback",
                "localhost",
                33359,
                "/callback",
            ),
        ] {
            let asked = LoopbackReturn::asked_by(&asking(redirect, STATE)).expect(redirect);
            assert_eq!((asked.host.as_str(), asked.port), (host, port));
            assert_eq!((asked.path.as_str(), asked.redirect()), (path, redirect));
        }
    }

    #[test]
    fn an_address_that_returns_anywhere_else_asks_for_no_return() {
        for redirect in [
            "http://127.0.0.1:80/callback",
            "http://127.0.0.1/callback",
            "https://localhost:4000/callback",
            "http://localhost.evil.example:4000/callback",
            "http://192.168.1.4:4000/callback",
            "http://0.0.0.0:4000/callback",
            "http://[::1]:4000/callback",
            "http://127.1:4000/callback",
            "http://LOCALHOST:4000/callback",
            "http://user@localhost:4000/callback",
            "http://localhost:4000/callback?next=x",
            "http://localhost:4000/callback#x",
        ] {
            assert!(
                LoopbackReturn::asked_by(&asking(redirect, STATE)).is_none(),
                "{redirect}"
            );
        }
        let good = "http://localhost:4000/callback";
        assert!(LoopbackReturn::asked_by(&asking(good, "short")).is_none());
        let asked = asking(good, STATE);
        assert!(LoopbackReturn::asked_by(&asked.replacen("https", "http", 1)).is_none());
        assert!(LoopbackReturn::asked_by(&format!("{asked}&state={STATE}")).is_none());
        assert!(
            LoopbackReturn::asked_by(&format!("{asked}&redirect_uri=http://localhost:4001/x"))
                .is_none()
        );
    }

    /// A desk writes the address; only the agent's own login is caught.
    #[test]
    fn an_agents_return_is_caught_only_for_its_own_login() {
        let at = |site: &str, redirect: &str| {
            asking(redirect, STATE).replacen("https://auth.example", site, 1)
        };
        let codex = "http://127.0.0.1:1455/auth/callback";
        let claude = "http://localhost:33359/callback";
        for (agent, site, redirect, caught) in [
            ("codex-acp", "https://auth.openai.com", codex, true),
            ("claude-acp", "https://claude.com", claude, true),
            ("claude-acp", "https://claude.ai", claude, true),
            // Another program's sign-in, under either agent's name.
            ("codex-acp", "https://accounts.google.com", codex, false),
            ("claude-acp", "https://github.com", claude, false),
            ("claude-acp", "https://auth.openai.com", codex, false),
            (
                "claude-acp",
                "https://claude.com.evil.example",
                claude,
                false,
            ),
            ("claude-acp", "https://claude.com:8443", claude, false),
            ("claude-acp", "https://github.com@claude.com", claude, false),
            (
                "codex-acp",
                "https://auth.openai.com",
                "http://127.0.0.1:1456/auth/callback",
                false,
            ),
            (
                "codex-acp",
                "https://auth.openai.com",
                "http://127.0.0.1:1455/",
                false,
            ),
            (
                "claude-acp",
                "https://claude.com",
                "http://127.0.0.1:33359/callback",
                false,
            ),
            ("grok-build", "https://claude.com", claude, false),
        ] {
            assert_eq!(
                LoopbackReturn::asked_by_agent(&at(site, redirect), agent).is_some(),
                caught,
                "{agent} {site} {redirect}"
            );
        }
    }

    #[test]
    fn only_this_sign_ins_return_is_accepted_and_only_its_four_parts_go_on() {
        let asked =
            LoopbackReturn::asked_by(&asking("http://localhost:4000/callback", STATE)).unwrap();
        let base = "http://localhost:4000/callback";
        assert_eq!(
            asked.accept_address(&format!(" {base}?extra=1&state={STATE}&code=a%26b#frag\n")),
            Some(format!("{base}?code=a%26b&state={STATE}"))
        );
        assert_eq!(
            asked.accept_address(&format!("{base}?error=access_denied&state={STATE}")),
            Some(format!("{base}?state={STATE}&error=access_denied"))
        );
        for address in [
            format!("{base}?code=a&state=another-sign-ins-state-entirely"),
            format!("{base}?code=a"),
            format!("{base}?state={STATE}"),
            format!("{base}?code=a&code=b&state={STATE}"),
            format!("http://localhost:4001/callback?code=a&state={STATE}"),
            format!("http://127.0.0.1:4000/callback?code=a&state={STATE}"),
            format!("{base}/../admin?code=a&state={STATE}"),
            format!("{base}?code={}&state={STATE}", "a".repeat(LONGEST_ADDRESS)),
            base.to_string(),
            String::new(),
        ] {
            assert!(asked.accept_address(&address).is_none(), "{address}");
        }
    }
}
