use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use feat_core::config::{CONFIG_VERSION, Config, Group, Repo, default_env_branches};
use feat_core::feature::{
    CreateRequest, RemoveOptions, RepoSpec, create, remove, resolve_feature, status,
};
use feat_core::matrix;

fn git(path: &Path, args: &[&str]) {
    let output = Command::new("git")
        .arg("-C")
        .arg(path)
        .args(args)
        .output()
        .expect("run git");
    assert!(
        output.status.success(),
        "git {:?} failed: {}",
        args,
        String::from_utf8_lossy(&output.stderr)
    );
}

fn init_repo(root: &Path, name: &str, base: &str) -> PathBuf {
    let path = root.join(name);
    fs::create_dir_all(&path).unwrap();
    git(&path, &["init", "-b", base]);
    fs::write(path.join("README.md"), format!("# {name}\n")).unwrap();
    git(&path, &["add", "."]);
    git(
        &path,
        &[
            "-c",
            "user.name=test",
            "-c",
            "user.email=test@local",
            "commit",
            "-m",
            "init",
        ],
    );
    path
}

fn repo(name: &str, path: PathBuf, base: &str) -> Repo {
    Repo {
        name: name.to_string(),
        path,
        base: base.to_string(),
        env_branches: default_env_branches(),
        is_default: true,
    }
}

#[test]
fn migrates_v1_config_to_a_default_group() {
    let dir = tempfile::tempdir().unwrap();
    let repo_path = dir.path().join("repo-a");
    let config_path = dir.path().join("repos.json");
    let legacy = serde_json::json!({
        "featuresRoot": dir.path().join("features"),
        "branchTemplate": "hewei/{name}",
        "repos": [{
            "name": "repo-a",
            "path": repo_path,
            "base": "dev",
            "default": true
        }]
    });
    fs::write(&config_path, serde_json::to_string_pretty(&legacy).unwrap()).unwrap();

    let config = Config::load(&config_path).unwrap();
    assert_eq!(config.version, CONFIG_VERSION);
    assert_eq!(config.groups.len(), 1);
    assert_eq!(config.groups[0].id, "im");
    assert_eq!(config.groups[0].repos, vec!["repo-a"]);
}

#[test]
fn creates_status_and_removes_a_feature() {
    let dir = tempfile::tempdir().unwrap();
    let repo_a = init_repo(dir.path(), "repo-a", "dev");
    let repo_b = init_repo(dir.path(), "repo-b", "main");
    let config = Config {
        version: CONFIG_VERSION,
        features_root: dir.path().join("features"),
        branch_template: "hewei/{name}".to_string(),
        groups: vec![Group {
            id: "im".to_string(),
            name: "书谱 IM".to_string(),
            repos: vec!["repo-a".to_string(), "repo-b".to_string()],
        }],
        repos: vec![
            repo("repo-a", repo_a.clone(), "dev"),
            repo("repo-b", repo_b.clone(), "main"),
        ],
        adopted_dirs: vec![],
    };
    let request = CreateRequest {
        group: "im".to_string(),
        feature: "demo".to_string(),
        branch: Some("hewei/demo".to_string()),
        repos: vec![RepoSpec::new("repo-a"), RepoSpec::new("repo-b")],
        fetch: false,
    };

    let result = create(&config, &request).unwrap();
    assert!(result.ok);
    assert!(result.dir.join("repo-a").join(".git").exists());
    assert!(result.dir.join("repo-b").join(".git").exists());
    assert!(result.dir.join("demo.code-workspace").exists());
    assert!(result.dir.join("AGENTS.md").exists());

    let summary = resolve_feature(&config, "im/demo").unwrap();
    let status = status(&config, &summary).unwrap();
    assert_eq!(status.repos.len(), 2);
    assert!(status.repos.iter().all(|repo| repo.branch == "hewei/demo"));

    let matrix = matrix::compute(&config, &summary, false, &status).unwrap();
    assert_eq!(matrix.repos.len(), 2);
    assert!(matrix.repos.iter().all(|repo| repo.unpushed >= 1));

    remove(
        &config,
        &summary,
        &RemoveOptions {
            force: true,
            keep_branch: false,
        },
    )
    .unwrap();
    assert!(!summary.dir.exists());
}
