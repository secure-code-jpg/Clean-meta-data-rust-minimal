// SPDX-License-Identifier: GPL-3.0-only
use plain_clean::{
    files::{self, Item, Target},
    formats::Policy,
    portal::Picker,
    preview::Preview,
};
use std::path::{Path, PathBuf};
use std::sync::{
    atomic::{AtomicBool, AtomicUsize, Ordering},
    mpsc::{self, Receiver, TryRecvError},
    Arc,
};
use std::thread;

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub struct Options {
    pub policy: Policy,
    pub force: bool,
}

#[derive(Default, Debug, PartialEq, Eq)]
pub struct Summary {
    pub verified: usize,
    pub skipped: usize,
    pub failed: usize,
    pub pending: usize,
    pub removed: usize,
}

impl Summary {
    pub fn label(&self) -> String {
        let mut text = format!(
            "{} verified  ·  {} blocks removed  ·  {} skipped  ·  {} failed",
            self.verified, self.removed, self.skipped, self.failed
        );
        if self.pending > 0 {
            text.push_str(&format!("  ·  {} cancelled", self.pending));
        }
        text
    }
}

pub enum Command {
    Open { folder: bool },
    Forwarded(Vec<PathBuf>),
    Inspect(Item, Policy),
    Save(Arc<Vec<Item>>, Options),
    Replace(Arc<Vec<Item>>, Options),
}

pub enum Outcome {
    Verified(String),
    Skipped(String),
    Failed(String),
}

pub enum Reply {
    Message(String),
    Opened(Vec<Item>, usize),
    Preview(Result<Preview, String>),
    Finished(Vec<Outcome>, Vec<(usize, files::Stamp)>, Summary),
}

#[derive(Default)]
struct State {
    stop: AtomicBool,
    count: AtomicUsize,
    choosing: AtomicBool,
}

impl State {
    fn choose(&self, picker: Picker) -> Result<Vec<PathBuf>, String> {
        self.choosing.store(true, Ordering::Relaxed);
        let answer = picker.choose();
        self.choosing.store(false, Ordering::Relaxed);
        answer
    }

    fn discover(&self, paths: Vec<PathBuf>, folder: bool) -> Result<Reply, String> {
        let (items, skipped) =
            files::discover(paths, folder, &self.stop, &self.count).map_err(|e| e.to_string())?;
        Ok(Reply::Opened(items, skipped))
    }

    fn run(&self, command: Command) -> Result<Reply, String> {
        match command {
            Command::Open { folder } => {
                let paths = self.choose(if folder {
                    Picker::Folder
                } else {
                    Picker::Files
                })?;
                if paths.is_empty() {
                    return Ok(Reply::Message("Selection cancelled.".into()));
                }
                self.discover(paths, folder)
            }
            Command::Forwarded(paths) => {
                if paths.iter().any(|path| !path.is_absolute()) {
                    return Err("Open local files with the desktop file manager.".into());
                }
                self.discover(paths, false)
            }
            Command::Inspect(item, policy) => Ok(Reply::Preview(
                files::preview_with(&item, &self.stop, Path::new("/proc/self/exe"), policy)
                    .map_err(|e| e.to_string()),
            )),
            Command::Save(items, options) => {
                let picker = if items.len() == 1 {
                    Picker::Save(items[0].suggested_name())
                } else {
                    Picker::Destination
                };
                let Some(path) = self.choose(picker)?.pop() else {
                    return Ok(Reply::Message("Save cancelled.".into()));
                };
                let target = if items.len() == 1 {
                    Target::File(path)
                } else {
                    Target::Folder(path)
                };
                Ok(self.process(items, target, options))
            }
            Command::Replace(items, options) => Ok(self.process(items, Target::Replace, options)),
        }
    }

    fn process(&self, items: Arc<Vec<Item>>, target: Target, options: Options) -> Reply {
        let mut summary = Summary::default();
        let mut updated = Vec::new();
        let mut results = Vec::with_capacity(items.len());
        for (index, item) in items.iter().enumerate() {
            if self.stop.load(Ordering::Relaxed) {
                break;
            }
            match files::clean_with(item, &target, &self.stop, options.force, options.policy) {
                Ok(saved) => {
                    if let Some(n) = saved.removed {
                        summary.verified += 1;
                        summary.removed += n;
                    } else {
                        summary.skipped += 1;
                    }
                    if let Some(stamp) = saved.updated {
                        updated.push((index, stamp));
                    }
                    results.push(if saved.removed.is_some() {
                        Outcome::Verified(saved.note)
                    } else {
                        Outcome::Skipped(saved.note)
                    });
                }
                Err(_) if self.stop.load(Ordering::Relaxed) => break,
                Err(error) => {
                    summary.failed += 1;
                    results.push(Outcome::Failed(plain_clean::plain(&error.to_string())));
                }
            }
            self.count.store(index + 1, Ordering::Relaxed);
        }
        summary.pending = items.len() - results.len();
        Reply::Finished(results, updated, summary)
    }
}

