use std::collections::BTreeMap;
use std::io::Write;
use std::path::{Path, PathBuf};

use clap::{Parser, Subcommand};
use feat_core::config::{
    Config, Group, Repo, default_config_path, default_env_branches, expand_path, valid_group_id,
    valid_name,
};
use feat_core::error::{FeatError, Result};
use feat_core::feature::{
    CreateRequest, FeatureSummary, RepoSpec, list_features, load_meta, meta_path, preflight,
    resolve_feature, status as feature_status, write_workspace,
};
use feat_core::git::Git;
use feat_core::matrix;
use feat_core::scan::{self, AdoptMap};

use crate::platform;

#[derive(Parser, Debug)]
#[command(
    name = "feat",
    version,
    about = "多仓库功能工作区管理器：git worktree + 原生 GUI + CLI"
)]
pub struct Cli {
    /// 配置文件路径，默认 $FEAT_CONFIG 或系统配置目录
    #[arg(long, global = true)]
    pub config: Option<PathBuf>,

    /// 输出机器可读 JSON
    #[arg(long, global = true)]
    pub json: bool,

    #[command(subcommand)]
    pub command: Command,
}

#[derive(Subcommand, Debug)]
pub enum Command {
    /// 打开原生 GUI
    Gui,
    /// 项目组管理
    Group {
        #[command(subcommand)]
        command: GroupCommand,
    },
    /// 仓库管理
    Repo {
        #[command(subcommand)]
        command: RepoCommand,
    },
    /// 列出某个仓库可用的分支
    Branches {
        repo: String,
        #[arg(long)]
        remote: bool,
    },
    /// 新建功能工作区
    New {
        feature: String,
        #[arg(long)]
        group: String,
        /// 逗号分隔的仓库名；缺省使用项目组仓库
        #[arg(long)]
        repos: Option<String>,
        /// 统一分支名；缺省使用 branchTemplate
        #[arg(long)]
        branch: Option<String>,
        /// 逐仓库基线：a=dev;b=origin/test
        #[arg(long)]
        base_map: Option<String>,
        /// 逐仓库分支：a=hewei/x;b=hewei/y
        #[arg(long)]
        branch_map: Option<String>,
        #[arg(long)]
        no_fetch: bool,
        #[arg(long)]
        open_code: bool,
    },
    /// 查看功能状态
    Status {
        feature: Option<String>,
        #[arg(long)]
        watch: bool,
    },
    /// 查看推送/合并矩阵
    Matrix {
        feature: Option<String>,
        #[arg(long)]
        refresh: bool,
    },
    /// 列出所有功能
    List {
        #[arg(long)]
        group: Option<String>,
    },
    /// 打开功能目录
    Open {
        feature: String,
        #[arg(long)]
        code: bool,
        #[arg(long)]
        folder: bool,
        #[arg(long)]
        terminal: bool,
    },
    /// 删除功能工作区
    Remove {
        feature: String,
        #[arg(long)]
        force: bool,
        #[arg(long)]
        keep_branch: bool,
    },
    /// 扫描历史 worktree
    Scan,
    /// 清理失效 worktree 登记和空目录
    Clean {
        #[arg(long)]
        apply: bool,
    },
    /// 接管旧 worktree 目录
    Adopt {
        dir: PathBuf,
        #[arg(long)]
        group: String,
        #[arg(long)]
        feature: String,
        /// 显式映射：repo=path，可重复
        #[arg(long = "map")]
        map: Vec<String>,
    },
    /// 输出 shell 提示符片段
    Prompt,
    /// 检查配置、仓库和基线
    Doctor,
}

#[derive(Subcommand, Debug)]
pub enum GroupCommand {
    List,
    Add {
        id: String,
        #[arg(long)]
        name: Option<String>,
        #[arg(long)]
        repos: Option<String>,
    },
    Update {
        id: String,
        #[arg(long)]
        name: Option<String>,
        #[arg(long)]
        repos: Option<String>,
    },
    Remove {
        id: String,
    },
}

