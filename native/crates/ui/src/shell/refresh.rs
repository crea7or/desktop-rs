use super::*;
use desktop_core::Worktree;
use std::{path::Path, sync::Mutex, time::Duration};

pub(super) struct Monitoring {
    target: Worktree,
    _task: Task<()>,
}

impl Shell {
    pub(super) fn refresh(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.refresh_for_change(RepositoryChange::Unknown, window, cx);
    }

    pub(super) fn resume_refresh(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(change) = self.refresh_pending.take() else {
            return false;
        };
        self.refresh_for_change(change, window, cx);
        true
    }

    fn refresh_for_change(
        &mut self,
        change: RepositoryChange,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(repository) = self.active else {
            return;
        };
        if self.quitting {
            return;
        }
        if self.activity().busy() || self.registration_edit || self.session_task.is_some() {
            accumulate_change(&mut self.refresh_pending, change);
            return;
        }
        if self
            .review_query(cx)
            .as_ref()
            .and_then(desktop_core::DiffQuery::change)
            .is_some_and(|selected| affects_change(&change, selected))
        {
            self.invalidate_worktree_review(cx);
        }
        self.read_session(repository, true, window, cx);
    }

    pub(super) fn read_session(
        &mut self,
        repository: RepositoryId,
        refreshing: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (id, token) = if refreshing {
            self.session.refresh(repository)
        } else {
            self.session.select(repository)
        };
        let registration = self.registration(repository).cloned();
        let sync_service = self.services.repositories.service.clone();
        let service = Arc::clone(&self.services.sessions);
        // Desktop knows a repository's remotes: read their configuration after the inspection
        // on the same worker, so it adds no Git process running alongside.
        let known = self.remote_facts.get(&repository).copied();
        let due = std::mem::take(&mut self.remote_facts_due) || known.is_none();
        let remote_reader =
            self.services
                .github
                .clone()
                .zip(registration.clone())
                .map(|(github, registration)| {
                    let git = self.services.repositories.service.clone();
                    (github, git, registration)
                });
        let queued = std::time::Instant::now();
        let timings = std::env::var_os("DESKTOP_NATIVE_GIT_TIMINGS").is_some();
        let worker = cx.background_spawn(async move {
            if timings {
                eprintln!(
                    "repository inspection queued {} ms",
                    queued.elapsed().as_millis()
                );
            }
            let result = service.load(repository, registration.as_ref(), token);
            let worktree = match &result {
                desktop_core::SessionOutcome::Ready(snapshot) => snapshot
                    .inspection
                    .as_ref()
                    .map(|inspection| &inspection.worktree),
                _ => None,
            };
            let config = worktree.and_then(|worktree| {
                let file = std::fs::metadata(worktree.common_dir.join("config")).ok()?;
                Some((file.modified().ok()?, file.len()))
            });
            let fetched = worktree.and_then(|worktree| fetch_time(&worktree.git_dir));
            let facts = remote_reader
                .filter(|_| due || known.is_some_and(|known| known.config != config))
                .and_then(|(github, git, registration)| {
                    remote_facts(github.as_ref(), git.as_ref(), &registration, config)
                });
            let preferences = registration
                .as_ref()
                .and_then(|r| sync_service.sync_preferences(r).ok());
            (result, facts, fetched, preferences)
        });
        self.session_task = Some(cx.spawn_in(window, async move |weak, cx| {
            let (result, facts, fetched, preferences) = worker.await;
            let _ = weak.update_in(cx, |shell, window, cx| {
                let before = shell.inspection().cloned();
                if !shell.session.publish(id, result) {
                    // Nothing took what this one read.
                    shell.remote_facts_due |= due;
                    return;
                }
                if let Some(facts) = facts {
                    shell.remote_facts.insert(repository, facts);
                    if refreshing {
                        shell.read_github_repository(repository, window, cx);
                    }
                }
                shell.remote_preferences = preferences;
                shell.last_fetch = fetched.map(|time| (repository, time));
                shell.session_task.take();
                let after = shell.inspection().cloned();
                if let Some(after) = &after {
                    shell.startup_milestone("repository_shown");
                    shell.observe_tutorial(after, window, cx);
                    shell.unavailable_repositories.remove(&repository);
                    if !refreshing
                        && let Some(registration) = shell.registration(repository).cloned()
                    {
                        shell.remember_registration(registration);
                    }
                    shell.error = None;
                    shell.changes.reconcile(&after.status.changes);
                    if shell.overlay.is_none()
                        && !shell.quitting
                        && after.operation.as_ref().is_some_and(|op| {
                            op.native_actions && op.phase == desktop_core::OperationPhase::Conflicts
                        })
                        && before
                            .as_ref()
                            .and_then(|i| i.operation.as_ref())
                            .is_none_or(|op| op.phase != desktop_core::OperationPhase::Conflicts)
                    {
                        shell.tab = Tab::Changes;
                        shell.open(Overlay::ConflictList, window, cx);
                    }
                    shell.reconcile_partials(repository, &after.status);
                    if shell.refresh_pending.is_none() {
                        shell.retain_pending_local_tags(
                            repository,
                            |name, object| {
                                after.refs.iter().any(|reference| {
                                    reference.name == name
                                        && (reference.object.as_str() == object
                                            || reference
                                                .tag_commit
                                                .as_ref()
                                                .is_some_and(|commit| commit.as_str() == object))
                                })
                            },
                            window,
                            cx,
                        );
                    }
                    shell.commit_author_stale = true;
                    let history_changed = before.as_ref().is_none_or(|previous| {
                        previous.worktree != after.worktree
                            || previous.status.head != after.status.head
                            || previous.status.branch != after.status.branch
                            || previous.history != after.history
                            || previous.history_error != after.history_error
                    });
                    if shell.comparison_changed(after, cx)
                        || (history_changed && shell.comparing(cx))
                    {
                        shell.invalidate_comparison(cx);
                    } else if history_changed {
                        shell.reset_history(cx);
                    }
                    shell.monitor(repository, &after.worktree, before.is_none(), window, cx);
                    shell.schedule_background_fetch(repository, window, cx);
                    // Read the remotes again on the next refresh when remote-tracking refs change.
                    let remotes = |inspection: &desktop_core::Inspection| {
                        inspection
                            .refs
                            .iter()
                            .filter_map(|reference| {
                                reference
                                    .name
                                    .strip_prefix("refs/remotes/")?
                                    .split_once('/')
                            })
                            .map(|(remote, _)| remote.to_owned())
                            .collect::<std::collections::BTreeSet<_>>()
                    };
                    if before
                        .as_ref()
                        .is_some_and(|before| remotes(before) != remotes(after))
                    {
                        shell.remote_facts_due = true;
                    }
                    if shell.tab == Tab::Changes {
                        shell.sync_worktree_review(window, cx);
                    }
                } else {
                    shell.stop_background_fetch();
                    shell.clear_review(cx);
                    if matches!(shell.session.state(), SessionState::Missing(_)) {
                        shell.unavailable_repositories.insert(repository);
                    }
                    shell.reset_comparison(cx);
                }
                if let SessionState::Failed(_, message) = shell.session.state() {
                    shell.error = Some(message.clone().into());
                    if !refreshing && shell.folder_prompt.is_none() && !shell.quitting {
                        shell.open(Overlay::Error, window, cx);
                    }
                }
                shell.finish_github_link(repository, window, cx);
                if !shell.resume_refresh(window, cx) {
                    shell.maybe_auto_suggest_conflicts(repository, window, cx);
                }
                cx.notify();
            });
        }));
        cx.notify();
    }

