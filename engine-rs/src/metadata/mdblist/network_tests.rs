//! Kotlin MdbListNetworkEngineTest (the response-size limit has no Rust counterpart).
use super::http::*;

#[test]
fn query_values_cannot_change_request_destination() {
    let mut request = MdbListHttpRequest::new(MdbListHttpMethod::Get, "/lists/user");
    request.query = query(&[("cursor", "a&b=#\u{96ea}")]);
    let url = request_url("https://api.mdblist.com", &request).unwrap();
    assert_eq!(Some("api.mdblist.com"), url.host_str());
    let cursor = url.query_pairs().find(|(k, _)| k == "cursor").map(|(_, v)| v.into_owned());
    assert_eq!(Some("a&b=#\u{96ea}".to_string()), cursor);
    for path in ["//other.test/path", "/path?secret", "/path#fragment", "/path\\other"] {
        let request = MdbListHttpRequest::new(MdbListHttpMethod::Get, path);
        assert!(request_url("https://api.mdblist.com", &request).is_none(), "{path}");
    }
}
