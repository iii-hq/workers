//! Touches, a few keys and turning: the server's second stream.
//!
//! **What isn't here can't be done.** scrcpy's server also starts apps, reads and
//! writes the clipboard, types, switches the screen off and more. No code here
//! writes any of those messages, so nobody who may use a [`Hand`] gets there.

use std::io::Result;

use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};

const KEYCODE: u8 = 0;
const TOUCH: u8 = 2;
const SCROLL: u8 = 3;
const ROTATE: u8 = 11;

const DOWN: u8 = 0;
const UP: u8 = 1;
const MOVE: u8 = 2;

/// What a person has, and what the server keeps apart.
const MOST_FINGERS: usize = 10;
/// The most the server scrolls at once.
const MOST_STEPS: f32 = 16.0;

/// A place on the picture, and how large the picture was that whoever touches
/// saw. The server drops a touch on a picture that has another size by now, so
/// one made before the phone was turned lands nowhere.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Place {
    x: u16,
    y: u16,
    width: u16,
    height: u16,
}

impl Place {
    /// `None` when it isn't on the picture.
    pub fn new(x: u16, y: u16, (width, height): (u16, u16)) -> Option<Self> {
        (x < width && y < height).then_some(Self {
            x,
            y,
            width,
            height,
        })
    }

    /// The nearest place on a picture of another size.
    fn on(self, (width, height): (u16, u16)) -> Self {
        Self {
            x: self.x.min(width.saturating_sub(1)),
            y: self.y.min(height.saturating_sub(1)),
            width,
            height,
        }
    }

