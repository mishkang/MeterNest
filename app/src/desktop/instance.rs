// The primary process owns the activation channel for its lifetime.
mod platform {
    use std::fs::{File, OpenOptions};
    use std::io;
    use std::os::fd::AsRawFd;
    use std::os::unix::{
        fs::{MetadataExt, OpenOptionsExt},
        net::UnixDatagram,
    };
    use std::path::PathBuf;

    pub struct Primary {
        socket: UnixDatagram,
        path: PathBuf,
        _lock: File,
    }
    impl Drop for Primary {
        fn drop(&mut self) {
            let _ = std::fs::remove_file(&self.path);
        }
    }
    impl Primary {
        pub fn listen(&self, event: impl Fn() + Send + 'static) {
            let Ok(socket) = self.socket.try_clone() else {
                return;
            };
            std::thread::spawn(move || {
                let mut data = [0; 8];
                while let Ok(length) = socket.recv(&mut data) {
                    if &data[..length] == b"open" {
                        event();
                    }
                }
            });
        }
    }

    pub fn open(tray_only: bool) -> io::Result<Option<Primary>> {
        let uid = unsafe { libc::geteuid() };
        let directory = std::env::temp_dir().join(format!("meternest-native-{uid}"));
        let mut dir = std::fs::DirBuilder::new();
        use std::os::unix::fs::DirBuilderExt;
        dir.mode(0o700);
        if let Err(err) = dir.create(&directory) {
            if err.kind() != io::ErrorKind::AlreadyExists {
                return Err(err);
            }
        }
        let meta = std::fs::symlink_metadata(&directory)?;
        if !meta.is_dir() || meta.uid() != uid || meta.mode() & 0o077 != 0 {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "Invalid MeterNest instance directory",
            ));
        }
        let lock = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .mode(0o600)
            .custom_flags(libc::O_NOFOLLOW)
            .open(directory.join("instance.lock"))?;
        let path = directory.join("activate.sock");
        let result = unsafe { libc::flock(lock.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) };
        if result != 0 {
            let err = io::Error::last_os_error();
            if err.kind() != io::ErrorKind::WouldBlock {
                return Err(err);
            }
            if !tray_only {
                let sender = UnixDatagram::unbound()?;
                for _ in 0..30 {
                    if sender.send_to(b"open", &path).is_ok() {
                        return Ok(None);
                    }
                    std::thread::sleep(std::time::Duration::from_millis(25));
                }
                return Err(io::Error::other(
                    "The running MeterNest instance could not be activated",
                ));
            }
            return Ok(None);
        }
        match std::fs::remove_file(&path) {
            Ok(()) => {}
            Err(err) if err.kind() == io::ErrorKind::NotFound => {}
            Err(err) => return Err(err),
        }
        let socket = UnixDatagram::bind(&path)?;
        Ok(Some(Primary {
            socket,
            path,
            _lock: lock,
        }))
    }
}

pub use platform::open;
