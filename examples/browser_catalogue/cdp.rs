// Copyright 2026 yungSNAT
// SPDX-License-Identifier: Apache-2.0

//! The CDP connection and its deadline-bound socket.

use super::*;

// Tungstenite can perform several reads in one handshake or message. Refresh
// the timeout for each blocking operation so partial reads cannot extend it.
pub(super) struct DeadlineStream {
    stream: TcpStream,
    deadline: Instant,
    read_limit: Duration,
}

impl DeadlineStream {
    fn timeout(&self, limit: Duration) -> io::Result<Duration> {
        time_left(self.deadline)
            .map(|left| left.min(limit))
            .map_err(|_| io::ErrorKind::TimedOut.into())
    }
}

impl Read for DeadlineStream {
    fn read(&mut self, bytes: &mut [u8]) -> io::Result<usize> {
        self.stream
            .set_read_timeout(Some(self.timeout(self.read_limit)?))?;
        self.stream.read(bytes)
    }
}

impl Write for DeadlineStream {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.stream
            .set_write_timeout(Some(self.timeout(COMMAND_TIMEOUT)?))?;
        self.stream.write(bytes)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.stream.flush()
    }
}

/// One CDP connection. Events are handled whilst any command or wait reads the socket.
pub(super) struct Cdp {
    pub(super) socket: WebSocket<DeadlineStream>,
    sequence: u64,
    origin: String,
    completed_downloads: Vec<String>,
}

impl Cdp {
    pub(super) fn connect(endpoint: &str, origin: String, deadline: Instant) -> Outcome<Self> {
        let address: SocketAddr = endpoint
            .strip_prefix("ws://")
            .and_then(|rest| rest.split('/').next())
            .and_then(|address| address.parse::<SocketAddr>().ok())
            .filter(|address| address.ip().is_loopback())
            .ok_or_else(|| fail(format!("Unexpected DevTools endpoint: {endpoint}")))?;
        let handshake_deadline = deadline.min(Instant::now() + COMMAND_TIMEOUT);
        let stream = TcpStream::connect_timeout(&address, time_left(handshake_deadline)?);
        time_left(deadline)?;
        let handshake = tungstenite::client(
            endpoint,
            DeadlineStream {
                stream: stream?,
                deadline: handshake_deadline,
                read_limit: COMMAND_TIMEOUT,
            },
        );
        time_left(deadline)?;
        let (mut socket, _) =
            handshake.map_err(|error| fail(format!("WebSocket handshake: {error}")))?;
        socket.get_mut().deadline = deadline;
        socket.get_mut().read_limit = SOCKET_POLL;
        Ok(Self {
            socket,
            sequence: 0,
            origin,
            completed_downloads: Vec::new(),
        })
    }

    fn post(&mut self, method: &str, params: Value, session: Option<&str>) -> Outcome<u64> {
        self.sequence += 1;
        let mut message = json!({"id": self.sequence, "method": method, "params": params});
        if let Some(session) = session {
            message["sessionId"] = json!(session);
        }
        let sent = self.socket.send(Message::text(message.to_string()));
        time_left(self.socket.get_ref().deadline)?;
        sent?;
        Ok(self.sequence)
    }

    /// Read one message, answer or record events, and return a command reply.
    fn receive(&mut self) -> Outcome<Option<Value>> {
        let received = self.socket.read();
        time_left(self.socket.get_ref().deadline)?;
        let text = match received {
            Ok(Message::Text(text)) => text,
            Ok(_) => return Ok(None),
            Err(tungstenite::Error::Io(error))
                if matches!(
                    error.kind(),
                    io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut
                ) =>
            {
                return Ok(None);
            }
            Err(error) => return Err(error.into()),
        };
        let message: Value = serde_json::from_str(&text)?;
        if message.get("id").is_some() {
            return Ok(Some(message));
        }
        let params = &message["params"];
        match message["method"].as_str() {
            Some("Browser.downloadProgress") if params["state"] == "completed" => {
                if let Some(guid) = params["guid"].as_str() {
                    self.completed_downloads.push(guid.to_string());
                }
            }
            Some("Fetch.requestPaused") => {
                let allowed = params["request"]["url"]
                    .as_str()
                    .is_some_and(|url| url.starts_with(&self.origin));
                let (method, reply) = if allowed {
                    (
                        "Fetch.continueRequest",
                        json!({"requestId": params["requestId"]}),
                    )
                } else {
                    (
                        "Fetch.failRequest",
                        json!({"requestId": params["requestId"], "errorReason": "BlockedByClient"}),
                    )
                };
                let session = message["sessionId"].as_str();
                self.post(method, reply, session)?;
            }
            _ => {}
        }
        Ok(None)
    }

