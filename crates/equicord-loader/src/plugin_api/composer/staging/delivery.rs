//! A generated upload belongs to one plugin lifetime and the captured editor.
//! A queued UI task must claim its ticket immediately before native staging.
//! Cancellation, timeout and the UI task compete for that one claim.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{LazyLock, Mutex};
use std::time::{Duration, Instant};

use super::super::{ACCOUNT, Composer, MOST_EDITS, snowflake, target_for_attachment};
use super::ATTACHMENT_LIMIT;
use crate::api::RequestScope;

// Leave room for one full-size attachment per pane. This budget covers all
// plugins and includes canceled jobs until the worker releases its payload.
const PENDING_BYTES: usize = 2 * ATTACHMENT_LIMIT;

const QUEUE_LIMIT: Duration = Duration::from_secs(10);
static NEXT: AtomicU64 = AtomicU64::new(1);
static PENDING: LazyLock<Queue> = LazyLock::new(Queue::default);

struct Job {
    owner: String,
    scope: RequestScope,
    channel: u64,
    bytes: usize,
    deadline: Instant,
    done: Option<Sender<bool>>,
}

impl Job {
    fn eligible(&self, now: Instant) -> bool {
        now < self.deadline && self.scope.active()
    }
}

#[derive(Default)]
struct Queue(Mutex<HashMap<u64, Job>>);

impl Queue {
    #[cfg(test)]
    fn reserve(&self, owner: &str, channel: u64, bytes: usize) -> Result<(u64, Receiver<bool>), String> {
        self.reserve_scoped(owner, channel, bytes, RequestScope::account())
    }

    fn reserve_scoped(
        &self,
        owner: &str,
        channel: u64,
        bytes: usize,
        scope: RequestScope,
    ) -> Result<(u64, Receiver<bool>), String> {
        if bytes > ATTACHMENT_LIMIT {
            return Err("Attachment exceeds 25 MiB".into());
        }
        let mut jobs = self.0.lock().unwrap_or_else(|e| e.into_inner());
        if jobs.len() >= MOST_EDITS || jobs.values().map(|job| job.bytes).sum::<usize>() + bytes > PENDING_BYTES {
            return Err("Too many attachments are waiting.".into());
        }
        let id = NEXT.fetch_add(1, Ordering::Relaxed);
        let (send, receive) = mpsc::channel();
        jobs.insert(
            id,
            Job {
                owner: owner.to_owned(),
                scope,
                channel,
                bytes,
                deadline: Instant::now() + QUEUE_LIMIT,
                done: Some(send),
            },
        );
        Ok((id, receive))
    }

    fn pending(&self, id: u64) -> bool {
        self.0
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(&id)
            .is_some_and(|job| job.done.is_some() && job.eligible(Instant::now()))
    }

    #[cfg(any(test, all(windows, target_arch = "x86_64")))]
    fn unclaimed(&self, channel: u64) -> Vec<u64> {
        let jobs = self.0.lock().unwrap_or_else(|e| e.into_inner());
        let now = Instant::now();
        let mut tickets: Vec<_> = jobs
            .iter()
            .filter(|(_, job)| job.channel == channel && job.done.is_some() && job.eligible(now))
            .map(|(&id, _)| id)
            .collect();
        // Another channel can reorder the map without changing this draft.
        tickets.sort_unstable();
        tickets
    }

    fn take(&self, id: u64) -> Option<Sender<bool>> {
        // Enforce expiry inside the claim, even if the worker is still
        // writing the file or hasn't woken up to process its timeout yet.
        let mut jobs = self.0.lock().unwrap_or_else(|e| e.into_inner());
        let job = jobs.get_mut(&id)?;
        let done = job.done.take()?;
        job.eligible(Instant::now()).then_some(done)
    }

    fn finish(&self, id: u64) {
        self.0.lock().unwrap_or_else(|e| e.into_inner()).remove(&id);
    }

    fn cancel(&self, matches: impl Fn(&Job) -> bool) {
        for job in self.0.lock().unwrap_or_else(|e| e.into_inner()).values_mut() {
            if matches(job) {
                job.done = None;
            }
        }
    }

    fn wait(&self, id: u64, receiver: &Receiver<bool>, timeout: Duration) -> bool {
        let remaining = self
            .0
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(&id)
            .map_or(Duration::ZERO, |job| {
                job.deadline.saturating_duration_since(Instant::now())
            });
        match receiver.recv_timeout(remaining.min(timeout)) {
            Ok(added) => added,
            Err(RecvTimeoutError::Disconnected) => false,
            // If the UI has already claimed this file, it may be in use by
            // Phoenix. Only that synchronous call can now authorize cleanup.
            Err(RecvTimeoutError::Timeout) => self.take(id).is_none() && receiver.recv() == Ok(true),
        }
    }
}

