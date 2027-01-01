// SPDX-License-Identifier: GPL-3.0-only
//! Operate relative to directory descriptors, even when another process moves a path.
use crate::{formats, plain, preview};
use rustix::fs::{self, AtFlags, FileType, Mode, OFlags};
use std::ffi::{OsStr, OsString};
use std::fs::{File, Metadata};
use std::io::{self, BufReader, BufWriter, Read, Seek, SeekFrom, Write};
use std::os::unix::{ffi::OsStrExt, fs::MetadataExt};
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

const MAX_FILES: usize = 10_000;
const MAX_VISITS: usize = 50_000;
const MAX_DEPTH: usize = 32;
const MAX_NAME_BYTES: usize = 4 * 1024 * 1024;
const BUFFER: usize = 64 * 1024;

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Stamp {
    device: u64,
    inode: u64,
    len: u64,
    modified: (i64, i64),
    changed: (i64, i64),
}

impl From<&Metadata> for Stamp {
    fn from(m: &Metadata) -> Self {
        Self {
            device: m.dev(),
            inode: m.ino(),
            len: m.len(),
            modified: (m.mtime(), m.mtime_nsec()),
            changed: (m.ctime(), m.ctime_nsec()),
        }
    }
}

#[derive(Clone, Debug)]
pub struct Item {
    path: PathBuf,
    relative: PathBuf,
    stamp: Stamp,
}

impl Item {
    pub fn label(&self) -> String {
        plain(&self.relative.to_string_lossy())
    }
    pub fn size(&self) -> u64 {
        self.stamp.len
    }
    pub fn refresh(&mut self, stamp: Stamp) {
        self.stamp = stamp;
    }
    pub fn suggested_name(&self) -> String {
        clean_name(&self.relative, 0).to_string_lossy().into_owned()
    }
}

pub enum Target {
    File(PathBuf),
    Folder(PathBuf),
    Replace,
}

pub struct Saved {
    /// None for a skipped input. Some(0) for a verified forced rewrite.
    pub removed: Option<usize>,
    pub updated: Option<Stamp>,
    pub note: String,
}

fn clean_name(path: &Path, suffix: usize) -> OsString {
    let mut name = path.file_stem().unwrap_or(OsStr::new("file")).to_owned();
    name.push("-clean");
    if suffix > 0 {
        name.push(format!("-{suffix}"));
    }
    if let Some(ext) = path.extension() {
        name.push(".");
        name.push(ext);
    }
    name
}

fn check(stop: &AtomicBool) -> io::Result<()> {
    if stop.load(Ordering::Relaxed) {
        return Err(io::Error::other("Cancelled."));
    }
    Ok(())
}

fn invalid() -> io::Error {
    io::Error::other("Invalid file or directory selection.")
}

fn parts(path: &Path) -> io::Result<(&Path, &OsStr)> {
    Ok((
        path.parent().ok_or_else(invalid)?,
        path.file_name().ok_or_else(invalid)?,
    ))
}

fn dir_flags() -> OFlags {
    OFlags::PATH | OFlags::CLOEXEC | OFlags::DIRECTORY | OFlags::NOFOLLOW
}

// Only create subfolders below an already selected output folder.
fn descend(mut dir: File, components: std::path::Components<'_>, create: bool) -> io::Result<File> {
    for component in components {
        let Component::Normal(name) = component else {
            return Err(invalid());
        };
        if create {
            match fs::mkdirat(&dir, name, Mode::RWXU) {
                Ok(()) | Err(rustix::io::Errno::EXIST) => (),
                Err(e) => return Err(e.into()),
            }
        }
        dir = fs::openat(&dir, name, dir_flags(), Mode::empty())?.into();
    }
    Ok(dir)
}

fn directory(path: &Path) -> io::Result<File> {
    // Flatpak aliases $XDG_RUNTIME_DIR/doc to a fixed mount. Open that mount
    // directly and keep NOFOLLOW on every component provided by the caller.
    if let Some(runtime) = std::env::var_os("XDG_RUNTIME_DIR") {
        let docs = PathBuf::from(runtime).join("doc");
        if let Ok(relative) = path.strip_prefix(&docs) {
            let mount = Path::new("/run/flatpak/doc");
            if docs.canonicalize().ok().as_deref() == Some(mount) {
                let root = fs::open(mount, dir_flags(), Mode::empty())?;
                return descend(root.into(), relative.components(), false);
            }
        }
    }
    let mut components = path.components();
    if components.next() != Some(Component::RootDir) {
        return Err(invalid());
    }
    descend(
        fs::open("/", dir_flags(), Mode::empty())?.into(),
        components,
        false,
    )
}

