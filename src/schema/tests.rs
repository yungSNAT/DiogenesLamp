use super::*;

#[test]
fn numeric_hosts_follow_the_url_standard() {
    assert_eq!(public_https_host("https://127.1/").unwrap(), "127.0.0.1");
    assert_eq!(public_https_host("https://0x7f.01/").unwrap(), "127.0.0.1");
    assert_eq!(
        public_https_host("https://2130706433/").unwrap(),
        "127.0.0.1"
    );
    assert_eq!(
        public_https_host("https://127.0.0.1./").unwrap(),
        "127.0.0.1"
    );
    assert!(public_https_host("https://256.1.1.1/").is_err());
    assert!(public_https_host("https://1.2.3.4.5/").is_err());
    assert!(public_https_host("https://example.09/").is_err());
    assert!(public_https_host("https://4294967296/").is_err());
    assert_eq!(public_https_host("https://0x/").unwrap(), "0.0.0.0");
    assert_eq!(public_https_host("https://[::1]/").unwrap(), "::1");
    assert_eq!(
        public_https_host("https://%77eidian.com/").unwrap(),
        "weidian.com"
    );
}