#[derive(Subcommand, Debug)]
pub enum RepoCommand {
    List,
    Add {
        name: String,
        #[arg(long)]
        path: PathBuf,
        #[arg(long)]
        base: Option<String>,
        #[arg(long)]
        groups: Option<String>,
        #[arg(long)]
        env: Option<String>,
        #[arg(long)]
        default: bool,
    },
    Update {
        name: String,
        #[arg(long)]
        path: Option<PathBuf>,
        #[arg(long)]
        base: Option<String>,
        #[arg(long)]
        groups: Option<String>,
        #[arg(long)]
        env: Option<String>,
        #[arg(long)]
        default: Option<bool>,
    },
    Remove {
        name: String,
    },
}

impl Cli {
    pub fn run(self) -> Result<()> {
        let config_path = self.config.clone().unwrap_or_else(default_config_path);
        let mut config = Config::load(&config_path)?;
        config.validate()?;

        match self.command {
            Command::Gui => launch_gui(&config_path),
            Command::Group { command } => run_group(&config_path, command, self.json),
            Command::Repo { command } => run_repo(&config_path, &mut config, command, self.json),
            Command::Branches { repo, remote } => run_branches(&config, &repo, remote, self.json),
            Command::New {
                feature,
                group,
                repos,
                branch,
                base_map,
                branch_map,
                no_fetch,
                open_code,
            } => run_new(
                &config,
                &feature,
                &group,
                repos.as_deref(),
                branch,
                base_map.as_deref(),
                branch_map.as_deref(),
                !no_fetch,
                open_code,
                self.json,
            ),
            Command::Status { feature, watch } => {
                run_status(&config, feature.as_deref(), watch, self.json)
            }
            Command::Matrix { feature, refresh } => {
                run_matrix(&config, feature.as_deref(), refresh, self.json)
            }
            Command::List { group } => run_list(&config, group.as_deref(), self.json),
            Command::Open {
                feature,
                code,
                folder,
                terminal,
            } => run_open(&config, &feature, code, folder, terminal, self.json),
            Command::Remove {
                feature,
                force,
                keep_branch,
            } => run_remove(&config, &feature, force, keep_branch, self.json),
            Command::Scan => run_scan(&config, self.json),
            Command::Clean { apply } => run_clean(&config, apply, self.json),
            Command::Adopt {
                dir,
                group,
                feature,
                map,
            } => run_adopt(
                &config,
                &config_path,
                &dir,
                &group,
                &feature,
                &map,
                self.json,
            ),
            Command::Prompt => run_prompt(&config),
            Command::Doctor => run_doctor(&config, &config_path, self.json),
        }
    }
}

fn run_group(path: &Path, command: GroupCommand, json: bool) -> Result<()> {
    match command {
        GroupCommand::List => {
            let config = Config::load(path)?;
            if json {
                return print_json(&config.groups);
            }
            for group in &config.groups {
                println!(
                    "{:<16} {:<20} {} repos",
                    group.id,
                    group.name,
                    group.repos.len()
                );
            }
            Ok(())
        }
        GroupCommand::Add { id, name, repos } => {
            if !valid_group_id(&id) {
                return Err(FeatError::Validation(format!("项目组 id 不合法：{id}")));
            }
            let repo_names = parse_list(repos.as_deref());
            Config::mutate(path, |config| {
                if config.group(&id).is_some() {
                    return Err(FeatError::Conflict(format!("项目组已存在：{id}")));
                }
                ensure_repos_exist(config, &repo_names)?;
                config.groups.push(Group {
                    id: id.clone(),
                    name: name.unwrap_or_else(|| id.clone()),
                    repos: repo_names.clone(),
                });
                Ok(())
            })?;
            println!("已添加项目组：{id}");
            Ok(())
        }
        GroupCommand::Update { id, name, repos } => {
            let repo_names = repos.as_deref().map(|value| parse_list(Some(value)));
            Config::mutate(path, |config| {
                if let Some(names) = &repo_names {
                    ensure_repos_exist(config, names)?;
                }
                let group = config
                    .group_mut(&id)
                    .ok_or_else(|| FeatError::NotFound(format!("项目组不存在：{id}")))?;
                if let Some(name) = name.clone() {
                    group.name = name;
                }
                if let Some(names) = repo_names.clone() {
                    group.repos = names;
                }
                Ok(())
            })?;
            println!("已更新项目组：{id}");
            Ok(())
        }
        GroupCommand::Remove { id } => {
            let config = Config::load(path)?;
            let features = list_features(&config)?;
            if let Some(feature) = features.iter().find(|feature| feature.group == id) {
                return Err(FeatError::Conflict(format!(
                    "项目组 {id} 还有功能工作区：{}",
                    feature.id
                )));
            }
            Config::mutate(path, |config| {
                let before = config.groups.len();
                config.groups.retain(|group| group.id != id);
                if config.groups.len() == before {
                    return Err(FeatError::NotFound(format!("项目组不存在：{id}")));
                }
                Ok(())
            })?;
            println!("已删除项目组：{id}");
            Ok(())
        }
    }
}

