use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;

use serde::Serialize;
use wait_timeout::ChildExt;

use crate::error::{FeatError, Result};

#[derive(Debug, Clone, Default)]
pub struct CmdResult {
    pub success: bool,
    pub stdout: String,
    pub stderr: String,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CommitInfo {
    pub sha: String,
    pub short: String,
    pub date: String,
    pub subject: String,
}

#[derive(Debug, Clone, Default)]
pub struct RepoState {
    pub branch: String,
    pub upstream: Option<String>,
    pub ahead: usize,
    pub behind: usize,
    pub dirty: usize,
}

#[derive(Debug, Clone, Default)]
pub struct Worktree {
    pub path: PathBuf,
    pub head: String,
    pub branch: Option<String>,
    pub detached: bool,
    pub prunable: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BranchInfo {
    pub name: String,
    pub sha: String,
    pub date: String,
    pub remote: bool,
}

#[derive(Debug, Clone)]
pub struct Git {
    cwd: PathBuf,
    timeout: Duration,
}

impl Git {
    pub fn new(cwd: impl Into<PathBuf>) -> Self {
        Self {
            cwd: cwd.into(),
            timeout: Duration::from_secs(120),
        }
    }

    pub fn with_timeout(mut self, timeout: Duration) -> Self {
        self.timeout = timeout;
        self
    }

    pub fn cwd(&self) -> &Path {
        &self.cwd
    }

    pub fn try_run(&self, args: &[&str]) -> Result<CmdResult> {
        let mut command = Command::new("git");
        command
            .arg("-C")
            .arg(&self.cwd)
            .arg("--no-pager")
            .arg("-c")
            .arg("core.quotepath=false")
            .arg("-c")
            .arg("color.ui=false")
            .args(args)
            .env("GIT_TERMINAL_PROMPT", "0")
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            command.creation_flags(0x0800_0000);
        }

        let mut child = command.spawn().map_err(|error| {
            FeatError::Git(format!("无法启动 git（{}）：{error}", self.cwd.display()))
        })?;

        let stdout = child.stdout.take();
        let stderr = child.stderr.take();
        let out_thread = stdout.map(|mut pipe| {
            std::thread::spawn(move || {
                let mut buffer = Vec::new();
                let _ = pipe.read_to_end(&mut buffer);
                buffer
            })
        });
        let err_thread = stderr.map(|mut pipe| {
            std::thread::spawn(move || {
                let mut buffer = Vec::new();
                let _ = pipe.read_to_end(&mut buffer);
                buffer
            })
        });

        let status = child.wait_timeout(self.timeout).map_err(|error| {
            FeatError::Git(format!("等待 git 失败（{}）：{error}", self.cwd.display()))
        })?;
        let status = match status {
            Some(status) => status,
            None => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(FeatError::Git(format!(
                    "git 超时（{} 秒）：git {}",
                    self.timeout.as_secs(),
                    args.join(" ")
                )));
            }
        };

        let stdout = out_thread
            .and_then(|handle| handle.join().ok())
            .unwrap_or_default();
        let stderr = err_thread
            .and_then(|handle| handle.join().ok())
            .unwrap_or_default();

        Ok(CmdResult {
            success: status.success(),
            stdout: String::from_utf8_lossy(&stdout).into_owned(),
            stderr: String::from_utf8_lossy(&stderr).into_owned(),
        })
    }

    pub fn run(&self, args: &[&str]) -> Result<String> {
        let result = self.try_run(args)?;
        if !result.success {
            let message = result.stderr.trim();
            let message = if message.is_empty() {
                result.stdout.trim().to_string()
            } else {
                message.to_string()
            };
            return Err(FeatError::Git(format!(
                "git {} 失败：{}",
                args.join(" "),
                message
            )));
        }
        Ok(result.stdout)
    }

    pub fn is_repo(&self) -> bool {
        self.try_run(&["rev-parse", "--git-dir"])
            .map(|result| result.success)
            .unwrap_or(false)
    }

    pub fn current_branch(&self) -> Result<String> {
        let result = self.try_run(&["symbolic-ref", "--quiet", "--short", "HEAD"])?;
        if result.success {
            Ok(result.stdout.trim().to_string())
        } else {
            Ok("(detached)".to_string())
        }
    }