    fn schedule_background_fetch(
        &mut self,
        repository: RepositoryId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.quitting || self.background_fetch.is_some() {
            return;
        }
        let Some(registration) = self.registration(repository).cloned() else {
            return;
        };
        let access = &self.services.repositories;
        let service = Arc::clone(&access.service);
        let executor = cx.background_executor().clone();
        let cancel = CancelToken::default();
        let mut worker_cancel = cancel.clone();
        let task = cx.spawn_in(window, async move |weak, cx| {
            loop {
                executor.timer(Duration::from_secs(300)).await;
                let readiness = weak.update_in(cx, |shell, _, _| {
                    (shell.active == Some(repository) && !shell.quitting).then(|| {
                        shell.activity().undisturbed()
                            && shell.settings.value(Key::BackgroundFetch) == Value::Toggle(true)
                            && shell
                                .inspection()
                                .is_some_and(|inspection| inspection.operation.is_none())
                    })
                });
                match readiness {
                    Ok(Some(true)) if !worker_cancel.is_cancelled() => {}
                    Ok(Some(false)) => continue,
                    _ => break,
                }
                let service = service.clone();
                let registration = registration.clone();
                // Each fetch reports its own progress, which the toolbar button shows.
                let cancel = CancelToken::tracking_background_transfer();
                let shown = weak.update_in(cx, |shell, window, cx| {
                    let Some((_, current)) = &mut shell.background_fetch else {
                        return false;
                    };
                    *current = cancel.clone();
                    shell.background_transfer = Some(cancel.clone());
                    shell.watch_background_transfer(cancel.clone(), window, cx);
                    cx.notify();
                    true
                });
                if !matches!(shown, Ok(true)) {
                    break;
                }
                worker_cancel = cancel.clone();
                let result = cx
                    .background_spawn(
                        async move { service.background_fetch(&registration, &cancel) },
                    )
                    .await;
                let _ = weak.update(cx, |shell, cx| {
                    shell.background_transfer.take();
                    shell.read_fetch_time(cx);
                    cx.notify();
                });
                if matches!(
                    result,
                    Some(
                        desktop_core::LocalOutcome::Applied(_)
                            | desktop_core::LocalOutcome::Inspect(_)
                    )
                ) {
                    let _ = weak.update_in(cx, |shell, window, cx| {
                        if shell.active == Some(repository) && !shell.quitting {
                            shell.refresh(window, cx);
                        }
                    });
                }
            }
        });
        self.background_fetch = Some((task, cancel));
    }

