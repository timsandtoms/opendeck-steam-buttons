//! HTTPS GET requests. Behind a trait so the tests can stand in for Steam's and SteamGridDB's servers.

use std::future::Future;
use std::pin::Pin;
use std::time::Duration;

pub type LocalFut<'a, T> = Pin<Box<dyn Future<Output = T> + 'a>>;

#[derive(Debug, Clone)]
pub struct Resp {
    pub status: u16,
    /// Header names in lowercase.
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

impl Resp {
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers.iter().find(|(k, _)| k.eq_ignore_ascii_case(name)).map(|(_, v)| v.as_str())
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum HttpErr {
    /// Could not connect, timed out, or the connection broke.
    Network(String),
    /// The answer was bigger than allowed.
    TooLarge,
}

impl std::fmt::Display for HttpErr {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            HttpErr::Network(m) => write!(f, "{m}"),
            HttpErr::TooLarge => write!(f, "response too large"),
        }
    }
}

/// One GET, following no redirects.
pub trait Http {
    fn get<'a>(&'a self, url: &'a str, headers: &'a [(&'a str, String)], timeout_ms: u64, max_bytes: usize) -> LocalFut<'a, Result<Resp, HttpErr>>;
}

/// The real thing.
pub struct NetHttp {
    client: Option<reqwest::Client>,
}

impl NetHttp {
    pub fn new() -> Self {
        let client = reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .connect_timeout(Duration::from_secs(10))
            .build()
            .ok();
        NetHttp { client }
    }
}

impl Http for NetHttp {
    fn get<'a>(&'a self, url: &'a str, headers: &'a [(&'a str, String)], timeout_ms: u64, max_bytes: usize) -> LocalFut<'a, Result<Resp, HttpErr>> {
        Box::pin(async move {
            let Some(client) = &self.client else { return Err(HttpErr::Network("no HTTPS support".into())) };
            let mut req = client.get(url).timeout(Duration::from_millis(timeout_ms));
            for (k, v) in headers {
                req = req.header(*k, v.as_str());
            }
            let mut res = req.send().await.map_err(|e| HttpErr::Network(describe(e)))?;
            let status = res.status().as_u16();
            let headers = res
                .headers()
                .iter()
                .map(|(k, v)| (k.as_str().to_ascii_lowercase(), String::from_utf8_lossy(v.as_bytes()).into_owned()))
                .collect();
            let mut body = Vec::new();
            loop {
                match res.chunk().await {
                    Ok(Some(c)) => {
                        if body.len() + c.len() > max_bytes {
                            return Err(HttpErr::TooLarge);
                        }
                        body.extend_from_slice(&c);
                    }
                    Ok(None) => break,
                    Err(e) => return Err(HttpErr::Network(describe(e))),
                }
            }
            Ok(Resp { status, headers, body })
        })
    }
}

/// What went wrong, without the address: Steam's has the person's API key in it, and this text
/// ends up in the panel and in OpenDeck's log.
fn describe(e: reqwest::Error) -> String {
    let e = e.without_url();
    if e.is_timeout() {
        "timeout".into()
    } else {
        let mut s = e.to_string();
        let mut src = std::error::Error::source(&e);
        while let Some(inner) = src {
            s.push_str(": ");
            s.push_str(&inner.to_string());
            src = inner.source();
        }
        s
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn errors_never_contain_the_address_because_it_can_hold_a_key() {
        #[allow(deprecated)]
        let _ = rustls::crypto::ring::default_provider().install_default();
        let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        let err = rt.block_on(NetHttp::new().get("http://127.0.0.1:1/?key=SECRET", &[], 5000, 1000)).unwrap_err();
        assert!(matches!(&err, HttpErr::Network(m) if !m.is_empty() && !m.contains("SECRET")), "{err}");
    }
}

#[cfg(test)]
pub mod fake {
    //! A stand-in for the network: answers from a list of rules, and records what was asked.
    use super::*;
    use std::cell::RefCell;

    pub type Rule = Box<dyn Fn(&str, &[(&str, String)]) -> Option<Result<Resp, HttpErr>>>;

    #[derive(Default)]
    pub struct FakeHttp {
        pub rules: RefCell<Vec<Rule>>,
        pub calls: RefCell<Vec<(String, Vec<(String, String)>)>>,
        /// Milliseconds each answer takes.
        pub delay_ms: u64,
    }

    pub fn ok(status: u16, body: impl Into<Vec<u8>>) -> Result<Resp, HttpErr> {
        Ok(Resp { status, headers: vec![], body: body.into() })
    }

    impl FakeHttp {
        pub fn on(&self, f: impl Fn(&str, &[(&str, String)]) -> Option<Result<Resp, HttpErr>> + 'static) {
            self.rules.borrow_mut().push(Box::new(f));
        }
        pub fn urls(&self) -> Vec<String> {
            self.calls.borrow().iter().map(|(u, _)| u.clone()).collect()
        }
    }

    impl Http for FakeHttp {
        fn get<'a>(&'a self, url: &'a str, headers: &'a [(&'a str, String)], _timeout_ms: u64, max_bytes: usize) -> LocalFut<'a, Result<Resp, HttpErr>> {
            Box::pin(async move {
                self.calls.borrow_mut().push((url.to_string(), headers.iter().map(|(k, v)| (k.to_string(), v.clone())).collect()));
                if self.delay_ms > 0 {
                    tokio::time::sleep(Duration::from_millis(self.delay_ms)).await;
                }
                for rule in self.rules.borrow().iter() {
                    if let Some(r) = rule(url, headers) {
                        if let Ok(resp) = &r {
                            if resp.body.len() > max_bytes {
                                return Err(HttpErr::TooLarge);
                            }
                        }
                        return r;
                    }
                }
                Ok(Resp { status: 404, headers: vec![], body: vec![] })
            })
        }
    }
}
