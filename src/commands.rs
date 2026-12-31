// SPDX-License-Identifier: GPL-3.0-only
use plain_clean::{
    files::{self, Item, Target},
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

pub enum Command {
    Open { folder: bool },
    Forwarded(Vec<PathBuf>),
    Inspect(Item),
    Save(Arc<Vec<Item>>),
    Replace(Arc<Vec<Item>>),
}

pub enum Reply {
    Message(String),
    Opened(Vec<Item>, usize),
    Preview(Result<Preview, String>),
    Finished(Vec<Result<String, String>>, Vec<(usize, files::Stamp)>),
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
            Command::Inspect(item) => Ok(Reply::Preview(
                files::preview(&item, &self.stop, Path::new("/proc/self/exe"))
                    .map_err(|e| e.to_string()),
            )),
            Command::Save(items) => {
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
                Ok(self.process(items, target))
            }
            Command::Replace(items) => Ok(self.process(items, Target::Replace)),
        }
    }

    fn process(&self, items: Arc<Vec<Item>>, target: Target) -> Reply {
        let mut updated = Vec::new();
        let mut results = Vec::with_capacity(items.len());
        for (index, item) in items.iter().enumerate() {
            if self.stop.load(Ordering::Relaxed) {
                break;
            }
            match files::clean(item, &target, &self.stop) {
                Ok(saved) => {
                    if let Some(stamp) = saved.updated {
                        updated.push((index, stamp));
                    }
                    results.push(Ok(saved.note));
                }
                Err(_) if self.stop.load(Ordering::Relaxed) => break,
                Err(error) => results.push(Err(plain_clean::plain(&error.to_string()))),
            }
            self.count.store(index + 1, Ordering::Relaxed);
        }
        Reply::Finished(results, updated)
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
            Command::Inspect(_) => ("Reading metadata", false),
            Command::Open { .. } | Command::Forwarded(_) => ("Scanning files", false),
            Command::Save(_) => ("Saving clean copies", true),
            Command::Replace(_) => ("Replacing originals", true),
        };
        let previewing = matches!(command, Command::Inspect(_));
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
