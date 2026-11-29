//! The listing in the preview pane, read on a thread of its own.
//!
//! Reading a folder can block for as long as the filesystem likes: a stalled
//! network share or a cloud placeholder that has to be fetched held the whole
//! picker, Esc included, until it answered. So the preview asks a worker
//! thread and the event loop picks the answer up when it comes. A quick read
//! is still waited for, briefly, so a local folder appears in the same frame
//! as the selection that asked for it instead of after a blank one.
//!
//! Only the preview works this way. Browse's own columns are read on the
//! spot (see `crate::browse`), since nothing can be shown or chosen in a
//! column until its folder has been read.

use std::collections::VecDeque;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender, TryRecvError};
use std::time::{Duration, Instant};

use crate::browse::{self, Item};

/// Entries kept for the preview. Enough to fill any pane; bounds the cost on huge folders.
pub(super) const PREVIEW_LIMIT: usize = 500;

/// How long a new selection waits for its listing before the frame is drawn
/// without it: about one frame.
const SAME_FRAME: Duration = Duration::from_millis(16);

/// Folders whose listing is kept, so moving back and forth over the same
/// few does not read them again. F5 forgets them.
const CACHE_SIZE: usize = 32;

/// A worker that has said nothing for this long while a listing is wanted is
/// taken to be stuck on a folder that will not answer, and left behind.
const STUCK: Duration = Duration::from_secs(1);

/// What reads a folder for the preview. A parameter so tests can stand in a
/// slow or failing one.
pub(super) type Reader = Arc<dyn Fn(&Path) -> io::Result<Vec<Item>> + Send + Sync>;

/// What the preview knows of the folder it is showing.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Listing {
    /// Asked for and not answered yet.
    Reading,
    Ready(Arc<[Item]>),
    /// Why it could not be read.
    Failed(String),
}

type Answer = Result<Arc<[Item]>, String>;

impl From<Answer> for Listing {
    fn from(answer: Answer) -> Self {
        match answer {
            Ok(items) => Self::Ready(items),
            Err(reason) => Self::Failed(reason),
        }
    }
}

struct Request {
    dir: PathBuf,
    generation: u64,
}

struct Done {
    dir: PathBuf,
    generation: u64,
    answer: Answer,
}

/// The two ends the picker holds of one worker thread.
struct Worker {
    requests: Sender<Request>,
    done: Receiver<Done>,
}

impl Worker {
    /// Starts a thread that reads one folder at a time.
    ///
    /// The thread is never joined. It ends when the picker drops its ends of
    /// the channels, once whatever read it is in returns; and if that read is
    /// on a dead share and never does, the process exits without it, since
    /// nothing waits for a thread that is not the main one.
    fn spawn(reader: Reader) -> io::Result<Self> {
        let (requests, inbox) = mpsc::channel::<Request>();
        let (outbox, done) = mpsc::channel();
        std::thread::Builder::new()
            .name("preview".into())
            .spawn(move || {
                while let Ok(mut request) = inbox.recv() {
                    // Only the newest request matters: the others were for
                    // selections already left behind, and their answers would
                    // be dropped anyway.
                    while let Ok(newer) = inbox.try_recv() {
                        request = newer;
                    }
                    let answer = reader(&request.dir)
                        .map(Arc::from)
                        .map_err(|error| reason(&error));
                    let done = Done {
                        dir: request.dir,
                        generation: request.generation,
                        answer,
                    };
                    if outbox.send(done).is_err() {
                        return;
                    }
                }
            })?;
        Ok(Self { requests, done })
    }
}

pub(super) struct Preview {
    reader: Reader,
    worker: Option<Worker>,
    /// Counts the changes of folder. An answer carrying an older number is
    /// for a folder no longer on screen.
    generation: u64,
    /// The folder on screen and what is known of it.
    current: Option<(PathBuf, Listing)>,
    /// Most recently used first.
    cache: VecDeque<(PathBuf, Answer)>,
    /// Since when the worker has been silent while a listing is awaited.
    waiting_since: Option<Instant>,
    /// The folder whose request started that wait, when it is known to be
    /// the one the worker is on. Another folder asked for since is queued
    /// behind it.
    waiting_for: Option<PathBuf>,
    same_frame: Duration,
    stuck: Duration,
}

