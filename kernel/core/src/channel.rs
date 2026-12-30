//! Message channels: two ends, each with a bounded inbox.
//!
//! This holds the state and decides who to wake. The caller does the blocking.
//! `W` identifies a waiting thread. Each end has one owner, so at most one
//! thread waits at each: for a message, or for room to send one.
//!
//! A message can carry a handle, `H`, which may be the end of another channel.
//! While an end is on its way in a message, there are no handles in its own
//! inbox. So ends never form a circle that nobody can reach, and never nest
//! more than one deep.

use alloc::boxed::Box;
use alloc::collections::VecDeque;

/// Messages waiting in one inbox before senders have to wait.
pub const CAPACITY: usize = 4;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side {
    A,
    B,
}

#[derive(Debug, PartialEq, Eq)]
pub struct Message<H> {
    pub data: Box<[u8]>,
    pub handle: Option<H>,
}

type Inbox<H> = VecDeque<Message<H>>;

#[derive(Debug)]
struct End<W, H> {
    inbox: Inbox<H>,
    open: bool,
    /// On its way in a message, so nobody can receive from it.
    travelling: bool,
    waiter: Option<W>,
}

impl<W, H> End<W, H> {
    fn holds_handle(&self) -> bool {
        self.inbox.iter().any(|message| message.handle.is_some())
    }
}

#[derive(Debug)]
pub struct Channel<W, H> {
    a: End<W, H>,
    b: End<W, H>,
}

/// `wake` is a thread that may now be able to continue. It must check again,
/// because wakes can be spurious.
#[derive(Debug, PartialEq, Eq)]
pub enum Sent<W, H> {
    Done {
        wake: Option<W>,
    },
    /// The caller is registered as waiting, and gets its message back.
    Full(Message<H>),
    Closed,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Received<W, H> {
    Message {
        message: Message<H>,
        wake: Option<W>,
    },
    /// The caller is registered as waiting.
    Empty,
    /// The next message is larger than the caller allows. It stays queued.
    TooLong,
    /// The next message carries a handle, which the caller has no room for. It
    /// stays queued.
    NoRoom,
    /// The other end is gone and every message it sent has been received.
    Closed,
}

impl<W, H> Channel<W, H> {
    pub fn new() -> Self {
        let end = || End {
            inbox: VecDeque::new(),
            open: true,
            travelling: false,
            waiter: None,
        };
        Self { a: end(), b: end() }
    }

    /// The end at `side`, then the other one.
    fn ends(&mut self, side: Side) -> (&mut End<W, H>, &mut End<W, H>) {
        match side {
            Side::A => (&mut self.a, &mut self.b),
            Side::B => (&mut self.b, &mut self.a),
        }
    }

    /// If the message carries an end, that end must have departed.
    pub fn send(&mut self, side: Side, message: Message<H>, caller: W) -> Sent<W, H> {
        let (own, peer) = self.ends(side);
        // One handle at a time also bounds the memory that messages can use.
        let refuses_handle = peer.travelling || peer.holds_handle();
        if !peer.open {
            Sent::Closed
        } else if peer.inbox.len() >= CAPACITY || message.handle.is_some() && refuses_handle {
            own.waiter = Some(caller);
            Sent::Full(message)
        } else {
            peer.inbox.push_back(message);
            Sent::Done {
                wake: peer.waiter.take(),
            }
        }
    }

    /// `room` is whether the caller can take a handle.
    pub fn receive(&mut self, side: Side, limit: usize, room: bool, caller: W) -> Received<W, H> {
        let (own, peer) = self.ends(side);
        match own.inbox.front() {
            Some(next) if next.data.len() > limit => return Received::TooLong,
            Some(next) if next.handle.is_some() && !room => return Received::NoRoom,
            Some(_) => {}
            None if !peer.open => return Received::Closed,
            None => {}
        }
        match own.inbox.pop_front() {
            Some(message) => Received::Message {
                message,
                wake: peer.waiter.take(),
            },
            None => {
                own.waiter = Some(caller);
                Received::Empty
            }
        }
    }

    /// Whether receiving would not wait. If it would, `caller` is woken once
    /// that may have changed.
    pub fn poll(&mut self, side: Side, caller: W) -> bool {
        let (own, peer) = self.ends(side);
        let ready = !own.inbox.is_empty() || !peer.open;
        if !ready {
            own.waiter = Some(caller);
        }
        ready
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

    /// Prepares an end for being sent. Fails if a handle waits in its inbox.
    pub fn depart(&mut self, side: Side) -> bool {
        let (own, _) = self.ends(side);
        own.travelling = !own.holds_handle();
        own.travelling
    }

    /// The end was received, or was not sent after all. Returns a thread to wake.
    pub fn arrive(&mut self, side: Side) -> Option<W> {
        let (own, peer) = self.ends(side);
        own.travelling = false;
        peer.waiter.take()
    }

    /// Returns a thread to wake and the unread messages, which the caller must
    /// drop once it no longer has this channel locked. Messages already sent to
    /// the other end can still be received.
    pub fn close(&mut self, side: Side) -> (Option<W>, Inbox<H>) {
        let (own, peer) = self.ends(side);
        own.open = false;
        own.waiter = None;
        (peer.waiter.take(), core::mem::take(&mut own.inbox))
    }
}

impl<W, H> Default for Channel<W, H> {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::Side::*;
    use super::*;

