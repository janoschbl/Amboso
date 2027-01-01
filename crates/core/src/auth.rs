//! Sign-in through the browser: OAuth2 authorization code with PKCE and a loopback redirect.
//!
//! Every Forgejo registers a few public OAuth apps for command line tools. Using one of them means
//! nobody has to create an app or a token first. Forgejo ignores the port of a 127.0.0.1 redirect.

use std::io::{BufRead as _, BufReader, Read as _, Write as _};
use std::net::{TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use anyhow::{Context as _, Result, bail};
use base64::{Engine as _, engine::general_purpose::URL_SAFE_NO_PAD};
use sha2::{Digest as _, Sha256};
use url::Url;

use crate::api::{self, Tokens};
use crate::i18n::t;

/// Forgejo's built-in "tea" app, see `models/auth/oauth2.go`.
pub const CLIENT_ID: &str = "d57cb8c4-630c-4168-8324-ec79935e18d4";
const TIMEOUT: Duration = Duration::from_secs(600);

/// Accepts what people paste: no scheme, a trailing slash, or a link to some page.
pub fn parse_server(input: &str) -> Result<Url> {
    let input = input.trim();
    if input.is_empty() {
        bail!(t("Gib die Adresse deines Servers ein.", "Enter the address of your server."));
    }
    let with_scheme = if input.contains("://") {
        input.to_owned()
    } else {
        let host = input.split(['/', ':']).next().unwrap_or_default();
        let local = host == "localhost" || host.starts_with("127.");
        format!("{}://{input}", if local { "http" } else { "https" })
    };
    let mut url = Url::parse(&with_scheme)
        .ok()
        .filter(|url| matches!(url.scheme(), "http" | "https") && url.host_str().is_some())
        .context(t("Das ist keine gültige Adresse.", "That is not a valid address."))?;
    url.set_query(None);
    url.set_fragment(None);
    let _ = url.set_username("");
    let _ = url.set_password(None);
    let path = url.path().trim_end_matches('/').to_owned();
    url.set_path(&path);
    Ok(url)
}

pub struct Server {
    /// Without a trailing slash.
    pub base: String,
    /// The address Forgejo itself puts into links. Can differ from the one the user typed.
    pub issuer: String,
}

/// Find the Forgejo behind an address, walking up from a pasted page to the server's root.
pub fn discover(input: &str) -> Result<Server> {
    let mut url = parse_server(input)?;
    let mut last_error = None;
    loop {
        let base = url.as_str().trim_end_matches('/').to_owned();
        match api::get_json(&format!("{base}/.well-known/openid-configuration")) {
            Ok(config) => {
                let endpoint = config["authorization_endpoint"].as_str().unwrap_or_default();
                if let Some(issuer) = endpoint.strip_suffix("/login/oauth/authorize") {
                    return Ok(Server { base, issuer: issuer.to_owned() });
                }
            }
            Err(error) => last_error = Some(error),
        }
        if matches!(url.path(), "" | "/") {
            break;
        }
        let parent = url.path().rsplit_once('/').map_or("", |(parent, _)| parent).to_owned();
        url.set_path(&parent);
    }
    let message = t(
        "Dort antwortet kein Forgejo mit Browser-Anmeldung.",
        "No Forgejo with browser sign-in answers there.",
    );
    match last_error {
        Some(error) => Err(error.context(message)),
        None => bail!(message),
    }
}

fn random_token() -> Result<String> {
    let mut bytes = [0_u8; 32];
    getrandom::fill(&mut bytes).map_err(|error| anyhow::anyhow!("no randomness: {error}"))?;
    Ok(URL_SAFE_NO_PAD.encode(bytes))
}

/// A sign-in that waits for the browser to come back.
pub struct Attempt {
    /// The page to open in the browser.
    pub url: String,
    base: String,
    listener: TcpListener,
    redirect: String,
    verifier: String,
    state: String,
}

pub fn begin(server: &Server) -> Result<Attempt> {
    let listener = TcpListener::bind("127.0.0.1:0")?;
    listener.set_nonblocking(true)?;
    let redirect = format!("http://127.0.0.1:{}", listener.local_addr()?.port());
    let (verifier, state) = (random_token()?, random_token()?);
    let challenge = URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()));
    let url = Url::parse_with_params(
        &format!("{}/login/oauth/authorize", server.base),
        [
            ("client_id", CLIENT_ID),
            ("redirect_uri", &redirect),
            ("response_type", "code"),
            ("code_challenge_method", "S256"),
            ("code_challenge", &challenge),
            ("state", &state),
        ],
    )?;
    Ok(Attempt { url: url.into(), base: server.base.clone(), listener, redirect, verifier, state })
}

impl Attempt {
    /// Blocks until the user is back, `cancel` is set, or ten minutes pass. The page at the end
    /// leads to `back`, for apps that a link can bring to the front.
    pub fn wait(self, cancel: &AtomicBool, back: Option<&str>) -> Result<Tokens> {
        let started = Instant::now();
        let code = loop {
            if cancel.load(Ordering::Relaxed) {
                bail!(t("Anmeldung abgebrochen.", "Sign-in cancelled."));
            }
            if started.elapsed() > TIMEOUT {
                bail!(t("Die Anmeldung hat zu lange gedauert.", "Sign-in took too long."));
            }
            match self.listener.accept() {
                Ok((stream, _)) => {
                    if let Some(result) = answer(stream, &self.state, back) {
                        break result?;
                    }
                }
                Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                    std::thread::sleep(Duration::from_millis(80));
                }
                Err(error) => return Err(error.into()),
            }
        };
        api::token_request(
            &self.base,
            &[
                ("client_id", CLIENT_ID),
                ("grant_type", "authorization_code"),
                ("code", &code),
                ("code_verifier", &self.verifier),
                ("redirect_uri", &self.redirect),
            ],
        )
    }
}