impl Default for Preview {
    fn default() -> Self {
        Self::new(Arc::new(read))
    }
}

impl Preview {
    pub(super) fn new(reader: Reader) -> Self {
        Self {
            reader,
            worker: None,
            generation: 0,
            current: None,
            cache: VecDeque::new(),
            waiting_since: None,
            waiting_for: None,
            // The tests that draw a real folder after asking for it need it
            // to be there, however busy the machine running them is. The
            // ones about slow reads set their own wait.
            same_frame: if cfg!(test) {
                Duration::from_secs(10)
            } else {
                SAME_FRAME
            },
            stuck: STUCK,
        }
    }

    #[cfg(test)]
    pub(super) fn with_waits(mut self, same_frame: Duration, stuck: Duration) -> Self {
        self.same_frame = same_frame;
        self.stuck = stuck;
        self
    }

    /// What is known of `dir`, when it is the folder on screen.
    pub(super) fn listing(&self, dir: &Path) -> Option<&Listing> {
        self.current
            .as_ref()
            .filter(|(shown, _)| shown == dir)
            .map(|(_, listing)| listing)
    }

    /// Puts `dir` on screen, or nothing. A folder not seen lately is asked
    /// for, and its answer waited for for about a frame. Says whether what
    /// is on screen changed.
    pub(super) fn show(&mut self, dir: Option<PathBuf>) -> bool {
        if self.current.as_ref().map(|(shown, _)| shown) == dir.as_ref() {
            return false;
        }
        self.generation += 1;
        let Some(dir) = dir else {
            self.current = None;
            return true;
        };
        if let Some(answer) = self.cached(&dir) {
            // The worker may still be stuck on another folder, so the wait
            // goes on being timed.
            self.current = Some((dir, answer.into()));
            return true;
        }
        self.current = Some((dir.clone(), Listing::Reading));
        self.request(dir);
        let deadline = Instant::now() + self.same_frame;
        while let Some(left) = deadline.checked_duration_since(Instant::now()) {
            let Some(worker) = &self.worker else {
                break;
            };
            match worker.done.recv_timeout(left) {
                Ok(done) => {
                    if self.accept(done) {
                        break;
                    }
                }
                Err(RecvTimeoutError::Timeout) => break,
                Err(RecvTimeoutError::Disconnected) => {
                    self.lost();
                    break;
                }
            }
        }
        true
    }

    /// Takes in whatever the worker has finished. Says whether what is on
    /// screen changed. Called every pass of the event loop.
    pub(super) fn poll(&mut self) -> bool {
        let mut changed = false;
        while let Some(worker) = &self.worker {
            match worker.done.try_recv() {
                Ok(done) => changed |= self.accept(done),
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => {
                    changed |= self.lost();
                    break;
                }
            }
        }
        // A folder queued behind a read that does not answer is handed to a
        // new worker, even when nothing else is asked for meanwhile.
        if let (Some(since), Some((dir, Listing::Reading))) = (self.waiting_since, &self.current)
            && since.elapsed() >= self.stuck
            && self.waiting_for.as_ref() != Some(dir)
        {
            let dir = dir.clone();
            self.request(dir);
        }
        changed
    }

    /// F5, or after something that may have changed what is on disk: reads
    /// everything again, starting with the folder on screen.
    pub(super) fn clear(&mut self) {
        self.cache.clear();
        self.current = None;
        self.generation += 1;
    }

    fn cached(&mut self, dir: &Path) -> Option<Answer> {
        let at = self.cache.iter().position(|(path, _)| path == dir)?;
        let entry = self.cache.remove(at)?;
        let answer = entry.1.clone();
        self.cache.push_front(entry);
        Some(answer)
    }

