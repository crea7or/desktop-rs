use desktop_core::{RepositoryChange, RepositoryWatch, Worktree, WorktreeChangePath};
use notify::{Event, EventKind, RecommendedWatcher, RecursiveMode, Watcher, event::ModifyKind};
use std::{ffi::OsStr, path::Path};

struct NativeRepositoryWatch {
    _watcher: RecommendedWatcher,
}

impl RepositoryWatch for NativeRepositoryWatch {}

pub fn watch_worktree(
    worktree: &Worktree,
    invalidate: Box<dyn Fn(RepositoryChange) + Send>,
) -> notify::Result<Box<dyn RepositoryWatch>> {
    let target = worktree.clone();
    let mut watcher = notify::recommended_watcher(move |result: notify::Result<Event>| {
        let change = match result {
            Err(_) => Some(RepositoryChange::Unknown),
            Ok(event) => event_change(&target, event),
        };
        if let Some(change) = change {
            invalidate(change);
        }
    })?;
    watcher.watch(&worktree.root, RecursiveMode::Recursive)?;
    // External administrative directories occur with linked worktrees and separate Git dirs.
    if !worktree.common_dir.starts_with(&worktree.root) {
        watcher.watch(&worktree.common_dir, RecursiveMode::Recursive)?;
    }
    if !worktree.git_dir.starts_with(&worktree.root)
        && !worktree.git_dir.starts_with(&worktree.common_dir)
    {
        watcher.watch(&worktree.git_dir, RecursiveMode::Recursive)?;
    }
    // A parent watch can also report a rename or deletion of the worktree itself.
    if let Some(parent) = worktree.root.parent()
        && !parent.starts_with(&worktree.common_dir)
        && !parent.starts_with(&worktree.git_dir)
    {
        let _ = watcher.watch(parent, RecursiveMode::NonRecursive);
    }
    Ok(Box::new(NativeRepositoryWatch { _watcher: watcher }))
}

fn event_change(target: &Worktree, event: Event) -> Option<RepositoryChange> {
    if event.need_rescan() {
        return Some(RepositoryChange::Unknown);
    }
    if matches!(event.kind, EventKind::Access(_)) {
        return None;
    }
    if event.paths.is_empty() {
        return Some(RepositoryChange::Unknown);
    }
    // Creating a file can also change the timestamp of its parent directory.
    // That notification affects the directory entry, while moving it affects its children.
    let subtree = !matches!(
        event.kind,
        EventKind::Modify(ModifyKind::Any | ModifyKind::Data(_) | ModifyKind::Metadata(_))
    );
    let mut paths = std::collections::HashSet::new();
    let mut relevant_event = false;
    for path in event
        .paths
        .into_iter()
        .filter(|path| relevant(target, path))
    {
        relevant_event = true;
        let Ok(relative) = path.strip_prefix(&target.root) else {
            return Some(RepositoryChange::Unknown);
        };
        if !subtree && (path == target.git_dir || path == target.common_dir) {
            continue;
        }
        if path.starts_with(&target.git_dir)
            || path.starts_with(&target.common_dir)
            || (subtree && relative.as_os_str().is_empty())
            || relative == Path::new(".git")
            || relative
                .file_name()
                .is_some_and(|name| name.eq_ignore_ascii_case(".gitattributes"))
        {
            return Some(RepositoryChange::Unknown);
        }
        paths.insert(WorktreeChangePath {
            path: relative.to_owned(),
            subtree,
        });
    }
    relevant_event.then_some(RepositoryChange::Paths(paths))
}

fn relevant(target: &Worktree, path: &Path) -> bool {
    for directory in [&target.git_dir, &target.common_dir] {
        if let Ok(relative) = path.strip_prefix(directory) {
            return metadata_relevant(relative);
        }
    }
    path.strip_prefix(&target.root).is_ok_and(|relative| {
        relative
            .components()
            .next()
            .is_none_or(|part| part.as_os_str() != ".git")
            || relative == Path::new(".git")
    })
}

