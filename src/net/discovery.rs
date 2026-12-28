use super::{agent, Http, Res};
use crate::instance::{base, official, origin, HOME};
use serde_json::Value;
use std::time::Duration;

const INVALID: &str = "This isn't a Fluxer server.";
const UNSAFE: &str = "The server gave an unsafe address.";
const NEW: &str = "This server may need a newer nyxr.";
const OLD: &str = "This server is too old for nyxr.";
pub(super) const OFFLINE: &str = "Can't reach this server.";

fn failure(e: ureq::Error) -> String {
    let certificate = match e {
        ureq::Error::Rustls(rustls::Error::InvalidCertificate(_)) => true,
        ureq::Error::Io(ref err) => matches!(
            err.get_ref().and_then(|e| e.downcast_ref::<rustls::Error>()),
            Some(rustls::Error::InvalidCertificate(_))
        ),
        _ => false,
    };
    if certificate { "The server's certificate isn't trusted." } else { OFFLINE }.into()
}

/// Keep credentials and browser handoff on the chosen origin, including its
/// port. Only the built-in service has known, separate sign-in hosts.
fn endpoint(server: &str, name: &str, url: &str) -> Res<String> {
    let socket = name == "gateway";
    let url = url.trim_end_matches('/');
    let web = if socket { format!("http{}", url.strip_prefix("ws").ok_or(UNSAFE)?) } else { url.into() };
    let host = base(&web).ok_or(UNSAFE)?;
    let (_, rest) = web.split_once("://").ok_or(UNSAFE)?;
    let path = rest.find('/').map_or("", |i| &rest[i..]);
    if web.contains(['?', '#'])
        || path
            .split('/')
            .any(|p| p == "." || p == ".." || !p.bytes().all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b)))
    {
        return Err(UNSAFE.into());
    }
    // base() has already removed an explicit :443. A different port is
    // another service, even on a known domain.
    let builtin = server == HOME
        && official(&host)
        && host.strip_prefix("https://").is_some_and(|authority| !authority.contains(':'));
    if host != server
        && !builtin
        && (matches!(name, "api" | "gateway" | "webapp")
            || !host.starts_with("https://")
            || (server != HOME && official(&host)))
    {
        return Err(UNSAFE.into());
    }
    let url = format!("{host}{path}");
    Ok(if socket { url.replacen("http", "ws", 1) } else { url })
}

impl Http {
    pub(super) fn login_error(&self, error: &str) -> String {
        let message = crate::text::line(error);
        if self.newer {
            format!("{message}\n{NEW}")
        } else {
            message.into_owned()
        }
    }

    pub fn discover(input: &str) -> Res<Http> {
        let server = origin(input)?;
        let agent = agent(&server);
        for prefix in ["", "/api"] {
            let request = agent.get(format!("{server}{prefix}/.well-known/fluxer")).config();
            let mut r = request.timeout_global(Some(Duration::from_secs(15))).build().call().map_err(failure)?;
            if r.status().is_server_error() {
                return Err(OFFLINE.into());
            }
            if r.status().is_redirection() {
                return Err("Enter the server's final address.".into());
            }
            if r.status().is_success() {
                let body = r.body_mut().with_config().limit(1 << 20).read_to_vec().map_err(|_| INVALID)?;
                if let Ok(doc) = serde_json::from_slice::<Value>(&body) {
                    return Self::document(&server, &doc);
                }
            }
        }
        Err(INVALID.into())
    }

