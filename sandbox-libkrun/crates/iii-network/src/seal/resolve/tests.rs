// Copyright Motia LLC and/or licensed to Motia LLC under one or more
// contributor license agreements. Licensed under the Elastic License 2.0;
// you may not use this file except in compliance with the Elastic License 2.0.
// This software is patent protected. We welcome discussions - reach out at team@iii.dev
// See LICENSE and PATENTS files for details.

use super::*;

#[test]
fn each_resolver_code_is_no_address_or_a_fault() {
    for code in [libc::EAI_NONAME, libc::EAI_NODATA] {
        assert_eq!(answer(Err(code)), Ok(vec![]), "{code}");
    }
    assert_eq!(
        answer(Err(libc::EAI_AGAIN)),
        Err(DestinationFault::Temporary)
    );
    for code in [
        libc::EAI_FAIL,
        libc::EAI_FAMILY,
        libc::EAI_MEMORY,
        libc::EAI_SYSTEM,
        libc::EAI_SERVICE,
        libc::EAI_BADFLAGS,
        12345,
    ] {
        assert_eq!(answer(Err(code)), Err(DestinationFault::Resolver), "{code}");
    }
    // A success with no address of a known family is no "no such name".
    assert_eq!(answer(Ok(vec![])), Err(DestinationFault::Resolver));
    let both = vec![Ipv6Addr::LOCALHOST.into(), Ipv4Addr::LOCALHOST.into()];
    assert_eq!(answer(Ok(both.clone())), Ok(both));
}

#[test]
fn the_system_resolver_gives_every_address() {
    assert_eq!(
        lookup("203.0.113.9"),
        Ok(vec![Ipv4Addr::new(203, 0, 113, 9).into()])
    );
    assert_eq!(
        lookup("2001:db8::9"),
        Ok(vec!["2001:db8::9".parse().unwrap()])
    );
    let localhost = lookup("localhost").unwrap();
    assert!(!localhost.is_empty() && localhost.iter().all(IpAddr::is_loopback));
    assert_eq!(lookup("a\0b"), Err(DestinationFault::Resolver));
}

/// What a name server answers, for the second question that macOS needs.
mod second_question {
    use super::super::confirm::says_no_address;
    use super::*;
    use hickory_proto::op::{Message, ResponseCode};
    use hickory_proto::rr::{RData, Record, rdata::A};
    use hickory_proto::serialize::binary::{BinDecodable, BinEncodable};
    use hickory_resolver::config::{NameServerConfig, ResolverConfig};
    use hickory_resolver::net::runtime::TokioRuntimeProvider;
    use std::time::Duration;

    /// The result for a name server that gives `reply`; `None`: no reply.
    async fn asked(reply: Option<(ResponseCode, bool)>) -> Result<(), DestinationFault> {
        let server = tokio::net::UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let mut config = NameServerConfig::udp(Ipv4Addr::LOCALHOST.into());
        config.connections[0].port = server.local_addr().unwrap().port();
        let mut builder = hickory_resolver::Resolver::builder_with_config(
            ResolverConfig::from_name_servers(vec![config]),
            TokioRuntimeProvider::default(),
        );
        builder.options_mut().timeout = Duration::from_millis(200);
        builder.options_mut().attempts = 1;
        let resolver = builder.build().unwrap();
        let serve = async {
            let mut buf = [0; 512];
            loop {
                let (n, from) = server.recv_from(&mut buf).await.unwrap();
                let query = Message::from_bytes(&buf[..n]).unwrap();
                assert_eq!(query.queries[0].name().to_ascii(), "gone.example.");
                let Some((code, address)) = reply else {
                    continue;
                };
                let mut answer = Message::response(query.id, query.op_code);
                answer.metadata.response_code = code;
                answer.metadata.recursion_available = true;
                answer.add_query(query.queries[0].clone());
                if address {
                    answer.add_answer(Record::from_rdata(
                        query.queries[0].name().clone(),
                        60,
                        RData::A(A(Ipv4Addr::new(203, 0, 113, 9))),
                    ));
                }
                let raw = answer.to_bytes().unwrap();
                server.send_to(&raw, from).await.unwrap();
            }
        };
        tokio::select! {
            result = says_no_address(&resolver, "gone.example") => result,
            () = serve => unreachable!(),
        }
    }

    #[tokio::test]
    async fn only_a_name_servers_no_is_no_address() {
        assert_eq!(asked(Some((ResponseCode::NXDomain, false))).await, Ok(()));
        assert_eq!(asked(Some((ResponseCode::NoError, false))).await, Ok(()));
        for reply in [
            Some((ResponseCode::ServFail, false)),
            Some((ResponseCode::Refused, false)),
            Some((ResponseCode::NoError, true)),
            None,
        ] {
            assert_eq!(
                asked(reply).await,
                Err(DestinationFault::Temporary),
                "{reply:?}"
            );
        }
    }
}