pub(crate) struct AttachmentTarget {
    pub(in super::super) composer: Composer,
    pub(in super::super) id: u64,
    receipt: Receiver<bool>,
}

impl AttachmentTarget {
    pub(in super::super) fn accepted(&self) -> bool {
        PENDING.wait(self.id, &self.receipt, QUEUE_LIMIT)
    }
}

impl Drop for AttachmentTarget {
    fn drop(&mut self) {
        PENDING.finish(self.id);
    }
}

pub(in super::super) fn pending(id: u64) -> bool {
    PENDING.pending(id)
}

#[cfg(all(windows, target_arch = "x86_64"))]
pub(in super::super) fn unclaimed(channel: u64) -> Vec<u64> {
    PENDING.unclaimed(channel)
}

pub(in super::super) fn claim(id: u64, account: usize) -> Option<Sender<bool>> {
    let done = PENDING.take(id)?;
    (account == ACCOUNT.load(Ordering::Acquire)).then_some(done)
}

pub(in super::super) fn cancel(id: u64) {
    PENDING.take(id);
}

pub(crate) fn release_owner(name: &str) {
    PENDING.cancel(|job| job.owner == name);
}

pub(in super::super) fn forget_channel(channel: u64) {
    PENDING.cancel(|job| job.channel == channel);
}

pub(in super::super) fn clear_account() {
    PENDING.cancel(|_| true);
}

pub(crate) fn attachment_target(
    owner: &str,
    channel: &str,
    bytes: usize,
    scope: RequestScope,
) -> Result<AttachmentTarget, String> {
    if owner.is_empty() {
        return Err("Missing attachment owner".into());
    }
    let channel = snowflake(channel).ok_or("Invalid composer channel")?;
    // Reserve before sampling the editor. A pane close or account change
    // during that lookup must also invalidate this job.
    let (id, receipt) = PENDING.reserve_scoped(owner, channel, bytes, scope)?;
    let composer = target_for_attachment(channel).inspect_err(|_| PENDING.finish(id))?;
    Ok(AttachmentTarget { composer, id, receipt })
}