    type Channel = super::Channel<u32, char>;

    fn text(message: &str) -> Message<char> {
        Message {
            data: message.as_bytes().into(),
            handle: None,
        }
    }

    fn with(handle: char) -> Message<char> {
        Message {
            data: Box::default(),
            handle: Some(handle),
        }
    }

    const SENT: Sent<u32, char> = Sent::Done { wake: None };

    #[test]
    fn delivers_in_order_and_in_both_directions() {
        let mut c = Channel::new();
        assert_eq!(c.send(A, text("1"), 10), Sent::Done { wake: None });
        assert_eq!(c.send(A, text("2"), 10), Sent::Done { wake: None });
        assert_eq!(c.send(B, text("3"), 20), Sent::Done { wake: None });
        for (side, expected) in [(B, "1"), (B, "2"), (A, "3")] {
            let message = text(expected);
            assert_eq!(
                c.receive(side, 9, true, 0),
                Received::Message {
                    message,
                    wake: None
                }
            );
        }
    }

    #[test]
    fn wakes_a_waiting_receiver_once() {
        let mut c = Channel::new();
        assert_eq!(c.receive(B, 9, true, 20), Received::Empty);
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
            c.receive(B, 9, true, 20),
            Received::Message { wake: Some(10), .. }
        ));
        assert_eq!(c.send(A, text("last"), 10), Sent::Done { wake: None });
    }

    #[test]
    fn watching_reports_a_closed_peer() {
        let mut c = Channel::new();
        assert!(c.watch(A, 10));
        assert_eq!(c.close(B).0, Some(10));
        assert!(!c.watch(A, 10));
    }

    #[test]
    fn an_oversized_message_is_not_lost() {
        let mut c = Channel::new();
        c.send(A, text("long"), 10);
        assert_eq!(c.receive(B, 3, true, 20), Received::TooLong);
        assert!(matches!(
            c.receive(B, 4, true, 20),
            Received::Message { .. }
        ));
    }

    #[test]
    fn closing_wakes_the_peer_and_keeps_sent_messages() {
        let mut c = Channel::new();
        assert_eq!(c.receive(B, 9, true, 20), Received::Empty);
        assert_eq!(c.close(A).0, Some(20));
        assert_eq!(c.receive(B, 9, true, 20), Received::Closed);

        let mut c = Channel::new();
        c.send(A, text("x"), 10);
        assert_eq!(c.close(A).0, None);
        assert!(matches!(
            c.receive(B, 9, true, 20),
            Received::Message { .. }
        ));
        assert_eq!(c.receive(B, 9, true, 20), Received::Closed);
        assert_eq!(c.send(B, text("y"), 20), Sent::Closed);
    }

    #[test]
    fn handles_are_delivered_one_at_a_time() {
        let mut c = Channel::new();
        assert_eq!(c.send(A, with('x'), 10), SENT);
        // Another handle waits, and other messages do not.
        assert_eq!(c.send(A, with('y'), 10), Sent::Full(with('y')));
        assert_eq!(c.send(A, text("1"), 10), SENT);
        assert_eq!(c.receive(B, 9, false, 20), Received::NoRoom);
        assert_eq!(
            c.receive(B, 9, true, 20),
            Received::Message {
                message: with('x'),
                wake: Some(10)
            }
        );
        assert_eq!(c.send(A, with('y'), 10), SENT);
        // A message without a handle needs no room.
        assert!(matches!(
            c.receive(B, 9, false, 20),
            Received::Message { .. }
        ));
    }

    #[test]
    fn a_travelling_end_holds_no_handles() {
        let mut c = Channel::new();
        assert_eq!(c.send(A, with('x'), 10), SENT);
        assert!(!c.depart(B));
        assert!(matches!(
            c.receive(B, 9, true, 20),
            Received::Message { .. }
        ));
        assert!(c.depart(B));
        assert_eq!(c.send(A, with('y'), 10), Sent::Full(with('y')));
        assert_eq!(c.send(A, text("1"), 10), SENT);
        assert_eq!(c.arrive(B), Some(10));
        assert_eq!(c.send(A, with('y'), 10), SENT);
        // The handle comes back to whoever drops it.
        let (_, unread) = c.close(B);
        assert_eq!(unread, [text("1"), with('y')]);
        assert_eq!(c.send(A, with('z'), 10), Sent::Closed);
    }

    #[test]
    fn polling_agrees_with_receiving() {
        let mut c = Channel::new();
        assert!(!c.poll(B, 20));
        assert_eq!(c.send(A, text("x"), 10), Sent::Done { wake: Some(20) });
        assert!(c.poll(B, 20));
        assert!(matches!(
            c.receive(B, 9, true, 20),
            Received::Message { .. }
        ));
        assert!(!c.poll(B, 20));
        assert_eq!(c.close(A).0, Some(20));
        assert!(c.poll(B, 20));
        assert_eq!(c.receive(B, 9, true, 20), Received::Closed);
    }
}
