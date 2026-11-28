use std::io;
use std::path::{Path, PathBuf};

/// The compiler asks the host for imports and relative dependency paths.
pub trait SourceLoader {
    fn read(&self, path: &Path) -> io::Result<String>;
    fn canonicalize(&self, path: &Path) -> io::Result<PathBuf>;

    fn is_file(&self, path: &Path) -> bool {
        self.read(path).is_ok()
    }
}

pub(crate) struct FileSources;

impl SourceLoader for FileSources {
    fn read(&self, path: &Path) -> io::Result<String> {
        std::fs::read_to_string(path)
    }

    fn canonicalize(&self, path: &Path) -> io::Result<PathBuf> {
        std::fs::canonicalize(path)
    }

    fn is_file(&self, path: &Path) -> bool {
        path.is_file()
    }
}
