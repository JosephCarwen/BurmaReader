//! HTTP-клиент источников: TLS Windows (schannel) с системными корневыми сертификатами,
//! прокси из настроек Windows, сжатие gzip. Агент создаётся при первом запросе, не при запуске.

use std::sync::OnceLock;
use std::time::Duration;

use base64::Engine;
use ureq::Agent;
use ureq::tls::{RootCerts, TlsConfig, TlsProvider};

use crate::error::{Error, Result};

/// Ответ-текст (JSON, лента) — не больше 8 МБ.
const TEXT_LIMIT: u64 = 8 << 20;
/// Картинка обложки — не больше 16 МБ.
pub const IMAGE_LIMIT: u64 = 16 << 20;

const JSON: &str = "application/json";
const XML: &str = "application/atom+xml, application/xml;q=0.9, */*;q=0.5";

/// HTTP Basic для своего каталога: заголовок уходит только на его хост.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Auth {
    host: String,
    header: String,
}

fn agent() -> &'static Agent {
    static AGENT: OnceLock<Agent> = OnceLock::new();
    AGENT.get_or_init(|| {
        let tls = TlsConfig::builder()
            .provider(TlsProvider::NativeTls)
            .root_certs(RootCerts::PlatformVerifier)
            .build();
        Agent::config_builder()
            .tls_config(tls)
            .timeout_connect(Some(Duration::from_secs(8)))
            .timeout_global(Some(Duration::from_secs(25)))
            .user_agent(concat!("BurmaReader/", env!("CARGO_PKG_VERSION")))
            .build()
            .into()
    })
}

/// GET: тело (не больше `limit`) и тип содержимого.
pub fn get(
    url: &str,
    accept: &str,
    auth: Option<&Auth>,
    limit: u64,
) -> Result<(Vec<u8>, Option<String>)> {
    let mut request = agent().get(url).header("Accept", accept);
    if let Some(auth) = auth.filter(|a| host_of(url).as_deref() == Some(a.host.as_str())) {
        request = request.header("Authorization", auth.header.as_str());
    }
    let mut response = request.call().map_err(map_error)?;
    let mime = response.body().mime_type().map(str::to_string);
    let bytes = response
        .body_mut()
        .with_config()
        .limit(limit)
        .read_to_vec()
        .map_err(map_error)?;
    Ok((bytes, mime))
}

pub fn get_json(url: &str) -> Result<serde_json::Value> {
    let (bytes, _) = get(url, JSON, None, TEXT_LIMIT)?;
    serde_json::from_slice(&bytes).map_err(|e| Error::BadResponse(e.to_string()))
}

/// XML в объявленной кодировке (каталоги OPDS бывают и в windows-1251).
pub fn get_xml(url: &str, auth: Option<&Auth>) -> Result<String> {
    let (bytes, _) = get(url, XML, auth, TEXT_LIMIT)?;
    Ok(crate::formats::xml::decode(&bytes))
}

fn map_error(e: ureq::Error) -> Error {
    match e {
        ureq::Error::StatusCode(code) => Error::HttpStatus(code),
        ureq::Error::BodyExceedsLimit(_) | ureq::Error::Decompress(..) => {
            Error::BadResponse(e.to_string())
        }
        other => Error::Network(other.to_string()),
    }
}

/// Хост с портом в нижнем регистре: `https://имя@Host:8080/x` → `host:8080`.
pub fn host_of(url: &str) -> Option<String> {
    let rest = url.split_once("://")?.1;
    let authority = rest.split(['/', '?', '#']).next()?;
    let host = authority.rsplit_once('@').map_or(authority, |(_, h)| h);
    (!host.is_empty()).then(|| host.to_ascii_lowercase())
}