fn details(dir: &File, name: &OsStr) -> io::Result<Metadata> {
    let fd = fs::openat(
        dir,
        name,
        OFlags::PATH | OFlags::CLOEXEC | OFlags::NOFOLLOW,
        Mode::empty(),
    )?;
    File::from(fd).metadata()
}

fn kind_at(dir: &File, name: &OsStr) -> io::Result<FileType> {
    let stat = fs::statat(dir, name, AtFlags::SYMLINK_NOFOLLOW)?;
    Ok(FileType::from_raw_mode(stat.st_mode))
}

// Only open regular files. Recheck the actual descriptor after the name lookup.
fn read_file(dir: &File, name: &OsStr, kind: FileType) -> io::Result<(File, Metadata)> {
    if kind != FileType::RegularFile {
        return Err(invalid());
    }
    let fd = fs::openat(
        dir,
        name,
        OFlags::RDONLY | OFlags::CLOEXEC | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::NOCTTY,
        Mode::empty(),
    )?;
    let file = File::from(fd);
    let meta = file.metadata()?;
    if !meta.is_file() {
        return Err(invalid());
    }
    Ok((file, meta))
}

struct Scan<'a> {
    items: Vec<Item>,
    skipped: usize,
    visits: usize,
    bytes: usize,
    stop: &'a AtomicBool,
    count: &'a AtomicUsize,
}

// Most signatures are sufficient on their own. Avoid allocating a lowercase
// extension for every entry in a folder.
fn accepted(kind: &str, name: &OsStr) -> bool {
    let extensions: &[&str] = match kind {
        "Zip" => &[
            "docx", "xlsx", "pptx", "odt", "ods", "odp", "odg", "odf", "odc", "odi", "odm", "zip",
            "jar", "apk", "cbz", "cbr", "epub", "dotx", "xltx", "potx", "ppsx", "ott", "ots",
            "otp", "otg", "vsdx", "vssx", "vstx", "kra", "3mf", "kmz", "pages", "numbers", "key",
        ],
        "OLE" => &["doc", "xls", "ppt", "dot", "xlt", "pot", "msg"],
        "STL" => &["stl"],
        "OBJ" => &["obj"],
        "MTL" => &["mtl"],
        "CUE" => &["cue"],
        "TXT" => &["txt"],
        "Flatpak" => &["flatpak"],
        _ => return true,
    };
    Path::new(name)
        .extension()
        .and_then(OsStr::to_str)
        .is_some_and(|ext| extensions.iter().any(|x| ext.eq_ignore_ascii_case(x)))
}

impl Scan<'_> {
    fn count_visit(&mut self) -> io::Result<()> {
        check(self.stop)?;
        self.visits += 1;
        if self.visits > MAX_VISITS {
            return Err(io::Error::other(
                "Folder too large. Choose a smaller subfolder.",
            ));
        }
        Ok(())
    }

    fn visit(
        &mut self,
        dir: &File,
        name: &OsStr,
        root: &Path,
        base: &Path,
        depth: Option<usize>,
    ) -> io::Result<()> {
        let Ok(kind) = kind_at(dir, name) else {
            self.skipped += 1;
            return Ok(());
        };
        if let (FileType::Directory, Some(level)) = (kind, depth) {
            if level < MAX_DEPTH {
                if let Ok(sub) = fs::openat(dir, name, dir_flags(), Mode::empty()) {
                    return self.walk(&sub.into(), &root.join(name), &base.join(name), level + 1);
                }
            }
            self.skipped += 1;
            return Ok(());
        }
        let Ok((file, meta)) = read_file(dir, name, kind) else {
            self.skipped += 1;
            return Ok(());
        };
        let format = formats::sniff(&mut Checked(&file, self.stop))
            .ok()
            .flatten();
        if !format.is_some_and(|format| accepted(format, name)) {
            self.skipped += 1;
            return Ok(());
        }
        let path = root.join(name);
        let relative = base.join(name);
        self.bytes += path.as_os_str().len() + relative.as_os_str().len();
        if self.items.len() >= MAX_FILES || self.bytes > MAX_NAME_BYTES {
            return Err(io::Error::other(
                "File list too large. Choose a smaller batch.",
            ));
        }
        self.items.push(Item {
            path,
            relative,
            stamp: Stamp::from(&meta),
        });
        self.count.store(self.items.len(), Ordering::Relaxed);
        Ok(())
    }

    fn walk(&mut self, dir: &File, root: &Path, base: &Path, depth: usize) -> io::Result<()> {
        let flags = OFlags::DIRECTORY | OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::CLOEXEC;
        let reader = match fs::openat(dir, ".", flags, Mode::empty()) {
            Ok(fd) => fd,
            Err(e) if depth == 0 => return Err(e.into()),
            Err(_) => {
                self.skipped += 1;
                return Ok(());
            }
        };
        for entry in fs::Dir::new(reader)? {
            let entry = entry?;
            let name = OsStr::from_bytes(entry.file_name().to_bytes());
            if name == "." || name == ".." {
                continue;
            }
            self.count_visit()?;
            if name.as_bytes().starts_with(b".") {
                self.skipped += 1;
                continue;
            }
            self.visit(dir, name, root, base, Some(depth))?;
        }
        Ok(())
    }
}

