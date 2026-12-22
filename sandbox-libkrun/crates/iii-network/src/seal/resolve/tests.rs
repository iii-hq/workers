// Copyright Motia LLC and/or licensed to Motia LLC under one or more
// contributor license agreements. Licensed under the Elastic License 2.0;
// you may not use this file except in compliance with the Elastic License 2.0.
// This software is patent protected. We welcome discussions - reach out at team@iii.dev
// See LICENSE and PATENTS files for details.

use hickory_resolver::proto::rr::Name;

use super::*;

const NO: fn() -> Result<(), DestinationFault> = || Ok(());
const NOT_ASKED: fn() -> Result<(), DestinationFault> = || unreachable!("a second question");

#[test]
fn each_resolver_code_is_no_address_or_a_fault() {
    for code in [libc::EAI_NONAME, libc::EAI_NODATA] {
        assert_eq!(answer(Err(code), NO), Ok(vec![]), "{code}");
    }
    let temporary = answer(Err(libc::EAI_AGAIN), NOT_ASKED);
    assert_eq!(temporary, Err(DestinationFault::Temporary));
    for code in [
        libc::EAI_FAIL,
        libc::EAI_FAMILY,
        libc::EAI_MEMORY,
        libc::EAI_SYSTEM,
        libc::EAI_SERVICE,
        libc::EAI_BADFLAGS,
        12345,
    ] {
        let failed = answer(Err(code), NOT_ASKED);
        assert_eq!(failed, Err(DestinationFault::Resolver), "{code}");
    }
    // A success with no address of a known family is no "no such name".
    let empty = answer(Ok(vec![]), NOT_ASKED);
    assert_eq!(empty, Err(DestinationFault::Resolver));
    let both = vec![Ipv6Addr::LOCALHOST.into(), Ipv4Addr::LOCALHOST.into()];
    assert_eq!(answer(Ok(both.clone()), NOT_ASKED), Ok(both));
}

/// glibc 2.43 gives EAI_NODATA for A: SERVFAIL with AAAA: no record, and only
/// the IPv6 address for A: SERVFAIL with AAAA: an address.
#[test]
fn no_ipv4_address_needs_a_name_server_that_says_so() {
    let six = vec![Ipv6Addr::LOCALHOST.into()];
    assert_eq!(answer(Ok(six.clone()), NO), Ok(six.clone()));
    for found in [Err(libc::EAI_NONAME), Err(libc::EAI_NODATA), Ok(six)] {
        let fault = DestinationFault::Temporary;
        assert_eq!(answer(found, || Err(fault)), Err(fault));
    }
}

#[test]
fn getaddrinfo_gives_every_address() {
    let peer: IpAddr = Ipv4Addr::new(203, 0, 113, 9).into();
    assert_eq!(lookup("203.0.113.9"), Ok(vec![peer]));
    let six: IpAddr = "2001:db8::9".parse().unwrap();
    assert_eq!(getaddrinfo("2001:db8::9"), Ok(vec![six]));
    let localhost = getaddrinfo("localhost").unwrap();
    assert!(!localhost.is_empty() && localhost.iter().all(IpAddr::is_loopback));
    assert_eq!(lookup("a\0b"), Err(DestinationFault::Resolver));
}

#[test]
fn the_second_question_covers_the_search_domains() {
    let asked = |domain: Option<&str>, search: &[&str], name| {
        let domains = |domain: &&str| Name::from_ascii(domain).unwrap();
        let domain = domain.as_ref().map(domains);
        let search = search.iter().map(domains).collect();
        names(&ResolverConfig::from_parts(domain, search, vec![]), name)
    };
    assert_eq!(
        asked(
            Some("host.example"),
            &["corp.example", "lab.example."],
            "db.prod"
        ),
        ["db.prod.", "db.prod.corp.example.", "db.prod.lab.example."]
    );
    // No search list: the domain of the host.
    assert_eq!(
        asked(Some("host.example"), &[], "db.prod"),
        ["db.prod.", "db.prod.host.example."]
    );
    // systemd-resolved writes the root when there is no search domain.
    assert_eq!(asked(None, &["."], "db.prod"), ["db.prod."]);
    // mDNS.
    assert_eq!(asked(None, &["local"], "db.prod"), ["db.prod."]);
    assert!(asked(None, &["."], "db.local").is_empty());
}