/// Логин и пароль из адреса (`http://имя:пароль@хост/…`): адрес без них и заголовок Basic.
pub fn split_auth(url: &str) -> (String, Option<Auth>) {
    let Some((scheme, rest)) = url.split_once("://") else {
        return (url.to_string(), None);
    };
    let end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let Some((userinfo, host)) = rest[..end].rsplit_once('@') else {
        return (url.to_string(), None);
    };
    let (user, password) = userinfo.split_once(':').unwrap_or((userinfo, ""));
    let decode =
        |s: &str| crate::server::http::decode_component(s, false).unwrap_or_else(|| s.to_string());
    let credentials = format!("{}:{}", decode(user), decode(password));
    let header = format!(
        "Basic {}",
        base64::engine::general_purpose::STANDARD.encode(credentials)
    );
    let auth = Auth {
        host: host.to_ascii_lowercase(),
        header,
    };
    (format!("{scheme}://{host}{}", &rest[end..]), Some(auth))
}

/// Адрес ссылки `href` из документа по адресу `base`.
pub fn resolve(base: &str, href: &str) -> String {
    let href = href.trim();
    if has_scheme(href) {
        return href.to_string();
    }
    let Some((scheme, rest)) = base.split_once("://") else {
        return href.to_string();
    };
    if let Some(net) = href.strip_prefix("//") {
        return format!("{scheme}://{net}");
    }
    let authority_end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let origin = format!("{scheme}://{}", &rest[..authority_end]);
    let path = &rest[authority_end..];
    let path = &path[..path.find(['?', '#']).unwrap_or(path.len())];
    if href.starts_with('?') {
        return format!("{origin}{path}{href}");
    }
    let joined = if href.starts_with('/') {
        href.to_string()
    } else {
        let dir = &path[..path.rfind('/').map_or(0, |i| i + 1)];
        let dir = if dir.is_empty() { "/" } else { dir };
        format!("{dir}{href}")
    };
    format!("{origin}{}", normalize(&joined))
}

fn has_scheme(href: &str) -> bool {
    href.split_once(':').is_some_and(|(scheme, _)| {
        !scheme.is_empty()
            && scheme
                .chars()
                .next()
                .is_some_and(|c| c.is_ascii_alphabetic())
            && scheme
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.'))
    })
}

/// Убирает из пути `.` и `..` (запрос после `?` не трогает).
fn normalize(path: &str) -> String {
    let (path, query) = match path.find(['?', '#']) {
        Some(i) => path.split_at(i),
        None => (path, ""),
    };
    let mut parts: Vec<&str> = Vec::new();
    let segments: Vec<&str> = path.split('/').collect();
    for (i, segment) in segments.iter().enumerate() {
        let last = i + 1 == segments.len();
        match *segment {
            "." => {
                if last {
                    parts.push("");
                }
            }
            ".." => {
                if parts.len() > 1 {
                    parts.pop();
                }
                if last {
                    parts.push("");
                }
            }
            s => parts.push(s),
        }
    }
    format!("{}{query}", parts.join("/"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolves_links() {
        let base = "http://host:8080/opds/root.xml?x=1";
        assert_eq!(
            resolve(base, "/opds/search?q={searchTerms}"),
            "http://host:8080/opds/search?q={searchTerms}"
        );
        assert_eq!(
            resolve(base, "covers/1.jpg"),
            "http://host:8080/opds/covers/1.jpg"
        );
        assert_eq!(resolve(base, "../i/1.jpg"), "http://host:8080/i/1.jpg");
        assert_eq!(resolve(base, "//cdn.org/a.jpg"), "http://cdn.org/a.jpg");
        assert_eq!(resolve(base, "https://x.org/a"), "https://x.org/a");
        assert_eq!(
            resolve(base, "?page=2"),
            "http://host:8080/opds/root.xml?page=2"
        );
        assert_eq!(resolve("http://host", "a/b"), "http://host/a/b");
    }

    #[test]
    fn splits_credentials() {
        let (url, auth) = split_auth("http://reader:p%40ss@192.168.1.5:8080/opds");
        assert_eq!(url, "http://192.168.1.5:8080/opds");
        let auth = auth.unwrap();
        assert_eq!(auth.host, "192.168.1.5:8080");
        // base64("reader:p@ss")
        assert_eq!(auth.header, "Basic cmVhZGVyOnBAc3M=");
        assert_eq!(
            split_auth("https://host/opds"),
            ("https://host/opds".to_string(), None)
        );
        assert_eq!(
            host_of("https://User@Host.org:81/x?y"),
            Some("host.org:81".into())
        );
    }
}
