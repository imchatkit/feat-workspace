use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::config::{Config, valid_name};
use crate::error::{FeatError, Result};
use crate::feature::{
    FEATURE_VERSION, FeatureMeta, FeatureRef, FeatureRepo, list_features, load_meta, meta_path,
    write_docs, write_meta, write_workspace,
};
use crate::git::Git;

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WorktreeRow {
    pub repo: String,
    pub path: PathBuf,
    pub branch: Option<String>,
    pub head: String,
    pub dirty: usize,
    pub ahead: usize,
    pub behind: usize,
    pub registered: Option<String>,
    pub prunable: bool,
    pub missing: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StaleRepo {
    pub id: String,
    pub repo: String,
    pub path: PathBuf,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ScanReport {
    pub rows: Vec<WorktreeRow>,
    pub stale: Vec<StaleRepo>,
    pub unregistered: usize,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CleanReport {
    pub dry_run: bool,
    pub pruned: Vec<String>,
    pub removed_dirs: Vec<PathBuf>,
}

pub fn scan(config: &Config) -> Result<ScanReport> {
    let mut registry: BTreeMap<PathBuf, String> = BTreeMap::new();
    let features = list_features(config)?;
    let mut stale = Vec::new();
    for feature in &features {
        let Some(meta) = load_meta(&feature.dir)? else {
            continue;
        };
        for entry in &meta.repos {
            registry.insert(normalize(&entry.path), feature.id.clone());
            if !entry.path.exists() {
                stale.push(StaleRepo {
                    id: feature.id.clone(),
                    repo: entry.name.clone(),
                    path: entry.path.clone(),
                });
            }
        }
    }

    let mut rows = Vec::new();
    for repo in &config.repos {
        let git = Git::new(&repo.path);
        if !git.is_repo() {
            continue;
        }
        for worktree in git.worktrees()? {
            let wt_git = Git::new(&worktree.path);
            let is_main = normalize(&worktree.path) == normalize(&repo.path);
            let state = if worktree.path.exists() {
                wt_git.status().unwrap_or_default()
            } else {
                Default::default()
            };
            let registered = if is_main {
                Some("(main)".to_string())
            } else {
                registry.get(&normalize(&worktree.path)).cloned()
            };
            rows.push(WorktreeRow {
                repo: repo.name.clone(),
                path: worktree.path.clone(),
                branch: worktree.branch.clone(),
                head: worktree.head.clone(),
                dirty: state.dirty,
                ahead: state.ahead,
                behind: state.behind,
                registered,
                prunable: worktree.prunable,
                missing: !worktree.path.exists(),
            });
        }
    }
    let unregistered = rows.iter().filter(|row| row.registered.is_none()).count();
    Ok(ScanReport {
        rows,
        stale,
        unregistered,
    })
}

pub fn clean(config: &Config, apply: bool) -> Result<CleanReport> {
    let mut pruned = Vec::new();
    let mut removed_dirs = Vec::new();
    for repo in &config.repos {
        let git = Git::new(&repo.path);
        if !git.is_repo() {
            continue;
        }
        if apply {
            let before = git.worktrees()?.len();
            let _ = git.worktree_prune();
            let after = git.worktrees()?.len();
            if before != after {
                pruned.push(repo.name.clone());
            }
        } else if git.worktrees()?.iter().any(|worktree| worktree.prunable) {
            pruned.push(repo.name.clone());
        }
    }

    if apply && config.features_root.exists() {
        for group_entry in fs::read_dir(&config.features_root)? {
            let group_entry = group_entry?;
            if !group_entry.file_type()?.is_dir() {
                continue;
            }
            for feature_entry in fs::read_dir(group_entry.path())? {
                let feature_entry = feature_entry?;
                if !feature_entry.file_type()?.is_dir() {
                    continue;
                }
                if meta_path(&feature_entry.path()).exists() {
                    continue;
                }
                let mut entries = fs::read_dir(feature_entry.path())?;
                if entries.next().is_none() {
                    if fs::remove_dir(feature_entry.path()).is_ok() {
                        removed_dirs.push(feature_entry.path());
                    }
                }
            }
            let mut entries = fs::read_dir(group_entry.path())?;
            if entries.next().is_none() {
                let _ = fs::remove_dir(group_entry.path());
            }
        }
    }

    Ok(CleanReport {
        dry_run: !apply,
        pruned,
        removed_dirs,
    })
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AdoptMap {
    pub name: String,
    pub path: PathBuf,
}

pub fn adopt(
    config: &Config,
    config_path: &Path,
    dir: &Path,
    group: &str,
    feature: &str,
    map: &[AdoptMap],
) -> Result<FeatureMeta> {
    if !dir.exists() {
        return Err(FeatError::NotFound(format!(
            "目录不存在：{}",
            dir.display()
        )));
    }
    if !valid_name(feature) {
        return Err(FeatError::Validation(format!("功能名不合法：{feature}")));
    }
    if config.group(group).is_none() {
        return Err(FeatError::NotFound(format!("项目组不存在：{group}")));
    }
    if meta_path(dir).exists() {
        return Err(FeatError::Conflict(format!(
            "目录已经登记过：{}",
            dir.display()
        )));
    }

    let candidates = if map.is_empty() {
        detect_worktrees(dir)
    } else {
        map.iter()
            .map(|item| item.path.clone())
            .filter(|path| path.join(".git").exists())
            .collect()
    };
    if candidates.is_empty() {
        return Err(FeatError::NotFound(format!(
            "在 {} 下没有发现 git worktree，请用 --map 指定 repo=path",
            dir.display()
        )));
    }

    let repos_by_common: Vec<(String, PathBuf)> = config
        .repos
        .iter()
        .filter_map(|repo| {
            let common = Git::new(&repo.path).common_dir()?;
            Some((repo.name.clone(), common))
        })
        .collect();

    let mut entries = Vec::new();
    for path in candidates {
        let git = Git::new(&path);
        let repo_name = if let Some(item) = map.iter().find(|item| item.path == path) {
            item.name.clone()
        } else {
            let common = git.common_dir().ok_or_else(|| {
                FeatError::Git(format!("无法识别 worktree 的源仓库：{}", path.display()))
            })?;
            repos_by_common
                .iter()
                .find(|(_, candidate)| candidate == &common)
                .map(|(name, _)| name.clone())
                .ok_or_else(|| {
                    FeatError::NotFound(format!(
                        "worktree 的源仓库未登记：{}（{}）",
                        path.display(),
                        common.display()
                    ))
                })?
        };
        let repo = config
            .repo(&repo_name)
            .ok_or_else(|| FeatError::NotFound(format!("仓库未登记：{repo_name}")))?;
        let branch = git.current_branch()?;
        entries.push(FeatureRepo {
            name: repo_name,
            source: repo.path.clone(),
            path: path.clone(),
            base: repo.base.clone(),
            branch,
        });
    }

    let now = chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true);
    let meta = FeatureMeta {
        version: FEATURE_VERSION,
        group: group.to_string(),
        feature: feature.to_string(),
        branch: entries
            .first()
            .map(|entry| entry.branch.clone())
            .unwrap_or_default(),
        created_at: now.clone(),
        updated_at: now,
        repos: entries,
    };
    write_meta(dir, &meta)?;
    write_workspace(dir, &meta)?;
    write_docs(dir, &meta)?;

    let dir = dir.to_path_buf();
    Config::mutate(config_path, |config| {
        if !config.adopted_dirs.iter().any(|item| item == &dir) {
            config.adopted_dirs.push(dir);
        }
        Ok(())
    })?;
    Ok(meta)
}

fn detect_worktrees(dir: &Path) -> Vec<PathBuf> {
    let mut found = Vec::new();
    if dir.join(".git").exists() {
        found.push(dir.to_path_buf());
    }
    if let Ok(entries) = fs::read_dir(dir) {
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() && path.join(".git").exists() {
                found.push(path);
            }
        }
    }
    found
}

fn normalize(path: &Path) -> PathBuf {
    std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf())
}

pub fn feature_ref_for(config: &Config, id: &str) -> Result<FeatureRef> {
    let summary = crate::feature::resolve_feature(config, id)?;
    Ok(FeatureRef::new(summary.group, summary.feature))
}
