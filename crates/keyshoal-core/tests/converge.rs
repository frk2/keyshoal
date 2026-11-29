//! Property tests: replicas that exchange in any order converge to the union
//! of every change, and parsers never panic on hostile bytes.

mod common;

use std::collections::BTreeSet;

use common::{TestRandom, exchange, fields, keys};
use keyshoal_core::{Replica, journal::Journal, sync::Session};
use proptest::{prelude::*, strategy::ValueTree};

#[derive(Debug, Clone)]
enum Op {
    Add(usize),
    Edit(usize, usize),
    Delete(usize, usize),
    Resolve(usize, usize, usize),
    Sync(usize, usize),
}

fn op(n: usize) -> impl Strategy<Value = Op> {
    prop_oneof![
        3 => (0..n).prop_map(Op::Add),
        4 => (0..n, any::<usize>()).prop_map(|(r, k)| Op::Edit(r, k)),
        2 => (0..n, any::<usize>()).prop_map(|(r, k)| Op::Delete(r, k)),
        2 => (0..n, any::<usize>(), any::<usize>()).prop_map(|(r, k, v)| Op::Resolve(r, k, v)),
        4 => (0..n, 0..n).prop_map(|(a, b)| Op::Sync(a, b)),
    ]
}

fn pair(nodes: &mut [Replica], a: usize, b: usize) -> (&mut Replica, &mut Replica) {
    assert_ne!(a, b);
    if a < b {
        let (left, right) = nodes.split_at_mut(b);
        (&mut left[a], &mut right[0])
    } else {
        let (left, right) = nodes.split_at_mut(a);
        (&mut right[0], &mut left[b])
    }
}

struct Stats {
    conflicts_seen: usize,
    resolves: usize,
    deletes: usize,
}