fn metadata_relevant(path: &Path) -> bool {
    if path.extension() == Some(OsStr::new("lock")) {
        return false;
    }
    if path == Path::new("info/exclude")
        || path == Path::new("info/grafts")
        || path == Path::new("info/attributes")
    {
        return true;
    }
    path.iter().next().is_none_or(|component| {
        [
            "HEAD",
            "index",
            "refs",
            "packed-refs",
            "reftable",
            "config",
            "config.worktree",
            "shallow",
            "MERGE_HEAD",
            "CHERRY_PICK_HEAD",
            "REVERT_HEAD",
            "rebase-apply",
            "rebase-merge",
            "gitdir",
            "commondir",
        ]
        .contains(&component.to_str().unwrap_or_default())
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use desktop_core::ObjectFormat;
    use std::path::PathBuf;

    #[test]
    fn a_file_rename_reports_both_paths_and_an_index_change_is_unknown() {
        let root = PathBuf::from("worktree");
        let git_dir = root.join(".git");
        let target = Worktree {
            root: root.clone(),
            common_dir: git_dir.clone(),
            git_dir: git_dir.clone(),
            object_format: ObjectFormat::Sha1,
            shallow: false,
        };
        use notify::event::RenameMode;
        let event = Event::new(EventKind::Modify(ModifyKind::Name(RenameMode::Both)))
            .add_path(root.join("old"))
            .add_path(root.join("new"));
        assert!(
            matches!(event_change(&target, event), Some(RepositoryChange::Paths(paths))
            if paths == ["old", "new"].map(|path| WorktreeChangePath { path: path.into(), subtree: true }).into())
        );
        let event = Event::new(EventKind::Any).add_path(git_dir.join("index"));
        assert!(matches!(
            event_change(&target, event),
            Some(RepositoryChange::Unknown)
        ));
    }

    #[test]
    fn linked_worktree_events_include_shared_refs_and_exclude_object_churn() {
        let root = PathBuf::from("linked");
        let common_dir = PathBuf::from("main/.git");
        let git_dir = common_dir.join("worktrees/linked");
        let worktree = Worktree {
            root: root.clone(),
            common_dir: common_dir.clone(),
            git_dir: git_dir.clone(),
            object_format: ObjectFormat::Sha1,
            shallow: false,
        };
        assert!(relevant(&worktree, &root.join("new.txt")));
        assert!(relevant(&worktree, &root));
        assert!(relevant(&worktree, &git_dir.join("index")));
        assert!(relevant(&worktree, &common_dir.join("refs/heads/main")));
        assert!(!relevant(
            &worktree,
            &common_dir.join("refs/heads/main.lock")
        ));
        assert!(!relevant(
            &worktree,
            &common_dir.join("objects/pack/temporary")
        ));
        assert!(!relevant(
            &worktree,
            &common_dir.join("worktrees/other/index")
        ));
    }

    #[test]
    fn linked_subscription_receives_external_shared_ref_deletion() -> anyhow::Result<()> {
        use std::{fs, sync::mpsc, time::Duration};

        let scratch = tempfile::tempdir()?;
        let root = scratch.path().join("linked");
        let common_dir = scratch.path().join("main/.git");
        let git_dir = common_dir.join("worktrees/linked");
        let refs = common_dir.join("refs/heads");
        fs::create_dir_all(&root)?;
        fs::create_dir_all(&git_dir)?;
        fs::create_dir_all(&refs)?;
        let branch = refs.join("shared");
        fs::write(&branch, b"fixture")?;
        let worktree = Worktree {
            root: root.canonicalize()?,
            common_dir: common_dir.canonicalize()?,
            git_dir: git_dir.canonicalize()?,
            object_format: ObjectFormat::Sha1,
            shallow: false,
        };
        let (tx, rx) = mpsc::sync_channel(1);
        let _watch = watch_worktree(
            &worktree,
            Box::new(move |change| {
                let _ = tx.try_send(change);
            }),
        )?;
        fs::remove_file(&branch)?;
        assert!(matches!(
            rx.recv_timeout(Duration::from_secs(5))?,
            RepositoryChange::Unknown
        ));
        Ok(())
    }
}
