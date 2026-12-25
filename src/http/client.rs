// Copyright 2026 yungSNAT
// SPDX-License-Identifier: Apache-2.0

//! The polite client: retries, backoff, rate limits and bounded downloads.

use super::*;

/// The exponential backoff, or longer if the server asked for longer.
fn backoff(attempt: u32, requested: Option<f64>) -> f64 {
    2f64.powi(attempt as i32).max(requested.unwrap_or(0.0))
}

fn retry_after(response: &dyn Response) -> Option<f64> {
    retry_after_seconds(&response.header("Retry-After")?, jiff::Timestamp::now())
}

pub struct Client {
    limiter: Arc<RateLimiter>,
    resolver: Arc<Resolver>,
    transport: Arc<Transport>,
    user_agent: String,
    clock: Arc<dyn Clock>,
}

impl Client {
    pub fn new(limiter: Arc<RateLimiter>) -> Client {
        Client::with_parts(
            limiter,
            default_resolver_for_build(),
            default_transport(),
            Arc::new(SystemClock::default()),
        )
    }

    pub fn with_parts(
        limiter: Arc<RateLimiter>,
        resolver: Arc<Resolver>,
        transport: Arc<Transport>,
        clock: Arc<dyn Clock>,
    ) -> Client {
        Client {
            limiter,
            resolver,
            transport,
            user_agent: USER_AGENT.into(),
            clock,
        }
    }

    fn follow_redirects(
        &self,
        url: &str,
        referer: Option<&str>,
    ) -> Result<Box<dyn Response>, Failure> {
        let mut current = url.to_string();
        let mut waited_on_429 = false;
        let mut hop = 0;
        loop {
            let target = validated_target(&current, &*self.resolver)
                .map_err(|e| Failure::Final(FetchError::Fetch(e)))?;
            let mut headers: Headers = vec![
                ("User-Agent".into(), self.user_agent.clone()),
                ("Host".into(), host_header(&target.hostname)),
            ];
            if let Some(referer) = referer.filter(|r| !r.is_empty()) {
                headers.push(("Referer".into(), referer.to_string()));
            }
            let send = || {
                self.limiter.wait(&target.hostname);
                (self.transport)(&target, &headers).map_err(|e| {
                    let text = match e {
                        TransportError::Proxy(m) | TransportError::Request(m) => m,
                    };
                    Failure::Retryable(format!("request failed for {}: {text}", target.url), None)
                })
            };
            let mut response = send()?;
            // One wait, so a repeated 429 still counts towards the seller's blocked streak.
            if response.status() == 429
                && !waited_on_429
                && let Some(wait) = retry_after(&*response)
            {
                waited_on_429 = true;
                drop(response);
                self.clock.sleep(wait);
                response = send()?;
            }
            let status = response.status();
            if matches!(status, 301 | 302 | 303 | 307 | 308) {
                let location =
                    pystr::strip(&response.header("Location").unwrap_or_default()).to_string();
                drop(response);
                if location.is_empty() {
                    return Err(Failure::Final(FetchError::Fetch(format!(
                        "redirect missing Location for {}",
                        target.url
                    ))));
                }
                if hop >= MAX_REDIRECTS {
                    return Err(Failure::Final(FetchError::Fetch(format!(
                        "too many redirects for {url}"
                    ))));
                }
                current = pyurl::urljoin(&target.url, &location).map_err(|_| {
                    Failure::Final(FetchError::Fetch(format!(
                        "refusing malformed URL: {location}"
                    )))
                })?;
                hop += 1;
                continue;
            }
            if matches!(status, 403 | 429 | 567) {
                return Err(Failure::Final(FetchError::Blocked(status)));
            }
            if (500..600).contains(&status) {
                let wait = if status == 503 {
                    retry_after(&*response)
                } else {
                    None
                };
                return Err(Failure::Retryable(
                    format!("HTTP {status} for {}", target.url),
                    wait,
                ));
            }
            if status != 200 {
                return Err(Failure::Final(FetchError::Fetch(format!(
                    "HTTP {status} for {}",
                    target.url
                ))));
            }
            return Ok(response);
        }
    }

    fn fetch_response(
        &self,
        url: &str,
        referer: Option<&str>,
    ) -> Result<Box<dyn Response>, FetchError> {
        let mut last_error = String::new();
        for attempt in 0..RETRIES {
            match self.follow_redirects(url, referer) {
                Ok(response) => return Ok(response),
                Err(Failure::Final(error)) => return Err(error),
                Err(Failure::Retryable(message, wait)) => {
                    last_error = message;
                    if attempt + 1 < RETRIES {
                        self.clock.sleep(backoff(attempt, wait));
                    }
                }
            }
        }
        Err(FetchError::Fetch(format!("gave up on {url}: {last_error}")))
    }

