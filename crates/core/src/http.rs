//! HTTP access.
//!
//! A thin wrapper over a blocking `ureq` agent. Requests follow redirects (P3M redirects
//! downloads to a CDN), honour the usual proxy variables, and return errors that name the URL.

use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::time::Duration;

use crate::transfer::Transfers;

/// Largest response body rok reads into memory (package indexes are a few MB).
const MAX_BODY: u64 = 512 * 1024 * 1024;
/// Largest file rok downloads to disk (R itself is about 110 MB).
const MAX_DOWNLOAD: u64 = 4 * 1024 * 1024 * 1024;
const RETRY_DELAYS: [Duration; 2] = [Duration::from_millis(150), Duration::from_millis(450)];

#[derive(Debug, thiserror::Error)]
pub enum HttpError {
    #[error("Could not get {url} (HTTP {status}).")]
    Status { url: String, status: u16 },
    #[error(
        "Could not reach {url}: {source}\nCheck the network connection, and HTTPS_PROXY if you use a proxy."
    )]
    Transport {
        url: String,
        #[source]
        source: Box<ureq::Error>,
    },
    #[error("{path}: {source}")]
    Io {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
}

/// The result of a HEAD request: status and the headers rok looks at.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Head {
    pub status: u16,
    headers: Vec<(String, String)>,
}

impl Head {
    pub fn new(status: u16, headers: Vec<(String, String)>) -> Head {
        Head { status, headers }
    }

    /// A header value; names are case-insensitive.
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(name))
            .map(|(_, v)| v.as_str())
    }
}

/// A shareable HTTP client.
#[derive(Debug, Clone)]
pub struct Http {
    agent: ureq::Agent,
    /// The same settings, but redirects are returned instead of followed.
    no_redirect: ureq::Agent,
}

impl Default for Http {
    fn default() -> Self {
        Http::new()
    }
}

impl Http {
    pub fn new() -> Http {
        let config = |max_redirects: u32| {
            ureq::Agent::config_builder()
                .user_agent(format!("rok/{}", env!("CARGO_PKG_VERSION")))
                .timeout_connect(Some(Duration::from_secs(30)))
                .timeout_send_request(Some(Duration::from_secs(30)))
                .timeout_recv_response(Some(Duration::from_secs(30)))
                .timeout_global(Some(Duration::from_secs(600)))
                .proxy(ureq::Proxy::try_from_env())
                .http_status_as_error(false)
                .max_redirects(max_redirects)
                .build()
        };
        Http {
            agent: config(10).into(),
            no_redirect: config(0).into(),
        }
    }

    /// GET `url` and return the body. `user_agent` replaces the default User-Agent.
    pub fn get_bytes(&self, url: &str, user_agent: Option<&str>) -> Result<Vec<u8>, HttpError> {
        match user_agent {
            Some(ua) => self.get_with(url, &[("User-Agent", ua)]),
            None => self.get_with(url, &[]),
        }
    }

    /// GET `url` with extra headers (such as `Authorization`) and return the body.
    pub fn get_with(&self, url: &str, headers: &[(&str, &str)]) -> Result<Vec<u8>, HttpError> {
        retry(|| {
            let mut req = self.agent.get(url);
            for (k, v) in headers {
                req = req.header(*k, *v);
            }
            let mut resp = Self::success(url, req.call())?;
            resp.body_mut()
                .with_config()
                .limit(MAX_BODY)
                .read_to_vec()
                .map_err(|source| HttpError::Transport {
                    url: url.to_string(),
                    source: Box::new(source),
                })
        })
    }

    /// GET `url` with extra headers. Any status is returned, with the headers and the body
    /// (for an error, its explanation); only transport failures are errors.
    pub fn get_any(
        &self,
        url: &str,
        headers: &[(&str, &str)],
    ) -> Result<(Head, Vec<u8>), HttpError> {
        retry(|| {
            let transport = |source| HttpError::Transport {
                url: url.to_string(),
                source: Box::new(source),
            };
            let mut req = self.agent.get(url);
            for (k, v) in headers {
                req = req.header(*k, *v);
            }
            let mut resp = req.call().map_err(transport)?;
            let head = Self::head_from(&resp);
            let body = resp
                .body_mut()
                .with_config()
                .limit(MAX_BODY)
                .read_to_vec()
                .map_err(transport)?;
            Ok((head, body))
        })
    }

    /// GET `url` and return the body, reporting the progress to `transfers` as `name`.
    pub fn get_tracked(
        &self,
        url: &str,
        name: &str,
        transfers: &dyn Transfers,
    ) -> Result<Vec<u8>, HttpError> {
        let mut resp = retry(|| Self::success(url, self.agent.get(url).call()))?;
        transfers.start(name, resp.body().content_length());
        let mut reader = Tracked {
            inner: resp.body_mut().with_config().limit(MAX_BODY).reader(),
            name,
            transfers,
        };
        let mut body = Vec::new();
        reader
            .read_to_end(&mut body)
            .map_err(|e| HttpError::Transport {
                url: url.to_string(),
                source: Box::new(e.into()),
            })?;
        Ok(body)
    }

