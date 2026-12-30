//! Message channels: two ends, each with a bounded inbox.
//!
//! This holds the state and decides who to wake. The caller does the blocking.
//! `W` identifies a waiting thread. Each end has one owner, so at most one
//! thread waits at each: for a message, or for room to send one.

use alloc::boxed::Box;
use alloc::collections::VecDeque;

/// Messages waiting in one inbox before senders have to wait.
pub const CAPACITY: usize = 4;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side {
    A,
    B,
}

#[derive(Debug)]
struct End<W> {
    inbox: VecDeque<Box<[u8]>>,
    open: bool,
    waiter: Option<W>,
}

#[derive(Debug)]
pub struct Channel<W> {
    a: End<W>,
    b: End<W>,
}

/// `wake` is a thread that may now be able to continue. It must check again,
/// because wakes can be spurious.
#[derive(Debug, PartialEq, Eq)]
pub enum Sent<W> {
    Done {
        wake: Option<W>,
    },
    /// The caller is registered as waiting, and gets its message back.
    Full(Box<[u8]>),
    Closed,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Received<W> {
    Message {
        data: Box<[u8]>,
        wake: Option<W>,
    },
    /// The caller is registered as waiting.
    Empty,
    /// The next message is larger than the caller allows. It stays queued.
    TooLong,
    /// The other end is gone and every message it sent has been received.
    Closed,
}

impl<W> Channel<W> {
    pub fn new() -> Self {
        let end = || End {
            inbox: VecDeque::new(),
            open: true,
            waiter: None,
        };
        Self { a: end(), b: end() }
    }

    /// The end at `side`, then the other one.
    fn ends(&mut self, side: Side) -> (&mut End<W>, &mut End<W>) {
        match side {
            Side::A => (&mut self.a, &mut self.b),
            Side::B => (&mut self.b, &mut self.a),
        }
    }

    pub fn send(&mut self, side: Side, message: Box<[u8]>, caller: W) -> Sent<W> {
        let (own, peer) = self.ends(side);
        if !peer.open {
            Sent::Closed
        } else if peer.inbox.len() >= CAPACITY {
            own.waiter = Some(caller);
            Sent::Full(message)
        } else {
            peer.inbox.push_back(message);
            Sent::Done {
                wake: peer.waiter.take(),
            }
        }
    }

    pub fn receive(&mut self, side: Side, limit: usize, caller: W) -> Received<W> {
        let (own, peer) = self.ends(side);
        match own.inbox.front() {
            Some(next) if next.len() > limit => return Received::TooLong,
            Some(_) => {}
            None if !peer.open => return Received::Closed,
            None => {}
        }
        match own.inbox.pop_front() {
            Some(data) => Received::Message {
                data,
                wake: peer.waiter.take(),
            },
            None => {
                own.waiter = Some(caller);
                Received::Empty
            }
        }
    }

    /// Whether the other end is open. If so, `caller` is woken when it closes,
    /// or when a message arrives.
    pub fn watch(&mut self, side: Side, caller: W) -> bool {
        let (own, peer) = self.ends(side);
        if peer.open {
            own.waiter = Some(caller);
        }
        peer.open
    }

    /// Returns a thread to wake. Unread messages at this end are discarded;
    /// those already sent to the other end can still be received.
    pub fn close(&mut self, side: Side) -> Option<W> {
        let (own, peer) = self.ends(side);
        own.open = false;
        own.inbox = VecDeque::new();
        own.waiter = None;
        peer.waiter.take()
    }
}

impl<W> Default for Channel<W> {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::Side::*;
    use super::*;

    fn text(message: &str) -> Box<[u8]> {
        message.as_bytes().into()
    }

    #[test]
    fn delivers_in_order_and_in_both_directions() {
        let mut c = Channel::new();
        assert_eq!(c.send(A, text("1"), 10), Sent::Done { wake: None });
        assert_eq!(c.send(A, text("2"), 10), Sent::Done { wake: None });
        assert_eq!(c.send(B, text("3"), 20), Sent::Done { wake: None });
        for (side, expected) in [(B, "1"), (B, "2"), (A, "3")] {
            let data = text(expected);
            assert_eq!(
                c.receive(side, 9, 0),
                Received::Message { data, wake: None }
            );
        }
    }

    #[test]
    fn wakes_a_waiting_receiver_once() {
        let mut c = Channel::new();
        assert_eq!(c.receive(B, 9, 20), Received::Empty);
        assert_eq!(c.send(A, text("x"), 10), Sent::Done { wake: Some(20) });
        assert_eq!(c.send(A, text("y"), 10), Sent::Done { wake: None });
    }

    #[test]
    fn a_full_channel_makes_the_sender_wait_for_room() {
        let mut c = Channel::new();
        for _ in 0..CAPACITY {
            assert_eq!(c.send(A, text("x"), 10), Sent::Done { wake: None });
        }
        assert_eq!(c.send(A, text("last"), 10), Sent::Full(text("last")));
        assert!(matches!(
            c.receive(B, 9, 20),
            Received::Message { wake: Some(10), .. }
        ));
        assert_eq!(c.send(A, text("last"), 10), Sent::Done { wake: None });
    }

    #[test]
    fn watching_reports_a_closed_peer() {
        let mut c = Channel::new();
        assert!(c.watch(A, 10));
        assert_eq!(c.close(B), Some(10));
        assert!(!c.watch(A, 10));
    }

    #[test]
    fn an_oversized_message_is_not_lost() {
        let mut c = Channel::new();
        c.send(A, text("long"), 10);
        assert_eq!(c.receive(B, 3, 20), Received::TooLong);
        assert!(matches!(c.receive(B, 4, 20), Received::Message { .. }));
    }

    #[test]
    fn closing_wakes_the_peer_and_keeps_sent_messages() {
        let mut c = Channel::new();
        assert_eq!(c.receive(B, 9, 20), Received::Empty);
        assert_eq!(c.close(A), Some(20));
        assert_eq!(c.receive(B, 9, 20), Received::Closed);

        let mut c = Channel::new();
        c.send(A, text("x"), 10);
        assert_eq!(c.close(A), None);
        assert!(matches!(c.receive(B, 9, 20), Received::Message { .. }));
        assert_eq!(c.receive(B, 9, 20), Received::Closed);
        assert_eq!(c.send(B, text("y"), 20), Sent::Closed);
    }
}