    pub fn ref_exists(&self, reference: &str) -> bool {
        self.try_run(&["show-ref", "--verify", "--quiet", reference])
            .map(|result| result.success)
            .unwrap_or(false)
    }

    pub fn local_branch_exists(&self, branch: &str) -> bool {
        self.ref_exists(&format!("refs/heads/{branch}"))
    }

    pub fn remote_branch_exists(&self, branch: &str) -> bool {
        self.ref_exists(&format!("refs/remotes/origin/{branch}"))
    }

    pub fn branch_list(&self) -> Result<Vec<BranchInfo>> {
        let output = self.run(&[
            "for-each-ref",
            "--format=%(refname:short)%00%(objectname:short)%00%(committerdate:short)",
            "refs/heads",
            "refs/remotes/origin",
        ])?;
        let mut branches = Vec::new();
        for line in output.lines() {
            let mut parts = line.split('\0');
            let name = parts.next().unwrap_or_default().to_string();
            let sha = parts.next().unwrap_or_default().to_string();
            let date = parts.next().unwrap_or_default().to_string();
            if name.is_empty() || name == "origin" || name == "origin/HEAD" {
                continue;
            }
            let remote = name.starts_with("origin/");
            branches.push(BranchInfo {
                name,
                sha,
                date,
                remote,
            });
        }
        Ok(branches)
    }

    pub fn worktrees(&self) -> Result<Vec<Worktree>> {
        let output = self.run(&["worktree", "list", "--porcelain"])?;
        let mut worktrees = Vec::new();
        let mut current = Worktree::default();
        let mut has_current = false;
        for line in output.lines().chain(std::iter::once("")) {
            if line.is_empty() {
                if has_current {
                    worktrees.push(std::mem::take(&mut current));
                    has_current = false;
                }
                continue;
            }
            if let Some(path) = line.strip_prefix("worktree ") {
                current.path = PathBuf::from(path);
                has_current = true;
            } else if let Some(head) = line.strip_prefix("HEAD ") {
                current.head = head.to_string();
            } else if let Some(branch) = line.strip_prefix("branch ") {
                current.branch = branch
                    .strip_prefix("refs/heads/")
                    .unwrap_or(branch)
                    .to_string()
                    .into();
            } else if line == "detached" {
                current.detached = true;
            } else if line.starts_with("prunable") {
                current.prunable = true;
            }
        }
        Ok(worktrees)
    }

    pub fn worktree_for_branch(&self, branch: &str) -> Result<Option<PathBuf>> {
        Ok(self
            .worktrees()?
            .into_iter()
            .find(|worktree| worktree.branch.as_deref() == Some(branch))
            .map(|worktree| worktree.path))
    }

    pub fn status(&self) -> Result<RepoState> {
        let output = self.run(&["status", "--porcelain=v2", "--branch"])?;
        let mut state = RepoState::default();
        let mut dirty = 0usize;
        for line in output.lines() {
            if let Some(value) = line.strip_prefix("# branch.head ") {
                state.branch = value.to_string();
            } else if let Some(value) = line.strip_prefix("# branch.upstream ") {
                state.upstream = Some(value.to_string());
            } else if let Some(value) = line.strip_prefix("# branch.ab ") {
                let mut parts = value.split_whitespace();
                if let Some(ahead) = parts.next() {
                    state.ahead = ahead.trim_start_matches('+').parse().unwrap_or(0);
                }
                if let Some(behind) = parts.next() {
                    state.behind = behind.trim_start_matches('-').parse().unwrap_or(0);
                }
            } else if !line.starts_with('#') {
                dirty += 1;
            }
        }
        state.dirty = dirty;
        Ok(state)
    }

    pub fn rev_list_count(&self, args: &[&str]) -> usize {
        let mut full = vec!["rev-list", "--count"];
        full.extend_from_slice(args);
        self.try_run(&full)
            .ok()
            .filter(|result| result.success)
            .and_then(|result| result.stdout.trim().parse().ok())
            .unwrap_or(0)
    }

    pub fn rev_count(&self, range: &str) -> usize {
        self.rev_list_count(&[range])
    }

    pub fn unpushed_count(&self, branch: &str) -> usize {
        self.rev_list_count(&[branch, "--not", "--remotes=origin"])
    }

