// Copyright Motia LLC and/or licensed to Motia LLC under one or more
// contributor license agreements. Licensed under the Elastic License 2.0.

//! Transport prerequisite only: no VM, filesystem grant, engine client or listener.
//! The pinned SDK can produce and consume its local byte streams on an inherited
//! socket. Its own read sizing and the socket's backpressure carry large writes.
#![cfg(target_os = "linux")]

use futures::StreamExt;
use iii_sdk::{InputStream, OutputStream};
use std::time::Duration;
use tokio::io::AsyncReadExt;
use tokio::net::UnixStream;

#[tokio::test]
async fn private_socket_carries_one_large_logical_write_and_reply_via_sdk_streams() {
    tokio::time::timeout(Duration::from_secs(15), async {
        let (host, vm) = UnixStream::pair().unwrap();
        let (hr, hw) = host.into_split();
        let (vr, vw) = vm.into_split();
        let mut host_in = InputStream::from_reader(hr);
        let host_out = OutputStream::to_writer(hw);
        let mut vm_in = InputStream::from_reader(vr);
        let vm_out = OutputStream::to_writer(vw);
        let expected: Vec<_> = (0..2 * 1024 * 1024 + 37usize)
            .map(|n| ((n % 251) ^ ((n >> 12) & 0xff)) as u8)
            .collect();
        let send = async {
            vm_out.write(&expected).await.unwrap(); // one logical write
            vm_out.close().await.unwrap(); // only this direction ends
        };
        let mediate = async {
            let mut total = 0;
            let mut pieces = 0;
            while let Some(piece) = host_in.next().await {
                let bytes = piece.unwrap(); // the SDK chooses the pieces
                assert_eq!(
                    Some(bytes.as_ref()),
                    expected.get(total..total + bytes.len())
                );
                total += bytes.len();
                pieces += 1;
                host_out.write(&bytes).await.unwrap();
            }
            assert_eq!(total, expected.len());
            assert!(pieces > 1);
            host_out.close().await.unwrap();
        };
        let receive = async {
            let mut actual = Vec::new(); // known, deterministic test fixture only
            vm_in.read_to_end(&mut actual).await.unwrap();
            assert_eq!(actual, expected);
        };
        tokio::join!(send, mediate, receive);
    })
    .await
    .expect("private SDK stream did not complete");
}
