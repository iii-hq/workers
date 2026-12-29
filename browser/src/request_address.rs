//! The address of a page's request as `browser::network::read` and its event
//! show it: whole, but without the values of known sign-in names. An agent
//! reads these entries and a chat keeps what it read.

/// In place of a value; the name stays, so a reader sees that it was there.
const HIDDEN: &str = "REDACTED";

/// Query names whose value signs somebody in, as `signs_in` reads them. A few
/// (`state`, `code`, `key`) can be an ordinary filter too and are hidden then as
/// well: the name alone doesn't tell.
const SIGN_IN_NAMES: &[&str] = &[
    "accesskey",
    "accesstoken",
    "apikey",
    "apitoken",
    "assertion",
    "auth",
    "authorization",
    "authtoken",
    "clientsecret",
    "code",
    "codeverifier",
    "idtoken",
    "jwt",
    "key",
    "oauthtoken",
    "otp",
    "pass",
    "passwd",
    "password",
    "privatetoken",
    "pwd",
    "refreshtoken",
    "samlresponse",
    "secret",
    "session",
    "sessionid",
    "sid",
    "sig",
    "signature",
    "state",
    "ticket",
    "token",
    "xamzcredential",
    "xamzsecuritytoken",
    "xamzsignature",
    "xapikey",
    "xgoogcredential",
    "xgoogsignature",
];

/// `access_token`, `accessToken` and `Access-Token` are one name, and
/// `user[password]` counts by its last part.
fn signs_in(name: &str) -> bool {
    let name = percent_encoding::percent_decode_str(name).decode_utf8_lossy();
    let last = name.rsplit('[').find(|part| *part != "]").unwrap_or(&name);
    let plain: String = last
        .chars()
        .filter(|c| !matches!(c, '-' | '_' | ']'))
        .map(|c| c.to_ascii_lowercase())
        .collect();
    SIGN_IN_NAMES.contains(&plain.as_str())
}

/// `address` without the values of sign-in names in its query, without a name
/// and password before its host, and without what stands behind its `#`. The
/// caller has cut it to a length: a page chooses its own addresses.
pub fn without_sign_in(address: &str) -> String {
    let (rest, fragment) = match address.split_once('#') {
        Some((rest, _)) => (rest, "#REDACTED"),
        None => (address, ""),
    };
    let (place, query) = match rest.split_once('?') {
        Some((place, query)) => (place, Some(query)),
        None => (rest, None),
    };
    let mut out = String::with_capacity(address.len());
    match place.split_once("://") {
        Some((scheme, after)) => {
            let host_end = after.find('/').unwrap_or(after.len());
            let (authority, path) = after.split_at(host_end);
            out.push_str(scheme);
            out.push_str("://");
            match authority.rsplit_once('@') {
                Some((_, host)) => {
                    out.push_str(HIDDEN);
                    out.push('@');
                    out.push_str(host);
                }
                None => out.push_str(authority),
            }
            out.push_str(path);
        }
        None => out.push_str(place),
    }
    for (i, field) in query.into_iter().flat_map(|q| q.split('&')).enumerate() {
        out.push(if i == 0 { '?' } else { '&' });
        match field.split_once('=') {
            Some((name, value)) if !value.is_empty() && signs_in(name) => {
                out.push_str(name);
                out.push('=');
                out.push_str(HIDDEN);
            }
            _ => out.push_str(field),
        }
    }
    out.push_str(fragment);
    out
}

#[cfg(test)]
mod tests {
    use super::without_sign_in;

    #[test]
    fn values_that_sign_in_are_hidden_and_the_rest_stays() {
        for (address, shown) in [
            (
                "https://a.test/callback?code=abc&state=xyz&next=%2Fhome",
                "https://a.test/callback?code=REDACTED&state=REDACTED&next=%2Fhome",
            ),
            (
                "https://a.test/v1?Access-Token=t&accessToken=u&api%5Fkey=v&q=ok",
                "https://a.test/v1?Access-Token=REDACTED&accessToken=REDACTED&api%5Fkey=REDACTED&q=ok",
            ),
            (
                "https://a.test/?user%5Bname%5D=ann&user[password]=pw&pwd[]=x",
                "https://a.test/?user%5Bname%5D=ann&user[password]=REDACTED&pwd[]=REDACTED",
            ),
            (
                "https://b.test/f.png?X-Amz-Expires=60&X-Amz-Signature=ab%3D=",
                "https://b.test/f.png?X-Amz-Expires=60&X-Amz-Signature=REDACTED",
            ),
            (
                "https://ann:p@ss@a.test:8443/x@y?e=ann@a.test",
                "https://REDACTED@a.test:8443/x@y?e=ann@a.test",
            ),
            ("https://ann:pw@a.test", "https://REDACTED@a.test"),
            ("https://a.test/#access_token=t", "https://a.test/#REDACTED"),
            ("https://a.test/#/next?token=t", "https://a.test/#REDACTED"),
        ] {
            assert_eq!(without_sign_in(address), shown);
        }
    }

    #[test]
    fn an_ordinary_address_stays_as_it_is() {
        for address in [
            "",
            "https://a.test/token/code?page=2&keyboard=de&zip=8000",
            "https://a.test/?token&code=&&=x",
            "https://a.test/é?q=ü",
            "data:text/plain;base64,YT1i",
            "blob:https://a.test/5c1d",
        ] {
            assert_eq!(without_sign_in(address), address);
        }
    }
}
