//! Unlock and save, at the real cost settings, on whatever runner CI uses.
//! The numbers that matter are the ones CI reports, never a local run.

use criterion::{Criterion, criterion_group, criterion_main};
use salted_core::Store;

const MASTER: &str = "benchmark passphrase, not a secret";
/// A large vault for a person: 1,000 entries of 64-byte values.
const ENTRIES: usize = 1000;

fn vault_with_entries() -> (tempfile::TempDir, Store) {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::at(dir.path());
    store.create(MASTER, false).unwrap();
    let mut session = store.unlock(MASTER).unwrap().0;
    for i in 0..ENTRIES {
        session
            .put("bench", &format!("KEY_{i}"), &"v".repeat(64))
            .unwrap();
    }
    (dir, store)
}

fn benches(c: &mut Criterion) {
    let (_dir, store) = vault_with_entries();
    let mut group = c.benchmark_group("vault");
    group.sample_size(10);
    group.bench_function("unlock (Argon2id 256 MiB, 1000 entries)", |b| {
        b.iter(|| store.unlock(MASTER).unwrap().0);
    });
    let mut session = store.unlock(MASTER).unwrap().0;
    group.bench_function("save one entry (1000 entries)", |b| {
        b.iter(|| session.put("bench", "KEY_0", "changed").unwrap());
    });
    group.finish();
}

criterion_group!(vault, benches);
criterion_main!(vault);