    /// A buffered GET, bounded to 8 MiB.
    pub fn get(&self, url: &str, referer: Option<&str>) -> Result<Page, FetchError> {
        let mut last_error = String::new();
        for attempt in 0..RETRIES {
            let (failure, wait) = match self.follow_redirects(url, referer) {
                Err(Failure::Final(error)) => return Err(error),
                Err(Failure::Retryable(message, wait)) => (message, wait),
                Ok(mut response) => {
                    let mut body = Vec::new();
                    let read = loop {
                        match response.next_chunk() {
                            Ok(None) => break Ok(()),
                            Ok(Some(chunk)) => {
                                if body.len() + chunk.len() > MAX_HTML_BYTES {
                                    return Err(FetchError::Fetch(format!(
                                        "HTML body exceeds {MAX_HTML_BYTES}-byte limit"
                                    )));
                                }
                                body.extend_from_slice(&chunk);
                            }
                            Err(e) => break Err(e),
                        }
                    };
                    match read {
                        Ok(()) => {
                            return Ok(Page {
                                status: response.status(),
                                content_type: response.header("Content-Type"),
                                content: body,
                            });
                        }
                        Err(e) => (format!("body read failed for {url}: {e}"), None),
                    }
                }
            };
            last_error = failure;
            if attempt + 1 < RETRIES {
                self.clock.sleep(backoff(attempt, wait));
            }
        }
        Err(FetchError::Fetch(format!("gave up on {url}: {last_error}")))
    }

    /// Ok(None) is a deterministic refusal (False); Err(stream) is retried.
    fn write_bounded_image(
        &self,
        response: &mut dyn Response,
        dest: &Path,
    ) -> Result<bool, String> {
        let mime = content_type(response);
        if !IMAGE_MIMES
            .iter()
            .any(|(_, mimes)| mimes.contains(&mime.as_str()))
        {
            return Ok(false);
        }
        if let Some(declared) = response.header("Content-Length") {
            match pystr::parse_int(&declared) {
                Some(n) if (0..=i128::from(MAX_IMAGE_BYTES)).contains(&n) => {}
                _ => return Ok(false),
            }
        }
        let parent = dest.parent().unwrap_or(Path::new("."));
        if pyerr::mkdir_parents(parent).is_err() {
            return Ok(false);
        }
        let name = dest
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        let Ok((tmp, mut file)) = crate::storage::create_temp(parent, &format!("{name}."), ".tmp")
        else {
            return Ok(false);
        };
        let outcome = (|| -> Result<bool, String> {
            use std::io::Write;
            let mut observed: u64 = 0;
            loop {
                match response.next_chunk() {
                    Ok(None) => break,
                    Ok(Some(chunk)) => {
                        if chunk.is_empty() {
                            continue;
                        }
                        observed += chunk.len() as u64;
                        // Too large, or not stored: either way no image.
                        if observed > MAX_IMAGE_BYTES || file.write_all(&chunk).is_err() {
                            return Ok(false);
                        }
                    }
                    Err(e) => return Err(e),
                }
            }
            drop(file);
            if observed == 0 {
                return Ok(false);
            }
            if verify_image(&tmp, &mime).is_err() || covers::resize_cover(&tmp).is_err() {
                return Ok(false);
            }
            Ok(std::fs::rename(&tmp, dest).is_ok())
        })();
        if outcome != Ok(true) {
            let _ = std::fs::remove_file(&tmp);
        }
        outcome
    }

    /// Fetch a bounded image into dest atomically. Ok(false) means this
    /// attempt failed, not that dest is absent.
    pub fn download(
        &self,
        url: &str,
        dest: &Path,
        referer: Option<&str>,
    ) -> Result<bool, FetchError> {
        for attempt in 0..RETRIES {
            let mut response = match self.fetch_response(url, referer) {
                Ok(response) => response,
                Err(FetchError::Blocked(status)) => return Err(FetchError::Blocked(status)),
                Err(FetchError::Fetch(_)) => return Ok(false),
            };
            match self.write_bounded_image(&mut *response, dest) {
                Ok(result) => return Ok(result),
                Err(_) => {
                    if attempt + 1 < RETRIES {
                        self.clock.sleep(2f64.powi(attempt as i32));
                    }
                }
            }
        }
        Ok(false)
    }
}

/// `_verify_image`: decodable within bounds, and the MIME matches.
pub fn verify_image(path: &Path, mime: &str) -> Result<(), String> {
    let opened = covers::open(path).map_err(|e| e.to_string())?;
    if opened.width == 0 || opened.height == 0 {
        return Err("image has invalid dimensions".into());
    }
    if opened.width > 8192 || opened.height > 8192 {
        return Err("image dimensions exceed limit".into());
    }
    if u64::from(opened.width) * u64::from(opened.height) > 20_000_000 {
        return Err("image pixel count exceeds limit".into());
    }
    let allowed = IMAGE_MIMES
        .iter()
        .find(|(format, _)| *format == opened.format_name())
        .is_some_and(|(_, mimes)| mimes.contains(&mime));
    if !allowed {
        return Err("image MIME does not match decoded format".into());
    }
    opened
        .decode()
        .map(|_| ())
        .map_err(|e| format!("invalid image: {e}"))
}
