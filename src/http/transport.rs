// Copyright 2026 yungSNAT
// SPDX-License-Identifier: Apache-2.0

//! The real transport: pinned connections over rustls.

use super::*;

// --- The real transport: pinned connections over rustls. ---

#[derive(Debug)]
struct PinnedResolver {
    addr: std::net::SocketAddr,
}

impl ureq::unversioned::resolver::Resolver for PinnedResolver {
    fn resolve(
        &self,
        _uri: &ureq::http::Uri,
        _config: &ureq::config::Config,
        _timeout: ureq::unversioned::transport::NextTimeout,
    ) -> Result<ureq::unversioned::resolver::ResolvedSocketAddrs, ureq::Error> {
        let mut addrs = self.empty();
        addrs.push(self.addr);
        Ok(addrs)
    }
}

/// Most-recently-used cache: entries per key, the oldest evicted past `max`.
pub struct Lru<V> {
    max: usize,
    entries: Vec<((String, String, u16), V)>,
}

impl<V: Clone> Lru<V> {
    pub const fn new(max: usize) -> Lru<V> {
        Lru {
            max,
            entries: Vec::new(),
        }
    }

    /// The cached value for `key`, or a new one from `make`; Err from
    /// `make` is returned and nothing is cached.
    pub fn get_or_insert<E>(
        &mut self,
        key: (String, String, u16),
        make: impl FnOnce() -> Result<V, E>,
    ) -> Result<(V, Vec<V>), E> {
        if let Some(index) = self.entries.iter().position(|(k, _)| *k == key) {
            let entry = self.entries.remove(index);
            let value = entry.1.clone();
            self.entries.push(entry);
            return Ok((value, Vec::new()));
        }
        let value = make()?;
        self.entries.push((key, value.clone()));
        let mut evicted = Vec::new();
        while self.entries.len() > self.max {
            evicted.push(self.entries.remove(0).1);
        }
        Ok((value, evicted))
    }

    pub fn remove(&mut self, key: &(String, String, u16)) -> Option<V> {
        let index = self.entries.iter().position(|(k, _)| k == key)?;
        Some(self.entries.remove(index).1)
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }
}

thread_local! {
    /// Agents per (hostname, address, port), so a worker reuses keep-alive
    /// connections. The key includes the validated address: a host that
    /// resolves elsewhere gets a new agent pinned there.
    static AGENTS: RefCell<Lru<ureq::Agent>> = const { RefCell::new(Lru::new(MAX_AGENTS_PER_THREAD)) };
}
pub const MAX_AGENTS_PER_THREAD: usize = 4;

/// The configuration every pinned agent uses: no proxy, no automatic
/// redirects, no cookies (the cookies feature is off), HTTPS only.
pub fn agent_config() -> ureq::config::Config {
    ureq::Agent::config_builder()
        .proxy(None)
        .max_redirects(0)
        .http_status_as_error(false)
        .https_only(true)
        .user_agent(ureq::config::AutoHeaderValue::None)
        .accept(ureq::config::AutoHeaderValue::None)
        .accept_encoding(ureq::config::AutoHeaderValue::None)
        .timeout_connect(Some(TIMEOUT))
        .timeout_recv_response(Some(TIMEOUT))
        .timeout_recv_body(Some(Duration::from_secs(120)))
        .build()
}

fn pinned_agent(target: &Target, ip: &str) -> Result<ureq::Agent, TransportError> {
    let key = (target.hostname.clone(), ip.to_string(), target.port);
    let addr: std::net::IpAddr = ip
        .parse()
        .map_err(|_| TransportError::Request(format!("bad address {ip}")))?;
    let port = target.port;
    AGENTS.with(|cache| {
        cache
            .borrow_mut()
            .get_or_insert(key, || {
                Ok(ureq::Agent::with_parts(
                    agent_config(),
                    ureq::unversioned::transport::DefaultConnector::default(),
                    PinnedResolver {
                        addr: std::net::SocketAddr::new(addr, port),
                    },
                ))
            })
            .map(|(agent, _evicted)| agent)
    })
}

fn drop_agent(target: &Target, ip: &str) {
    let key = (target.hostname.clone(), ip.to_string(), target.port);
    AGENTS.with(|cache| cache.borrow_mut().remove(&key));
}

pub(super) struct UreqResponse {
    pub(super) status: u16,
    pub(super) headers: Vec<(String, String)>,
    pub(super) reader: Box<dyn Read + Send>,
}

impl Response for UreqResponse {
    fn status(&self) -> u16 {
        self.status
    }

    fn header(&self, name: &str) -> Option<String> {
        self.headers
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(name))
            .map(|(_, v)| v.clone())
    }

    fn next_chunk(&mut self) -> Result<Option<Vec<u8>>, String> {
        let mut buffer = vec![0u8; 65536];
        match self.reader.read(&mut buffer) {
            Ok(0) => Ok(None),
            Ok(n) => {
                buffer.truncate(n);
                Ok(Some(buffer))
            }
            Err(e) => Err(e.to_string()),
        }
    }
}

pub(super) fn open_pinned_to(
    target: &Target,
    ip: &str,
    headers: &Headers,
) -> Result<Box<dyn Response>, TransportError> {
    let agent = pinned_agent(target, ip)?;
    let mut request = agent.get(&target.url);
    for (name, value) in headers {
        if name.eq_ignore_ascii_case("Host") {
            continue;
        }
        request = request.header(name.as_str(), value.as_str());
    }
    request = request
        .header("Accept-Encoding", "gzip, deflate")
        .header("Accept", "*/*")
        .header("Connection", "keep-alive");
    request.call().map(ureq_response).map_err(|e| {
        drop_agent(target, ip);
        TransportError::Request(e.to_string())
    })
}
