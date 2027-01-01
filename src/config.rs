use std::net::{Ipv4Addr, Ipv6Addr};
use std::path::PathBuf;
use std::{env, fmt, fs, io};

use serde::{Deserialize, Deserializer, de};

use crate::diagnostics::{Diagnostic, Family};

#[derive(Clone, Default, Deserialize)]
pub(crate) struct Token(String);

impl Token {
    fn is_valid(&self) -> bool {
        !self.0.is_empty() && !self.0.chars().any(|c| c.is_whitespace() || c.is_control())
    }
}

impl From<String> for Token {
    fn from(value: String) -> Self {
        Self(value)
    }
}

impl fmt::Debug for Token {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("[REDACTED]")
    }
}

pub(crate) struct RemoteConfig {
    api_url: String,
    token: Token,
}

impl fmt::Debug for RemoteConfig {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("RemoteConfig")
            .field("api_url", &"[REDACTED]")
            .field("token", &self.token)
            .finish()
    }
}

impl RemoteConfig {
    pub fn api_url(&self) -> &str {
        self.api_url.trim_end_matches('/')
    }

    pub fn authorization(&self) -> Result<ureq::http::HeaderValue, Diagnostic> {
        let mut header = ureq::http::HeaderValue::from_str(&format!("Bearer {}", self.token.0))
            .map_err(|_| {
                Diagnostic::new(Family::Auth, "invalid-token", "Invalid Studio API token.")
            })?;
        header.set_sensitive(true);
        Ok(header)
    }

    // Redact after decoding JSON so escaped token characters cannot bypass it.
    pub fn redact(&self, value: &str) -> String {
        value.replace(&self.token.0, "[REDACTED]")
    }

    pub fn contains_token(&self, value: &str) -> bool {
        value.contains(&self.token.0)
    }

    pub fn valid_preview_url(&self, url: &str) -> bool {
        // Never print a grant that embeds the API credential, even in an encoded query.
        if !valid_http_url(url) || self.contains_token(url) {
            return false;
        }
        let Some((prefix, rest)) = url.split_once('%') else {
            return true;
        };
        let mut decoded = prefix.as_bytes().to_vec();
        for escape in rest.split('%') {
            // valid_http_url already checked that each escape starts with two hex digits.
            let (hex, tail) = escape.split_at(2);
            decoded.push(u8::from_str_radix(hex, 16).unwrap());
            decoded.extend_from_slice(tail.as_bytes());
        }
        !self.contains_token(&String::from_utf8_lossy(&decoded))
    }

    pub fn resolve(api_url: Option<String>, token: Option<Token>) -> Result<Self, Diagnostic> {
        let api_url = api_url.or_else(|| env_value("WEBFLARE_API_URL"));
        let token = token.or_else(|| env_value("WEBFLARE_API_TOKEN").map(Token));
        let file = if api_url.is_none() || token.is_none() {
            ConfigFile::load()?
        } else {
            ConfigFile::default()
        };

        let config = Self {
            api_url: api_url.or(file.api_url).unwrap_or_default(),
            token: token.or(file.token).unwrap_or_default(),
        };
        if !valid_api_url(&config.api_url) {
            return Err(Diagnostic::new(
                Family::Config,
                "invalid-api-url",
                "A valid Studio API URL is required.",
            )
            .with_hint(
                "Set --api-url or WEBFLARE_API_URL to an HTTPS base URL. \
                 HTTP is allowed only for localhost, 127.0.0.1 or [::1].",
            ));
        }
        if !config.token.is_valid() {
            return Err(Diagnostic::new(
                Family::Auth,
                "invalid-token",
                "A Studio API token is required.",
            )
            .with_hint(
                "Set WEBFLARE_API_TOKEN or pass --token with a non-empty token without whitespace.",
            ));
        }
        Ok(config)
    }
}

// A supplied non-Unicode value must fail validation, not fall back to another source.
fn env_value(name: &str) -> Option<String> {
    env::var_os(name).map(|value| value.into_string().unwrap_or_default())
}

#[derive(Default)]
struct ConfigFile {
    api_url: Option<String>,
    token: Option<Token>,
}

