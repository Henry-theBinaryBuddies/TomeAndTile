//! Start-up safety checks (#136): combinations of settings the server refuses
//! to run with. Pure, so the decision can be tested without touching the
//! environment; `main` reads the variables and prints the result.

use std::net::IpAddr;

/// The settings the guards look at.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct StartupSettings {
    /// `TT_DEV_AUTH=1`.
    pub dev_auth: bool,
    /// `TT_DEV_AUTH_ALLOW_REMOTE=1`: the explicit second switch.
    pub dev_auth_allow_remote: bool,
    /// `TT_PUBLIC_URL`, trimmed; `None` or empty means unset.
    pub public_url: Option<String>,
    /// `TT_BIND` (the default is `127.0.0.1`).
    pub bind: String,
}

/// Is `bind` an address only this machine can reach: `localhost`, anything in
/// 127.0.0.0/8, or `::1` (also written as an IPv4-mapped loopback)? A
/// wildcard (`0.0.0.0`, `::`), a LAN address and any other host name are not.
pub fn is_loopback_bind(bind: &str) -> bool {
    let host = bind.trim().trim_start_matches('[').trim_end_matches(']');
    if host.eq_ignore_ascii_case("localhost") {
        return true;
    }
    match host.parse::<IpAddr>() {
        Ok(IpAddr::V4(ip)) => ip.is_loopback(),
        Ok(IpAddr::V6(ip)) => {
            ip.is_loopback() || ip.to_ipv4_mapped().is_some_and(|v4| v4.is_loopback())
        }
        Err(_) => false,
    }
}