    pub(super) fn document(server: &str, v: &Value) -> Res<Http> {
        let endpoints = v["endpoints"].as_object().ok_or(INVALID)?;
        let version = &v["api_code_version"];
        if !version.is_null() && !version.is_i64() && !version.is_u64() {
            return Err(INVALID.into());
        }
        if server != HOME && version.as_i64().is_some_and(|n| n < 1) {
            return Err(OLD.into());
        }
        let newer =
            version.as_u64().is_some_and(|n| n > 1) || !matches!(v["codename"].as_str(), None | Some("" | "tungsten"));
        let get = |k: &str| endpoints.get(k).and_then(Value::as_str).filter(|s| !s.is_empty());
        let declared = get("api_public").or_else(|| get("api_client")).or_else(|| get("api")).ok_or(INVALID)?;
        let api = endpoint(server, "api", declared)?;
        let gateway = endpoint(server, "gateway", get("gateway").ok_or(INVALID)?)?;
        let web = endpoint(server, "webapp", get("webapp").unwrap_or(server))?;
        let mut hosts = crate::jump::hosts(server);
        if server == HOME {
            if let Some(host) = crate::links::host(&web).filter(|h| !hosts.contains(h)) {
                hosts.push(host);
            }
        }
        let service = |name: &str, default: &str| endpoint(server, name, get(name).unwrap_or(default));
        let media = service("media", &format!("{server}/media"))?;
        let cdn = service("static_cdn", &media)?;
        let invite = service("invite", &format!("{web}/invite"))?;
        let features = &v["features"];
        let gift =
            if features["premium_enabled"] == false { String::new() } else { service("gift", &format!("{web}/gift"))? };
        Ok(Http {
            agent: agent(server),
            origin: server.into(),
            newer,
            api,
            gateway,
            media,
            cdn,
            web,
            invite,
            gift,
            per_server: crate::here::gate(&v["limits"]),
            hosts,
            limits: v["limits"].clone(),
            enforced: features["interaction_tier"] == "enforced",
            dms_disabled: v["community"]["direct_messages_disabled"] == true,
            presigned: features["presigned_attachment_uploads"] == true,
            discovery: features["discovery_enabled"] != false,
            voice: features["voice_enabled"] != false,
            gifs: v["services"]["gif_enabled"] != false,
            ..Self::empty()
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const SERVER: &str = "https://chat.example.org:8080";

    fn public() -> Value {
        json!({"api_code_version":1, "endpoints":{
            "api":"https://web.fluxer.app/api", "api_public":"https://fluxer.com/api",
            "gateway":"wss://gateway.fluxer.com", "media":"https://fluxerusercontent.com",
            "static_cdn":"https://fluxerstatic.com", "upload_relay":"https://uploads.fluxer.app",
            "invite":"https://fluxer.gg", "gift":"https://fluxer.gift", "webapp":"https://fluxer.com"
        }})
    }

    #[test]
    fn public_services_can_move_within_official_domains() {
        let mut v = public();
        let h = Http::document(HOME, &v).unwrap();
        assert_eq!(h.api, "https://fluxer.com/api");
        assert_eq!(h.gateway, "wss://gateway.fluxer.com");
        assert_eq!(h.web, HOME);
        v["endpoints"]["api_public"] = "https://next.fluxer.app:443/api".into();
        v["endpoints"]["webapp"] = "https://new.web.fluxer.com".into();
        v["endpoints"]["gateway"] = "wss://edge.gateway.fluxer.com:443/socket".into();
        let moved = Http::document(HOME, &v).unwrap();
        assert!(moved.hosts.iter().any(|h| h == "new.web.fluxer.com"));
        assert_eq!(moved.gateway, "wss://edge.gateway.fluxer.com/socket");
        assert_eq!(moved.api, "https://next.fluxer.app/api");
        for (service, url) in [
            ("gateway", "wss://gateway.fluxer.com.evil.org"),
            ("gateway", "wss://evilfluxer.com"),
            ("gateway", "wss://gateway.fluxer.com:8443"),
            ("gateway", "ws://gateway.fluxer.com"),
            ("webapp", "https://fluxer.com:444"),
            ("api_public", "https://evilfluxer.com/api"),
        ] {
            let mut bad = v.clone();
            bad["endpoints"][service] = url.into();
            assert!(Http::document(HOME, &bad).is_err(), "{url}");
        }
    }

    fn document() -> Value {
        json!({"api_code_version":1, "codename":"tungsten", "endpoints":{
            "api":"https://chat.example.org:8080/api/",
            "gateway":"wss://chat.example.org:8080/gateway",
            "media":"https://media.example.org",
            "static_cdn":"https://cdn.example.org",
            "marketing":"https://fluxer.com"
        }, "features":{"self_hosted":false,"voice_enabled":false,"premium_enabled":false,"discovery_enabled":false},
        "services":{"gif_enabled":false}})
    }

    #[test]
    fn the_origin_decides_which_links_are_ours() {
        let h = Http::document(SERVER, &document()).unwrap();
        assert_eq!(h.api, format!("{SERVER}/api"));
        assert_eq!(h.web, SERVER);
        assert_eq!(h.media, "https://media.example.org");
        assert_eq!(h.cdn, "https://cdn.example.org");
        assert_eq!(h.invite, format!("{SERVER}/invite"));
        assert_eq!(h.hosts, ["chat.example.org:8080"]);
        assert!(h.gift.is_empty() && !h.voice && !h.discovery && !h.gifs);
        let mut v = document();
        v["features"]["premium_enabled"] = true.into();
        for (name, url) in [
            ("api_public", "https://other.example.org/api"),
            ("api", "http://127.0.0.1/api"),
            ("api", "https://chat.example.org:8080@other.example.org/api"),
            ("api", "https://chat.example.org:8080/api?redirect=1"),
            ("gateway", "wss://chat.example.org/gateway"),
            ("gateway", "ws://chat.example.org:8080/gateway"),
            ("gateway", "wss://gateway.fluxer.app"),
            ("webapp", "https://fluxer.com"),
            ("webapp", "file:///tmp/x"),
            ("invite", "https://fluxer.gg"),
            ("gift", "https://fluxer.gift"),
            ("media", "http://192.168.1.1"),
            ("static_cdn", "javascript:alert(1)"),
        ] {
            let mut bad = v.clone();
            bad["endpoints"][name] = url.into();
            assert!(Http::document(SERVER, &bad).is_err(), "{name} {url}");
        }
    }

    #[test]
    fn newer_servers_are_tried_before_suggesting_an_update() {
        for (origin, mut v) in [(SERVER, document()), (HOME, public())] {
            let current = Http::document(origin, &v).unwrap();
            assert_eq!(current.login_error("Declined"), "Declined");
            v["api_code_version"] = 2.into();
            let next = Http::document(origin, &v).unwrap();
            assert_eq!(next.login_error("Failed"), format!("Failed\n{NEW}"));
            v["api_code_version"] = 1.into();
            v["codename"] = "future".into();
            let next = Http::document(origin, &v).unwrap();
            assert_eq!(next.login_error("Failed"), format!("Failed\n{NEW}"));
        }
        let mut old = document();
        old["api_code_version"] = 0.into();
        assert_eq!(Http::document(SERVER, &old).err().as_deref(), Some(OLD));
    }

    #[test]
    fn migrating_never_removes_the_only_copy_or_relabels_a_token() {
        use std::fs;
        let root = std::env::temp_dir().join(format!("nyxr-migration-{}", std::process::id()));
        crate::os::own_dir(&root).unwrap();
        let path = root.join("session");
        let home = Http::document(HOME, &public()).unwrap();
        let other = Http::document(SERVER, &document()).unwrap();
        crate::instance::write(&path, b"legacy").unwrap();
        assert!(other.saved(&path).is_none());
        let tmp = path.with_extension(format!("tmp-{}", std::process::id()));
        fs::create_dir(&tmp).unwrap();
        assert_eq!(home.saved(&path).as_deref(), Some("legacy"));
        assert_eq!(fs::read(&path).unwrap(), b"legacy");
        fs::remove_dir(tmp).unwrap();
        assert_eq!(home.saved(&path).as_deref(), Some("legacy"));
        let mut saved: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        assert_eq!(saved, json!({"origin": HOME, "token":"legacy"}));
        assert!(other.saved(&path).is_none());
        // Files written during development also contained the previous endpoints.
        saved["api"] = "https://api.fluxer.app".into();
        saved["gateway"] = "wss://gateway.fluxer.app".into();
        crate::instance::write(&path, &serde_json::to_vec(&saved).unwrap()).unwrap();
        assert_eq!(home.saved(&path).as_deref(), Some("legacy"));
        assert!(other.saved(&path).is_none());
        other.save_session(&path, "custom").unwrap();
        assert!(home.saved(&path).is_none());
        assert_eq!(other.saved(&path).as_deref(), Some("custom"));
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn only_api_attachments_can_use_the_session() {
        let h = Http::document(SERVER, &document()).unwrap();
        let path = "/v1/channels/1/attachments/2/a.txt";
        assert!(h.api_file(&format!("{}{path}", h.api)));
        for host in [
            "https://chat.example.org/api",
            "https://chat.example.org:8080.example.org/api",
            "https://other.example.org/api",
            "https://media.example.org",
            SERVER,
        ] {
            assert!(!h.api_file(&format!("{host}{path}")));
        }
        for path in ["/v1/users/@me", "/v1/channels/1/attachments/2/../x", "/channels/1/attachments/2/%2f.."] {
            assert!(!h.api_file(&format!("{}{path}", h.api)));
        }
    }

    #[test]
    fn discovery_and_authenticated_requests_never_follow_redirects() {
        use std::io::{Read, Write};
        use std::net::TcpListener;
        let entry = TcpListener::bind("127.0.0.1:0").unwrap();
        let target = entry.local_addr().unwrap();
        let server = format!("http://{}", entry.local_addr().unwrap());
        let join = std::thread::spawn(move || {
            for _ in 0..3 {
                let (mut client, _) = entry.accept().unwrap();
                let mut bytes = [0; 4096];
                let n = client.read(&mut bytes).unwrap();
                let request = String::from_utf8_lossy(&bytes[..n]);
                assert!(!request.contains("/other"), "a redirect was followed");
                write!(client, "HTTP/1.1 307 Temporary Redirect\r\nLocation: http://{target}/other\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").unwrap();
            }
        });
        assert!(Http::discover(&server).is_err());
        let http = Http::document(
            &server,
            &json!({"endpoints":{"api":format!("{server}/api"),
            "gateway": server.replacen("http", "ws", 1)}}),
        )
        .unwrap();
        http.set_token("bound");
        assert!(http.call("GET", "/users/@me", None).is_err());
        assert!(super::super::dial(&format!("ws://{target}/gateway")).is_err());
        join.join().unwrap();
    }
}