    pub fn ahead_behind(&self, left: &str, right: &str) -> (usize, usize) {
        let range = format!("{left}...{right}");
        self.try_run(&["rev-list", "--left-right", "--count", &range])
            .ok()
            .filter(|result| result.success)
            .map(|result| {
                let mut parts = result.stdout.split_whitespace();
                let left = parts
                    .next()
                    .and_then(|value| value.parse().ok())
                    .unwrap_or(0);
                let right = parts
                    .next()
                    .and_then(|value| value.parse().ok())
                    .unwrap_or(0);
                (left, right)
            })
            .unwrap_or((0, 0))
    }

    pub fn is_ancestor(&self, ancestor: &str, descendant: &str) -> Result<bool> {
        let result = self.try_run(&["merge-base", "--is-ancestor", ancestor, descendant])?;
        if result.success {
            Ok(true)
        } else if result.stderr.trim().is_empty() {
            Ok(false)
        } else {
            Err(FeatError::Git(result.stderr.trim().to_string()))
        }
    }

    pub fn merge_base(&self, left: &str, right: &str) -> Option<String> {
        self.try_run(&["merge-base", left, right])
            .ok()
            .filter(|result| result.success)
            .map(|result| result.stdout.trim().to_string())
            .filter(|value| !value.is_empty())
    }

    pub fn commit_info(&self, reference: &str) -> Option<CommitInfo> {
        let result = self
            .try_run(&["log", "-1", "--format=%H%n%h%n%cs%n%s", reference])
            .ok()?;
        if !result.success {
            return None;
        }
        let mut lines = result.stdout.lines();
        Some(CommitInfo {
            sha: lines.next()?.to_string(),
            short: lines.next()?.to_string(),
            date: lines.next()?.to_string(),
            subject: lines.next().unwrap_or_default().to_string(),
        })
    }

    pub fn fetch(&self, reference: &str) -> Result<()> {
        let result = self.try_run(&["fetch", "--prune", "origin", reference])?;
        if result.success {
            Ok(())
        } else {
            Err(FeatError::Git(format!(
                "git fetch 失败：{}",
                result.stderr.trim()
            )))
        }
    }

    pub fn fetch_all(&self) -> Result<()> {
        let result = self.try_run(&["fetch", "--prune", "origin"])?;
        if result.success {
            Ok(())
        } else {
            Err(FeatError::Git(format!(
                "git fetch 失败：{}",
                result.stderr.trim()
            )))
        }
    }

    pub fn common_dir(&self) -> Option<PathBuf> {
        let result = self.try_run(&["rev-parse", "--git-common-dir"]).ok()?;
        if !result.success {
            return None;
        }
        let value = PathBuf::from(result.stdout.trim());
        let value = if value.is_absolute() {
            value
        } else {
            self.cwd.join(value)
        };
        std::fs::canonicalize(&value).ok().or(Some(value))
    }

    pub fn worktree_add_new(&self, target: &Path, branch: &str, base_ref: &str) -> Result<()> {
        self.run(&[
            "worktree",
            "add",
            "-b",
            branch,
            &target.to_string_lossy(),
            base_ref,
        ])?;
        Ok(())
    }

    pub fn worktree_add_existing(&self, target: &Path, branch: &str) -> Result<()> {
        self.run(&["worktree", "add", &target.to_string_lossy(), branch])?;
        Ok(())
    }

    pub fn worktree_add_track(&self, target: &Path, branch: &str) -> Result<()> {
        self.run(&[
            "worktree",
            "add",
            "--track",
            "-b",
            branch,
            &target.to_string_lossy(),
            &format!("origin/{branch}"),
        ])?;
        Ok(())
    }

    pub fn worktree_remove(&self, target: &Path, force: bool) -> Result<()> {
        let mut args = vec!["worktree", "remove"];
        if force {
            args.push("--force");
        }
        let target_text = target.to_string_lossy().to_string();
        args.push(&target_text);
        self.run(&args)?;
        Ok(())
    }

    pub fn worktree_prune(&self) -> Result<()> {
        self.run(&["worktree", "prune"])?;
        Ok(())
    }

    pub fn branch_delete(&self, branch: &str, force: bool) -> Result<()> {
        self.run(&["branch", if force { "-D" } else { "-d" }, branch])?;
        Ok(())
    }
}
