//! The address of a page's request as `browser::network::read` lists it: whole,
//! but without the values of names that are always secrets. A chat keeps what
//! its agent read; whoever needs such a value asks for the whole address.

/// In place of a value; the name stays, so a reader sees that it was there.
const HIDDEN: &str = "REDACTED";

/// Names whose value is a secret wherever they stand, as `is_secret` reads them.
/// Not `code`, `state`, `key`, `session` or a link's signature: many sites use
/// those for something else, or an agent needs the address with them.
const SECRET_NAMES: &[&str] = &[
    "accesstoken",
    "authtoken",
    "clientsecret",
    "codeverifier",
    "idtoken",
    "oauthtoken",
    "passwd",
    "password",
    "privatetoken",
    "pwd",
    "refreshtoken",
    "samlresponse",
];

/// `access_token`, `accessToken` and `Access-Token` are one name, and
/// `user[password]` counts by its last part.
fn is_secret(name: &str) -> bool {
    let name = percent_encoding::percent_decode_str(name).decode_utf8_lossy();
    let last = name.rsplit('[').find(|part| *part != "]").unwrap_or(&name);
    let plain: String = last
        .chars()
        .filter(|c| !matches!(c, '-' | '_' | ']'))
        .map(|c| c.to_ascii_lowercase())
        .collect();
    SECRET_NAMES.contains(&plain.as_str())
}

/// Append `fields` (`a=1&b=2`) without the values of secrets.
fn push_fields(out: &mut String, fields: &str) {
    for (i, field) in fields.split('&').enumerate() {
        if i > 0 {
            out.push('&');
        }
        match field.split_once('=') {
            Some((name, value)) if !value.is_empty() && is_secret(name) => {
                out.push_str(name);
                out.push('=');
                out.push_str(HIDDEN);
            }
            _ => out.push_str(field),
        }
    }
}

/// `address` without the values of secrets in its query and behind its `#`, and
/// without a name and password before its host.
pub fn without_secrets(address: &str) -> String {
    let (rest, fragment) = match address.split_once('#') {
        Some((rest, fragment)) => (rest, Some(fragment)),
        None => (address, None),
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
    if let Some(query) = query {
        out.push('?');
        push_fields(&mut out, query);
    }
    if let Some(fragment) = fragment {
        out.push('#');
        // Some have a path there, and a query of its own behind it.
        let (path, fields) = match fragment.split_once('?') {
            Some((path, fields)) => (Some(path), fields),
            None => (None, fragment),
        };
        if let Some(path) = path {
            out.push_str(path);
            out.push('?');
        }
        push_fields(&mut out, fields);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::without_secrets;

    #[test]
    fn secrets_are_hidden_and_the_rest_stays() {
        for (address, shown) in [
            (
                "https://a.test/v1?Access-Token=t&accessToken=u&client%5Fsecret=v&q=ok",
                "https://a.test/v1?Access-Token=REDACTED&accessToken=REDACTED&client%5Fsecret=REDACTED&q=ok",
            ),
            (
                "https://a.test/?user%5Bname%5D=ann&user[password]=pw&pwd[]=x",
                "https://a.test/?user%5Bname%5D=ann&user[password]=REDACTED&pwd[]=REDACTED",
            ),
            (
                "https://ann:p@ss@a.test:8443/x@y?e=ann@a.test",
                "https://REDACTED@a.test:8443/x@y?e=ann@a.test",
            ),
            ("https://ann:pw@a.test", "https://REDACTED@a.test"),
            (
                "https://a.test/#access_token=t&state=s",
                "https://a.test/#access_token=REDACTED&state=s",
            ),
            (
                "https://a.test/?a=1#/next?password=t",
                "https://a.test/?a=1#/next?password=REDACTED",
            ),
        ] {
            assert_eq!(without_secrets(address), shown);
        }
    }

    #[test]
    fn what_an_agent_uses_again_stays_as_it_is() {
        for address in [
            "",
            "https://b.test/f.mp4?X-Amz-Expires=60&X-Amz-Signature=ab%3D=",
            "https://a.test/callback?code=abc&state=xyz&key=k&session=2",
            "https://a.test/token/password?page=2&zip=8000",
            "https://a.test/?password&pwd=&&=x",
            "https://a.test/é?q=ü#part",
            "https://a.test/#/next",
            "data:text/plain;base64,YT1i",
            "blob:https://a.test/5c1d",
        ] {
            assert_eq!(without_secrets(address), address);
        }
    }
}