    pub(super) fn call(
        &mut self,
        method: &str,
        params: Value,
        session: Option<&str>,
    ) -> Outcome<Value> {
        let id = self.post(method, params, session)?;
        let until = Instant::now() + COMMAND_TIMEOUT;
        loop {
            if let Some(mut reply) = self.receive()?
                && reply["id"] == id
            {
                if let Some(error) = reply.get("error") {
                    return Err(fail(error.to_string()));
                }
                return Ok(reply["result"].take());
            }
            if Instant::now() >= until {
                return Err(fail(format!("CDP timeout: {method}")));
            }
        }
    }

    fn pump(&mut self, duration: Duration) -> Outcome<()> {
        let until = Instant::now() + duration;
        while Instant::now() < until {
            self.receive()?;
        }
        Ok(())
    }

    pub(super) fn evaluate(&mut self, session: &str, expression: &str) -> Outcome<Value> {
        let mut response = self.call(
            "Runtime.evaluate",
            json!({"expression": expression, "returnByValue": true, "awaitPromise": true}),
            Some(session),
        )?;
        if let Some(details) = response.get("exceptionDetails") {
            return Err(fail(details.to_string()));
        }
        Ok(response
            .pointer_mut("/result/value")
            .map(Value::take)
            .unwrap_or(Value::Null))
    }

    fn wait_for<T>(
        &mut self,
        label: &str,
        timeout: Duration,
        mut check: impl FnMut(&mut Self) -> Outcome<Option<T>>,
    ) -> Outcome<T> {
        let end = Instant::now() + timeout;
        while Instant::now() < end {
            if let Some(value) = check(self)? {
                return Ok(value);
            }
            self.pump(Duration::from_millis(40))?;
        }
        Err(fail(format!("Timed out: {label}")))
    }

    pub(super) fn wait_true(
        &mut self,
        session: &str,
        expression: &str,
        label: &str,
        timeout: Duration,
    ) -> Outcome<()> {
        self.wait_for(label, timeout, |cdp| {
            Ok((cdp.evaluate(session, expression)? == true).then_some(()))
        })
    }

    pub(super) fn frames(&mut self, session: &str) -> Outcome<()> {
        self.evaluate(
            session,
            "new Promise(r => requestAnimationFrame(() => requestAnimationFrame(r)))",
        )?;
        Ok(())
    }

    pub(super) fn key(&mut self, session: &str, value: &str) -> Outcome<()> {
        let vk = match value {
            "Tab" => 9,
            "Enter" => 13,
            "ArrowRight" => 39,
            "End" => 35,
            "Home" => 36,
            "p" => 80,
            _ => unreachable!("unmapped key {value}"),
        };
        let code = if value == "p" { "KeyP" } else { value };
        for kind in ["keyDown", "keyUp"] {
            self.call(
                "Input.dispatchKeyEvent",
                json!({"type": kind, "key": value, "code": code, "windowsVirtualKeyCode": vk, "nativeVirtualKeyCode": vk}),
                Some(session),
            )?;
        }
        self.frames(session)
    }

    pub(super) fn focus_state(&mut self, session: &str) -> Outcome<Value> {
        self.evaluate(
            session,
            r##"(() => {const cards=[...document.querySelectorAll('#grid > .card[tabindex="0"]')]; const a=document.activeElement; return {stops:cards.length,connected:a?.isConnected,activeCard:a===cards[0],pos:Number(a?.getAttribute('aria-posinset')),size:Number(a?.getAttribute('aria-setsize')),count:state.filtered.length};})()"##,
        )
    }

    pub(super) fn upload(&mut self, session: &str, path: &Path) -> Outcome<Value> {
        self.evaluate(
            session,
            r##"document.querySelector("#catalogue-tools").open=true;document.querySelector("#action-status").textContent="""##,
        )?;
        let document = self.call("DOM.getDocument", json!({}), Some(session))?;
        let found = self.call(
            "DOM.querySelector",
            json!({"nodeId": document["root"]["nodeId"], "selector": "#import-backup"}),
            Some(session),
        )?;
        self.call(
            "DOM.setFileInputFiles",
            json!({"nodeId": found["nodeId"], "files": [text(path)?]}),
            Some(session),
        )?;
        self.wait_true(
            session,
            r##"document.querySelector("#action-status").textContent.startsWith("Imported ")"##,
            "import",
            WAIT_TIMEOUT,
        )?;
        self.evaluate(
            session,
            r##"document.querySelector("#action-status").textContent"##,
        )
    }

    pub(super) fn download(
        &mut self,
        session: &str,
        downloads: &Path,
    ) -> Outcome<(PathBuf, Value)> {
        let previous = self.completed_downloads.len();
        self.evaluate(
            session,
            r##"document.querySelector("#export-favs").click()"##,
        )?;
        let guid = self.wait_for("download", WAIT_TIMEOUT, |cdp| {
            Ok(cdp.completed_downloads.get(previous).cloned())
        })?;
        let path = downloads.join(guid);
        let backup = serde_json::from_str(&fs::read_to_string(&path)?)?;
        Ok((path, backup))
    }
}
