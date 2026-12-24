use anyhow::Result;
use std::path::Path;

pub(super) type Watcher = notify::RecommendedWatcher;

pub(super) fn subscribe(
    root: &Path,
    notify_path: impl Fn(Option<&Path>) + Send + 'static,
) -> Result<Watcher> {
    use notify::{EventKind, RecursiveMode, Watcher};
    let mut watcher =
        notify::recommended_watcher(move |result: notify::Result<notify::Event>| match result {
            Ok(event) if event.need_rescan() => notify_path(None),
            Ok(event) if matches!(event.kind, EventKind::Access(_)) => {}
            Ok(event) => {
                for path in event.paths {
                    notify_path(Some(&path));
                }
            }
            Err(_) => notify_path(None),
        })?;
    watcher.watch(root, RecursiveMode::Recursive)?;
    Ok(watcher)
}