#[cfg(all(test, windows, target_arch = "x86_64"))]
pub(in crate::plugin_api::composer) fn stage_in_memory(
    owner: &str,
    scope: RequestScope,
    composer: Composer,
    name: &str,
    bytes: Vec<u8>,
) -> Result<Vec<u8>, String> {
    let (id, receipt) = PENDING.reserve_scoped(owner, composer.channel, bytes.len(), scope)?;
    let target = AttachmentTarget { composer, id, receipt };
    let mut staged = Vec::new();
    super::stage_file(
        target,
        &mut staged,
        std::path::Path::new(name),
        bytes,
        |pane, ticket, path| {
            assert_eq!((pane, ticket, path.as_str()), (composer, id, name));
            let Some(done) = claim(ticket, pane.account) else {
                return false;
            };
            assert!(claim(ticket, pane.account).is_none());
            done.send(true).is_ok()
        },
    )?;
    Ok(staged)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn generated_attachment_files_survive_only_a_confirmed_native_claim() {
        use super::super::{attach_in, expire};
        use std::fs;
        use std::path::PathBuf;

        let _lock = crate::api::settings_model::tests::LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let cache = std::env::temp_dir().join(format!("equicord-stage-{:016x}", getrandom::u64().unwrap()));
        fs::create_dir(&cache).unwrap();
        let root = cache.join("composer-files");
        let channel = 300_000_000_000_000_123;
        let composer = Composer {
            account: ACCOUNT.load(Ordering::Acquire),
            #[cfg(target_arch = "x86_64")]
            mount: 1,
            view: [22, 0, 0, 0],
            handle: [33, 0, 0, 0],
            channel,
            #[cfg(all(windows, target_arch = "x86_64"))]
            owner: Some(crate::plugin_api::composer::owner::Owner::Sidebar),
            #[cfg(all(windows, target_arch = "x86_64"))]
            window: 1,
        };
        let owner = "StagingFixture";
        let bytes = b"\0local fixture\xff";
        let name = "résumé 🦀.txt";
        enum Outcome {
            NoWindow,
            Unloaded,
            Closed,
            Rejected,
            #[cfg(windows)]
            Locked,
            Accepted,
        }
        for outcome in [
            Outcome::NoWindow,
            Outcome::Unloaded,
            Outcome::Closed,
            Outcome::Rejected,
            #[cfg(windows)]
            Outcome::Locked,
            Outcome::Accepted,
        ] {
            let (id, receipt) = PENDING.reserve(owner, channel, bytes.len()).unwrap();
            let target = AttachmentTarget { composer, id, receipt };
            let mut staged = None;
            #[cfg(windows)]
            let mut lock = None;
            let accepted = matches!(outcome, Outcome::Accepted);
            // Replace just the GPUI post. Exercise the real write, ticket,
            // completion and cleanup without creating any native upload.
            let result = attach_in(&cache, target, name, bytes.to_vec(), |editor, ticket, filename| {
                assert_eq!(editor, composer);
                assert_eq!(ticket, id);
                let path = PathBuf::from(filename);
                assert_eq!(path.file_name().and_then(|s| s.to_str()), Some(name));
                assert_eq!(path.parent().unwrap().parent(), Some(root.as_path()));
                assert_eq!(fs::read(&path).unwrap(), bytes);
                staged = Some(path.clone());
                match outcome {
                    Outcome::NoWindow => return false,
                    #[cfg(windows)]
                    Outcome::Locked => {
                        use std::os::windows::fs::OpenOptionsExt;
                        lock = Some(fs::OpenOptions::new().read(true).share_mode(0).open(&path).unwrap());
                        return false;
                    }
                    Outcome::Unloaded => release_owner(owner),
                    Outcome::Closed => forget_channel(channel),
                    Outcome::Rejected | Outcome::Accepted => {
                        claim(ticket, editor.account).unwrap().send(accepted).unwrap()
                    }
                }
                assert!(claim(ticket, editor.account).is_none());
                true
            });
            assert_eq!(result.is_ok(), accepted);
            assert!(!pending(id));
            let path = staged.unwrap();
            let marker = path.parent().unwrap().with_extension("upload");
            #[cfg(windows)]
            if let Some(lock) = lock {
                assert!(!accepted);
                assert!(path.is_file());
                assert_eq!(fs::read_to_string(&marker).unwrap(), name);
                drop(lock);
                expire(&root, Duration::ZERO);
            }
            assert_eq!(path.exists(), accepted);
            if accepted {
                assert_eq!(fs::read_to_string(&marker).unwrap(), name);
                assert_eq!(fs::read(&path).unwrap(), bytes);
                expire(&root, Duration::ZERO);
            }
            assert!(!marker.exists() && !path.exists());
            assert_eq!(fs::read_dir(&root).unwrap().count(), 0);
        }
        fs::remove_dir(root).unwrap();
        fs::remove_dir(cache).unwrap();
    }

    #[test]
    fn generated_attachments_require_canonical_channels() {
        assert_eq!(snowflake("123456789012345678"), Some(123456789012345678));
        for alias in [
            "",
            "1",
            "0123456789012345678",
            "+123456789012345678",
            "18446744073709551615",
        ] {
            assert_eq!(snowflake(alias), None);
        }
    }

    #[test]
    fn generated_attachments_expire_before_owner_registry_cleanup() {
        use std::sync::Arc;

        let queue = Queue::default();
        let old = Arc::new(());
        let (id, waiting) = queue.reserve_scoped("First", 1, 1, RequestScope::plugin(&old)).unwrap();
        let (started, started_waiting) = queue.reserve_scoped("First", 1, 1, RequestScope::plugin(&old)).unwrap();
        let native = queue.take(started).unwrap();
        assert!(queue.pending(id));
        // The owner lease ends before its registries are swept. A new
        // instance of the same plugin cannot restore the first ticket.
        drop(old);
        let fresh = Arc::new(());
        let (next, _) = queue
            .reserve_scoped("First", 1, 1, RequestScope::plugin(&fresh))
            .unwrap();
        assert!(!queue.pending(id));
        assert_eq!(queue.unclaimed(1), [next]);
        assert!(queue.take(id).is_none());
        assert!(!queue.wait(id, &waiting, Duration::ZERO));
        // Already claimed files still need the native receipt before cleanup.
        native.send(true).unwrap();
        assert!(queue.wait(started, &started_waiting, Duration::ZERO));
        assert!(queue.take(next).is_some());
    }

    #[test]
    fn generated_attachments_cancel_on_unload_and_account_change_without_affecting_other_owners() {
        let queue = Queue::default();
        let (first, waiting) = queue.reserve("First", 1, 1).unwrap();
        let (second, second_waiting) = queue.reserve("Second", 2, 1).unwrap();
        queue.cancel(|job| job.owner == "First");
        let (fresh, fresh_waiting) = queue.reserve("First", 1, 1).unwrap();
        assert!(!queue.wait(first, &waiting, Duration::ZERO));
        assert!(queue.take(first).is_none());
        queue.take(second).unwrap().send(true).unwrap();
        assert!(queue.wait(second, &second_waiting, Duration::ZERO));
        queue.cancel(|_| true);
        assert!(!queue.wait(fresh, &fresh_waiting, Duration::ZERO));
        assert!(queue.take(fresh).is_none());
    }

    #[test]
    fn closing_a_pane_only_cancels_its_unclaimed_files_even_if_the_same_editor_reopens() {
        let queue = Queue::default();
        let (main, main_result) = queue.reserve("Plugin", 1, 100).unwrap();
        let (side, side_result) = queue.reserve("Plugin", 2, 100).unwrap();
        let (staged, staged_result) = queue.reserve("Plugin", 2, 100).unwrap();
        let native = queue.take(staged).unwrap();
        queue.cancel(|job| job.channel == 2);
        let (reopened, _) = queue.reserve("Plugin", 2, 100).unwrap();
        assert!(!queue.wait(side, &side_result, Duration::ZERO));
        assert!(queue.take(side).is_none());
        assert!(queue.pending(reopened));
        native.send(true).unwrap();
        assert!(queue.wait(staged, &staged_result, Duration::ZERO));
        queue.take(main).unwrap().send(true).unwrap();
        assert!(queue.wait(main, &main_result, Duration::ZERO));
    }

    #[test]
    fn generated_files_share_a_byte_and_worker_budget_until_their_workers_exit() {
        let queue = Queue::default();
        assert!(queue.reserve("First", 1, ATTACHMENT_LIMIT + 1).is_err());
        let (first, _) = queue.reserve("First", 1, ATTACHMENT_LIMIT).unwrap();
        let (second, _) = queue.reserve("Second", 2, ATTACHMENT_LIMIT).unwrap();
        assert!(queue.reserve("Other", 1, 1).is_err());
        queue.cancel(|job| job.channel == 1);
        assert!(queue.reserve("Other", 1, 1).is_err());
        queue.finish(first);
        assert!(queue.reserve("Other", 1, ATTACHMENT_LIMIT).is_ok());
        queue.finish(second);
        for _ in 1..MOST_EDITS {
            queue.reserve("Other", 1, 1).unwrap();
        }
        assert!(queue.reserve("Other", 1, 1).is_err());
    }

    #[test]
    fn submit_sees_only_live_unclaimed_uploads_for_its_channel() {
        let queue = Queue::default();
        let (first, _) = queue.reserve("First", 1, 1).unwrap();
        let (second, _) = queue.reserve("Second", 1, 2).unwrap();
        let (side, _) = queue.reserve("First", 2, 3).unwrap();
        assert_eq!(queue.unclaimed(1), [first, second]);
        assert_eq!(queue.unclaimed(2), [side]);
        assert!(queue.take(first).is_some());
        assert_eq!(queue.unclaimed(1), [second]);
        queue.cancel(|job| job.owner == "Second");
        assert!(queue.unclaimed(1).is_empty());
        assert_eq!(queue.unclaimed(2), [side]);
        queue.0.lock().unwrap().get_mut(&side).unwrap().deadline = Instant::now();
        assert!(queue.unclaimed(2).is_empty());
    }

    #[test]
    fn generated_attachment_deadlines_start_before_processing_and_are_checked_by_the_claim() {
        let queue = Queue::default();
        let (late, waiting) = queue.reserve("First", 1, 42).unwrap();
        let (claimed, confirmed) = queue.reserve("Second", 2, 42).unwrap();
        let receipt = queue.take(claimed).unwrap();
        for job in queue.0.lock().unwrap().values_mut() {
            job.deadline = Instant::now();
        }
        // The worker hasn't started its wait yet. A stale GPUI task must
        // still be unable to claim the file, including after the next draw.
        assert!(!queue.pending(late));
        assert!(queue.take(late).is_none());
        assert!(!queue.wait(late, &waiting, QUEUE_LIMIT));
        // The other file already belongs to the native call.
        receipt.send(true).unwrap();
        assert!(queue.wait(claimed, &confirmed, QUEUE_LIMIT));
    }

    #[test]
    fn generated_attachments_time_out_before_dispatch_and_never_reach_a_later_pane() {
        let queue = Queue::default();
        let (late, waiting) = queue.reserve("First", 1, 1).unwrap();
        assert!(queue.pending(late));
        assert!(!queue.wait(late, &waiting, Duration::ZERO));
        assert!(!queue.pending(late));
        assert!(queue.take(late).is_none());
        let (started, waiting) = queue.reserve("First", 1, 1).unwrap();
        let claimed = queue.take(started).unwrap();
        queue.cancel(|job| job.owner == "First");
        assert!(queue.take(started).is_none());
        claimed.send(true).unwrap();
        assert!(queue.wait(started, &waiting, Duration::ZERO));
    }
}
