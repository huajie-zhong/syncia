use std::{collections::BTreeSet, net::SocketAddr, sync::mpsc::{channel, Receiver}, time::{Duration, Instant}};
use syncia::link::*;
use syncia_core::Side;

struct End {
    link: Link,
    events: Receiver<LinkEvent>,
}
fn end(me: Side, key: u8, known: &[u16]) -> End {
    let (tell, events) = channel();
    let known = known.iter().map(|p| SocketAddr::from(([127, 0, 0, 1], *p))).collect();
    let link = Link::start(Config { me, key: [key; 32], port: 0, known, beacons: false, outdated: Default::default() }, move |e| {
        let _ = tell.send(e);
    });
    End { link: link.unwrap(), events }
}
impl End {
    fn until<T>(&self, secs: u64, f: impl Fn(LinkEvent) -> Option<T>) -> Option<T> {
        let end = Instant::now() + Duration::from_secs(secs);
        while let Ok(e) = self.events.recv_timeout(end.saturating_duration_since(Instant::now())) {
            if let Some(x) = f(e) {
                return Some(x);
            }
        }
        None
    }
    fn up(&self) -> u32 {
        self.until(10, |e| if let LinkEvent::Up(n) = e { Some(n) } else { None }).expect("connected")
    }
    fn message(&self) -> (u16, Vec<u8>) {
        self.until(10, |e| if let LinkEvent::Message(f, b) = e { Some((f, b)) } else { None }).expect("a message")
    }
}

#[test]
fn messages_both_ways() {
    let a = end(Side::Leader, 1, &[]);
    let b = end(Side::Follower, 1, &[a.link.port]);
    let n = a.up();
    assert_eq!(n, b.up());
    for size in [0, 1, 65_515, 65_516, 5_000_000] {
        let data: Vec<u8> = (0..size).map(|i: u32| (i.wrapping_mul(2654435761) >> 24) as u8).collect();
        a.link.send(n, Class::Ordered, 7, data.clone());
        assert!(b.message() == (7, data.clone()), "{size}");
        b.link.send(n, Class::Bulk, 0, data.clone());
        assert!(a.message() == (0, data));
        // Text becomes smaller on the way.
        let text: Vec<u8> = (0..size as usize).map(|i| b"fn main() { println!(\"hello\") }\n"[i % 32]).collect();
        b.link.send(n, Class::Bulk, 0, text.clone());
        assert!(a.message() == (0, text))
    }
    // An urgent message overtakes a long one, and a message for an old connection goes nowhere.
    a.link.send(n - 1, Class::Ordered, 1, vec![9]);
    let long: Vec<u8> = (0..200_000_000u32).map(|i| (i.wrapping_mul(2654435761) >> 24) as u8).collect();
    a.link.send(n, Class::Bulk, 1, long);
    a.link.send(n, Class::Ordered, 2, vec![5]);
    assert_eq!(b.message(), (2, vec![5]));
    let start = Instant::now();
    assert_eq!(b.message().1.len(), 200_000_000);
    println!("200 MB in {:?}", start.elapsed());

    // One program ends. The other one notices at once, and is found again.
    b.link.stop();
    drop(b);
    a.until(3, |e| matches!(e, LinkEvent::Down).then_some(())).expect("down");
    let b = end(Side::Follower, 1, &[a.link.port]);
    let m = a.up();
    assert!(m == b.up() && m != n)
}

/// Both dial at the same moment: in the end both use the same connection.
#[test]
fn both_dial() {
    let mut numbers = BTreeSet::new();
    for _ in 0..30 {
        let a = end(Side::Leader, 1, &[]);
        let b = end(Side::Follower, 1, &[a.link.port]);
        let c = end(Side::Leader, 1, &[b.link.port, b.link.port]); // a third one with the same key, as if A had restarted
        a.link.stop();
        let n = c.up();
        numbers.insert(n);
        let met = b.until(10, |e| if let LinkEvent::Up(m) = e { (m == n).then_some(()) } else { None });
        assert!(met.is_some());
        b.link.send(n, Class::Ordered, 3, vec![1]);
        assert_eq!(c.message(), (3, vec![1]))
    }
    assert!(numbers.len() > 25)
}

#[test]
fn strangers() {
    use std::io::{Read, Write};
    let a = end(Side::Leader, 1, &[]);
    let wrong_key = end(Side::Follower, 2, &[a.link.port]);
    let same_side = end(Side::Leader, 1, &[a.link.port]);
    assert!(a.until(2, |e| matches!(e, LinkEvent::Up(_)).then_some(())).is_none());
    for e in [&wrong_key, &same_side] {
        assert!(e.events.try_iter().all(|e| !matches!(e, LinkEvent::Up(_))))
    }
    // Connections that say nothing or nonsense do not keep the right one out for long, nor use much.
    let quiet: Vec<_> = (0..200).map(|_| std::net::TcpStream::connect(("127.0.0.1", a.link.port)).unwrap()).collect();
    let mut noise = std::net::TcpStream::connect(("127.0.0.1", a.link.port)).unwrap();
    let _ = noise.write_all(&[0xff; 1000]);
    let _ = noise.read(&mut [0; 10]);
    let b = end(Side::Follower, 1, &[a.link.port]);
    let n = b.until(25, |e| if let LinkEvent::Up(n) = e { Some(n) } else { None }).expect("connected in spite of them");
    assert_eq!(a.up(), n);
    drop(quiet)
}
