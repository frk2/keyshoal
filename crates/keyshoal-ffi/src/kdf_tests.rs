use super::*;
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::thread;
use std::time::Duration;

pub(super) struct KdfPause {
    entered: Sender<()>,
    resume: Receiver<()>,
}

impl Keyshoal {
    // One shot and local to this vault, so parallel tests cannot hit the hook.
    pub(super) fn pause_before_kdf(&self) {
        let pause = self.kdf_pause.lock().unwrap().take();
        if let Some(pause) = pause {
            pause.entered.send(()).unwrap();
            pause.resume.recv().unwrap();
        }
    }
}

fn during_kdf<T: Send>(
    app: &Keyshoal,
    operation: impl FnOnce() -> T + Send,
    check: impl FnOnce() + Send,
) -> T {
    // A deadlock guard, not a measurement of the KDF or runner speed.
    const GUARD: Duration = Duration::from_secs(15);
    thread::scope(|scope| {
        let (entered, started) = mpsc::channel();
        let (release, resume) = mpsc::channel();
        *app.kdf_pause.lock().unwrap() = Some(KdfPause { entered, resume });
        let worker = scope.spawn(operation);
        started
            .recv_timeout(GUARD)
            .expect("worker did not reach the KDF");

        let (done, checked) = mpsc::channel();
        let observer = scope.spawn(move || {
            check();
            done.send(()).unwrap();
        });
        let finished = checked.recv_timeout(GUARD);
        // Always release the worker before joining, even if a regression
        // made the observer wait for a lock held by the worker.
        release.send(()).unwrap();
        assert_ne!(
            finished,
            Err(RecvTimeoutError::Timeout),
            "vault operations blocked while the KDF was paused"
        );
        observer.join().unwrap();
        worker.join().unwrap()
    })
}

#[test]
fn state_and_lock_never_wait_for_a_kdf_and_a_lock_during_it_wins() {
    const PASS: &str = "Fixture passphrase, never in use";
    let dir = tempfile::tempdir().unwrap();
    let app = Keyshoal::new(dir.path().to_str().unwrap().into()).unwrap();
    app.create(PASS.into(), "Home".into()).unwrap();
    app.lock();

    let unlocking = during_kdf(
        &app,
        || app.unlock(PASS.into()),
        || {
            assert_eq!(app.state(), VaultState::Locked);
            let _ = app.sync_status();
            app.lock();
        },
    );
    assert!(matches!(unlocking, Err(KeyshoalError::Locked)));
    assert_eq!(app.state(), VaultState::Locked);
    assert!(matches!(app.list(), Err(KeyshoalError::Locked)));

    // The lock also cancels a passphrase change without writing it to disk.
    app.unlock(PASS.into()).unwrap();
    let changing = during_kdf(
        &app,
        || app.change_passphrase(PASS.into(), "Second fixture passphrase".into()),
        || app.lock(),
    );
    assert!(matches!(changing, Err(KeyshoalError::Locked)));
    app.unlock(PASS.into()).unwrap();

    // Deleting during create must leave no vault behind.
    let fresh_dir = tempfile::tempdir().unwrap();
    let fresh = Keyshoal::new(fresh_dir.path().to_str().unwrap().into()).unwrap();
    let creating = during_kdf(
        &fresh,
        || fresh.create(PASS.into(), "Home".into()),
        || {
            assert_eq!(fresh.state(), VaultState::NoVault);
            fresh.delete_vault().unwrap();
        },
    );
    assert!(matches!(creating, Err(KeyshoalError::Locked)));
    assert_eq!(fresh.state(), VaultState::NoVault);
}
