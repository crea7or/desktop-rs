use super::Git;
use desktop_core::{CancelToken, RepositoryChange, Worktree};
use std::{collections::HashSet, path::Path};

impl Git {
    pub fn filter_watched_changes(
        &self,
        worktree: &Worktree,
        change: RepositoryChange,
    ) -> Option<RepositoryChange> {
        let RepositoryChange::Paths(mut paths) = change else {
            return Some(change);
        };
        let mut input = Vec::new();
        for event in &paths {
            let path = &event.path;
            // Retain broad invalidations and changes to the rules themselves.
            if path
                .file_name()
                .is_some_and(|name| name.eq_ignore_ascii_case(".gitignore"))
            {
                return Some(RepositoryChange::Unknown);
            }
            let Some(name) = path.to_str() else {
                return Some(RepositoryChange::Paths(paths));
            };
            if name.is_empty() {
                if event.subtree {
                    return Some(RepositoryChange::Unknown);
                }
                continue;
            }
            // check-ignore rejects the global literal pathspec flag. Prefix
            // names with ./ so a leading colon cannot introduce pathspec magic.
            input.extend_from_slice(b"./");
            input.extend_from_slice(name.as_bytes());
            input.push(0);
        }
        if input.is_empty() {
            return None;
        }
        // Git consults the index by default, so a tracked file still triggers
        // a refresh even when a later ignore rule matches its name.
        let Ok(output) = self.output_with_input(
            &worktree.root,
            "check watched paths",
            &["--no-literal-pathspecs", "check-ignore", "-z", "--stdin"],
            Some(input),
            &CancelToken::default(),
        ) else {
            return Some(RepositoryChange::Paths(paths));
        };
        if !output.status.success() {
            return Some(RepositoryChange::Paths(paths));
        }
        let ignored: HashSet<_> = output
            .stdout
            .split(|b| *b == 0)
            .filter_map(|bytes| std::str::from_utf8(bytes).ok())
            .filter(|path| !path.is_empty())
            .map(|path| Path::new(path.strip_prefix("./").unwrap_or(path)))
            .collect();
        paths.retain(|event| {
            !event.path.as_os_str().is_empty() && !ignored.contains(event.path.as_path())
        });
        (!paths.is_empty()).then_some(RepositoryChange::Paths(paths))
    }
}
