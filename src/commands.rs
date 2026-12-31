// SPDX-License-Identifier: GPL-3.0-only
use plain_clean::{
    files::{self, Item, Target},
    formats::Report,
    portal::Picker,
};
use std::path::PathBuf;
use std::sync::{
    atomic::{AtomicBool, AtomicUsize, Ordering},
    Arc,
};
use std::thread::{self, JoinHandle};

pub enum Command {
    Open { folder: bool },
    Forwarded(Vec<PathBuf>),
    Inspect(Item),
    Save(Arc<Vec<Item>>, bool),
    Replace(Arc<Vec<Item>>, bool),
}

pub enum Reply {
    Message(String),
    Opened(Vec<Item>, usize),
    Preview(Result<Report, String>),
    Finished(Vec<Result<String, String>>, Option<Vec<Item>>),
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
                files::preview(&item, &self.stop).map_err(|e| e.to_string()),
            )),
            Command::Save(items, force) => {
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
                Ok(self.process(items, target, force))
            }
            Command::Replace(items, force) => Ok(self.process(items, Target::Replace, force)),
        }
    }

    fn process(&self, items: Arc<Vec<Item>>, target: Target, force: bool) -> Reply {
        let mut updated = matches!(target, Target::Replace).then(|| items.as_ref().clone());
        let mut results = Vec::with_capacity(items.len());
        for (index, item) in items.iter().enumerate() {
            if self.stop.load(Ordering::Relaxed) {
                break;
            }
            match files::clean(item, &target, &self.stop, force) {
                Ok(saved) => {
                    if let (Some(list), Some(new)) = (&mut updated, saved.updated) {
                        list[index] = new;
                    }
                    results.push(Ok(saved.note));
                }
                Err(_) if self.stop.load(Ordering::Relaxed) => break,
                Err(error) => results.push(Err(error.to_string())),
            }
            self.count.store(index + 1, Ordering::Relaxed);
        }
        Reply::Finished(results, updated)
    }
}

pub struct Job {
    state: Arc<State>,
    thread: JoinHandle<Reply>,
    description: &'static str,
    writing: bool,
}

impl Job {
    pub fn start(command: Command) -> Self {
        let state = Arc::new(State::default());
        let runner = state.clone();
        let (description, writing) = match &command {
            Command::Inspect(_) => ("Reading metadata", false),
            Command::Open { .. } | Command::Forwarded(_) => ("Scanning files", false),
            Command::Save(_, _) => ("Saving clean copies", true),
            Command::Replace(_, _) => ("Replacing originals", true),
        };
        let thread = thread::spawn(move || runner.run(command).unwrap_or_else(Reply::Message));
        Self {
            state,
            thread,
            description,
            writing,
        }
    }

    pub fn writing(&self) -> bool {
        self.writing
    }
    pub fn completed(&self) -> usize {
        self.state.count.load(Ordering::Relaxed)
    }
    pub fn finished(&self) -> bool {
        self.thread.is_finished()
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

    pub fn join(self) -> Reply {
        self.thread
            .join()
            .unwrap_or_else(|_| Reply::Message("Worker stopped unexpectedly.".into()))
    }
}
