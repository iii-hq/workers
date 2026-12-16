// Copyright Motia LLC and/or licensed to Motia LLC under one or more
// contributor license agreements. Licensed under the Elastic License 2.0;
// you may not use this file except in compliance with the Elastic License 2.0.
// This software is patent protected. We welcome discussions - reach out at team@iii.dev
// See LICENSE and PATENTS files for details.

use super::*;

const GW: Ipv4Addr = Ipv4Addr::new(100, 96, 0, 1);
const PEER: Ipv4Addr = Ipv4Addr::new(203, 0, 113, 9);

fn grant(host: &str, port: u16) -> SealDestination {
    SealDestination {
        host: host.into(),
        port,
    }
}

#[test]
fn shared_peer_does_not_share_authority() {
    let mut grants = [
        grant("b.test", 443),
        grant("a.test", 80),
        grant("a.test", 81),
        grant("203.0.113.9", 22),
    ];
    let mut lookups = Vec::new();
    let policy = SealPolicy::compile(&grants, |name| {
        lookups.push(name.to_owned());
        Ok(PEER.into())
    })
    .unwrap();
    assert_eq!(lookups, ["a.test", "b.test"]);
    let a = policy.dns_a("A.Test.").unwrap();
    let b = policy.dns_a("b.test").unwrap();
    assert_ne!(a, b);
    grants.reverse();
    let reordered = SealPolicy::compile(&grants, |_| Ok(PEER.into())).unwrap();
    assert_eq!(reordered.dns_a("a.test"), Some(a));
    for name in ["x.a.test", "a.test..", "203.0.113.9", "other.test"] {
        assert_eq!(policy.dns_a(name), None);
    }
    for (alias, port) in [(a, 80), (a, 81), (b, 443), (PEER, 22)] {
        assert_eq!(
            policy.route((alias, port).into(), GW),
            Ok((PEER, port).into())
        );
    }
    for (ip, port, host) in [
        (a, 443, "a.test"),
        (b, 80, "b.test"),
        (b, 22, "b.test"),
        (PEER, 443, "203.0.113.9"),
    ] {
        assert_eq!(policy.route((ip, port).into(), GW), Err(host.into()));
    }
}

#[test]
fn only_exact_guest_literal_translates_to_loopback() {
    let policy = SealPolicy::compile(
        &[grant("100.96.0.1", 49134), grant("127.0.0.1", 80)],
        |_| unreachable!(),
    )
    .unwrap();
    let local = Ipv4Addr::LOCALHOST;
    assert_eq!(
        policy.route((GW, 49134).into(), GW),
        Ok((local, 49134).into())
    );
    assert_eq!(policy.route((GW, 80).into(), GW), Err(GW.to_string()));
    assert_eq!(
        policy.route((local, 49134).into(), GW),
        Err(local.to_string())
    );
}

#[test]
fn malformed_or_oversized_grants_never_call_resolver() {
    for bad in [
        "",
        "*.test",
        "UPPER",
        "a.",
        "-a",
        "a..b",
        "127.1",
        "0x7f",
        "a.123",
        "::1",
        "0.0.0.0",
        "224.0.0.1",
        "198.18.0.1",
    ] {
        assert!(
            SealPolicy::compile(
                &[grant("valid.test", 443), grant(bad, 443)],
                |_| unreachable!()
            )
            .is_err(),
            "{bad}"
        );
    }
    assert!(SealPolicy::compile(&[grant("ok", 0)], |_| unreachable!()).is_err());
    assert!(
        SealPolicy::compile(&vec![grant("ok", 80); MAX_GRANTS + 1], |_| unreachable!()).is_err()
    );
    assert!(
        serde_json::from_str::<SealDestination>(r#"{"host":"ok","port":80,"wildcard":true}"#)
            .is_err()
    );
}

#[test]
fn every_name_requires_a_supported_pin() {
    for pin in ["198.18.0.1", "::1", "0.0.0.0", "255.255.255.255"] {
        assert!(SealPolicy::compile(&[grant("a", 80)], |_| Ok(pin.parse().unwrap())).is_err());
    }
    let result = SealPolicy::compile(&[grant("a", 80), grant("b", 80)], |name| match name {
        "a" => Ok(PEER.into()),
        _ => Err(io::ErrorKind::NotFound.into()),
    });
    assert_eq!(result.unwrap_err().kind(), io::ErrorKind::NotFound);
}

/// Host loopback holds the engine's operator listener. Only the exact gateway
/// grant reaches it, never a name, whatever loopback address it resolves to.
#[test]
fn a_name_resolving_to_loopback_is_refused() {
    for pin in ["127.0.0.1", "127.0.0.53", "127.255.255.254"] {
        let error =
            SealPolicy::compile(&[grant("engine.test", 49134)], |_| Ok(pin.parse().unwrap()))
                .unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::InvalidInput, "{pin}");
        assert!(!error.to_string().contains("engine.test"), "{error}");
    }
    // One loopback name refuses the whole seal, before any later name resolves.
    let mut lookups = Vec::new();
    let result = SealPolicy::compile(&[grant("a.test", 80), grant("b.test", 80)], |name| {
        lookups.push(name.to_owned());
        Ok(Ipv4Addr::LOCALHOST.into())
    });
    assert!(result.is_err());
    assert_eq!(lookups, ["a.test"]);
    // The gateway literal still routes to host loopback.
    let policy = SealPolicy::compile(&[grant("100.96.0.1", 49134)], |_| unreachable!()).unwrap();
    assert_eq!(
        policy.route((GW, 49134).into(), GW),
        Ok((Ipv4Addr::LOCALHOST, 49134).into())
    );
}