pub struct Job {
    state: Arc<State>,
    reply: Receiver<Reply>,
    description: &'static str,
    writing: bool,
    previewing: bool,
}

impl Job {
    pub fn start(command: Command, ctx: eframe::egui::Context) -> Self {
        let state = Arc::new(State::default());
        let runner = state.clone();
        let (description, writing) = match &command {
            Command::Inspect(..) => ("Reading metadata", false),
            Command::Open { .. } | Command::Forwarded(_) => ("Scanning files", false),
            Command::Save(_, _) => ("Saving clean copies", true),
            Command::Replace(_, _) => ("Replacing originals", true),
        };
        let previewing = matches!(command, Command::Inspect(..));
        let (sender, reply) = mpsc::sync_channel(1);
        thread::spawn(move || {
            let result = runner.run(command).unwrap_or_else(Reply::Message);
            // Publish before waking the UI so it never waits on a worker thread.
            if sender.send(result).is_ok() {
                ctx.request_repaint();
            }
        });
        Self {
            state,
            reply,
            description,
            writing,
            previewing,
        }
    }

    pub fn writing(&self) -> bool {
        self.writing
    }
    pub fn wait_on_close(&self) -> bool {
        self.writing || self.previewing
    }
    pub fn completed(&self) -> usize {
        self.state.count.load(Ordering::Relaxed)
    }
    pub fn take_reply(&self) -> Option<Reply> {
        match self.reply.try_recv() {
            Ok(reply) => Some(reply),
            Err(TryRecvError::Empty) => None,
            Err(TryRecvError::Disconnected) => {
                Some(Reply::Message("Worker stopped unexpectedly.".into()))
            }
        }
    }
    pub fn cancel(&self) {
        self.state.stop.store(true, Ordering::Relaxed);
    }

    pub fn cancellable(&self) -> bool {
        !self.state.choosing.load(Ordering::Relaxed) && !self.state.stop.load(Ordering::Relaxed)
    }

    pub fn status(&self, n: usize, total: usize) -> String {
        if self.state.stop.load(Ordering::Relaxed) {
            return "Stopping…".into();
        }
        if self.state.choosing.load(Ordering::Relaxed) {
            return "Waiting for the file portal…".into();
        }
        if self.writing {
            return format!("{}   {n} / {total}", self.description);
        }
        if n > 0 {
            format!("{}   {n}", self.description)
        } else {
            self.description.into()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn batch_summary_distinguishes_verified_skipped_failed_and_cancelled() {
        let root = std::env::temp_dir().join(format!("plain-clean-summary-{}", std::process::id()));
        std::fs::create_dir(&root).unwrap();
        let paths: Vec<_> = ["a.pgm", "b.pgm", "c.pgm"].map(|s| root.join(s)).into();
        for (path, bytes) in paths.iter().zip([
            &b"P5\n#cam\n1 1\n255\nX"[..],
            b"P5\n1 1\n255\nX",
            b"P5\n1 1\n255\nX",
        ]) {
            std::fs::write(path, bytes).unwrap();
        }
        let state = State::default();
        let Reply::Opened(items, 0) = state.discover(paths.clone(), false).unwrap() else {
            panic!()
        };
        std::fs::remove_file(&paths[2]).unwrap();
        let items = Arc::new(items);
        let Reply::Finished(_, changed, summary) =
            state.process(items.clone(), Target::Replace, Options::default())
        else {
            panic!()
        };
        assert_eq!(changed.len(), 1);
        assert_eq!(
            summary,
            Summary {
                verified: 1,
                skipped: 1,
                failed: 1,
                removed: 1,
                pending: 0
            }
        );
        state.stop.store(true, Ordering::Relaxed);
        let Reply::Finished(_, _, summary) =
            state.process(items, Target::Replace, Options::default())
        else {
            panic!()
        };
        assert_eq!(summary.pending, 3);
        assert_eq!(summary.verified, 0);
        std::fs::remove_dir_all(root).unwrap();
    }
}