/// `None` for requests that are not the redirect, such as a favicon or another local program.
fn answer(stream: TcpStream, state: &str, back: Option<&str>) -> Option<Result<String>> {
    stream.set_nonblocking(false).ok()?;
    stream.set_read_timeout(Some(Duration::from_secs(3))).ok()?;
    let mut line = String::new();
    BufReader::new(stream.try_clone().ok()?.take(16 * 1024)).read_line(&mut line).ok()?;
    let result = parse_redirect(&line, state);
    let (status, text) = match &result {
        Some(Ok(_)) if back.is_some() => ("200 OK", t("Du bist angemeldet.", "You are signed in.")),
        Some(Ok(_)) => (
            "200 OK",
            t(
                "Angemeldet. Du kannst diesen Tab schließen und zu Amboso zurückgehen.",
                "Signed in. You can close this tab and go back to Amboso.",
            ),
        ),
        Some(Err(_)) => ("400 Bad Request", t("Die Anmeldung wurde abgelehnt.", "Sign-in was declined.")),
        None => ("404 Not Found", ""),
    };
    // Browsers may want a tap before they leave for an app, so there is a link as well.
    let back = back.map_or(String::new(), |link| {
        format!(
            "<meta http-equiv=refresh content=\"0;url={link}\"><a class=back href=\"{link}\">{}</a>",
            t("Zurück zu Amboso", "Back to Amboso")
        )
    });
    let body = format!(
        "<!doctype html><meta charset=utf-8><title>Amboso</title><style>body{{background:#0f0f10;\
         color:#f4f4f5;font:18px/1.5 system-ui,sans-serif;display:grid;place-content:center;\
         height:100vh;margin:0}}p{{max-width:28em;padding:24px;margin:0}}.back{{margin:0 24px;padding:14px 28px;\
         border-radius:14px;background:#e08a5c;color:#0f0f10;font-weight:600;text-align:center;\
         text-decoration:none}}</style><meta name=viewport content=\"width=device-width\"><p>{text}</p>{back}"
    );
    let mut stream = stream;
    let _ = write!(
        stream,
        "HTTP/1.1 {status}\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\n\
         Connection: close\r\nReferrer-Policy: no-referrer\r\n\r\n{body}",
        body.len()
    );
    result
}

fn parse_redirect(request_line: &str, state: &str) -> Option<Result<String>> {
    let target = request_line.strip_prefix("GET ")?.split(' ').next()?;
    let url = Url::parse("http://127.0.0.1").ok()?.join(target).ok()?;
    let get =
        |key: &str| url.query_pairs().find(|(name, _)| name == key).map(|(_, value)| value.into_owned());
    // A wrong state is somebody else's request: ignore it instead of ending the sign-in.
    if get("state")? != state {
        return None;
    }
    if let Some(code) = get("code") {
        return Some(Ok(code));
    }
    let reason = get("error_description").or_else(|| get("error")).unwrap_or_default();
    Some(Err(anyhow::anyhow!("{} {reason}", t("Die Anmeldung wurde abgelehnt.", "Sign-in was declined."))))
}

#[cfg(test)]
mod tests {
    use super::{parse_redirect, parse_server};

    #[test]
    fn server_addresses_people_type() {
        for (input, expected) in [
            ("git.example.org", "https://git.example.org/"),
            ("  https://git.example.org/ ", "https://git.example.org/"),
            ("http://git.example.org:3000", "http://git.example.org:3000/"),
            ("127.0.0.1:3999", "http://127.0.0.1:3999/"),
            ("localhost:3000/", "http://localhost:3000/"),
            ("https://example.org/git/", "https://example.org/git"),
            ("https://u:p@example.org/a/b?x=1#y", "https://example.org/a/b"),
        ] {
            assert_eq!(parse_server(input).unwrap().as_str(), expected, "{input}");
        }
        for input in ["", "   ", "ftp://x.org", "https://", "a b"] {
            assert!(parse_server(input).is_err(), "{input}");
        }
    }

    #[test]
    fn redirect_needs_our_state() {
        let code = parse_redirect("GET /?code=a%2Bb&state=s1 HTTP/1.1\r\n", "s1");
        assert_eq!(code.unwrap().unwrap(), "a+b");
        assert!(parse_redirect("GET /?code=x&state=evil HTTP/1.1", "s1").is_none());
        assert!(parse_redirect("GET /?code=x HTTP/1.1", "s1").is_none());
        assert!(parse_redirect("GET /favicon.ico HTTP/1.1", "s1").is_none());
        assert!(parse_redirect("GET /?error=access_denied&state=s1 HTTP/1.1", "s1").unwrap().is_err());
        assert!(parse_redirect("", "s1").is_none());
    }
}