fn run(n: usize, ops: &[Op], seed: u64) -> Result<Stats, TestCaseError> {
    let mut rng = TestRandom::new(seed);
    let k = keys(42);
    let mut nodes: Vec<Replica> = (0..n).map(|_| Replica::new(k.clone())).collect();
    let mut every_event = BTreeSet::new();
    let mut stats = Stats {
        conflicts_seen: 0,
        resolves: 0,
        deletes: 0,
    };
    let mut counter = 0;
    for op in ops {
        counter += 1;
        match *op {
            Op::Add(r) => {
                nodes[r]
                    .save(
                        &mut rng,
                        &fields(&format!("Login {counter}"), &format!("pw {counter}")),
                        None,
                    )
                    .unwrap();
            }
            Op::Edit(r, k) => {
                let live: Vec<_> = nodes[r]
                    .catalogue()
                    .unwrap()
                    .into_iter()
                    .filter(|e| !e.conflict)
                    .collect();
                if !live.is_empty() {
                    let id = live[k % live.len()].id.clone();
                    nodes[r]
                        .save(
                            &mut rng,
                            &fields(&format!("Edit {counter}"), &format!("pw {counter}")),
                            Some(&id),
                        )
                        .unwrap();
                }
            }
            Op::Delete(r, k) => {
                let live: Vec<_> = nodes[r]
                    .catalogue()
                    .unwrap()
                    .into_iter()
                    .filter(|e| !e.conflict)
                    .collect();
                if !live.is_empty() {
                    nodes[r].delete(&live[k % live.len()].id.clone()).unwrap();
                    stats.deletes += 1;
                }
            }
            Op::Resolve(r, k, v) => {
                let conflicted: Vec<_> = nodes[r]
                    .catalogue()
                    .unwrap()
                    .into_iter()
                    .filter(|e| e.conflict)
                    .collect();
                if !conflicted.is_empty() {
                    stats.conflicts_seen += 1;
                    let entry = &conflicted[k % conflicted.len()];
                    let variants = nodes[r].variants(&entry.id).unwrap();
                    let chosen = &variants[v % variants.len()];
                    // Every live variant reveals; a deletion variant does not.
                    prop_assert_eq!(
                        nodes[r].reveal(&entry.id, Some(&chosen.version)).is_ok(),
                        chosen.catalogue.is_some()
                    );
                    nodes[r]
                        .resolve(&entry.id, &chosen.version, &entry.stamp)
                        .unwrap();
                    prop_assert!(
                        nodes[r]
                            .catalogue()
                            .unwrap()
                            .iter()
                            .all(|e| e.id != entry.id || !e.conflict)
                    );
                    stats.resolves += 1;
                }
            }
            Op::Sync(a, b) if a != b => {
                let (x, y) = pair(&mut nodes, a, b);
                let result = exchange(x, y, &mut rng).unwrap();
                // Nothing changed during the exchange, so both sides now match.
                prop_assert!(result.initiator.matched && result.responder.matched);
                prop_assert_eq!(x.digest(), y.digest());
            }
            Op::Sync(..) => {}
        }
        for node in &nodes {
            every_event.extend(node.journal().ids().copied());
        }
    }

    // Gossip along a line and back: every replica reaches the union.
    for i in 0..n - 1 {
        let (x, y) = pair(&mut nodes, i, i + 1);
        exchange(x, y, &mut rng).unwrap();
    }
    for i in (0..n - 1).rev() {
        let (x, y) = pair(&mut nodes, i + 1, i);
        exchange(x, y, &mut rng).unwrap();
    }
    let first = &nodes[0];
    let union: BTreeSet<_> = first.journal().ids().copied().collect();
    prop_assert_eq!(
        &union,
        &every_event,
        "the converged state is exactly the union of all changes"
    );
    for node in &nodes[1..] {
        prop_assert_eq!(node.digest(), first.digest());
        prop_assert_eq!(node.store_bytes(), first.store_bytes());
        prop_assert_eq!(node.catalogue().unwrap(), first.catalogue().unwrap());
    }
    // Every visible, unconflicted login reveals the same password everywhere.
    for entry in first.catalogue().unwrap().iter().filter(|e| !e.conflict) {
        let expected = first.reveal(&entry.id, None).unwrap();
        for node in &nodes[1..] {
            let got = node.reveal(&entry.id, None).unwrap();
            prop_assert_eq!(got.as_str(), expected.as_str());
        }
    }
    // A login whose only current version is a deletion stays hidden.
    for (record, heads) in first.journal().heads() {
        let deleted = heads.len() == 1
            && first
                .journal()
                .get(heads.first().unwrap())
                .unwrap()
                .is_deletion();
        let shown = first
            .catalogue()
            .unwrap()
            .iter()
            .any(|e| e.id == keyshoal_core::crypto::hex(record));
        prop_assert_eq!(shown, !deleted);
    }
    // A store file reopens to the same state.
    let reopened = Replica::open(k, &first.store_bytes()).unwrap();
    prop_assert_eq!(reopened.digest(), first.digest());
    // Merging is idempotent: another exchange adds nothing.
    let (x, y) = pair(&mut nodes, n - 1, 0);
    let again = exchange(x, y, &mut rng).unwrap();
    prop_assert_eq!((again.initiator.added, again.responder.added), (0, 0));
    Ok(stats)
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 256, ..ProptestConfig::default() })]

    #[test]
    fn replicas_converge_to_the_union_of_all_changes(n in 2usize..=4, ops in prop::collection::vec(op(4), 1..60), seed in any::<u64>()) {
        let ops: Vec<Op> = ops.into_iter().map(|op| match op {
            Op::Add(r) => Op::Add(r % n),
            Op::Edit(r, k) => Op::Edit(r % n, k),
            Op::Delete(r, k) => Op::Delete(r % n, k),
            Op::Resolve(r, k, v) => Op::Resolve(r % n, k, v),
            Op::Sync(a, b) => Op::Sync(a % n, b % n),
        }).collect();
        run(n, &ops, seed)?;
    }

    #[test]
    fn merge_order_does_not_matter(order in Just((0..6usize).collect::<Vec<_>>()).prop_shuffle(), seed in any::<u64>()) {
        // Six replicas each make concurrent edits of one shared login; merging
        // their journals in any order gives the same heads and bytes.
        let mut rng = TestRandom::new(seed);
        let k = keys(43);
        let mut base = Replica::new(k.clone());
        let id = base.save(&mut rng, &fields("Shared", "base"), None).unwrap();
        let journals: Vec<Journal> = (0..6).map(|i| {
            let mut copy = base.clone();
            copy.save(&mut rng, &fields(&format!("Edit {i}"), "x"), Some(&id)).unwrap();
            copy.journal().clone()
        }).collect();
        let mut forward = base.clone();
        for journal in &journals {
            forward.merge(journal.events().cloned().collect()).unwrap();
        }
        let mut shuffled = base.clone();
        for &i in &order {
            shuffled.merge(journals[i].events().cloned().collect()).unwrap();
        }
        prop_assert_eq!(forward.store_bytes(), shuffled.store_bytes());
        prop_assert_eq!(forward.variants(&id).unwrap().len(), 6);
    }

    #[test]
    fn hostile_bytes_never_panic(bytes in prop::collection::vec(any::<u8>(), 0..512), flip in any::<usize>(), seed in any::<u64>()) {
        let mut rng = TestRandom::new(seed);
        let k = keys(44);
        let _ = Replica::open(k.clone(), &bytes);
        let mut replica = Replica::new(k.clone());
        replica.save(&mut rng, &fields("Fixture", "secret"), None).unwrap();
        let mut store = replica.store_bytes();
        let at = flip % store.len();
        store[at] ^= 1 << (flip % 8);
        prop_assert!(Replica::open(k.clone(), &store).is_err());
        for mut session in [Session::respond(&replica), Session::initiate(&replica, &mut rng).unwrap()] {
            prop_assert!(session.receive(&mut replica, &bytes, &mut rng).is_err());
        }
    }
}

#[test]
fn the_generated_runs_reach_conflicts_and_resolutions() {
    // Guard against a strategy that never exercises the interesting paths.
    let mut runner = proptest::test_runner::TestRunner::deterministic();
    let strategy = (prop::collection::vec(op(3), 20..60), any::<u64>());
    let (mut conflicts, mut resolves, mut deletes) = (0, 0, 0);
    for _ in 0..64 {
        let (ops, seed) = strategy.new_tree(&mut runner).unwrap().current();
        let stats = run(3, &ops, seed).unwrap();
        conflicts += stats.conflicts_seen;
        resolves += stats.resolves;
        deletes += stats.deletes;
    }
    println!(
        "coverage over 64 runs: {conflicts} conflicts seen, {resolves} resolved, {deletes} deletions"
    );
    assert!(conflicts > 20 && resolves > 20 && deletes > 20);
}