fn run_repo(path: &Path, config: &mut Config, command: RepoCommand, json: bool) -> Result<()> {
    match command {
        RepoCommand::List => {
            if json {
                return print_json(&config.repos);
            }
            for repo in &config.repos {
                println!(
                    "{:<24} {:<34} base={:<8} default={}",
                    repo.name,
                    repo.path.display(),
                    repo.base,
                    repo.is_default
                );
            }
            Ok(())
        }
        RepoCommand::Add {
            name,
            path: repo_path,
            base,
            groups,
            env,
            default,
        } => {
            if !valid_name(&name) {
                return Err(FeatError::Validation(format!("仓库名不合法：{name}")));
            }
            let repo_path = expand_path(&repo_path);
            let git = Git::new(&repo_path);
            if !repo_path.exists() || !git.is_repo() {
                return Err(FeatError::Validation(format!(
                    "不是有效的 git 仓库：{}",
                    repo_path.display()
                )));
            }
            let base = base.unwrap_or_else(|| "dev".to_string());
            let env_map = parse_map(env.as_deref()).unwrap_or_else(default_env_branches);
            let wanted_groups = groups
                .as_deref()
                .map(|value| parse_list(Some(value)))
                .unwrap_or_default();
            Config::mutate(path, |config| {
                if config.repo(&name).is_some() {
                    return Err(FeatError::Conflict(format!("仓库已存在：{name}")));
                }
                config.repos.push(Repo {
                    name: name.clone(),
                    path: repo_path.clone(),
                    base: base.clone(),
                    env_branches: env_map.clone(),
                    is_default: default,
                });
                let groups_to_add = if wanted_groups.is_empty() {
                    config
                        .groups
                        .first()
                        .map(|group| vec![group.id.clone()])
                        .unwrap_or_default()
                } else {
                    wanted_groups.clone()
                };
                for group_id in groups_to_add {
                    let group = config
                        .group_mut(&group_id)
                        .ok_or_else(|| FeatError::NotFound(format!("项目组不存在：{group_id}")))?;
                    if !group.repos.contains(&name) {
                        group.repos.push(name.clone());
                    }
                }
                Ok(())
            })?;
            println!("已添加仓库：{name}");
            Ok(())
        }
        RepoCommand::Update {
            name,
            path: repo_path,
            base,
            groups,
            env,
            default,
        } => {
            Config::mutate(path, |config| {
                let repo = config
                    .repo_mut(&name)
                    .ok_or_else(|| FeatError::NotFound(format!("仓库不存在：{name}")))?;
                if let Some(value) = &repo_path {
                    repo.path = expand_path(value);
                }
                if let Some(value) = &base {
                    repo.base = value.clone();
                }
                if let Some(value) = &env {
                    repo.env_branches = parse_map(Some(value.as_str())).unwrap_or_default();
                }
                if let Some(value) = default {
                    repo.is_default = value;
                }
                if let Some(value) = &groups {
                    let wanted = parse_list(Some(value.as_str()));
                    for group in &mut config.groups {
                        group.repos.retain(|item| item != &name);
                    }
                    for group_id in wanted {
                        let group = config.group_mut(&group_id).ok_or_else(|| {
                            FeatError::NotFound(format!("项目组不存在：{group_id}"))
                        })?;
                        group.repos.push(name.clone());
                    }
                }
                Ok(())
            })?;
            println!("已更新仓库：{name}");
            Ok(())
        }
        RepoCommand::Remove { name } => {
            let features = list_features(config)?;
            for feature in &features {
                if let Some(meta) = load_meta(&feature.dir)? {
                    if meta.repos.iter().any(|repo| repo.name == name) {
                        return Err(FeatError::Conflict(format!(
                            "仓库 {name} 仍被功能 {} 使用",
                            feature.id
                        )));
                    }
                }
            }
            Config::mutate(path, |config| {
                for group in &mut config.groups {
                    group.repos.retain(|repo| repo != &name);
                }
                let before = config.repos.len();
                config.repos.retain(|repo| repo.name != name);
                if config.repos.len() == before {
                    return Err(FeatError::NotFound(format!("仓库不存在：{name}")));
                }
                Ok(())
            })?;
            println!("已删除仓库：{name}");
            Ok(())
        }
    }
}