    fn remember(&mut self, dir: PathBuf, answer: Answer) {
        self.cache.retain(|(path, _)| *path != dir);
        self.cache.push_front((dir, answer));
        self.cache.truncate(CACHE_SIZE);
    }

    fn request(&mut self, dir: PathBuf) {
        let now = Instant::now();
        match self.waiting_since {
            // Leave it to finish on its own, if it ever does: a new worker
            // takes the requests, so the next folder does not queue behind
            // one that will not answer.
            Some(since) if now.duration_since(since) >= self.stuck => {
                self.worker = None;
                self.waiting_since = Some(now);
                self.waiting_for = Some(dir.clone());
            }
            Some(_) => {}
            None => {
                self.waiting_since = Some(now);
                self.waiting_for = Some(dir.clone());
            }
        }
        let mut request = Request {
            dir,
            generation: self.generation,
        };
        // A second try covers a worker that has gone, which only happens
        // when a reader panics.
        for _ in 0..2 {
            if self.worker.is_none() {
                match Worker::spawn(self.reader.clone()) {
                    Ok(worker) => self.worker = Some(worker),
                    Err(error) => {
                        self.fail(reason(&error));
                        return;
                    }
                }
            }
            let Some(worker) = &self.worker else {
                return;
            };
            match worker.requests.send(request) {
                Ok(()) => return,
                Err(mpsc::SendError(back)) => {
                    request = back;
                    self.worker = None;
                }
            }
        }
        self.lost();
    }

    /// Takes in one answer. Says whether it was for the folder on screen.
    fn accept(&mut self, done: Done) -> bool {
        let on_screen = matches!(
            &self.current,
            Some((dir, Listing::Reading)) if *dir == done.dir
        );
        if done.generation != self.generation && !on_screen {
            // Too late to be shown, but a sign the worker is not stuck, and
            // still what the folder holds.
            if self.waiting_since.is_some() {
                self.waiting_since = Some(Instant::now());
                self.waiting_for = None;
            }
            if done.answer.is_ok() {
                self.remember(done.dir, done.answer);
            }
            return false;
        }
        self.waiting_since = None;
        self.waiting_for = None;
        self.remember(done.dir.clone(), done.answer.clone());
        self.current = Some((done.dir, done.answer.into()));
        true
    }

    /// The worker went away without answering.
    fn lost(&mut self) -> bool {
        self.worker = None;
        self.waiting_since = None;
        self.waiting_for = None;
        self.fail("reading stopped".into())
    }

    fn fail(&mut self, why: String) -> bool {
        match &mut self.current {
            Some((_, listing)) if *listing == Listing::Reading => {
                *listing = Listing::Failed(why);
                true
            }
            _ => false,
        }
    }
}

/// Folders first, then files, each sorted case-insensitively as browse
/// sorts them. One `read_dir`, whose error is kept to be shown, where
/// `browse::read_dir` reads a failure as an empty folder.
pub(super) fn read(dir: &Path) -> io::Result<Vec<Item>> {
    let mut items: Vec<Item> = std::fs::read_dir(dir)?
        .flatten()
        .take(browse::DIR_LIMIT)
        .map(|e| Item::of(&e))
        .collect();
    items.sort_by_cached_key(|i| (!i.is_dir, i.name.to_lowercase()));
    items.truncate(PREVIEW_LIMIT);
    Ok(items)
}

