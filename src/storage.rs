//! Keep recovery copies on the local temporary volume. The destination only
//! needs ordinary file creation, reads, writes, truncation and fsync.
use crate::native::{Res, check};
use std::{
    fs::{self, File, OpenOptions},
    io::{self, Read, Seek, Write},
    path::{Path, PathBuf},
    sync::Mutex,
};

static WRITER: Mutex<()> = Mutex::new(());

fn flush(file: &mut File) -> io::Result<()> {
    file.flush()?;
    #[cfg(target_os = "macos")]
    {
        use std::os::fd::AsRawFd;
        // Match os.fsync used by the original player on external volumes.
        if unsafe { libc::fsync(file.as_raw_fd()) } != 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(())
    }
    #[cfg(not(target_os = "macos"))]
    file.sync_all()
}

fn create(path: &Path) -> io::Result<File> {
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    options.open(path)
}

fn copy(mut src: impl Read, dst: &mut File) -> io::Result<()> {
    let mut buf = vec![0u8; 128 * 1024];
    let mut written = 0u64;
    loop {
        let n = src.read(&mut buf)?;
        if n == 0 {
            break;
        }
        dst.write_all(&buf[..n])?;
        written += n as u64;
    }
    if dst.metadata()?.len() > written {
        dst.set_len(written)?;
    }
    flush(dst)
}

fn same(a: &mut File, b: &Path) -> io::Result<bool> {
    let mut b = File::open(b)?;
    if a.metadata()?.len() != b.metadata()?.len() {
        return Ok(false);
    }
    a.rewind()?;
    let mut left = vec![0u8; 128 * 1024];
    let mut right = vec![0u8; 128 * 1024];
    loop {
        let n = a.read(&mut left)?;
        if n == 0 {
            return Ok(b.read(&mut right[..1])? == 0);
        }
        b.read_exact(&mut right[..n])?;
        if left[..n] != right[..n] {
            return Ok(false);
        }
    }
}

pub(crate) struct Pending {
    dir: PathBuf,
    pub file: PathBuf,
    pub temp: PathBuf,
    pub original: String,
    keep: bool,
}

impl Pending {
    pub fn new(file: PathBuf, original: String) -> Res<Self> {
        let dir = std::env::temp_dir().join(format!("cratelog-recovery-{}", uuid::Uuid::new_v4()));
        let mut builder = fs::DirBuilder::new();
        #[cfg(unix)]
        {
            use std::os::unix::fs::DirBuilderExt;
            builder.mode(0o700);
        }
        builder.recursive(false).create(&dir)?;
        let ext = file.extension().unwrap_or_default();
        let temp = dir.join("pending").with_extension(ext);
        Ok(Self {
            dir,
            file,
            temp,
            original,
            keep: false,
        })
    }
    fn previous(&self) -> PathBuf {
        self.dir
            .join("previous")
            .with_extension(self.file.extension().unwrap_or_default())
    }

    pub fn stage_source(&self) -> Res<()> {
        copy(File::open(&self.file)?, &mut create(&self.temp)?)?;
        Ok(())
    }

    pub fn commit(mut self) -> Res<()> {
        let _lock = WRITER.lock().unwrap_or_else(|e| e.into_inner());
        let path = &self.file;
        check(path, &self.original)?;
        if path.is_symlink() {
            return Err(format!("Symbolic link · {}", path.display()).into());
        }
        let mut pending = OpenOptions::new().read(true).write(true).open(&self.temp)?;
        flush(&mut pending)?;
        let previous = self.previous();
        if !self.original.is_empty() {
            let mut old = File::open(path)?;
            if same(&mut old, &self.temp)? {
                return Ok(());
            }
            old.rewind()?;
            copy(old, &mut create(&previous)?)?;
        }
        let absolute = std::path::absolute(path)?;
        copy(
            absolute.to_string_lossy().as_bytes(),
            &mut create(&self.dir.join("target.txt"))?,
        )?;
        let result = (|| -> Res<()> {
            let mut out = if self.original.is_empty() {
                create(path)?
            } else {
                let mut current = OpenOptions::new().read(true).write(true).open(path)?;
                if !same(&mut current, &previous)? {
                    return Err(format!("File changed · {}", path.display()).into());
                }
                check(path, &self.original)?;
                current.rewind()?;
                current
            };
            copy(pending, &mut out)?;
            drop(out);
            if !same(&mut File::open(path)?, &self.temp)? {
                return Err("Readback mismatch".into());
            }
            Ok(())
        })();
        if let Err(e) = result {
            self.keep = true;
            return Err(format!(
                "{} · {} · Recovery: {}",
                path.display(),
                e,
                self.dir.display()
            )
            .into());
        }
        Ok(())
    }
}

impl Drop for Pending {
    fn drop(&mut self) {
        if !self.keep {
            for p in [
                self.temp.clone(),
                self.previous(),
                self.dir.join("target.txt"),
            ] {
                let _ = fs::remove_file(p);
            }
            let _ = fs::remove_dir(&self.dir);
        }
    }
}

pub(crate) fn save(path: &Path, bytes: &[u8], expected: &str) -> Res<()> {
    check(path, expected)?;
    let pending = Pending::new(path.into(), expected.into())?;
    create(&pending.temp)?.write_all(bytes)?;
    pending.commit()
}
