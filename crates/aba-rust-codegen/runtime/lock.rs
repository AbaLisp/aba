use std::path::Path;

pub fn copy_lock(from: &Path, to: &Path) -> std::io::Result<()> {
    use std::sync::atomic::{AtomicUsize, Ordering};
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let number = NEXT.fetch_add(1, Ordering::Relaxed);
    let temporary = to.with_extension(format!("lock.{}.{number}.tmp", std::process::id()));
    let mut source = std::fs::File::open(from)?;
    let mut pending = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&temporary)?;
    let copied = std::io::copy(&mut source, &mut pending);
    drop(pending);
    let result = copied.and_then(|_| std::fs::rename(&temporary, to));
    if result.is_err() {
        let _ = std::fs::remove_file(temporary);
    }
    result
}
