//! Reads the tags of list entries on a background thread, the visible rows first.

use crate::playlist::{read_meta, Meta, Source};
use std::collections::{BTreeMap, VecDeque};
use std::sync::mpsc::{channel, Receiver, Sender, TryRecvError};

enum Msg {
    /// New entries to read (list generation, index, where).
    Add(u64, Vec<(usize, Source)>),
    /// Read these first (they are on screen).
    Prioritize(u64, Vec<usize>),
}

pub struct TagLoader {
    tx: Sender<Msg>,
    rx: Receiver<(u64, usize, Result<Meta, String>)>,
}

impl Default for TagLoader {
    fn default() -> Self {
        Self::new()
    }
}

impl TagLoader {
    pub fn new() -> Self {
        let (tx, worker_rx) = channel::<Msg>();
        let (worker_tx, rx) = channel();
        std::thread::Builder::new()
            .name("spcdeck-tags".into())
            .spawn(move || worker(worker_rx, worker_tx))
            .expect("tag loader thread");
        TagLoader { tx, rx }
    }

    pub fn add(&self, generation: u64, entries: Vec<(usize, Source)>) {
        if !entries.is_empty() {
            let _ = self.tx.send(Msg::Add(generation, entries));
        }
    }

    pub fn prioritize(&self, generation: u64, indices: Vec<usize>) {
        if !indices.is_empty() {
            let _ = self.tx.send(Msg::Prioritize(generation, indices));
        }
    }

    /// Results ready so far (at most `max`).
    pub fn results(&self, max: usize) -> Vec<(u64, usize, Result<Meta, String>)> {
        self.rx.try_iter().take(max).collect()
    }
}

fn worker(rx: Receiver<Msg>, tx: Sender<(u64, usize, Result<Meta, String>)>) {
    let mut generation = 0u64;
    let mut pending: BTreeMap<usize, Source> = BTreeMap::new();
    let mut first: VecDeque<usize> = VecDeque::new();
    let handle = |m: Msg, generation: &mut u64, pending: &mut BTreeMap<usize, Source>, first: &mut VecDeque<usize>| match m {
        Msg::Add(g, entries) => {
            if g != *generation {
                *generation = g;
                pending.clear();
                first.clear();
            }
            pending.extend(entries);
        }
        Msg::Prioritize(g, idx) => {
            if g == *generation {
                // Newest request first: that's where the user is looking now.
                for i in idx.into_iter().rev() {
                    if pending.contains_key(&i) {
                        first.push_front(i);
                    }
                }
                first.truncate(512);
            }
        }
    };
    loop {
        // Take every pending message without waiting.
        loop {
            match rx.try_recv() {
                Ok(m) => handle(m, &mut generation, &mut pending, &mut first),
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => return,
            }
        }
        let next = loop {
            match first.pop_front() {
                Some(i) if pending.contains_key(&i) => break Some(i),
                Some(_) => continue,
                None => break pending.keys().next().copied(),
            }
        };
        match next {
            Some(i) => {
                let src = pending.remove(&i).unwrap();
                let meta = read_meta(&src);
                if tx.send((generation, i, meta)).is_err() {
                    return;
                }
            }
            None => match rx.recv() {
                Ok(m) => handle(m, &mut generation, &mut pending, &mut first),
                Err(_) => return,
            },
        }
    }
}
