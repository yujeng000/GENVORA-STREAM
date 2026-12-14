//! Validasi URL sumber video (pencegahan SSRF).
//!
//! v0.1 hanya memvalidasi; browser memutar URL langsung. Modul ini menjadi
//! gerbang wajib untuk setiap fetch sisi-server di v0.2+ (extractor/proxy).
//! Catatan: DNS rebinding perlu ditangani lagi saat server benar-benar fetch
//! (pin IP hasil resolve ke koneksi).
use serde::Serialize;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};
use std::time::Duration;

#[derive(Serialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum SourceKind {
    Direct,
    Hls,
    Unknown,
}

#[derive(Debug)]
pub struct Checked {
    pub normalized: String,
    pub kind: SourceKind,
}

#[derive(Debug)]
pub enum UrlError {
    Invalid(String),
    Blocked(String),
}

impl UrlError {
    pub fn message(&self) -> &str {
        match self {
            UrlError::Invalid(m) | UrlError::Blocked(m) => m,
        }
    }
}

fn blocked_v4(ip: Ipv4Addr) -> bool {
    let o = ip.octets();
    ip.is_loopback()
        || ip.is_private()
        || ip.is_link_local() // termasuk 169.254.169.254 (metadata cloud)
        || ip.is_unspecified()
        || ip.is_broadcast()
        || ip.is_multicast()
        || o[0] == 0
        || (o[0] == 100 && (64..=127).contains(&o[1])) // CGNAT
        || (o[0] == 192 && o[1] == 0 && o[2] == 0)
        || (o[0] == 198 && (o[1] == 18 || o[1] == 19))
        // dokumentasi (TEST-NET-1/2/3) dan relay 6to4 lama: bukan tujuan publik nyata
        || matches!(&o[..3], [192, 0, 2] | [198, 51, 100] | [203, 0, 113] | [192, 88, 99])
        || o[0] >= 240
}

fn blocked_v6(ip: Ipv6Addr) -> bool {
    if let Some(v4) = ip.to_ipv4_mapped() {
        return blocked_v4(v4);
    }
    let s = ip.segments();
    ip.is_loopback()
        || ip.is_unspecified()
        || ip.is_multicast()
        || (s[0] & 0xfe00) == 0xfc00 // unique local
        || (s[0] & 0xffc0) == 0xfe80 // link local
        || (s[0] & 0xffc0) == 0xfec0 // site-local lama (fec0::/10)
        || (s[0] == 0x2001 && s[1] == 0x0db8) // dokumentasi
        // Alamat khusus yang dapat membungkus/menerjemahkan tujuan IPv4 lain atau
        // memang bukan unicast publik; memeriksanya sebagai IPv6 biasa akan melewatkan
        // alamat privat yang dibungkus di dalamnya.
        || s[..6] == [0; 6] // IPv4-compatible ::a.b.c.d (termasuk :: dan ::1)
        || (s[..4] == [0; 4] && s[4] == 0xffff && s[5] == 0) // IPv4-translated ::ffff:0:a.b.c.d
        || (s[0] == 0x0064 && s[1] == 0xff9b && (s[2..6] == [0; 4] || s[2] == 1)) // NAT64 64:ff9b::/96 dan 64:ff9b:1::/48
        || (s[0] == 0x0100 && s[1] == 0 && s[2] == 0 && s[3] == 0) // discard-only 100::/64
        || (s[0] == 0x2001 && s[1] == 0) // Teredo 2001::/32
        || (s[0] == 0x2001 && s[1] == 2 && s[2] == 0) // benchmarking 2001:2::/48
        || (s[0] == 0x2001 && (s[1] & 0xfff0) == 0x0010) // ORCHID lama 2001:10::/28
        || (s[0] == 0x2001 && (s[1] & 0xfff0) == 0x0020) // ORCHIDv2 2001:20::/28
        || s[0] == 0x2002 // 6to4 2002::/16
        || s[0] == 0x5f00 // SRv6 SID 5f00::/16
}

pub fn is_blocked_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v) => blocked_v4(v),
        IpAddr::V6(v) => blocked_v6(v),
    }
}

fn kind_from_path(path: &str) -> SourceKind {
    let ext = path.rsplit('.').next().unwrap_or("").to_ascii_lowercase();
    match ext.as_str() {
        "m3u8" => SourceKind::Hls,
        "mp4" | "webm" | "mov" | "mkv" | "m4v" => SourceKind::Direct,
        _ => SourceKind::Unknown,
    }
}

/// `allow_private` hanya untuk pengembangan/test (GENVORA_ALLOW_PRIVATE_URLS).
pub async fn check(input: &str, allow_private: bool) -> Result<Checked, UrlError> {
    check_bounded(input, allow_private, 2048).await
}

/// Seperti [`check`], tetapi untuk URL stream hasil resolver (yt-dlp) yang query
/// bertanda tangannya sah-sah saja lebih panjang dari URL yang diketik pengguna.
pub async fn check_resolved(input: &str, allow_private: bool) -> Result<Checked, UrlError> {
    check_bounded(input, allow_private, 8192).await
}