    /// Reads when the open repository last fetched, for the toolbar.
    pub(super) fn read_fetch_time(&mut self, cx: &mut Context<Self>) {
        let (Some(repository), Some(inspection)) = (self.active, self.inspection()) else {
            return;
        };
        let directory = inspection.worktree.git_dir.clone();
        let worker = cx.background_spawn(async move { fetch_time(&directory) });
        cx.spawn(async move |weak, cx| {
            let time = worker.await;
            let _ = weak.update(cx, |shell, cx| {
                if shell.active == Some(repository) {
                    shell.last_fetch = time.map(|time| (repository, time));
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub(super) fn stop_background_fetch(&mut self) {
        if let Some((_, cancel)) = self.background_fetch.take() {
            cancel.cancel();
        }
        self.background_transfer = None;
    }

    fn monitor(
        &mut self,
        repository: RepositoryId,
        worktree: &Worktree,
        recovered: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.quitting
            || (!recovered
                && self
                    .monitoring
                    .as_ref()
                    .is_some_and(|monitor| monitor.target == *worktree))
        {
            return;
        }
        let access = &self.services.repositories;
        let service = Arc::clone(&access.service);
        let target = worktree.clone();
        // Keep a bounded path set and coalesce wake-ups separately. A full channel
        // must never discard a path from a batch.
        let changes = Arc::new(Mutex::new(Some(RepositoryChange::Unknown)));
        let incoming = changes.clone();
        let (events, receiver) = async_channel::bounded(1);
        let initial = events.clone();
        let filter = service.clone();
        let watched = worktree.clone();
        let worker = cx.background_spawn(async move {
            service.watch(
                &target,
                Box::new(move |change| {
                    accumulate_change(&mut incoming.lock().unwrap(), change);
                    let _ = events.try_send(());
                }),
            )
        });
        let executor = cx.background_executor().clone();
        let task = cx.spawn_in(window, async move |weak, cx| {
            let _subscription = match worker.await {
                Ok(subscription) => subscription,
                Err(message) => {
                    let _ = weak.update_in(cx, |shell, _, cx| {
                        // A later focus or manual refresh can attempt a fresh subscription.
                        shell.monitoring.take();
                        shell.notify_error(message);
                        cx.notify();
                    });
                    return;
                }
            };
            // Read once more after registration, in case a file changed during watcher setup.
            let _ = initial.try_send(());
            drop(initial);
            while receiver.recv().await.is_ok() {
                executor.timer(Duration::from_millis(200)).await;
                let Some(change) = changes.lock().unwrap().take() else {
                    continue;
                };
                // Check a whole batch off the UI and watcher threads. Events that
                // arrive during the check stay queued for the next batch.
                let filter = filter.clone();
                let watched = watched.clone();
                let Some(change) = cx
                    .background_spawn(
                        async move { filter.filter_watched_changes(&watched, change) },
                    )
                    .await
                else {
                    continue;
                };
                if weak
                    .update_in(cx, |shell, window, cx| {
                        if shell.active != Some(repository) || shell.quitting {
                            return false;
                        }
                        shell.refresh_for_change(change, window, cx);
                        true
                    })
                    .ok()
                    != Some(true)
                {
                    break;
                }
            }
        });
        self.monitoring = Some(Monitoring {
            target: worktree.clone(),
            _task: task,
        });
    }
}

fn accumulate_change(pending: &mut Option<RepositoryChange>, change: RepositoryChange) {
    if let Some(previous) = pending {
        previous.merge(change);
    } else {
        *pending = Some(change);
    }
}

fn affects_change(event: &RepositoryChange, selected: &Change) -> bool {
    let RepositoryChange::Paths(paths) = event else {
        return true;
    };
    std::iter::once(&selected.path)
        .chain(selected.original.as_ref())
        .any(|path| {
            let Ok(path) = std::str::from_utf8(path.bytes()) else {
                return true;
            };
            paths
                .iter()
                .any(|reported| paths_overlap(Path::new(path), &reported.path, reported.subtree))
        })
}

fn paths_overlap(selected: &Path, reported: &Path, subtree: bool) -> bool {
    // Directory moves can affect files below them. Events inside a selected
    // submodule can also change the diff shown for that submodule.
    if !subtree && selected.components().count() > reported.components().count() {
        return false;
    }
    selected
        .components()
        .zip(reported.components())
        .all(|(a, b)| {
            if cfg!(windows) {
                match (a.as_os_str().to_str(), b.as_os_str().to_str()) {
                    (Some(a), Some(b)) => {
                        a.eq_ignore_ascii_case(b) || a.to_uppercase() == b.to_uppercase()
                    }
                    _ => true,
                }
            } else {
                a == b
            }
        })
}

/// When a repository last fetched, in seconds since 1970. Git leaves the file empty when a
/// fetch fails.
fn fetch_time(git_dir: &std::path::Path) -> Option<i64> {
    let file = std::fs::metadata(git_dir.join("FETCH_HEAD"))
        .ok()
        .filter(|file| file.len() > 0)?;
    let since = file
        .modified()
        .ok()?
        .duration_since(std::time::UNIX_EPOCH)
        .ok()?;
    Some(since.as_secs() as i64)
}

/// Whether a repository has remotes, and whether one is on GitHub, from its configuration.
fn remote_facts(
    github: &dyn desktop_core::GitHubService,
    git: &dyn desktop_core::RepositoryService,
    registration: &Registration,
    config: Option<(std::time::SystemTime, u64)>,
) -> Option<RemoteFacts> {
    let inventory = git
        .remote_inventory(registration, &CancelToken::default())
        .ok()?;
    Some(RemoteFacts {
        config,
        any: !inventory.remotes.is_empty(),
        github: inventory.remotes.iter().any(|remote| {
            remote
                .fetch_urls
                .first()
                .is_some_and(|url| github.identify_remote(&remote.name, url).is_some())
        }),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use desktop_core::{ChangeKind, GitPath, WorktreeChangePath};

    #[test]
    fn queued_changes_keep_all_paths_and_match_rename_sources_and_directories() {
        let selected = Change {
            path: GitPath::new(b"folder/new.txt".to_vec()),
            original: Some(GitPath::new(b"old.txt".to_vec())),
            kind: ChangeKind::Renamed,
            index: b'R',
            worktree: b'.',
            submodule: None,
        };
        let path_change = |path: &str, subtree| {
            RepositoryChange::Paths(
                [WorktreeChangePath {
                    path: path.into(),
                    subtree,
                }]
                .into(),
            )
        };
        let mut pending = Some(path_change("folder/new.txt.bak", true));
        assert!(!affects_change(pending.as_ref().unwrap(), &selected));
        assert!(!affects_change(&path_change("folder", false), &selected));
        assert!(affects_change(&path_change("folder", true), &selected));
        accumulate_change(&mut pending, path_change("old.txt", false));
        assert!(affects_change(pending.as_ref().unwrap(), &selected));
        accumulate_change(&mut pending, RepositoryChange::Unknown);
        assert!(matches!(pending, Some(RepositoryChange::Unknown)));
    }
}