impl fmt::Debug for ConfigFile {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ConfigFile")
            .field("api_url", &self.api_url.as_ref().map(|_| "[REDACTED]"))
            .field("token", &self.token)
            .finish()
    }
}

impl<'de> Deserialize<'de> for ConfigFile {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct ConfigVisitor;

        impl<'de> de::Visitor<'de> for ConfigVisitor {
            type Value = ConfigFile;

            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("a configuration object")
            }

            fn visit_map<M: de::MapAccess<'de>>(self, mut map: M) -> Result<ConfigFile, M::Error> {
                let mut file = ConfigFile::default();
                // Only omitted fields are optional. Read present values as strings,
                // so JSON null cannot silently fall back to another source.
                while let Some(key) = map.next_key::<String>()? {
                    match key.as_str() {
                        "api_url" | "apiUrl" if file.api_url.is_none() => {
                            file.api_url = Some(map.next_value()?);
                        }
                        "token" if file.token.is_none() => file.token = Some(map.next_value()?),
                        _ => return Err(de::Error::custom("unknown or duplicate config field")),
                    }
                }
                Ok(file)
            }
        }

        // A derived struct deserializer also accepts positional arrays.
        deserializer.deserialize_map(ConfigVisitor)
    }
}

impl ConfigFile {
    fn load() -> Result<Self, Diagnostic> {
        let explicit = env::var_os("WEBFLARE_CONFIG").map(PathBuf::from);
        let optional = explicit.is_none();
        let Some(path) = explicit.or_else(default_path) else {
            return Ok(Self::default());
        };

        let read_error = |error: io::Error| {
            let mut diagnostic = Diagnostic::new(
                Family::Config,
                "read-config",
                format!("Cannot read configuration: {error}"),
            )
            .with_hint("Check the configuration file path and permissions.");
            diagnostic.file = Some(path.display().to_string().into());
            diagnostic
        };
        let invalid_config = || {
            let mut diagnostic = Diagnostic::new(
                Family::Config,
                "invalid-config",
                "Invalid Studio configuration file.",
            )
            .with_hint(
                "Use a regular file containing a JSON object with api_url and token string fields.",
            );
            diagnostic.file = Some(path.display().to_string().into());
            diagnostic
        };
        // Opening a FIFO can block, and Windows may refuse to open a directory.
        match fs::metadata(&path) {
            Ok(metadata) if !metadata.is_file() => return Err(invalid_config()),
            Ok(_) => {}
            Err(error) if optional && error.kind() == io::ErrorKind::NotFound => {
                return Ok(Self::default());
            }
            Err(error) => return Err(read_error(error)),
        }
        let file = fs::File::open(&path).map_err(read_error)?;
        // Recheck the opened file in case the path changed.
        if !file.metadata().map_err(read_error)?.is_file() {
            return Err(invalid_config());
        }
        serde_json::from_reader(io::BufReader::new(file)).map_err(|error| {
            if error.is_io() {
                return read_error(error.into());
            }
            // Serde's error text can quote file contents, including credentials.
            let mut diagnostic = invalid_config();
            diagnostic.line = Some(error.line());
            diagnostic.column = Some(error.column());
            diagnostic
        })
    }
}

fn default_path() -> Option<PathBuf> {
    #[cfg(windows)]
    let dir = env::var_os("APPDATA").map(PathBuf::from);
    #[cfg(target_os = "macos")]
    let dir =
        env::var_os("HOME").map(|home| PathBuf::from(home).join("Library/Application Support"));
    #[cfg(not(any(windows, target_os = "macos")))]
    let dir = env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .filter(|path| path.is_absolute())
        .or_else(|| env::var_os("HOME").map(|home| PathBuf::from(home).join(".config")));

    dir.filter(|dir| dir.is_absolute())
        .map(|dir| dir.join("webflare-studio/config.json"))
}

// Check the authority without resolving DNS or sending credentials.
fn valid_api_url(url: &str) -> bool {
    !url.contains('?') && valid_http_url(url)
}