fn run_branches(config: &Config, repo: &str, remote: bool, json: bool) -> Result<()> {
    let repo = config
        .repo(repo)
        .ok_or_else(|| FeatError::NotFound(format!("仓库不存在：{repo}")))?;
    let git = Git::new(&repo.path);
    let branches: Vec<_> = git
        .branch_list()?
        .into_iter()
        .filter(|branch| remote || !branch.remote)
        .collect();
    if json {
        return print_json(&branches);
    }
    for branch in branches {
        println!("{:<40} {:<10} {}", branch.name, branch.sha, branch.date);
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn run_new(
    config: &Config,
    feature: &str,
    group: &str,
    repos: Option<&str>,
    branch: Option<String>,
    base_map: Option<&str>,
    branch_map: Option<&str>,
    fetch: bool,
    open_code: bool,
    json: bool,
) -> Result<()> {
    let repo_names = repos
        .map(|value| parse_list(Some(value)))
        .unwrap_or_else(|| {
            config
                .group_repos(group)
                .map(|repos| repos.into_iter().map(|repo| repo.name.clone()).collect())
                .unwrap_or_default()
        });
    if repo_names.is_empty() {
        return Err(FeatError::Validation(format!(
            "项目组 {group} 没有仓库，请先执行 feat repo add"
        )));
    }
    let bases = parse_map(base_map).unwrap_or_default();
    let branches = parse_map(branch_map).unwrap_or_default();
    let specs = repo_names
        .into_iter()
        .map(|name| RepoSpec {
            base: bases.get(&name).cloned(),
            branch: branches.get(&name).cloned(),
            name,
        })
        .collect();
    let request = CreateRequest {
        group: group.to_string(),
        feature: feature.to_string(),
        branch,
        repos: specs,
        fetch,
    };
    let plan = preflight(config, &request)?;
    if !plan.can_create {
        if json {
            return print_json(&plan);
        }
        for repo in &plan.repos {
            println!(
                "{:<24} {:<10} {}",
                repo.name,
                repo.action,
                repo.errors.join("；")
            );
        }
        return Err(FeatError::Conflict("预检未通过".to_string()));
    }
    let result = feat_core::feature::create(config, &request)?;
    if open_code && result.ok {
        let _ = platform::open_workspace(&result.workspace);
    }
    if json {
        return print_json(&result);
    }
    if let Some(meta) = &result.meta {
        println!("功能工作区：{}", result.dir.display());
        println!("统一分支：{}", meta.branch);
        println!("VS Code：{}", result.workspace.display());
    }
    for name in &result.added {
        println!("  已创建：{name}");
    }
    for name in &result.skipped {
        println!("  已存在：{name}");
    }
    for failure in &result.failed {
        eprintln!("  {}：{}", failure.name, failure.message);
    }
    for warning in &result.warnings {
        eprintln!("  警告：{warning}");
    }
    if result.ok {
        Ok(())
    } else {
        Err(FeatError::Git("部分仓库创建失败".to_string()))
    }
}

fn run_status(config: &Config, feature: Option<&str>, watch: bool, json: bool) -> Result<()> {
    if watch {
        loop {
            print!("\x1b[2J\x1b[H");
            let _ = std::io::stdout().flush();
            let status = feature_status(config, &resolve_current(config, feature)?)?;
            print_status(&status);
            std::thread::sleep(std::time::Duration::from_secs(5));
        }
    }
    let status = feature_status(config, &resolve_current(config, feature)?)?;
    if json {
        return print_json(&status);
    }
    print_status(&status);
    Ok(())
}

fn print_status(status: &feat_core::feature::FeatureStatus) {
    println!(
        "\n{}  branch={}  {}",
        status.id,
        status.branch,
        status.dir.display()
    );
    println!(
        "{:<24} {:<32} {:>8} {:>7} {:<12}",
        "REPO", "BRANCH", "AHEAD/BEHIND", "DIRTY", "LAST"
    );
    for repo in &status.repos {
        if let Some(error) = &repo.error {
            println!("{:<24} ERROR {}", repo.name, error);
            continue;
        }
        println!(
            "{:<24} {:<32} {:>4}/{:<3} {:>7} {:<12}",
            repo.name, repo.branch, repo.ahead, repo.behind, repo.dirty, repo.last_date
        );
    }
    println!();
}

fn run_matrix(config: &Config, feature: Option<&str>, refresh: bool, json: bool) -> Result<()> {
    let summary = resolve_current(config, feature)?;
    let status = feature_status(config, &summary)?;
    let report = matrix::compute(config, &summary, refresh, &status)?;
    if json {
        return print_json(&report);
    }
    println!("\n{}  branch={}", report.id, report.branch);
    if let Some(fetched) = &report.fetched_at {
        println!("fetched: {fetched}");
    }
    for warning in &report.warnings {
        eprintln!("警告：{warning}");
    }
    println!(
        "{:<24} {:>8} {:<10} {:<10} {:<10} {:<10}",
        "REPO", "UNPUSHED", "dev", "test", "pre", "master"
    );
    for repo in &report.repos {
        let mut cells = Vec::new();
        for env in &repo.envs {
            cells.push(if !env.exists {
                "-".to_string()
            } else if repo.remote_tip.is_none() {
                "未推送".to_string()
            } else if env.merged {
                "✓".to_string()
            } else {
                format!("差{}", env.missing)
            });
        }
        while cells.len() < 4 {
            cells.push("-".to_string());
        }
        println!(
            "{:<24} {:>8} {:<10} {:<10} {:<10} {:<10}",
            repo.name, repo.unpushed, cells[0], cells[1], cells[2], cells[3]
        );
    }
    println!();
    Ok(())
}

fn run_list(config: &Config, group: Option<&str>, json: bool) -> Result<()> {
    let mut features = list_features(config)?;
    if let Some(group) = group {
        features.retain(|feature| feature.group == group);
    }
    if json {
        return print_json(&features);
    }
    println!(
        "{:<40} {:<32} {:>6} {:<12}",
        "FEATURE", "BRANCH", "REPOS", "CREATED"
    );
    for feature in features {
        println!(
            "{:<40} {:<32} {:>6} {:<12}",
            feature.id,
            feature.branch,
            feature.repo_count,
            &feature.created_at.chars().take(10).collect::<String>()
        );
    }
    Ok(())
}

fn run_open(
    config: &Config,
    feature: &str,
    code: bool,
    folder: bool,
    terminal: bool,
    json: bool,
) -> Result<()> {
    let summary = resolve_feature(config, feature)?;
    if json {
        return print_json(&summary);
    }
    if code {
        let meta = load_meta(&summary.dir)?
            .ok_or_else(|| FeatError::NotFound("功能登记不存在".to_string()))?;
        let workspace = write_workspace(&summary.dir, &meta)?;
        return platform::open_workspace(&workspace);
    }
    if terminal {
        return platform::open_terminal(&summary.dir);
    }
    let _ = folder;
    platform::open_path(&summary.dir)
}

fn run_remove(
    config: &Config,
    feature: &str,
    force: bool,
    keep_branch: bool,
    json: bool,
) -> Result<()> {
    let summary = resolve_feature(config, feature)?;
    let result = feat_core::feature::remove(
        config,
        &summary,
        &feat_core::feature::RemoveOptions { force, keep_branch },
    )?;
    if json {
        return print_json(&result);
    }
    println!("已移除：{}", result.removed.join("、"));
    for error in &result.errors {
        eprintln!("{}：{}", error.name, error.message);
    }
    if result.dir_removed {
        println!("已删除功能目录");
    }
    Ok(())
}

fn run_scan(config: &Config, json: bool) -> Result<()> {
    let report = scan::scan(config)?;
    if json {
        return print_json(&report);
    }
    println!(
        "{:<20} {:<30} {:<10} {:>6} {:<18}",
        "REPO", "BRANCH", "DIRTY", "PATH", "REGISTERED"
    );
    for row in &report.rows {
        println!(
            "{:<20} {:<30} {:<10} {:>6} {:<18}",
            row.repo,
            row.branch
                .clone()
                .unwrap_or_else(|| "(detached)".to_string()),
            if row.missing { "missing" } else { "" },
            row.dirty,
            row.registered.clone().unwrap_or_else(|| "-".to_string())
        );
        println!("  {}", row.path.display());
    }
    if !report.stale.is_empty() {
        println!("\n失效登记：");
        for item in &report.stale {
            println!("  {} {} {}", item.id, item.repo, item.path.display());
        }
    }
    println!("\n未登记 worktree：{}", report.unregistered);
    Ok(())
}

fn run_clean(config: &Config, apply: bool, json: bool) -> Result<()> {
    let report = scan::clean(config, apply)?;
    if json {
        return print_json(&report);
    }
    println!(
        "{}：清理仓库 {} 个，删除空目录 {} 个",
        if report.dry_run {
            "预演"
        } else {
            "已执行"
        },
        report.pruned.len(),
        report.removed_dirs.len()
    );
    for name in &report.pruned {
        println!("  prune: {name}");
    }
    for dir in &report.removed_dirs {
        println!("  rmdir: {}", dir.display());
    }
    Ok(())
}

fn run_adopt(
    config: &Config,
    config_path: &Path,
    dir: &Path,
    group: &str,
    feature: &str,
    map: &[String],
    json: bool,
) -> Result<()> {
    let mut maps = Vec::new();
    for item in map {
        let Some((name, path)) = item.split_once('=') else {
            return Err(FeatError::Validation(format!(
                "--map 需要 repo=path 形式：{item}"
            )));
        };
        maps.push(AdoptMap {
            name: name.to_string(),
            path: PathBuf::from(path),
        });
    }
    let meta = scan::adopt(config, config_path, dir, group, feature, &maps)?;
    if json {
        return print_json(&meta);
    }
    println!(
        "已接管：{}（{} 个仓库）",
        meta.feature_ref().id(),
        meta.repos.len()
    );
    Ok(())
}

fn run_prompt(config: &Config) -> Result<()> {
    let Some(summary) = find_current_feature(config) else {
        return Ok(());
    };
    let meta = load_meta(&summary.dir)?;
    let Some(meta) = meta else {
        return Ok(());
    };
    let mut parts = Vec::new();
    for entry in &meta.repos {
        let branch = head_branch(&entry.path).unwrap_or_else(|| "?".to_string());
        parts.push(format!("{}={}", short_name(&entry.name), branch));
    }
    println!("[feat:{}] {}", summary.id, parts.join(" "));
    Ok(())
}

fn run_doctor(config: &Config, config_path: &Path, json: bool) -> Result<()> {
    let mut report = serde_json::json!({
        "config": config_path,
        "featuresRoot": config.features_root,
        "repos": [],
        "groups": config.groups.len(),
    });
    let mut rows = Vec::new();
    for repo in &config.repos {
        let git = Git::new(&repo.path);
        let ok = repo.path.exists() && git.is_repo();
        let base_ok =
            ok && (git.local_branch_exists(&repo.base) || git.remote_branch_exists(&repo.base));
        rows.push(serde_json::json!({
            "name": repo.name,
            "path": repo.path,
            "ok": ok,
            "base": repo.base,
            "baseOk": base_ok,
        }));
    }
    report["repos"] = serde_json::Value::Array(rows.clone());
    if json {
        return print_json(&report);
    }
    println!("配置：{}", config_path.display());
    println!("功能目录：{}", config.features_root.display());
    println!("项目组：{} 个", config.groups.len());
    for row in rows {
        println!(
            "  {} {} {} base={} {}",
            row["name"].as_str().unwrap_or_default(),
            if row["ok"].as_bool().unwrap_or(false) {
                "OK"
            } else {
                "MISSING"
            },
            row["path"].as_str().unwrap_or_default(),
            row["base"].as_str().unwrap_or_default(),
            if row["baseOk"].as_bool().unwrap_or(false) {
                ""
            } else {
                "(base missing)"
            }
        );
    }
    Ok(())
}

fn resolve_current(config: &Config, feature: Option<&str>) -> Result<FeatureSummary> {
    if let Some(feature) = feature {
        return resolve_feature(config, feature);
    }
    find_current_feature(config)
        .ok_or_else(|| FeatError::NotFound("当前目录不在功能工作区内，请指定功能".to_string()))
}

fn launch_gui(config_path: &Path) -> Result<()> {
    let exe = std::env::current_exe()?;
    let name = if cfg!(windows) {
        "feat-gui.exe"
    } else {
        "feat-gui"
    };
    let gui = exe.with_file_name(name);
    if !gui.exists() {
        return Err(FeatError::NotFound(format!(
            "找不到 GUI 可执行文件：{}（请先构建 feat-gui）",
            gui.display()
        )));
    }
    let mut command = std::process::Command::new(gui);
    command.arg("--config").arg(config_path);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x0800_0000);
    }
    command.spawn()?;
    Ok(())
}