async fn check_bounded(input: &str, allow_private: bool, max_len: usize) -> Result<Checked, UrlError> {
    let input = input.trim();
    if input.is_empty() || input.len() > max_len {
        return Err(UrlError::Invalid("URL kosong atau terlalu panjang".into()));
    }
    let uri: axum::http::Uri = input.parse().map_err(|_| UrlError::Invalid("Format URL tidak valid".into()))?;
    match uri.scheme_str() {
        Some("http") | Some("https") => {}
        _ => return Err(UrlError::Invalid("Hanya http:// dan https:// yang didukung".into())),
    }
    let authority = uri.authority().ok_or_else(|| UrlError::Invalid("URL tidak memiliki host".into()))?;
    if authority.as_str().contains('@') {
        return Err(UrlError::Blocked("URL dengan kredensial (user:pass@) tidak diizinkan".into()));
    }
    let host = uri.host().unwrap_or_default().trim_start_matches('[').trim_end_matches(']').to_string();
    if host.is_empty() {
        return Err(UrlError::Invalid("URL tidak memiliki host".into()));
    }
    let port = authority.port_u16().unwrap_or(if uri.scheme_str() == Some("https") { 443 } else { 80 });

    let lower = host.to_ascii_lowercase();
    if !allow_private && (lower == "localhost" || lower.ends_with(".localhost") || lower.ends_with(".local") || lower.ends_with(".internal")) {
        return Err(UrlError::Blocked("Alamat lokal/internal tidak diizinkan".into()));
    }

    if let Ok(ip) = host.parse::<IpAddr>() {
        if !allow_private && is_blocked_ip(ip) {
            return Err(UrlError::Blocked("Alamat jaringan privat/loopback/metadata tidak diizinkan".into()));
        }
    } else if !allow_private {
        let addrs = tokio::time::timeout(Duration::from_secs(3), tokio::net::lookup_host((host.as_str(), port)))
            .await
            .map_err(|_| UrlError::Invalid("Pencarian DNS terlalu lama".into()))?
            .map_err(|_| UrlError::Invalid("Host tidak ditemukan".into()))?;
        let mut any = false;
        for a in addrs {
            any = true;
            if is_blocked_ip(a.ip()) {
                return Err(UrlError::Blocked("Host mengarah ke alamat jaringan privat".into()));
            }
        }
        if !any {
            return Err(UrlError::Invalid("Host tidak ditemukan".into()));
        }
    }

    Ok(Checked { kind: kind_from_path(uri.path()), normalized: uri.to_string() })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn blocks_private_and_metadata_targets() {
        for u in [
            "http://127.0.0.1/a.mp4",
            "http://10.0.0.5/a.mp4",
            "http://192.168.1.2:8080/a.mp4",
            "http://169.254.169.254/latest/meta-data",
            "http://[::1]/a.mp4",
            "http://[::ffff:127.0.0.1]/a.mp4",
            "http://localhost/a.mp4",
            "http://user:pass@93.184.216.34/a.mp4",
        ] {
            assert!(matches!(check(u, false).await, Err(UrlError::Blocked(_))), "harus diblokir: {u}");
        }
    }

    #[tokio::test]
    async fn rejects_bad_schemes() {
        for u in ["file:///etc/passwd", "ftp://93.184.216.34/a.mp4", "javascript:alert(1)", "", "not a url"] {
            assert!(check(u, false).await.is_err(), "harus ditolak: {u}");
        }
    }

    #[tokio::test]
    async fn dev_flag_allows_loopback_only_when_explicit() {
        assert!(check("http://127.0.0.1:9000/a.mp4", false).await.is_err());
        assert!(check("http://127.0.0.1:9000/a.mp4", true).await.is_ok());
        assert!(check("file:///etc/passwd", true).await.is_err(), "skema tetap divalidasi");
    }

    #[tokio::test]
    async fn accepts_public_ip_and_detects_kind() {
        let c = check("https://93.184.216.34/video/a.m3u8?x=1", false).await.unwrap();
        assert_eq!(c.kind, SourceKind::Hls);
        let c = check("http://93.184.216.34/a.MP4", false).await.unwrap();
        assert_eq!(c.kind, SourceKind::Direct);
        let c = check("http://93.184.216.34/watch", false).await.unwrap();
        assert_eq!(c.kind, SourceKind::Unknown);
    }

    #[test]
    fn blocks_special_ranges_that_wrap_or_translate_ipv4() {
        for ip in [
            "192.0.2.1", "198.51.100.1", "203.0.113.1", "192.88.99.1", // dokumentasi + relay 6to4 lama
            "64:ff9b::7f00:1", "64:ff9b:1::1", // NAT64 (yang pertama membungkus 127.0.0.1)
            "100::1", "2001::1", "2001:2::1", "2001:db8::1", "2001:10::1", "2001:20::1",
            "2002:7f00:1::1", "fec0::1", "feff::1", "::7f00:1", "::ffff:0:7f00:1", "5f00::1",
        ] {
            assert!(is_blocked_ip(ip.parse().unwrap()), "harus diblokir: {ip}");
        }
        // Tetangga publik nyata tidak ikut terblokir oleh rentang khusus di atas.
        for ip in ["93.184.216.34", "192.0.3.1", "203.0.114.1", "2606:4700:4700::1111", "2001:4860:4860::8888"] {
            assert!(!is_blocked_ip(ip.parse().unwrap()), "publik: {ip}");
        }
    }

    #[tokio::test]
    async fn resolved_urls_may_be_longer_but_stay_guarded() {
        let long = format!("https://93.184.216.34/v.mp4?sig={}", "a".repeat(3000));
        assert!(check(&long, false).await.is_err(), "URL ketikan pengguna tetap 2048");
        assert!(check_resolved(&long, false).await.is_ok());
        assert!(check_resolved("http://127.0.0.1/v.mp4", false).await.is_err());
        assert!(check_resolved("http://127.0.0.1/v.mp4", true).await.is_ok());
        assert!(check_resolved(&format!("https://93.184.216.34/{}", "a".repeat(9000)), false).await.is_err());
    }
}