fn valid_http_url(url: &str) -> bool {
    let Some((scheme, rest)) = url.split_once("://") else {
        return false;
    };
    if !(scheme.eq_ignore_ascii_case("https") || scheme.eq_ignore_ascii_case("http"))
        || rest.contains(['#', '\\', '"', '<', '>', '|', '^', '`', '{', '}'])
        || rest.chars().any(|c| c.is_whitespace() || c.is_control())
    {
        return false;
    }

    let (authority, path) = rest.split_once(['/', '?']).unwrap_or((rest, ""));
    for escape in path.split('%').skip(1) {
        let [first, second, ..] = escape.as_bytes() else {
            return false;
        };
        if !first.is_ascii_hexdigit() || !second.is_ascii_hexdigit() {
            return false;
        }
    }
    let host = match authority.rsplit_once(':') {
        Some((host, port)) if !authority.ends_with(']') => {
            if !port.bytes().all(|b| b.is_ascii_digit()) || !matches!(port.parse::<u16>(), Ok(1..))
            {
                return false;
            }
            host
        }
        _ => authority,
    };
    if scheme.eq_ignore_ascii_case("http") {
        return host.eq_ignore_ascii_case("localhost") || matches!(host, "127.0.0.1" | "[::1]");
    }
    if let Some(ip) = host.strip_prefix('[').and_then(|s| s.strip_suffix(']')) {
        return ip.parse::<Ipv6Addr>().is_ok();
    }
    if host.bytes().all(|b| b.is_ascii_digit() || b == b'.') {
        return host.parse::<Ipv4Addr>().is_ok();
    }
    let host = host.strip_suffix('.').unwrap_or(host);
    host.len() <= 253
        && host.split('.').all(|label| {
            (1..=63).contains(&label.len())
                && !label.starts_with('-')
                && !label.ends_with('-')
                && label
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'-')
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_http_base_urls_with_a_valid_host_and_port_are_accepted() {
        for url in [
            "https://example.com",
            "http://localhost:8080/api/v1/",
            "http://127.0.0.1",
            "https://[::1]:443",
            "http://[::1]",
            "http://[::1]:8080/studio",
            "HTTP://LOCALHOST:5000",
            "HTTPS://example.org/",
        ] {
            assert!(valid_api_url(url), "{url}");
        }
        for url in [
            "",
            "example.com",
            "ftp://example.com",
            "http://",
            "http://example.com",
            "http://localhost.example.com",
            "http://localhost@example.com",
            "http://127.0.0.1.example.com",
            "http://192.168.0.1:8080",
            "http://[::2]:8080",
            "https:///path",
            "https://:443",
            "http://bad host",
            "https://user@example.com",
            "https://example.org:65536",
            "http://localhost:abc",
            "https://[::",
            "https://256.0.0.1",
            "http://a..b",
            "https://example.com?query",
            "https://example.com/#fragment",
            "https://example.com/a|b",
        ] {
            assert!(!valid_api_url(url), "{url}");
        }
    }

    #[test]
    fn paths_require_complete_hex_percent_escapes() {
        for path in ["/api/v1%20test", "/a%2Fb", "/%2f%AF"] {
            assert!(
                valid_api_url(&format!("https://example.com{path}")),
                "{path}"
            );
        }
        for path in ["/a%", "/a%GG", "/a%2", "/%20%2Z", "/%é"] {
            assert!(
                !valid_api_url(&format!("https://example.com{path}")),
                "{path}"
            );
        }
        assert!(!valid_api_url("http://[::1]/a%2"));
        assert!(!valid_api_url("http://127.0.0.1/a%2"));
    }

    #[test]
    fn debug_output_redacts_urls_and_tokens_even_before_validation() {
        let file: ConfigFile = serde_json::from_str(
            r#"{"api_url":"https://user:secret@example.com?key=query-value","token":"test-value"}"#,
        )
        .unwrap();
        let file_debug = format!("{file:?}");
        let config = RemoteConfig {
            api_url: file.api_url.unwrap(),
            token: file.token.unwrap(),
        };
        for debug in [file_debug, format!("{config:?}")] {
            assert!(debug.contains("[REDACTED]"));
            for sensitive in ["user:secret", "example.com", "query-value", "test-value"] {
                assert!(!debug.contains(sensitive));
            }
        }
    }
}