pub fn find_current_feature(config: &Config) -> Option<FeatureSummary> {
    let mut dir = std::env::current_dir().ok()?;
    for _ in 0..6 {
        if meta_path(&dir).exists() {
            let meta = load_meta(&dir).ok()??;
            return Some(FeatureSummary {
                id: meta.feature_ref().id(),
                group: meta.group.clone(),
                feature: meta.feature.clone(),
                branch: meta.branch.clone(),
                dir: dir.clone(),
                repo_count: meta.repos.len(),
                created_at: meta.created_at.clone(),
            });
        }
        dir = dir.parent()?.to_path_buf();
    }
    let _ = config;
    None
}

fn head_branch(path: &Path) -> Option<String> {
    let dot_git = path.join(".git");
    if !dot_git.exists() {
        return None;
    }
    let git_dir = if dot_git.is_file() {
        let text = std::fs::read_to_string(&dot_git).ok()?;
        let line = text
            .lines()
            .next()?
            .strip_prefix("gitdir:")?
            .trim()
            .to_string();
        let value = PathBuf::from(line);
        if value.is_absolute() {
            value
        } else {
            path.join(value)
        }
    } else {
        dot_git
    };
    let head = std::fs::read_to_string(git_dir.join("HEAD")).ok()?;
    head.trim()
        .strip_prefix("ref: refs/heads/")
        .map(|value| value.to_string())
        .or_else(|| Some("(detached)".to_string()))
}