/// A reading error in a few words, for `(unreadable: …)`.
fn reason(error: &io::Error) -> String {
    match error.kind() {
        io::ErrorKind::NotFound => "not found".into(),
        io::ErrorKind::PermissionDenied => "access denied".into(),
        io::ErrorKind::NotADirectory => "not a folder".into(),
        _ => {
            let text = error.to_string();
            // The code adds nothing a reader of the pane can use.
            match text.rfind(" (os error ") {
                Some(at) => text[..at].to_string(),
                None => text,
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;
    use std::sync::atomic::{AtomicUsize, Ordering};

    fn item(name: &str, is_dir: bool) -> Item {
        Item {
            name: name.into(),
            is_dir,
            link: None,
        }
    }

    /// A reader that lists one file named after the folder, and counts its reads.
    fn counting() -> (Reader, Arc<AtomicUsize>) {
        let reads = Arc::new(AtomicUsize::new(0));
        let counter = reads.clone();
        let reader: Reader = Arc::new(move |dir: &Path| {
            counter.fetch_add(1, Ordering::SeqCst);
            let name = dir.file_name().unwrap().to_string_lossy().into_owned();
            Ok(vec![item(&name, false)])
        });
        (reader, reads)
    }

    /// A reader that blocks on folders named `slow` until the returned
    /// sender lets it go, one read per message, and answers the rest at once.
    fn gated() -> (Reader, Sender<()>) {
        let (open, gate) = mpsc::channel::<()>();
        let gate = Mutex::new(gate);
        let reader: Reader = Arc::new(move |dir: &Path| {
            let name = dir.file_name().unwrap().to_string_lossy().into_owned();
            if name == "slow" {
                gate.lock().unwrap().recv().ok();
            }
            Ok(vec![item(&name, false)])
        });
        (reader, open)
    }

    fn names(listing: Option<&Listing>) -> Vec<String> {
        match listing {
            Some(Listing::Ready(items)) => items.iter().map(|i| i.name.clone()).collect(),
            other => panic!("not ready: {other:?}"),
        }
    }

    /// Polls until the folder on screen has an answer, or panics.
    fn settle(preview: &mut Preview, dir: &Path) {
        let deadline = Instant::now() + Duration::from_secs(10);
        while preview.listing(dir) == Some(&Listing::Reading) {
            assert!(Instant::now() < deadline, "no answer for {dir:?}");
            preview.poll();
            std::thread::sleep(Duration::from_millis(2));
        }
    }

    #[test]
    fn a_quick_read_is_shown_in_the_same_frame() {
        let (reader, _) = counting();
        let mut preview = Preview::new(reader);
        let dir = PathBuf::from("quick");
        assert!(preview.show(Some(dir.clone())));
        assert_eq!(names(preview.listing(&dir)), ["quick"]);
    }

    #[test]
    fn a_slow_read_does_not_hold_the_caller_and_lands_on_a_later_poll() {
        let (reader, open) = gated();
        let mut preview =
            Preview::new(reader).with_waits(Duration::from_millis(16), Duration::from_secs(60));
        let slow = PathBuf::from("slow");
        let started = Instant::now();
        assert!(preview.show(Some(slow.clone())));
        assert!(
            started.elapsed() < Duration::from_secs(2),
            "show waited {:?}",
            started.elapsed()
        );
        assert_eq!(preview.listing(&slow), Some(&Listing::Reading));
        assert!(!preview.poll(), "nothing has finished");

        open.send(()).unwrap();
        settle(&mut preview, &slow);
        assert_eq!(names(preview.listing(&slow)), ["slow"]);
    }

    #[test]
    fn an_answer_for_a_folder_already_left_is_kept_but_not_shown() {
        let (reader, open) = gated();
        let mut preview =
            Preview::new(reader).with_waits(Duration::from_millis(16), Duration::from_secs(60));
        let slow = PathBuf::from("slow");
        let next = PathBuf::from("next");
        preview.show(Some(slow.clone()));
        // Moved on while the worker is still in the slow folder.
        preview.show(Some(next.clone()));
        open.send(()).unwrap();
        settle(&mut preview, &next);
        assert_eq!(names(preview.listing(&next)), ["next"]);
        assert_eq!(preview.listing(&slow), None);
        // It is still what the folder holds, so coming back shows it.
        assert!(preview.cached(&slow).is_some());
        assert!(preview.cached(&next).is_some());
    }

    #[test]
    fn a_folder_queued_behind_a_read_that_never_ends_still_loads() {
        // "dead" never answers, as a share that went away; the rest do.
        let reader: Reader = Arc::new(|dir: &Path| {
            if dir == Path::new("dead") {
                loop {
                    std::thread::park();
                }
            }
            Ok(vec![item(&dir.display().to_string(), false)])
        });
        let mut preview =
            Preview::new(reader).with_waits(Duration::from_millis(16), Duration::from_millis(50));
        let (dead, next, seen) = (
            PathBuf::from("dead"),
            PathBuf::from("next"),
            PathBuf::from("seen"),
        );
        preview.show(Some(seen.clone()));
        preview.show(Some(dead.clone()));
        // A folder seen before shows at once, and does not hide that the
        // worker is still stuck.
        preview.show(Some(seen.clone()));
        preview.show(Some(next.clone()));
        assert_eq!(preview.listing(&next), Some(&Listing::Reading));
        // Nothing else is asked for: the wait alone moves it to a new worker.
        let deadline = Instant::now() + Duration::from_secs(5);
        while preview.listing(&next) == Some(&Listing::Reading) && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(10));
            preview.poll();
        }
        assert_eq!(names(preview.listing(&next)), ["next"]);
    }

    #[test]
    fn folders_seen_lately_are_not_read_again() {
        let (reader, reads) = counting();
        let mut preview = Preview::new(reader);
        let (a, b) = (PathBuf::from("a"), PathBuf::from("b"));
        preview.show(Some(a.clone()));
        preview.show(Some(b.clone()));
        preview.show(Some(a.clone()));
        assert_eq!(names(preview.listing(&a)), ["a"]);
        assert_eq!(reads.load(Ordering::SeqCst), 2);
        // Showing the same folder again is not a change at all.
        assert!(!preview.show(Some(a.clone())));

        // The oldest falls out once the cache is full.
        for i in 0..CACHE_SIZE {
            preview.show(Some(PathBuf::from(format!("f{i}"))));
        }
        assert!(preview.cache.len() <= CACHE_SIZE);
        assert!(preview.cached(&b).is_none());
    }

    #[test]
    fn clearing_reads_the_folder_on_screen_again() {
        let (reader, reads) = counting();
        let mut preview = Preview::new(reader);
        let a = PathBuf::from("a");
        preview.show(Some(a.clone()));
        preview.clear();
        assert_eq!(preview.listing(&a), None);
        assert!(preview.show(Some(a.clone())));
        assert_eq!(names(preview.listing(&a)), ["a"]);
        assert_eq!(reads.load(Ordering::SeqCst), 2);
    }

    #[test]
    fn a_failed_read_says_why() {
        let reader: Reader = Arc::new(|_: &Path| Err(io::ErrorKind::PermissionDenied.into()));
        let mut preview = Preview::new(reader);
        let dir = PathBuf::from("locked");
        preview.show(Some(dir.clone()));
        assert_eq!(
            preview.listing(&dir),
            Some(&Listing::Failed("access denied".into()))
        );
    }

    #[test]
    fn a_stuck_worker_is_left_behind_for_a_new_one() {
        // The slow folder never answers while the test runs.
        let (reader, open) = gated();
        let mut preview =
            Preview::new(reader).with_waits(Duration::from_millis(16), Duration::from_millis(50));
        preview.show(Some(PathBuf::from("slow")));
        std::thread::sleep(Duration::from_millis(80));
        let next = PathBuf::from("next");
        preview.show(Some(next.clone()));
        settle(&mut preview, &next);
        assert_eq!(names(preview.listing(&next)), ["next"]);
        drop(open);
    }

    #[test]
    fn read_puts_folders_first_and_reports_a_missing_one() {
        let tmp = crate::testing::temp_dir().join(format!("tadoru-preview-{}", std::process::id()));
        std::fs::create_dir_all(tmp.join("zeta")).unwrap();
        std::fs::write(tmp.join("Alpha.txt"), "").unwrap();
        std::fs::write(tmp.join("beta.txt"), "").unwrap();
        let items = read(&tmp).unwrap();
        crate::testing::remove_tree(&tmp);
        assert_eq!(
            items,
            [
                item("zeta", true),
                item("Alpha.txt", false),
                item("beta.txt", false)
            ]
        );
        let error = read(&tmp).unwrap_err();
        assert_eq!(reason(&error), "not found");
    }
}
