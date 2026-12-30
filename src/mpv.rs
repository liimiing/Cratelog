//! A local, per-playback mpv IPC session. No shell or TCP listener.
use super::*;
use std::{fs, io, thread, time::Instant};
#[cfg(windows)]
type Stream = fs::File;
#[cfg(unix)]
type Stream = std::os::unix::net::UnixStream;
pub struct Engine {
    child: Child,
    writer: Option<Stream>,
    pub rx: Receiver<Value>,
    socket: PathBuf,
}
impl Drop for Engine {
    fn drop(&mut self) {
        self.writer.take();
        let _ = self.child.kill();
        let _ = self.child.wait();
        #[cfg(unix)]
        {
            let _ = fs::remove_file(&self.socket);
            if let Some(p) = self.socket.parent() {
                let _ = fs::remove_dir(p);
            }
        }
    }
}
impl Engine {
    pub fn open(preferred: &str) -> io::Result<Self> {
        let exe = if !preferred.is_empty() && Path::new(preferred).is_file() {
            PathBuf::from(preferred)
        } else {
            media_tool("mpv")
        };
        let nonce = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let id = format!("cratelog-{}-{nonce}", std::process::id());
        #[cfg(windows)]
        let socket = PathBuf::from(format!(r"\\.\pipe\{id}"));
        #[cfg(unix)]
        let socket = {
            use std::os::unix::fs::DirBuilderExt;
            let dir = PathBuf::from("/tmp").join(id);
            fs::DirBuilder::new().mode(0o700).create(&dir)?;
            dir.join("mpv.sock")
        };
        let child = cmd(exe)
            .args([
                "--idle=yes",
                "--no-terminal",
                "--no-config",
                "--no-video",
                "--osc=no",
                "--input-default-bindings=no",
                "--no-input-vo-keyboard",
                "--cache=yes",
                "--cache-secs=15",
                "--demuxer-max-bytes=32MiB",
                "--audio-buffer=0.5",
                "--sub-auto=exact",
                "--sub-codepage=auto",
                "--no-ytdl",
            ])
            .arg(format!("--input-ipc-server={}", socket.display()))
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()?;
        let (tx, rx) = channel();
        let mut engine = Self {
            child,
            writer: None,
            rx,
            socket,
        };
        let start = Instant::now();
        let input = loop {
            #[cfg(windows)]
            let stream = fs::OpenOptions::new()
                .read(true)
                .write(true)
                .open(&engine.socket);
            #[cfg(unix)]
            let stream = Stream::connect(&engine.socket);
            match stream {
                Ok(f) => break f,
                Err(e) => {
                    if engine.child.try_wait()?.is_some() || start.elapsed().as_secs() > 3 {
                        return Err(e);
                    }
                    thread::sleep(Duration::from_millis(15));
                }
            }
        };
        engine.writer = Some(input.try_clone()?);
        thread::spawn(move || {
            // Windows duplicate handles share the synchronous pipe lock. Read only
            // available bytes, buffering partial JSON lines across messages.
            let mut stream = input;
            let mut pending = Vec::new();
            let mut bytes = [0u8; 16384];
            loop {
                #[cfg(windows)]
                {
                    use std::{os::windows::io::AsRawHandle, ptr::null_mut};
                    let mut n = 0;
                    if unsafe {
                        windows_sys::Win32::System::Pipes::PeekNamedPipe(
                            stream.as_raw_handle(),
                            null_mut(),
                            0,
                            null_mut(),
                            &mut n,
                            null_mut(),
                        )
                    } == 0
                    {
                        break;
                    }
                    if n == 0 {
                        thread::sleep(Duration::from_millis(6));
                        continue;
                    }
                }
                let Ok(n) = stream.read(&mut bytes) else {
                    break;
                };
                if n == 0 {
                    break;
                }
                pending.extend_from_slice(&bytes[..n]);
                while let Some(end) = pending.iter().position(|b| *b == 10) {
                    if let Ok(event) = serde_json::from_slice::<Value>(&pending[..end]) {
                        if event.get("event").is_some() && tx.send(event).is_err() {
                            return;
                        }
                    }
                    pending.drain(..=end);
                }
            }
        });
        for (i, p) in [
            "time-pos",
            "paused-for-cache",
            "duration",
            "pause",
            "sub-text",
            "audio-params",
            "metadata",
            "track-list",
        ]
        .iter()
        .enumerate()
        {
            engine.send(json!(["observe_property", i + 1, p]));
        }
        Ok(engine)
    }
    pub fn send(&mut self, command: Value) {
        if let Some(f) = &mut self.writer {
            let _ = writeln!(f, "{}", json!({"command":command}));
        }
    }
}