fn short_name(name: &str) -> &str {
    match name {
        "im-cloud" => "server",
        "im-work-console-vue" => "console-vue",
        "admin-console" => "admin-be",
        "admin-console-ui" => "admin-ui",
        other => other.strip_prefix("im-").unwrap_or(other),
    }
}

fn parse_list(value: Option<&str>) -> Vec<String> {
    value
        .unwrap_or_default()
        .split(',')
        .map(str::trim)
        .filter(|item| !item.is_empty())
        .map(ToString::to_string)
        .collect()
}

fn parse_map(value: Option<&str>) -> Option<BTreeMap<String, String>> {
    let value = value?;
    let mut map = BTreeMap::new();
    for item in value.split([';', ',']) {
        let item = item.trim();
        if item.is_empty() {
            continue;
        }
        let (key, value) = item.split_once('=')?;
        map.insert(key.trim().to_string(), value.trim().to_string());
    }
    Some(map)
}

fn ensure_repos_exist(config: &Config, names: &[String]) -> Result<()> {
    for name in names {
        if config.repo(name).is_none() {
            return Err(FeatError::NotFound(format!("仓库不存在：{name}")));
        }
    }
    Ok(())
}

fn print_json<T: serde::Serialize>(value: &T) -> Result<()> {
    println!("{}", serde_json::to_string_pretty(value)?);
    Ok(())
}
