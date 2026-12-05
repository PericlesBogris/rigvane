//! When a site's TLS certificate expires. Read from the certificate the server
//! presents; the date is all that is taken from it.

/// Host and port of an `https://` target; `None` for anything else.
pub fn https_host_port(target: &str) -> Option<(String, u16)> {
    let t = target.trim();
    let rest = t.get(..8).filter(|s| s.eq_ignore_ascii_case("https://")).map(|_| &t[8..])?;
    let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
    let authority = authority.rsplit_once('@').map_or(authority, |(_, h)| h);
    let (host, port) = if let Some(v6) = authority.strip_prefix('[') {
        let (h, after) = v6.split_once(']')?;
        (h, after.strip_prefix(':'))
    } else {
        match authority.rsplit_once(':') {
            Some((h, p)) => (h, Some(p)),
            None => (authority, None),
        }
    };
    let port = match port {
        Some(p) => p.parse().ok().filter(|p| *p != 0)?,
        None => 443,
    };
    (!host.is_empty()).then(|| (host.to_string(), port))
}

/// Whole days from `now` to `not_after` (Unix seconds); negative once expired.
pub fn days_left(not_after: i64, now: i64) -> i64 {
    (not_after - now).div_euclid(86_400)
}

/// FILETIME (100 ns since 1601) to Unix seconds.
pub fn filetime_to_unix(ft: u64) -> i64 {
    (ft as i64 - 116_444_736_000_000_000).div_euclid(10_000_000)
}

pub fn now_unix() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64)
}

/// The expiry date of the certificate `host:port` presents, in Unix seconds.
/// The handshake accepts any certificate, so that an expired or otherwise
/// broken one can still be dated; nothing is sent over the connection.
/// Whether the certificate is trusted is the HTTP check's job.
#[cfg(windows)]
pub fn fetch_not_after(host: &str, port: u16) -> Result<i64, String> {
    use std::net::{TcpStream, ToSocketAddrs};
    use std::time::Duration;
    use windows_sys::Win32::Security::Cryptography::{CertCreateCertificateContext, CertFreeCertificateContext, PKCS_7_ASN_ENCODING, X509_ASN_ENCODING};

    // Every address in turn, like a browser: the first may be an IPv6 one this PC cannot reach.
    let mut last = String::from("DNS: not found");
    let mut tcp = None;
    for addr in (host, port).to_socket_addrs().map_err(|e| e.to_string())? {
        match TcpStream::connect_timeout(&addr, Duration::from_secs(8)) {
            Ok(s) => {
                tcp = Some(s);
                break;
            }
            Err(e) => last = e.to_string(),
        }
    }
    let tcp = tcp.ok_or(last)?;
    let _ = tcp.set_read_timeout(Some(Duration::from_secs(8)));
    let _ = tcp.set_write_timeout(Some(Duration::from_secs(8)));
    let connector = native_tls::TlsConnector::builder()
        .danger_accept_invalid_certs(true)
        .danger_accept_invalid_hostnames(true)
        .build()
        .map_err(|e| e.to_string())?;
    let tls = connector.connect(host, tcp).map_err(|e| e.to_string())?;
    let der = tls.peer_certificate().map_err(|e| e.to_string())?.ok_or("no certificate")?.to_der().map_err(|e| e.to_string())?;
    unsafe {
        let ctx = CertCreateCertificateContext(X509_ASN_ENCODING | PKCS_7_ASN_ENCODING, der.as_ptr(), der.len() as u32);
        if ctx.is_null() {
            return Err("unreadable certificate".into());
        }
        let ft = (*(*ctx).pCertInfo).NotAfter;
        CertFreeCertificateContext(ctx);
        Ok(filetime_to_unix(((ft.dwHighDateTime as u64) << 32) | ft.dwLowDateTime as u64))
    }
}

#[cfg(not(windows))]
pub fn fetch_not_after(_host: &str, _port: u16) -> Result<i64, String> {
    Err("not supported".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn host_and_port_of_https_targets_only() {
        let hp = |t: &str| https_host_port(t);
        assert_eq!(hp("https://example.org/"), Some(("example.org".into(), 443)));
        assert_eq!(hp("HTTPS://Site.gr:8443/a/b?c=d#e"), Some(("Site.gr".into(), 8443)));
        assert_eq!(hp("https://user:pw@site.gr"), Some(("site.gr".into(), 443)));
        assert_eq!(hp("https://[2001:db8::1]:8443/x"), Some(("2001:db8::1".into(), 8443)));
        assert_eq!(hp("https://[2001:db8::1]/"), Some(("2001:db8::1".into(), 443)));
        assert_eq!(hp("  https://site.gr?x  "), Some(("site.gr".into(), 443)));
        for not in ["http://site.gr", "site.gr:443", "1.1.1.1", "https://", "https://:443", "https://site.gr:0", "https://site.gr:99999", "https://[::1"] {
            assert_eq!(hp(not), None, "{not}");
        }
    }

    #[test]
    fn days_and_dates() {
        let now = 1_800_000_000;
        assert_eq!(days_left(now + 30 * 86_400 + 5, now), 30);
        assert_eq!(days_left(now + 86_399, now), 0);
        assert_eq!(days_left(now - 1, now), -1);
        // 2026-01-01T00:00:00Z
        assert_eq!(filetime_to_unix(134_116_992_000_000_000), 1_767_225_600);
    }

    /// Needs the internet: `cargo test -p vitalpane live_ssl -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn live_ssl() {
        for host in ["github.com", "expired.badssl.com"] {
            let r = fetch_not_after(host, 443).map(|t| days_left(t, now_unix()));
            println!("{host}: {r:?}");
            assert!(r.is_ok());
        }
        assert!(fetch_not_after("expired.badssl.com", 443).map(|t| days_left(t, now_unix()) < 0).unwrap());
    }
}