/// `Ok(warnings)` to start (print each warning), or `Err(message)` to refuse.
///
/// * `TT_DEV_AUTH=1` with an `https://` `TT_PUBLIC_URL` or a bind address
///   that is not loopback is refused unless `TT_DEV_AUTH_ALLOW_REMOTE=1`
///   is also set (then a loud warning). A loopback bind behind a tunnel
///   would otherwise put dev sign-in, where anyone is the GM, on the internet.
/// * A bind address that is not loopback needs `TT_PUBLIC_URL`; without it
///   asset links are built from the request's `Host` header, which the
///   client controls.
pub fn check_startup(s: &StartupSettings) -> Result<Vec<String>, String> {
    let loopback = is_loopback_bind(&s.bind);
    let public_url = s.public_url.as_deref().filter(|u| !u.is_empty());
    let https = public_url.is_some_and(|u| u.to_ascii_lowercase().starts_with("https://"));
    let mut warnings = Vec::new();

    if s.dev_auth && (https || !loopback) {
        let why = match (https, loopback) {
            (true, false) => "TT_PUBLIC_URL is https:// and TT_BIND is not loopback",
            (true, true) => "TT_PUBLIC_URL is https:// (a tunnel or proxy may expose this server)",
            _ => "TT_BIND is not a loopback address",
        };
        if !s.dev_auth_allow_remote {
            return Err(format!(
                "refusing to start: TT_DEV_AUTH=1 and {why}. Dev auth lets anyone who can \
                 reach the server sign in as any member, the GM included. Use invite sign-in \
                 (TT_MEMBERS_FILE) instead. To run dev auth here anyway (not recommended), also \
                 set TT_DEV_AUTH_ALLOW_REMOTE=1"
            ));
        }
        warnings.push(format!(
            "WARNING TT_DEV_AUTH_ALLOW_REMOTE=1: dev auth is ON and {why}. ANYONE who can \
             reach this server is the GM. This is NOT security; do not keep this on a server \
             you did not set up for throwaway testing."
        ));
    }

    if !loopback && public_url.is_none() {
        return Err(format!(
            "refusing to start: TT_BIND is {:?}, which is not a loopback address, and \
             TT_PUBLIC_URL is not set. Asset links would be built from the request's Host \
             header, which a client can choose. Set TT_PUBLIC_URL to the address players use \
             (for example https://play.example.org), or bind to 127.0.0.1",
            s.bind
        ));
    }
    Ok(warnings)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn settings(dev: bool, allow: bool, url: Option<&str>, bind: &str) -> StartupSettings {
        StartupSettings {
            dev_auth: dev,
            dev_auth_allow_remote: allow,
            public_url: url.map(str::to_string),
            bind: bind.to_string(),
        }
    }

    #[test]
    fn loopback_binds_are_recognised() {
        for yes in [
            "127.0.0.1",
            "127.1.2.3",
            "::1",
            "[::1]",
            "localhost",
            "LocalHost",
            "::ffff:127.0.0.1",
        ] {
            assert!(is_loopback_bind(yes), "{yes}");
        }
        for no in [
            "0.0.0.0",
            "::",
            "192.168.1.20",
            "10.0.0.5",
            "example.org",
            "128.0.0.1",
            "",
            "127.0.0.1.evil.example",
        ] {
            assert!(!is_loopback_bind(no), "{no}");
        }
    }

    #[test]
    fn the_everyday_setups_start_quietly() {
        // Dev auth on the laptop.
        assert_eq!(
            check_startup(&settings(true, false, None, "127.0.0.1")),
            Ok(vec![])
        );
        assert_eq!(
            check_startup(&settings(true, false, Some("http://localhost:5173"), "::1")),
            Ok(vec![])
        );
        // Invite sign-in behind a tunnel on loopback, and on a public bind
        // with a public URL.
        assert_eq!(
            check_startup(&settings(
                false,
                false,
                Some("https://play.example.org"),
                "127.0.0.1"
            )),
            Ok(vec![])
        );
        assert_eq!(
            check_startup(&settings(
                false,
                false,
                Some("https://play.example.org"),
                "0.0.0.0"
            )),
            Ok(vec![])
        );
    }

    #[test]
    fn dev_auth_with_https_or_a_remote_bind_is_refused() {
        for (url, bind) in [
            (Some("https://play.example.org"), "127.0.0.1"),
            (Some("HTTPS://play.example.org"), "127.0.0.1"),
            (None, "0.0.0.0"),
            (Some("http://192.168.1.20:8788"), "192.168.1.20"),
            (Some("https://play.example.org"), "0.0.0.0"),
        ] {
            let err = check_startup(&settings(true, false, url, bind)).unwrap_err();
            assert!(err.contains("TT_DEV_AUTH=1"), "{url:?} {bind}: {err}");
            assert!(err.contains("TT_DEV_AUTH_ALLOW_REMOTE=1"), "{err}");
        }
    }

    #[test]
    fn the_second_switch_allows_dev_auth_remotely_with_a_loud_warning() {
        let w = check_startup(&settings(
            true,
            true,
            Some("https://play.example.org"),
            "127.0.0.1",
        ))
        .unwrap();
        assert_eq!(w.len(), 1);
        assert!(w[0].contains("WARNING") && w[0].contains("ANYONE"));
        // Still needs a public URL on a remote bind.
        let err = check_startup(&settings(true, true, None, "0.0.0.0")).unwrap_err();
        assert!(err.contains("TT_PUBLIC_URL"), "{err}");
        // The switch alone changes nothing where dev auth is local.
        assert_eq!(
            check_startup(&settings(true, true, None, "127.0.0.1")),
            Ok(vec![])
        );
    }

    #[test]
    fn a_remote_bind_needs_a_public_url() {
        for bind in ["0.0.0.0", "::", "192.168.1.20", "play.example.org"] {
            let err = check_startup(&settings(false, false, None, bind)).unwrap_err();
            assert!(err.contains("TT_PUBLIC_URL") && err.contains(bind), "{err}");
            // An empty value counts as unset.
            assert!(check_startup(&settings(false, false, Some(""), bind)).is_err());
        }
        assert!(check_startup(&settings(
            false,
            false,
            Some("http://192.168.1.20:8788"),
            "0.0.0.0"
        ))
        .is_ok());
    }
}