    /// GET `url` into the file `path` without holding the body in memory, reporting the
    /// progress to `transfers` as `name`. Returns the size.
    pub fn download(
        &self,
        url: &str,
        path: &Path,
        name: &str,
        transfers: &dyn Transfers,
    ) -> Result<u64, HttpError> {
        let mut resp = retry(|| Self::success(url, self.agent.get(url).call()))?;
        let io = |source| HttpError::Io {
            path: path.to_path_buf(),
            source,
        };
        let mut file = std::fs::File::create(path).map_err(io)?;
        transfers.start(name, resp.body().content_length());
        let mut reader = Tracked {
            inner: resp.body_mut().with_config().limit(MAX_DOWNLOAD).reader(),
            name,
            transfers,
        };
        let mut buf = [0u8; 64 * 1024];
        let mut size = 0u64;
        loop {
            let n = reader.read(&mut buf).map_err(|e| HttpError::Transport {
                url: url.to_string(),
                source: Box::new(e.into()),
            })?;
            if n == 0 {
                break;
            }
            file.write_all(&buf[..n]).map_err(io)?;
            size += n as u64;
        }
        file.sync_all().map_err(io)?;
        Ok(size)
    }

    /// The response, if the request went through and the status is a success.
    fn success(
        url: &str,
        result: Result<ureq::http::Response<ureq::Body>, ureq::Error>,
    ) -> Result<ureq::http::Response<ureq::Body>, HttpError> {
        let resp = result.map_err(|source| HttpError::Transport {
            url: url.to_string(),
            source: Box::new(source),
        })?;
        let status = resp.status().as_u16();
        if !(200..300).contains(&status) {
            return Err(HttpError::Status {
                url: url.to_string(),
                status,
            });
        }
        Ok(resp)
    }

    /// HEAD `url`. Any status is returned as a [`Head`]; only transport failures are errors.
    pub fn head(&self, url: &str, user_agent: Option<&str>) -> Result<Head, HttpError> {
        retry(|| {
            let mut req = self.agent.head(url);
            if let Some(ua) = user_agent {
                req = req.header("User-Agent", ua);
            }
            Self::head_of(url, req.call())
        })
    }

    /// GET `url` without following a redirect, returning the status and headers only. P3M
    /// answers a package request with a redirect whose headers say whether the file is a
    /// binary; this reads them in one round trip.
    pub fn get_headers(&self, url: &str, user_agent: Option<&str>) -> Result<Head, HttpError> {
        retry(|| {
            let mut req = self.no_redirect.get(url);
            if let Some(ua) = user_agent {
                req = req.header("User-Agent", ua);
            }
            Self::head_of(url, req.call())
        })
    }

    fn head_of(
        url: &str,
        result: Result<ureq::http::Response<ureq::Body>, ureq::Error>,
    ) -> Result<Head, HttpError> {
        let resp = result.map_err(|source| HttpError::Transport {
            url: url.to_string(),
            source: Box::new(source),
        })?;
        Ok(Self::head_from(&resp))
    }

    fn head_from(resp: &ureq::http::Response<ureq::Body>) -> Head {
        let headers = resp
            .headers()
            .iter()
            .filter_map(|(k, v)| Some((k.as_str().to_string(), v.to_str().ok()?.to_string())))
            .collect();
        Head {
            status: resp.status().as_u16(),
            headers,
        }
    }
}

/// A reader that reports each chunk it reads.
struct Tracked<'a, R> {
    inner: R,
    name: &'a str,
    transfers: &'a dyn Transfers,
}

impl<R: Read> Read for Tracked<'_, R> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        let n = self.inner.read(buf)?;
        if n > 0 {
            self.transfers.advance(self.name, n as u64);
        }
        Ok(n)
    }
}

fn retry<T>(mut f: impl FnMut() -> Result<T, HttpError>) -> Result<T, HttpError> {
    let mut delays = RETRY_DELAYS.iter();
    loop {
        match f() {
            Ok(v) => return Ok(v),
            Err(e) if is_transient(&e) => match delays.next() {
                Some(d) => std::thread::sleep(*d),
                None => return Err(e),
            },
            Err(e) => return Err(e),
        }
    }
}

fn is_transient(err: &HttpError) -> bool {
    match err {
        HttpError::Status { status, .. } => matches!(status, 502..=504),
        HttpError::Transport { source, .. } => match source.as_ref() {
            // The whole request took too long (10 min): trying again would only wait as long.
            ureq::Error::Timeout(t) => *t != ureq::Timeout::Global,
            ureq::Error::ConnectionFailed => true,
            ureq::Error::Io(io) => io.kind() != std::io::ErrorKind::ConnectionRefused,
            _ => false,
        },
        HttpError::Io { .. } => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn retries_only_transient_failures() {
        let transport = |e: ureq::Error| HttpError::Transport {
            url: "https://example.org".into(),
            source: Box::new(e),
        };
        let status = |status: u16| HttpError::Status {
            url: "https://example.org".into(),
            status,
        };
        assert!(is_transient(&status(503)));
        assert!(!is_transient(&status(404)));
        assert!(is_transient(&transport(ureq::Error::Timeout(
            ureq::Timeout::Connect
        ))));
        assert!(!is_transient(&transport(ureq::Error::Timeout(
            ureq::Timeout::Global
        ))));
        assert!(!is_transient(&transport(ureq::Error::Io(
            std::io::ErrorKind::ConnectionRefused.into()
        ))));
    }
}