/// What the name servers answer to the second question.
mod second_question {
    use super::super::no_ipv4;
    use super::*;
    use hickory_proto::op::Message;
    use hickory_proto::rr::rdata::{A, CNAME};
    use hickory_proto::rr::{RData, Record};
    use hickory_proto::serialize::binary::{BinDecodable, BinEncodable};
    use tokio::net::UdpSocket;

    #[derive(Clone, Copy, Debug)]
    enum Reply {
        Code(ResponseCode),
        Address,
        /// The name is another one, which has no A record.
        Alias,
        /// The name does not exist, and the lookup in the search domain fails.
        SearchFails,
        Silent,
    }
    use Reply::*;
    const NX: Reply = Code(ResponseCode::NXDomain);
    const FAIL: Reply = Code(ResponseCode::ServFail);

    async fn serve(server: UdpSocket, reply: Reply) {
        let mut buf = [0; 512];
        loop {
            let (n, from) = server.recv_from(&mut buf).await.unwrap();
            let query = Message::from_bytes(&buf[..n]).unwrap();
            let asked = query.queries[0].name().clone();
            let mut answer = Message::response(query.id, query.op_code);
            answer.metadata.recursion_available = true;
            answer.add_query(query.queries[0].clone());
            match reply {
                Silent => continue,
                Code(code) => answer.metadata.response_code = code,
                SearchFails => {
                    let search = asked.to_ascii().ends_with(".corp.test.");
                    let code = [ResponseCode::NXDomain, ResponseCode::ServFail];
                    answer.metadata.response_code = code[usize::from(search)];
                }
                Address => {
                    let peer = RData::A(A(Ipv4Addr::new(203, 0, 113, 9)));
                    answer.add_answer(Record::from_rdata(asked, 60, peer));
                }
                Alias if asked.to_ascii() == "gone.example." => {
                    let other = Name::from_ascii("other.example.").unwrap();
                    let other = RData::CNAME(CNAME(other));
                    answer.add_answer(Record::from_rdata(asked, 60, other));
                }
                Alias => {}
            }
            let raw = answer.to_bytes().unwrap();
            server.send_to(&raw, from).await.unwrap();
        }
    }

    async fn asked(replies: &[Reply]) -> Result<(), DestinationFault> {
        let mut servers = Vec::new();
        for reply in replies {
            let server = UdpSocket::bind("127.0.0.1:0").await.unwrap();
            let mut config = NameServerConfig::udp(Ipv4Addr::LOCALHOST.into());
            config.connections[0].port = server.local_addr().unwrap().port();
            servers.push(config);
            tokio::spawn(serve(server, *reply));
        }
        let search = vec![Name::from_ascii("corp.test").unwrap()];
        let config = ResolverConfig::from_parts(None, search, servers);
        no_ipv4(&config, "gone.example", Duration::from_millis(200)).await
    }

    #[tokio::test]
    async fn only_a_name_servers_no_is_no_ipv4_address() {
        for replies in [
            &[NX][..],
            &[Code(ResponseCode::NoError)],
            &[Alias],
            // The next server answers for one that fails.
            &[FAIL, NX],
            &[Code(ResponseCode::Refused), NX],
            &[Silent, NX],
        ] {
            assert_eq!(asked(replies).await, Ok(()), "{replies:?}");
        }
        for replies in [
            &[][..],
            &[FAIL],
            &[SearchFails],
            &[Code(ResponseCode::Refused)],
            &[Silent, FAIL],
            &[Address],
            &[Address, NX],
        ] {
            let result = asked(replies).await;
            assert_eq!(result, Err(DestinationFault::Temporary), "{replies:?}");
        }
    }
}
