use std::collections::BTreeMap;

use serde::Serialize;

use crate::config::{Config, Repo, default_env_branches};
use crate::error::Result;
use crate::feature::{FeatureStatus, FeatureSummary, load_meta};
use crate::git::{CommitInfo, Git};

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct EnvStatus {
    pub name: String,
    pub branch: String,
    pub exists: bool,
    pub merged: bool,
    pub missing: usize,
    pub common: Option<CommitInfo>,
    pub env_tip: Option<CommitInfo>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RepoMatrix {
    pub name: String,
    pub branch: String,
    pub local_tip: Option<CommitInfo>,
    pub remote_tip: Option<CommitInfo>,
    pub unpushed: usize,
    pub behind_remote: usize,
    pub envs: Vec<EnvStatus>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MatrixReport {
    pub id: String,
    pub group: String,
    pub feature: String,
    pub branch: String,
    pub fetched_at: Option<String>,
    pub warnings: Vec<String>,
    pub repos: Vec<RepoMatrix>,
}

pub fn compute(
    config: &Config,
    feature: &FeatureSummary,
    refresh: bool,
    status: &FeatureStatus,
) -> Result<MatrixReport> {
    let meta = load_meta(&feature.dir)?
        .ok_or_else(|| crate::FeatError::NotFound(format!("功能登记不存在：{}", feature.id)))?;
    let mut warnings = Vec::new();
    if refresh {
        for entry in &meta.repos {
            let git = Git::new(&entry.source);
            if let Err(error) = git.fetch_all() {
                warnings.push(format!("{}：{error}", entry.name));
            }
        }
    }

    let mut repos = Vec::new();
    for entry in &meta.repos {
        let Some(repo) = config.repo(&entry.name) else {
            continue;
        };
        let worktree_git = Git::new(&entry.path);
        let source_git = Git::new(&entry.source);
        let remote_ref = format!("origin/{}", entry.branch);
        let remote_exists = source_git.remote_branch_exists(&entry.branch);
        let local_tip = worktree_git.commit_info("HEAD");
        let remote_tip = if remote_exists {
            source_git.commit_info(&remote_ref)
        } else {
            None
        };
        let unpushed = worktree_git.unpushed_count(&entry.branch);
        let behind_remote = if remote_exists {
            worktree_git.rev_count(&format!("{}..{remote_ref}", entry.branch))
        } else {
            0
        };
        let envs = env_statuses(repo, &source_git, &entry.branch, remote_exists);
        repos.push(RepoMatrix {
            name: entry.name.clone(),
            branch: entry.branch.clone(),
            local_tip,
            remote_tip,
            unpushed,
            behind_remote,
            envs,
        });
    }

    Ok(MatrixReport {
        id: status.id.clone(),
        group: status.group.clone(),
        feature: status.feature.clone(),
        branch: status.branch.clone(),
        fetched_at: if refresh {
            Some(chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true))
        } else {
            None
        },
        warnings,
        repos,
    })
}

fn env_statuses(repo: &Repo, git: &Git, branch: &str, remote_exists: bool) -> Vec<EnvStatus> {
    let defaults = default_env_branches();
    let mapping: BTreeMap<String, String> = defaults
        .into_iter()
        .map(|(key, fallback)| {
            let value = repo.env_branches.get(&key).cloned().unwrap_or(fallback);
            (key, value)
        })
        .collect();

    let mut envs = Vec::new();
    for name in ["dev", "test", "pre", "master"] {
        let env_branch = mapping
            .get(name)
            .cloned()
            .unwrap_or_else(|| name.to_string());
        let env_ref = format!("origin/{env_branch}");
        let exists = git.remote_branch_exists(&env_branch);
        let env_tip = if exists {
            git.commit_info(&env_ref)
        } else {
            None
        };
        if !exists {
            envs.push(EnvStatus {
                name: name.to_string(),
                branch: env_branch,
                exists: false,
                merged: false,
                missing: 0,
                common: None,
                env_tip,
            });
            continue;
        }
        if !remote_exists {
            envs.push(EnvStatus {
                name: name.to_string(),
                branch: env_branch,
                exists: true,
                merged: false,
                missing: 0,
                common: None,
                env_tip,
            });
            continue;
        }
        let remote_ref = format!("origin/{branch}");
        let merged = git.is_ancestor(&remote_ref, &env_ref).unwrap_or(false);
        let missing = if merged {
            0
        } else {
            git.rev_count(&format!("{env_ref}..{remote_ref}"))
        };
        let common = if merged {
            None
        } else {
            git.merge_base(&remote_ref, &env_ref)
                .and_then(|sha| git.commit_info(&sha))
        };
        envs.push(EnvStatus {
            name: name.to_string(),
            branch: env_branch,
            exists: true,
            merged,
            missing,
            common,
            env_tip,
        });
    }
    envs
}
