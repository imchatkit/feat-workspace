use std::collections::BTreeMap;
use std::fs::{self, File, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};

use fs2::FileExt;
use serde::{Deserialize, Serialize};

use crate::error::{FeatError, Result};

pub const CONFIG_VERSION: u32 = 2;
pub const DEFAULT_BRANCH_TEMPLATE: &str = "hewei/{name}";
pub const DEFAULT_GROUP_ID: &str = "im";
pub const DEFAULT_GROUP_NAME: &str = "书谱 IM";

pub fn default_env_branches() -> BTreeMap<String, String> {
    [
        ("dev", "dev"),
        ("test", "test"),
        ("pre", "pre"),
        ("master", "master"),
    ]
    .into_iter()
    .map(|(key, value)| (key.to_string(), value.to_string()))
    .collect()
}

fn default_branch_template() -> String {
    DEFAULT_BRANCH_TEMPLATE.to_string()
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Group {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub repos: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Repo {
    pub name: String,
    pub path: PathBuf,
    pub base: String,
    #[serde(default = "default_env_branches")]
    pub env_branches: BTreeMap<String, String>,
    #[serde(default, rename = "default")]
    pub is_default: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Config {
    #[serde(default)]
    pub version: u32,
    pub features_root: PathBuf,
    #[serde(default = "default_branch_template")]
    pub branch_template: String,
    #[serde(default)]
    pub groups: Vec<Group>,
    #[serde(default)]
    pub repos: Vec<Repo>,
    #[serde(default)]
    pub adopted_dirs: Vec<PathBuf>,
}

impl Config {
    pub fn default_for(path: &Path) -> Self {
        let root = dirs::home_dir()
            .unwrap_or_else(|| PathBuf::from("."))
            .join("feat-workspaces");
        let _ = path;
        Self {
            version: CONFIG_VERSION,
            features_root: root,
            branch_template: default_branch_template(),
            groups: vec![Group {
                id: "default".to_string(),
                name: "默认项目组".to_string(),
                repos: Vec::new(),
            }],
            repos: Vec::new(),
            adopted_dirs: Vec::new(),
        }
    }

    pub fn load(path: &Path) -> Result<Self> {
        if !path.exists() {
            let config = Self::default_for(path);
            config.save(path)?;
            return Ok(config);
        }
        let text = fs::read_to_string(path)?;
        let mut config: Self = serde_json::from_str(&text)?;
        let legacy = config.version < CONFIG_VERSION || config.groups.is_empty();
        config.normalize();
        if legacy {
            backup_config(path)?;
            config.version = CONFIG_VERSION;
            if config.groups.is_empty() {
                let repo_names = config.repos.iter().map(|repo| repo.name.clone()).collect();
                config.groups.push(Group {
                    id: DEFAULT_GROUP_ID.to_string(),
                    name: DEFAULT_GROUP_NAME.to_string(),
                    repos: repo_names,
                });
            }
            config.save(path)?;
        }
        Ok(config)
    }

    pub fn normalize(&mut self) {
        self.features_root = expand_path(&self.features_root);
        if self.branch_template.trim().is_empty() {
            self.branch_template = default_branch_template();
        }
        for repo in &mut self.repos {
            repo.path = expand_path(&repo.path);
            if repo.env_branches.is_empty() {
                repo.env_branches = default_env_branches();
            }
        }
        self.adopted_dirs = self
            .adopted_dirs
            .iter()
            .map(|path| expand_path(path))
            .collect();
    }

    pub fn save(&self, path: &Path) -> Result<()> {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        let temp = path.with_extension("json.tmp");
        let data = serde_json::to_vec_pretty(self)?;
        {
            let mut file = File::create(&temp)?;
            file.write_all(&data)?;
            file.write_all(b"\n")?;
            file.sync_all()?;
        }
        fs::rename(&temp, path)?;
        Ok(())
    }

    pub fn mutate<F>(path: &Path, edit: F) -> Result<Self>
    where
        F: FnOnce(&mut Self) -> Result<()>,
    {
        let _lock = ConfigLock::acquire(path)?;
        let mut config = Self::load(path)?;
        edit(&mut config)?;
        config.normalize();
        config.save(path)?;
        Ok(config)
    }

    pub fn group(&self, id: &str) -> Option<&Group> {
        self.groups.iter().find(|group| group.id == id)
    }

    pub fn group_mut(&mut self, id: &str) -> Option<&mut Group> {
        self.groups.iter_mut().find(|group| group.id == id)
    }

    pub fn repo(&self, name: &str) -> Option<&Repo> {
        self.repos.iter().find(|repo| repo.name == name)
    }

    pub fn repo_mut(&mut self, name: &str) -> Option<&mut Repo> {
        self.repos.iter_mut().find(|repo| repo.name == name)
    }

    pub fn group_repos(&self, group_id: &str) -> Result<Vec<&Repo>> {
        let group = self
            .group(group_id)
            .ok_or_else(|| FeatError::NotFound(format!("项目组不存在：{group_id}")))?;
        let mut repos = Vec::with_capacity(group.repos.len());
        for name in &group.repos {
            let repo = self.repo(name).ok_or_else(|| {
                FeatError::Conflict(format!("项目组 {group_id} 引用了不存在的仓库：{name}"))
            })?;
            repos.push(repo);
        }
        Ok(repos)
    }

    pub fn validate(&self) -> Result<()> {
        for repo in &self.repos {
            if !valid_name(&repo.name) {
                return Err(FeatError::Validation(format!(
                    "仓库名不合法：{}",
                    repo.name
                )));
            }
            if !repo.path.is_absolute() && !repo.path.to_string_lossy().starts_with('~') {
                return Err(FeatError::Validation(format!(
                    "仓库路径必须是绝对路径：{}",
                    repo.path.display()
                )));
            }
        }
        for group in &self.groups {
            if !valid_group_id(&group.id) {
                return Err(FeatError::Validation(format!(
                    "项目组 id 不合法：{}",
                    group.id
                )));
            }
            for name in &group.repos {
                if self.repo(name).is_none() {
                    return Err(FeatError::Conflict(format!(
                        "项目组 {} 引用了不存在的仓库：{name}",
                        group.id
                    )));
                }
            }
        }
        Ok(())
    }
}

pub struct ConfigLock {
    file: File,
}

impl ConfigLock {
    pub fn acquire(config_path: &Path) -> Result<Self> {
        let lock_path = config_path.with_extension("json.lock");
        if let Some(parent) = lock_path.parent() {
            fs::create_dir_all(parent)?;
        }
        let file = OpenOptions::new()
            .create(true)
            .read(true)
            .write(true)
            .open(&lock_path)?;
        file.lock_exclusive()
            .map_err(|error| FeatError::Locked(format!("无法锁定配置：{error}")))?;
        Ok(Self { file })
    }
}

impl Drop for ConfigLock {
    fn drop(&mut self) {
        let _ = self.file.unlock();
    }
}

pub fn expand_path(path: &Path) -> PathBuf {
    let text = path.to_string_lossy();
    if text.is_empty() {
        return path.to_path_buf();
    }
    match shellexpand::full(&text) {
        Ok(expanded) => PathBuf::from(expanded.as_ref()),
        Err(_) => path.to_path_buf(),
    }
}

fn backup_config(path: &Path) -> Result<()> {
    if !path.exists() {
        return Ok(());
    }
    let stamp = chrono::Utc::now().format("%Y%m%d%H%M%S");
    let backup = path.with_extension(format!("json.bak-{stamp}"));
    fs::copy(path, backup)?;
    Ok(())
}

pub fn valid_name(value: &str) -> bool {
    let mut chars = value.chars();
    match chars.next() {
        Some(first) if first.is_ascii_alphanumeric() => {}
        _ => return false,
    }
    chars.all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '.' | '_' | '-'))
}

pub fn valid_group_id(value: &str) -> bool {
    let mut chars = value.chars();
    match chars.next() {
        Some(first) if first.is_ascii_lowercase() || first.is_ascii_digit() => {}
        _ => return false,
    }
    chars.all(|ch| ch.is_ascii_lowercase() || ch.is_ascii_digit() || ch == '-')
}

pub fn default_config_path() -> PathBuf {
    if let Ok(value) = std::env::var("FEAT_CONFIG") {
        if !value.trim().is_empty() {
            return expand_path(Path::new(&value));
        }
    }
    dirs::config_dir()
        .unwrap_or_else(|| PathBuf::from("."))
        .join("feat")
        .join("repos.json")
}
