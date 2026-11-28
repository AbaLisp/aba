//! A temporary build or publication directory, removed on drop.

pub(crate) struct WorkFolder {
    pub(crate) path: std::path::PathBuf,
}

impl WorkFolder {
    pub(crate) fn new() -> std::io::Result<WorkFolder> {
        Self::in_directory(&std::env::temp_dir())
    }

    pub(crate) fn in_directory(directory: &std::path::Path) -> std::io::Result<WorkFolder> {
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        use std::sync::atomic::{AtomicU64, Ordering};
        static NEXT_FOLDER: AtomicU64 = AtomicU64::new(0);
        let number = NEXT_FOLDER.fetch_add(1, Ordering::Relaxed);
        let name = format!("aba-{}-{now}-{number}", std::process::id());
        let path = directory.join(name);
        std::fs::create_dir(&path)?;
        Ok(WorkFolder { path })
    }
}

impl Drop for WorkFolder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.path);
    }
}