    fn bytes(self) -> Vec<u8> {
        let mut out = Vec::with_capacity(12);
        out.extend(u32::from(self.x).to_be_bytes());
        out.extend(u32::from(self.y).to_be_bytes());
        out.extend(self.width.to_be_bytes());
        out.extend(self.height.to_be_bytes());
        out
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Phase {
    Down,
    Move,
    Up,
}

/// The keys there are, with Android's numbers (`KeyEvent`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u32)]
pub enum Key {
    Home = 3,
    Back = 4,
    Up = 19,
    Down = 20,
    Left = 21,
    Right = 22,
    Tab = 61,
    Enter = 66,
    Backspace = 67,
    Escape = 111,
    Delete = 112,
    RecentApps = 187,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Act {
    /// One of several fingers, told apart by a number of the caller's.
    Finger { id: u8, phase: Phase, at: Place },
    /// Pressed and let go.
    Key(Key),
    /// Steps of a wheel, to the right and up.
    Scroll { at: Place, right: f32, up: f32 },
    /// As the phone's own button for turning does.
    Rotate,
}

/// The one way to act on the device through this server.
pub struct Hand<W> {
    to: W,
    /// The fingers that lie on the screen, and where.
    down: Vec<(u8, Place)>,
    /// What isn't written yet, when somebody stopped waiting half way. A part of
    /// a message would spoil all that follow.
    unsent: Vec<u8>,
}

impl<W: AsyncWrite + Unpin> Hand<W> {
    pub fn new(to: W) -> Self {
        Self {
            to,
            down: Vec::new(),
            unsent: Vec::new(),
        }
    }

    /// Does it, and comes back when it is written. `false` for a finger that
    /// moves or lifts without lying on the screen, as one does that was lifted
    /// for somebody else, and for one that lies there already or is one too many.
    pub async fn act(&mut self, act: Act) -> Result<bool> {
        match act {
            Act::Finger { id, phase, at } => {
                let lies = self.down.iter().position(|(one, _)| *one == id);
                match (phase, lies) {
                    (Phase::Down, None) if self.down.len() < MOST_FINGERS => {
                        self.down.push((id, at));
                        self.finger(DOWN, id, at);
                    }
                    (Phase::Move, Some(nr)) => {
                        self.down[nr].1 = at;
                        self.finger(MOVE, id, at);
                    }
                    (Phase::Up, Some(nr)) => {
                        self.down.remove(nr);
                        self.finger(UP, id, at);
                    }
                    _ => return Ok(false),
                }
            }
            Act::Key(key) => {
                for action in [DOWN, UP] {
                    self.unsent.extend([KEYCODE, action]);
                    self.unsent.extend((key as u32).to_be_bytes());
                    // Not repeated, and nothing like shift held with it.
                    self.unsent.extend([0; 8]);
                }
            }
            Act::Scroll { at, right, up } => {
                self.unsent.push(SCROLL);
                self.unsent.extend(at.bytes());
                for steps in [right, up] {
                    // The cast ends at the largest and takes what is no number for 0.
                    let part = (steps / MOST_STEPS * 32_768.0) as i16;
                    self.unsent.extend(part.to_be_bytes());
                }
                self.unsent.extend([0; 4]);
            }
            Act::Rotate => self.unsent.push(ROTATE),
        }
        self.write().await?;
        Ok(true)
    }

    /// Lifts every finger, for whoever acts next. `size` is that of the picture
    /// now: a finger lifted on the picture from before the phone was turned would
    /// stay down.
    pub async fn lift(&mut self, size: (u16, u16)) -> Result<()> {
        for (id, at) in std::mem::take(&mut self.down) {
            self.finger(UP, id, at.on(size));
        }
        self.write().await
    }

    fn finger(&mut self, action: u8, id: u8, at: Place) {
        let pressure: u16 = if action == UP { 0 } else { u16::MAX };
        self.unsent.extend([TOUCH, action]);
        self.unsent.extend(u64::from(id).to_be_bytes());
        self.unsent.extend(at.bytes());
        self.unsent.extend(pressure.to_be_bytes());
        // No button of a mouse.
        self.unsent.extend([0; 8]);
    }

    async fn write(&mut self) -> Result<()> {
        while !self.unsent.is_empty() {
            let written = self.to.write(&self.unsent).await?;
            if written == 0 {
                return Err(std::io::ErrorKind::WriteZero.into());
            }
            self.unsent.drain(..written);
        }
        self.to.flush().await
    }
}

/// Waits on the other half of the hand's stream, where nothing should ever come:
/// the server only speaks there of the clipboard and of keyboards, and neither is
/// used. Comes back with why it is over. The worker then ends the server.
pub async fn silence<R: AsyncRead + Unpin>(mut from: R) -> &'static str {
    match from.read(&mut [0; 1]).await {
        Ok(0) => "the server on the device has ended",
        Ok(_) => "the server on the device said something nobody asked it for",
        Err(_) => "the connection to the device broke",
    }
}

/// The bytes here are what scrcpy 5.2's `ControlMessageReader.java` reads. None
/// of them has reached a device yet.
#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::AsyncReadExt;

    const SIZE: (u16, u16) = (1080, 1920);

    fn at(x: u16, y: u16) -> Place {
        Place::new(x, y, SIZE).unwrap()
    }

    fn finger(id: u8, phase: Phase, at: Place) -> Act {
        Act::Finger { id, phase, at }
    }

    /// Type, action, finger, place, size, pressure, two times no button.
    fn touch(action: u8, id: u8, x: [u8; 2], y: [u8; 2], size: [u8; 4], pressure: u8) -> Vec<u8> {
        let mut out = vec![2, action, 0, 0, 0, 0, 0, 0, 0, id];
        out.extend([0, 0, x[0], x[1], 0, 0, y[0], y[1]]);
        out.extend(size);
        out.extend([pressure; 2]);
        out.extend([0; 8]);
        out
    }
    const UPRIGHT: [u8; 4] = [0x04, 0x38, 0x07, 0x80];
    const TURNED: [u8; 4] = [0x07, 0x80, 0x04, 0x38];

    #[tokio::test]
    async fn each_act_is_the_message_the_server_reads() {
        let mut hand = Hand::new(Vec::new());
        assert!(
            hand.act(finger(3, Phase::Down, at(100, 200)))
                .await
                .unwrap()
        );
        let down = touch(0, 3, [0, 100], [0, 200], UPRIGHT, 0xff);
        assert_eq!(hand.to, down);
        assert_eq!(down.len(), 32);

        hand.to.clear();
        assert!(hand.act(Act::Key(Key::Enter)).await.unwrap());
        let press = |action| [0, action, 0, 0, 0, 66, 0, 0, 0, 0, 0, 0, 0, 0];
        assert_eq!(hand.to, [press(0), press(1)].concat());

        hand.to.clear();
        // The numbers of scrcpy's own test: 0, and -16 as 0x8000.
        let place = at(260, 1026);
        let scroll = |right, up| Act::Scroll {
            at: place,
            right,
            up,
        };
        hand.act(scroll(0.0, -16.0)).await.unwrap();
        let mut wheel = vec![3, 0, 0, 1, 4, 0, 0, 4, 2];
        wheel.extend(UPRIGHT);
        wheel.extend([0, 0, 0x80, 0, 0, 0, 0, 0]);
        assert_eq!(hand.to, wheel);
        hand.to.clear();
        hand.act(scroll(f32::NAN, 99.0)).await.unwrap();
        assert_eq!(hand.to[13..17], [0, 0, 0x7f, 0xff]);

        hand.to.clear();
        hand.act(Act::Rotate).await.unwrap();
        assert_eq!(hand.to, [11]);
    }

    #[tokio::test]
    async fn a_server_that_says_anything_is_ended() {
        assert!(silence(&b""[..]).await.contains("ended"));
        // Type 0: the clipboard of the phone.
        assert!(
            silence(&b"\0\0\0\0\x02hi"[..])
                .await
                .contains("nobody asked")
        );
    }

    #[tokio::test]
    async fn a_finger_that_does_not_lie_there_does_nothing() {
        let mut hand = Hand::new(Vec::new());
        let place = at(1, 1);
        assert!(!hand.act(finger(0, Phase::Move, place)).await.unwrap());
        assert!(!hand.act(finger(0, Phase::Up, place)).await.unwrap());
        for id in 0..10 {
            assert!(hand.act(finger(id, Phase::Down, place)).await.unwrap());
        }
        assert!(!hand.act(finger(0, Phase::Down, place)).await.unwrap());
        assert!(!hand.act(finger(10, Phase::Down, place)).await.unwrap());
        assert_eq!(hand.to.len(), 10 * 32);
        assert_eq!(Place::new(1080, 0, SIZE), None);
        assert_eq!(Place::new(0, 1920, SIZE), None);
    }

    #[tokio::test]
    async fn lifting_works_on_a_phone_that_was_turned_and_ends_the_gesture() {
        let mut hand = Hand::new(Vec::new());
        hand.act(finger(1, Phase::Down, at(5, 1900))).await.unwrap();
        hand.act(finger(2, Phase::Down, at(7, 8))).await.unwrap();
        hand.act(finger(2, Phase::Move, at(9, 8))).await.unwrap();
        hand.to.clear();
        hand.lift((1920, 1080)).await.unwrap();
        let first = touch(1, 1, [0, 5], [0x04, 0x37], TURNED, 0);
        let second = touch(1, 2, [0, 9], [0, 8], TURNED, 0);
        assert_eq!(hand.to, [first, second].concat());
        hand.to.clear();
        // Whoever had it goes on moving: nothing comes of it.
        assert!(!hand.act(finger(2, Phase::Move, at(9, 9))).await.unwrap());
        hand.lift(SIZE).await.unwrap();
        assert!(hand.to.is_empty());
    }

    #[tokio::test]
    async fn an_act_that_was_stopped_half_way_spoils_no_later_one() {
        // Takes 20 of the 32 bytes, then no more until somebody reads.
        let (ours, mut device) = tokio::io::duplex(20);
        let mut hand = Hand::new(ours);
        let down = hand.act(finger(0, Phase::Down, at(1, 2)));
        let stopped = tokio::time::timeout(std::time::Duration::from_millis(20), down).await;
        assert!(stopped.is_err());
        let reads = tokio::spawn(async move {
            let mut got = Vec::new();
            device.read_to_end(&mut got).await.unwrap();
            got
        });
        hand.lift(SIZE).await.unwrap();
        drop(hand);
        let whole = [
            touch(0, 0, [0, 1], [0, 2], UPRIGHT, 0xff),
            touch(1, 0, [0, 1], [0, 2], UPRIGHT, 0),
        ];
        assert_eq!(reads.await.unwrap(), whole.concat());
    }
}
