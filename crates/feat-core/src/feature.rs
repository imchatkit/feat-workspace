use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::config::{Config, Repo, valid_name};
use crate::error::{FeatError, Result};
use crate::git::{CommitInfo, Git};

pub const FEATURE_VERSION: u32 = 1;

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FeatureRef {
    pub group: String,
    pub feature: String,
}

impl FeatureRef {
    pub fn new(group: impl Into<String>, feature: impl Into<String>) -> Self {
        Self {
            group: group.into(),
            feature: feature.into(),
        }
    }

    pub fn id(&self) -> String {
        format!("{}/{}", self.group, self.feature)
    }

    pub fn parse(text: &str) -> Result<Self> {
        let Some((group, feature)) = text.split_once('/') else {
            return Err(FeatError::Validation(format!(
                "功能标识应写成 <项目组>/<功能>：{text}"
            )));
        };
        if group.is_empty() || feature.is_empty() {
            return Err(FeatError::Validation(format!(
                "功能标识应写成 <项目组>/<功能>：{text}"
            )));
        }
        Ok(Self::new(group, feature))
    }

    pub fn dir(&self, config: &Config) -> PathBuf {
        config.features_root.join(&self.group).join(&self.feature)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FeatureRepo {
    pub name: String,
    pub source: PathBuf,
    pub path: PathBuf,
    pub base: String,
    pub branch: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FeatureMeta {
    pub version: u32,
    pub group: String,
    pub feature: String,
    pub branch: String,
    pub created_at: String,
    pub updated_at: String,
    pub repos: Vec<FeatureRepo>,
}

impl FeatureMeta {
    pub fn feature_ref(&self) -> FeatureRef {
        FeatureRef::new(self.group.clone(), self.feature.clone())
    }
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FeatureSummary {
    pub id: String,
    pub group: String,
    pub feature: String,
    pub branch: String,
    pub dir: PathBuf,
    pub repo_count: usize,
    pub created_at: String,
}

#[derive(Debug, Clone)]
pub struct RepoSpec {
    pub name: String,
    pub base: Option<String>,
    pub branch: Option<String>,
}

impl RepoSpec {
    pub fn new(name: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            base: None,
            branch: None,
        }
    }
}

#[derive(Debug, Clone)]
pub struct CreateRequest {
    pub group: String,
    pub feature: String,
    pub branch: Option<String>,
    pub repos: Vec<RepoSpec>,
    pub fetch: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RepoPreflight {
    pub name: String,
    pub source: PathBuf,
    pub target: PathBuf,
    pub base: String,
    pub base_ref: Option<String>,
    pub branch: String,
    pub branch_local: bool,
    pub branch_remote: bool,
    pub occupied: Option<PathBuf>,
    pub target_exists: bool,
    pub target_is_worktree: bool,
    pub action: String,
    pub can_create: bool,
    pub errors: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CreatePlan {
    pub group: String,
    pub feature: String,
    pub branch: String,
    pub dir: PathBuf,
    pub repos: Vec<RepoPreflight>,
    pub can_create: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RepoFailure {
    pub name: String,
    pub message: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CreateResult {
    pub ok: bool,
    pub meta: Option<FeatureMeta>,
    pub dir: PathBuf,
    pub workspace: PathBuf,
    pub added: Vec<String>,
    pub skipped: Vec<String>,
    pub failed: Vec<RepoFailure>,
    pub warnings: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RepoStatus {
    pub name: String,
    pub path: PathBuf,
    pub branch: String,
    pub upstream: Option<String>,
    pub ahead: usize,
    pub behind: usize,
    pub dirty: usize,
    pub last_date: String,
    pub last_short: String,
    pub error: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FeatureStatus {
    pub id: String,
    pub group: String,
    pub feature: String,
    pub branch: String,
    pub dir: PathBuf,
    pub repos: Vec<RepoStatus>,
}

#[derive(Debug, Clone, Default)]
pub struct RemoveOptions {
    pub force: bool,
    pub keep_branch: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RemoveResult {
    pub removed: Vec<String>,
    pub errors: Vec<RepoFailure>,
    pub dir_removed: bool,
}

pub fn meta_path(dir: &Path) -> PathBuf {
    dir.join(".feature.json")
}

pub fn load_meta(dir: &Path) -> Result<Option<FeatureMeta>> {
    let path = meta_path(dir);
    if !path.exists() {
        return Ok(None);
    }
    let text = fs::read_to_string(&path)?;
    let meta: FeatureMeta = serde_json::from_str(&text)?;
    Ok(Some(meta))
}

pub fn write_meta(dir: &Path, meta: &FeatureMeta) -> Result<()> {
    fs::create_dir_all(dir)?;
    let text = serde_json::to_string_pretty(meta)?;
    fs::write(meta_path(dir), text + "\n")?;
    Ok(())
}

pub fn list_features(config: &Config) -> Result<Vec<FeatureSummary>> {
    let mut dirs: BTreeSet<PathBuf> = BTreeSet::new();
    if config.features_root.exists() {
        for group_entry in fs::read_dir(&config.features_root)? {
            let group_entry = group_entry?;
            if !group_entry.file_type()?.is_dir() {
                continue;
            }
            for feature_entry in fs::read_dir(group_entry.path())? {
                let feature_entry = feature_entry?;
                if feature_entry.file_type()?.is_dir() && meta_path(&feature_entry.path()).exists()
                {
                    dirs.insert(feature_entry.path());
                }
            }
        }
    }
    for dir in &config.adopted_dirs {
        if meta_path(dir).exists() {
            dirs.insert(dir.clone());
        }
    }

    let mut features = Vec::new();
    for dir in dirs {
        let Some(meta) = load_meta(&dir)? else {
            continue;
        };
        features.push(FeatureSummary {
            id: meta.feature_ref().id(),
            group: meta.group.clone(),
            feature: meta.feature.clone(),
            branch: meta.branch.clone(),
            dir,
            repo_count: meta.repos.len(),
            created_at: meta.created_at.clone(),
        });
    }
    features.sort_by(|left, right| left.id.cmp(&right.id));
    Ok(features)
}

pub fn resolve_feature(config: &Config, text: &str) -> Result<FeatureSummary> {
    let features = list_features(config)?;
    if text.contains('/') {
        let reference = FeatureRef::parse(text)?;
        if let Some(feature) = features.into_iter().find(|feature| {
            feature.group == reference.group && feature.feature == reference.feature
        }) {
            return Ok(feature);
        }
        let dir = reference.dir(config);
        if meta_path(&dir).exists() {
            let meta = load_meta(&dir)?.ok_or_else(|| {
                FeatError::NotFound(format!("功能工作区不存在：{}", reference.id()))
            })?;
            return Ok(FeatureSummary {
                id: reference.id(),
                group: meta.group.clone(),
                feature: meta.feature.clone(),
                branch: meta.branch.clone(),
                dir,
                repo_count: meta.repos.len(),
                created_at: meta.created_at.clone(),
            });
        }
        return Err(FeatError::NotFound(format!(
            "功能工作区不存在：{}",
            reference.id()
        )));
    }

    let matches: Vec<_> = features
        .into_iter()
        .filter(|feature| feature.feature == text)
        .collect();
    match matches.len() {
        0 => Err(FeatError::NotFound(format!("功能工作区不存在：{text}"))),
        1 => Ok(matches.into_iter().next().unwrap()),
        _ => Err(FeatError::Conflict(format!(
            "功能名 {text} 在多个项目组中存在，请写成 <项目组>/<功能>：{}",
            matches
                .iter()
                .map(|feature| feature.id.clone())
                .collect::<Vec<_>>()
                .join("、")
        ))),
    }
}

pub fn feature_branch(config: &Config, feature: &str) -> String {
    config.branch_template.replace("{name}", feature)
}

pub fn default_repo_specs(config: &Config, group_id: &str) -> Result<Vec<RepoSpec>> {
    let repos = config.group_repos(group_id)?;
    if repos.is_empty() {
        return Err(FeatError::Validation(format!(
            "项目组 {group_id} 还没有仓库，请先添加仓库"
        )));
    }
    Ok(repos
        .into_iter()
        .map(|repo| RepoSpec::new(repo.name.clone()))
        .collect())
}

pub fn preflight(config: &Config, request: &CreateRequest) -> Result<CreatePlan> {
    if !valid_name(&request.feature) {
        return Err(FeatError::Validation(format!(
            "功能名只允许字母、数字、点、下划线、短横线：{}",
            request.feature
        )));
    }
    let group = config
        .group(&request.group)
        .ok_or_else(|| FeatError::NotFound(format!("项目组不存在：{}", request.group)))?;
    if request.repos.is_empty() {
        return Err(FeatError::Validation("请至少选择一个仓库".to_string()));
    }
    let reference = FeatureRef::new(request.group.clone(), request.feature.clone());
    let dir = reference.dir(config);
    let branch = request
        .branch
        .clone()
        .filter(|value| !value.trim().is_empty())
        .unwrap_or_else(|| feature_branch(config, &request.feature));
    if branch.trim().is_empty() {
        return Err(FeatError::Validation("分支名不能为空".to_string()));
    }

    let existing = load_meta(&dir)?;
    if let Some(meta) = &existing {
        if meta.group != request.group {
            return Err(FeatError::Conflict(format!(
                "目标目录已被项目组 {} 的功能占用：{}",
                meta.group,
                dir.display()
            )));
        }
    }

    let mut preflights = Vec::new();
    for spec in &request.repos {
        let Some(repo) = config.repo(&spec.name) else {
            preflights.push(RepoPreflight {
                name: spec.name.clone(),
                source: PathBuf::new(),
                target: dir.join(&spec.name),
                base: String::new(),
                base_ref: None,
                branch: branch.clone(),
                branch_local: false,
                branch_remote: false,
                occupied: None,
                target_exists: false,
                target_is_worktree: false,
                action: "block".to_string(),
                can_create: false,
                errors: vec![format!("仓库未登记：{}", spec.name)],
            });
            continue;
        };
        preflights.push(preflight_repo(repo, spec, &dir, &branch, existing.as_ref()));
    }

    let can_create = preflights.iter().all(|item| item.can_create);
    let _ = group;
    Ok(CreatePlan {
        group: request.group.clone(),
        feature: request.feature.clone(),
        branch,
        dir,
        repos: preflights,
        can_create,
    })
}

fn preflight_repo(
    repo: &Repo,
    spec: &RepoSpec,
    feature_dir: &Path,
    default_branch: &str,
    existing: Option<&FeatureMeta>,
) -> RepoPreflight {
    let mut errors = Vec::new();
    let source = repo.path.clone();
    let target = feature_dir.join(&repo.name);
    let base = spec
        .base
        .clone()
        .filter(|value| !value.trim().is_empty())
        .unwrap_or_else(|| repo.base.clone());
    let branch = spec
        .branch
        .clone()
        .filter(|value| !value.trim().is_empty())
        .unwrap_or_else(|| default_branch.to_string());
    let git = Git::new(&source);
    let source_exists = source.exists();
    let is_repo = source_exists && git.is_repo();
    if !source_exists {
        errors.push(format!("源仓库目录不存在：{}", source.display()));
    } else if !is_repo {
        errors.push(format!("不是 git 仓库：{}", source.display()));
    }

    let base_ref = if is_repo {
        let remote = format!("origin/{base}");
        if git.remote_branch_exists(&base) {
            Some(remote)
        } else if git.local_branch_exists(&base) {
            Some(base.clone())
        } else {
            errors.push(format!("基线分支不存在：{base}"));
            None
        }
    } else {
        None
    };

    let target_exists = target.exists();
    let target_is_worktree = target.join(".git").exists();
    if target_exists && !target_is_worktree {
        errors.push(format!(
            "目标目录已存在且不是 worktree：{}",
            target.display()
        ));
    }

    let branch_local = is_repo && git.local_branch_exists(&branch);
    let branch_remote = is_repo && git.remote_branch_exists(&branch);
    let occupied = if is_repo {
        git.worktree_for_branch(&branch)
            .ok()
            .flatten()
            .filter(|path| path != &target)
    } else {
        None
    };
    if let Some(path) = &occupied {
        errors.push(format!(
            "分支 {branch} 已被其他 worktree 占用：{}",
            path.display()
        ));
    }

    if let Some(meta) = existing {
        if let Some(entry) = meta.repos.iter().find(|entry| entry.name == repo.name) {
            if entry.branch != branch {
                errors.push(format!(
                    "该功能已把 {} 登记为分支 {}，不能改成 {branch}",
                    repo.name, entry.branch
                ));
            }
        }
    }

    let action = if target_exists && target_is_worktree {
        "skip"
    } else if !errors.is_empty() {
        "block"
    } else if branch_local {
        "reuse"
    } else if branch_remote {
        "track"
    } else {
        "create"
    };
    let can_create = action != "block";

    RepoPreflight {
        name: repo.name.clone(),
        source,
        target,
        base,
        base_ref,
        branch,
        branch_local,
        branch_remote,
        occupied,
        target_exists,
        target_is_worktree,
        action: action.to_string(),
        can_create,
        errors,
    }
}

pub fn create(config: &Config, request: &CreateRequest) -> Result<CreateResult> {
    let plan = preflight(config, request)?;
    if !plan.can_create {
        let messages: Vec<String> = plan
            .repos
            .iter()
            .flat_map(|repo| {
                repo.errors
                    .iter()
                    .map(move |error| format!("{}：{error}", repo.name))
            })
            .collect();
        return Err(FeatError::Conflict(messages.join("；")));
    }

    fs::create_dir_all(&plan.dir)?;
    let mut working = load_meta(&plan.dir)?.unwrap_or_else(|| FeatureMeta {
        version: FEATURE_VERSION,
        group: plan.group.clone(),
        feature: plan.feature.clone(),
        branch: plan.branch.clone(),
        created_at: now(),
        updated_at: now(),
        repos: Vec::new(),
    });
    if working.repos.is_empty() {
        working.branch = plan.branch.clone();
    }

    let mut added = Vec::new();
    let mut skipped = Vec::new();
    let mut failed = Vec::new();
    let mut warnings = Vec::new();

    for repo_plan in &plan.repos {
        let git = Git::new(&repo_plan.source);

        if repo_plan.action == "skip" {
            skipped.push(repo_plan.name.clone());
            if !working
                .repos
                .iter()
                .any(|entry| entry.name == repo_plan.name)
            {
                working.repos.push(FeatureRepo {
                    name: repo_plan.name.clone(),
                    source: repo_plan.source.clone(),
                    path: repo_plan.target.clone(),
                    base: repo_plan.base.clone(),
                    branch: repo_plan.branch.clone(),
                });
            }
            continue;
        }

        if request.fetch {
            if let Err(error) = git.fetch(&repo_plan.base) {
                warnings.push(format!("{}：{error}", repo_plan.name));
            }
        }
        let _ = git.worktree_prune();

        let result = match repo_plan.action.as_str() {
            "reuse" => git.worktree_add_existing(&repo_plan.target, &repo_plan.branch),
            "track" => git.worktree_add_track(&repo_plan.target, &repo_plan.branch),
            _ => {
                let base_ref = repo_plan
                    .base_ref
                    .clone()
                    .unwrap_or_else(|| repo_plan.base.clone());
                git.worktree_add_new(&repo_plan.target, &repo_plan.branch, &base_ref)
            }
        };
        match result {
            Ok(()) => {
                added.push(repo_plan.name.clone());
                working.repos.retain(|entry| entry.name != repo_plan.name);
                working.repos.push(FeatureRepo {
                    name: repo_plan.name.clone(),
                    source: repo_plan.source.clone(),
                    path: repo_plan.target.clone(),
                    base: repo_plan.base.clone(),
                    branch: repo_plan.branch.clone(),
                });
            }
            Err(error) => failed.push(RepoFailure {
                name: repo_plan.name.clone(),
                message: error.to_string(),
            }),
        }
    }

    if working.repos.is_empty() {
        return Err(FeatError::Conflict("没有任何仓库创建成功".to_string()));
    }

    working.updated_at = now();
    write_meta(&plan.dir, &working)?;
    write_workspace(&plan.dir, &working)?;
    write_docs(&plan.dir, &working)?;

    let workspace = workspace_path(&plan.dir, &working.feature);
    Ok(CreateResult {
        ok: failed.is_empty(),
        meta: Some(working),
        dir: plan.dir,
        workspace,
        added,
        skipped,
        failed,
        warnings,
    })
}

pub fn status(_config: &Config, feature: &FeatureSummary) -> Result<FeatureStatus> {
    let meta = load_meta(&feature.dir)?
        .ok_or_else(|| FeatError::NotFound(format!("功能登记不存在：{}", feature.id)))?;
    let mut repos = Vec::new();
    for entry in &meta.repos {
        let git = Git::new(&entry.path);
        if !entry.path.exists() || !git.is_repo() {
            repos.push(RepoStatus {
                name: entry.name.clone(),
                path: entry.path.clone(),
                branch: entry.branch.clone(),
                upstream: None,
                ahead: 0,
                behind: 0,
                dirty: 0,
                last_date: String::new(),
                last_short: String::new(),
                error: Some("目录不存在或不是 worktree".to_string()),
            });
            continue;
        }
        let state = git.status().unwrap_or_default();
        let commit: Option<CommitInfo> = git.commit_info("HEAD");
        repos.push(RepoStatus {
            name: entry.name.clone(),
            path: entry.path.clone(),
            branch: state.branch,
            upstream: state.upstream,
            ahead: state.ahead,
            behind: state.behind,
            dirty: state.dirty,
            last_date: commit
                .as_ref()
                .map(|item| item.date.clone())
                .unwrap_or_default(),
            last_short: commit
                .as_ref()
                .map(|item| item.short.clone())
                .unwrap_or_default(),
            error: None,
        });
    }
    Ok(FeatureStatus {
        id: feature.id.clone(),
        group: meta.group,
        feature: meta.feature,
        branch: meta.branch,
        dir: feature.dir.clone(),
        repos,
    })
}

pub fn remove(
    config: &Config,
    feature: &FeatureSummary,
    options: &RemoveOptions,
) -> Result<RemoveResult> {
    let meta = load_meta(&feature.dir)?
        .ok_or_else(|| FeatError::NotFound(format!("功能登记不存在：{}", feature.id)))?;

    let mut dirty = Vec::new();
    for entry in &meta.repos {
        let git = Git::new(&entry.path);
        if entry.path.exists() && git.is_repo() {
            if let Ok(state) = git.status() {
                if state.dirty > 0 {
                    dirty.push(format!("{}（{} 个未提交）", entry.name, state.dirty));
                }
            }
        }
    }
    if !dirty.is_empty() && !options.force {
        return Err(FeatError::Conflict(format!(
            "以下仓库有未提交改动：{}。确认丢弃时加 --force",
            dirty.join("、")
        )));
    }

    let mut removed = Vec::new();
    let mut errors = Vec::new();
    for entry in &meta.repos {
        let git = Git::new(&entry.source);
        if entry.path.exists() {
            if let Err(error) = git.worktree_remove(&entry.path, options.force) {
                errors.push(RepoFailure {
                    name: entry.name.clone(),
                    message: error.to_string(),
                });
                continue;
            }
        }
        let _ = git.worktree_prune();
        if !options.keep_branch && git.local_branch_exists(&entry.branch) {
            if let Err(error) = git.branch_delete(&entry.branch, options.force) {
                errors.push(RepoFailure {
                    name: entry.name.clone(),
                    message: error.to_string(),
                });
                continue;
            }
        }
        removed.push(entry.name.clone());
    }

    let mut dir_removed = false;
    if errors.is_empty() {
        let _ = fs::remove_file(meta_path(&feature.dir));
        let _ = fs::remove_file(feature.dir.join("README.md"));
        let _ = fs::remove_file(feature.dir.join("AGENTS.md"));
        let _ = fs::remove_file(workspace_path(&feature.dir, &meta.feature));
        if is_under(&feature.dir, &config.features_root) {
            if let Ok(mut entries) = fs::read_dir(&feature.dir) {
                if entries.next().is_none() {
                    dir_removed = fs::remove_dir(&feature.dir).is_ok();
                    if let Some(parent) = feature.dir.parent() {
                        if parent != config.features_root {
                            let _ = fs::remove_dir(parent);
                        }
                    }
                }
            }
        }
    }

    Ok(RemoveResult {
        removed,
        errors,
        dir_removed,
    })
}

pub fn workspace_path(dir: &Path, feature: &str) -> PathBuf {
    dir.join(format!("{feature}.code-workspace"))
}

#[derive(Serialize)]
struct WorkspaceFile {
    folders: Vec<WorkspaceFolder>,
    settings: serde_json::Value,
}

#[derive(Serialize)]
struct WorkspaceFolder {
    path: String,
}

pub fn write_workspace(dir: &Path, meta: &FeatureMeta) -> Result<PathBuf> {
    let folders = meta
        .repos
        .iter()
        .filter_map(|entry| {
            entry.path.file_name().map(|name| WorkspaceFolder {
                path: name.to_string_lossy().into_owned(),
            })
        })
        .collect();
    let workspace = WorkspaceFile {
        folders,
        settings: serde_json::json!({}),
    };
    let path = workspace_path(dir, &meta.feature);
    fs::write(&path, serde_json::to_string_pretty(&workspace)? + "\n")?;
    Ok(path)
}

pub fn write_docs(dir: &Path, meta: &FeatureMeta) -> Result<()> {
    let id = meta.feature_ref().id();
    let mut table = String::from("| 仓库 | 分支 | 基线 | 路径 |\n| --- | --- | --- | --- |\n");
    for entry in &meta.repos {
        table.push_str(&format!(
            "| {} | `{}` | `{}` | `{}` |\n",
            entry.name,
            entry.branch,
            entry.base,
            entry.path.display()
        ));
    }

    let readme_head = format!(
        "# 功能工作区：{id}\n\n> 本目录是「{id}」的专属工作区。每个子目录都是一个独立仓库的 worktree，\n> 属于同一个功能，默认使用统一分支。修改代码请进入对应子目录单独提交。\n\n<!-- feat:begin -->\n<!-- feat:end -->\n\n## 常用命令\n\n```powershell\nfeat status {id}\nfeat matrix {id}\nfeat list\nfeat remove {id}\n```\n"
    );
    write_doc(&dir.join("README.md"), &readme_head, &table)?;

    let agents_head = format!(
        "# 功能工作区约束\n\n<!-- feat:begin -->\n<!-- feat:end -->\n\n## 工作规则\n\n- 本目录属于功能 `{id}`，各仓库分支应保持一致。\n- 动手前先运行 `feat status {id}` 确认分支和未提交文件。\n- 不要在功能根目录执行 git 命令；进入具体仓库子目录再操作。\n- 只提交本次功能相关改动，不要顺手格式化或改动无关代码。\n"
    );
    let block = format!(
        "功能：`{id}`　统一分支：`{}`　创建：{}\n\n{}",
        meta.branch, meta.created_at, table
    );
    write_doc(&dir.join("AGENTS.md"), &agents_head, &block)?;
    Ok(())
}

fn write_doc(path: &Path, header: &str, block: &str) -> Result<()> {
    let begin = "<!-- feat:begin -->";
    let end = "<!-- feat:end -->";
    if path.exists() {
        let text = fs::read_to_string(path)?;
        if let (Some(start), Some(stop)) = (text.find(begin), text.find(end)) {
            let stop = stop + end.len();
            let updated = format!(
                "{}{}\n{}\n{}{}",
                &text[..start],
                begin,
                block.trim_end(),
                end,
                &text[stop..]
            );
            fs::write(path, updated)?;
            return Ok(());
        }
    }
    let content = if header.contains(begin) {
        header.replacen(
            &format!("{begin}\n{end}"),
            &format!("{begin}\n{}\n{end}", block.trim_end()),
            1,
        )
    } else {
        format!("{header}\n{begin}\n{}\n{end}\n", block.trim_end())
    };
    fs::write(path, content)?;
    Ok(())
}

fn is_under(path: &Path, root: &Path) -> bool {
    let path = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    let root = std::fs::canonicalize(root).unwrap_or_else(|_| root.to_path_buf());
    path.starts_with(root)
}

fn now() -> String {
    chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true)
}