pub fn discover(
    paths: Vec<PathBuf>,
    folder: bool,
    stop: &AtomicBool,
    count: &AtomicUsize,
) -> io::Result<(Vec<Item>, usize)> {
    let mut scan = Scan {
        items: vec![],
        skipped: 0,
        visits: 0,
        bytes: 0,
        stop,
        count,
    };
    for path in paths {
        check(stop)?;
        if folder {
            scan.walk(&directory(&path)?, &path, Path::new(""), 0)?;
        } else {
            let (parent, name) = parts(&path)?;
            scan.count_visit()?;
            scan.visit(&directory(parent)?, name, parent, Path::new(""), None)?;
        }
    }
    check(stop)?;
    scan.items.sort_unstable_by(|a, b| {
        a.relative
            .cmp(&b.relative)
            .then_with(|| a.path.cmp(&b.path))
    });
    scan.items.dedup_by(|a, b| a.path == b.path);
    count.store(scan.items.len(), Ordering::Relaxed);
    Ok((scan.items, scan.skipped))
}

fn unchanged(item: &Item, current: &Metadata) -> io::Result<()> {
    if current.is_file() && item.stamp == Stamp::from(current) {
        return Ok(());
    }
    Err(io::Error::other(
        "File changed since selection. Reopen it to continue.",
    ))
}

struct Checked<'a>(&'a File, &'a AtomicBool);
impl Read for Checked<'_> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        check(self.1)?;
        self.0.read(buf)
    }
}
impl Seek for Checked<'_> {
    fn seek(&mut self, pos: SeekFrom) -> io::Result<u64> {
        check(self.1)?;
        self.0.seek(pos)
    }
}

pub fn preview(item: &Item, stop: &AtomicBool, worker: &Path) -> io::Result<preview::Preview> {
    preview_with(item, stop, worker, formats::Policy::default())
}

pub fn preview_with(
    item: &Item,
    stop: &AtomicBool,
    worker: &Path,
    policy: formats::Policy,
) -> io::Result<preview::Preview> {
    check(stop)?;
    let (parent, name) = parts(&item.path)?;
    let dir = directory(parent)?;
    let (file, meta) = read_file(&dir, name, kind_at(&dir, name)?)?;
    unchanged(item, &meta)?;
    let report = preview::read(worker, &file, stop, policy)?;
    check(stop)?;
    unchanged(item, &file.metadata()?)?;
    Ok(report)
}

struct Pending {
    dir: File,
    name: OsString,
    file: File,
    committed: bool,
}

impl Pending {
    fn create(dir: File, name: OsString) -> io::Result<Self> {
        let flags =
            OFlags::RDWR | OFlags::EXCL | OFlags::CREATE | OFlags::CLOEXEC | OFlags::NOFOLLOW;
        let file = fs::openat(&dir, name.as_os_str(), flags, Mode::RUSR | Mode::WUSR)?.into();
        Ok(Self {
            dir,
            name,
            file,
            committed: false,
        })
    }

    fn same_file(&self) -> io::Result<bool> {
        let opened = self.file.metadata()?;
        let now = details(&self.dir, &self.name)?;
        Ok(now.is_file()
            && (now.dev(), now.ino()) == (opened.dev(), opened.ino())
            && now.nlink() == 1)
    }
}

impl Drop for Pending {
    fn drop(&mut self) {
        if !self.committed && self.same_file().unwrap_or(false) {
            let _ = fs::unlinkat(&self.dir, self.name.as_os_str(), AtFlags::empty());
        }
    }
}

