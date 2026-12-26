use super::super::Owner;
use super::{ack_frame, end_frame, prove};
use iii_filesystem::GrantMode;
use std::io::{self, Read, Write};
use std::net::Shutdown;
use std::os::unix::fs::FileExt;
use std::os::unix::net::UnixStream;
use std::time::{Duration, Instant};

const G: [u8; 32] = [0x5a; 32];

fn served(data: &[u8]) -> io::Result<(Owner, (UnixStream, UnixStream))> {
    let file = tempfile::tempfile()?;
    file.write_all_at(data, 0)?;
    let (owner, lanes) = Owner::new(G, vec![(file, GrantMode::ReadWrite)])?;
    owner.end_on_frame()?;
    Ok((owner, lanes))
}

fn request(ctrl: &mut UnixStream, fields: [u64; 7]) -> io::Result<()> {
    ctrl.write_all(&G)?;
    for word in fields {
        ctrl.write_all(&word.to_le_bytes())?;
    }
    Ok(())
}

/// The hello of one slot: magic, generation, count, one mode.
fn skip_hello(ctrl: &mut UnixStream) -> io::Result<()> {
    ctrl.read_exact(&mut [0; 4 + 32 + 8 + 1])
}

/// One reply's value (status 0 asserted).
fn value(ctrl: &mut UnixStream) -> io::Result<u64> {
    let mut frame = [0; 56];
    ctrl.read_exact(&mut frame)?;
    let word = |i: usize| u64::from_le_bytes(frame[32 + i * 8..40 + i * 8].try_into().unwrap());
    assert_eq!(word(1), 0, "status");
    Ok(word(2))
}

/// Waits until the owner's service ends on its own (no revoke or drain).
fn ended_by_itself(owner: &Owner) {
    let until = Instant::now() + Duration::from_secs(10);
    while !owner.ended_by_itself() {
        assert!(Instant::now() < until, "service still running");
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn lost(owner: &Owner) -> bool {
    *owner.failure_signal().borrow()
}

/// The boot owner's END after the reap: the owner answers what the VMM
/// left queued first (an unread hello, replies, a read's payload on the
/// byte lane), then the ACK. The lanes' end that follows is in order.
#[test]
fn an_end_frame_after_the_reap_is_an_orderly_end() -> io::Result<()> {
    for left in ["hello", "replies", "payload"] {
        let (owner, (mut ctrl, data)) = served(&vec![7; 256 << 10])?;
        match left {
            "hello" => (),
            "replies" => {
                skip_hello(&mut ctrl)?;
                for seq in 1..=3 {
                    // A stat of slot 0 with the wrong access: EACCES, unread.
                    request(&mut ctrl, [seq, 1, 0, 0, 0, 0, 0])?;
                }
            }
            _ => {
                skip_hello(&mut ctrl)?;
                request(&mut ctrl, [1, 2, 0, 0, 0, 0, 0])?;
                let handle = value(&mut ctrl)?;
                // 128 KiB more than the byte lane's buffer holds.
                request(&mut ctrl, [2, 3, 0, handle, 0, 128 << 10, 0])?;
            }
        }
        assert!(prove(&G, &(ctrl, data)), "{left}");
        ended_by_itself(&owner);
        assert!(!lost(&owner), "{left}");
        owner.drain()?;
    }
    Ok(())
}

/// The VMM shut a lane (`Wire::break_off`, both ways, or only its write
/// side as macOS's fallback): no END is written, and the lanes' end is a
/// loss, however soon the boot owner ends after it.
#[test]
fn a_lane_the_vmm_shut_gets_no_end_and_is_a_loss() -> io::Result<()> {
    for (lane, how) in [
        (0, Shutdown::Both),
        (1, Shutdown::Both),
        (0, Shutdown::Write),
        (1, Shutdown::Write),
        (0, Shutdown::Read),
        (1, Shutdown::Read),
    ] {
        let (owner, (mut ctrl, data)) = served(b"x")?;
        skip_hello(&mut ctrl)?;
        [&ctrl, &data][lane].shutdown(how)?;
        assert!(!prove(&G, &(ctrl, data)), "lane {lane} {how:?}");
        ended_by_itself(&owner);
        assert!(lost(&owner), "lane {lane} {how:?}");
        owner.drain()?;
    }
    Ok(())
}

/// Lanes that end with no END (a crash of the boot owner, a VMM that ends
/// while it still holds them) are a loss.
#[test]
fn lanes_that_end_without_the_end_frame_are_a_loss() -> io::Result<()> {
    let (owner, lanes) = served(b"x")?;
    drop(lanes);
    ended_by_itself(&owner);
    assert!(lost(&owner));
    owner.drain()?;
    // A revoke right after (the manager saw the boot owner exit) does not
    // hide it, whichever comes first.
    let (owner, lanes) = served(b"x")?;
    drop(lanes);
    owner.revoke()?;
    assert!(lost(&owner));
    owner.drain()
}

/// An END of another generation, a partial request before it (the frame
/// read is then out of sequence), or any byte after it is no proof: a
/// protocol break, so a loss.
#[test]
fn a_broken_end_is_a_loss() -> io::Result<()> {
    for case in ["generation", "partial", "after"] {
        let (owner, (mut ctrl, data)) = served(b"x")?;
        skip_hello(&mut ctrl)?;
        match case {
            "generation" => ctrl.write_all(&end_frame(&[1; 32]))?,
            "partial" => {
                ctrl.write_all(&G[..13])?;
                ctrl.write_all(&end_frame(&G))?;
            }
            _ => {
                ctrl.write_all(&end_frame(&G))?;
                let mut ack = [0; 56];
                ctrl.read_exact(&mut ack)?;
                assert_eq!(ack, ack_frame(&G));
                request(&mut ctrl, [1, 1, 0, 0, 0, 0, 0])?;
            }
        }
        ended_by_itself(&owner);
        assert!(lost(&owner), "{case}");
        drop((ctrl, data));
        owner.drain()?;
    }
    Ok(())
}