fn destination(item: &Item, dest: &Target, parent: &File) -> io::Result<Pending> {
    match dest {
        Target::Replace => {
            let mut nonce = [0; 16];
            File::open("/dev/urandom")?.read_exact(&mut nonce)?;
            let name = format!(".plain-clean-{:032x}.tmp", u128::from_ne_bytes(nonce));
            Pending::create(parent.try_clone()?, name.into())
        }
        Target::File(path) => {
            let (dir, name) = parts(path)?;
            Pending::create(directory(dir)?, name.into())
        }
        Target::Folder(path) => {
            let (relative, _) = parts(&item.relative)?;
            let dir = descend(directory(path)?, relative.components(), true)?;
            for suffix in 0..1000 {
                match Pending::create(dir.try_clone()?, clean_name(&item.relative, suffix)) {
                    Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
                    result => return result,
                }
            }
            Err(io::Error::other("Too many file name collisions."))
        }
    }
}

pub fn clean(item: &Item, target: &Target, stop: &AtomicBool, force: bool) -> io::Result<Saved> {
    clean_with(item, target, stop, force, formats::Policy::default())
}

pub fn clean_with(
    item: &Item,
    target: &Target,
    stop: &AtomicBool,
    force: bool,
    policy: formats::Policy,
) -> io::Result<Saved> {
    check(stop)?;
    let (parent, name) = parts(&item.path)?;
    let dir = directory(parent)?;
    let (source, meta) = read_file(&dir, name, kind_at(&dir, name)?)?;
    unchanged(item, &meta)?;
    let replacing = matches!(target, Target::Replace);
    if replacing && (meta.nlink() != 1 || meta.permissions().readonly()) {
        return Err(io::Error::other(
            "Read-only or hard-linked original. Save a copy instead.",
        ));
    }
    let mut output = destination(item, target, &dir)?;
    let buffer = item.size().clamp(4096, BUFFER as u64) as usize;
    let mut reader = BufReader::with_capacity(buffer, Checked(&source, stop));
    let mut writer = BufWriter::with_capacity(buffer, &output.file);
    let report = formats::clean_with(&mut reader, &mut writer, policy)?;
    drop(reader);
    check(stop)?;
    if report.excluded || (report.blocks == 0 && !force) {
        // No commit. Discard the buffered tail and skip syncing the disposable file.
        let _ = writer.into_parts();
        unchanged(item, &source.metadata()?)?;
        unchanged(item, &details(&dir, name)?)?;
        return Ok(Saved {
            updated: None,
            removed: None,
            note: if report.excluded {
                "Excluded by cleanup options. File left unchanged."
            } else {
                "No selected metadata. File left unchanged."
            }
            .into(),
        });
    }
    writer.flush()?;
    drop(writer);
    output.file.rewind()?;
    let written = Stamp::from(&output.file.metadata()?);
    {
        let mut verify = BufReader::with_capacity(buffer, Checked(&output.file, stop));
        formats::verify(&mut verify, &report)?;
    }
    check(stop)?;
    output.file.sync_all()?;
    check(stop)?;
    if !output.same_file()? || Stamp::from(&output.file.metadata()?) != written {
        return Err(io::Error::other("Destination changed."));
    }
    unchanged(item, &source.metadata()?)?;
    unchanged(item, &details(&dir, name)?)?;
    check(stop)?;
    if replacing {
        // Never truncate the source. A denied rename leaves the original in place.
        fs::renameat(&output.dir, output.name.as_os_str(), &dir, name)?;
        output.committed = true;
        let updated = Stamp::from(&output.file.metadata()?);
        let note = if report.blocks == 0 {
            "Replaced and verified. No selected metadata. Forced rewrites can be dangerous.".into()
        } else {
            format!("Replaced and verified. Removed {} blocks.", report.blocks)
        };
        Ok(Saved {
            updated: Some(updated),
            removed: Some(report.blocks),
            note,
        })
    } else {
        output.committed = true;
        let saved = plain(&output.name.to_string_lossy());
        let note = if report.blocks == 0 {
            format!("Saved and verified {saved}. No selected metadata. Forced rewrites can be dangerous.")
        } else {
            format!("Saved and verified {saved}. Showing the original.")
        };
        Ok(Saved {
            updated: None,
            removed: Some(report.blocks),
            note,
        })
    }
}
