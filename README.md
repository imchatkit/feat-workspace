# feat-workspace

多仓库功能工作区管理器。把同一个功能涉及的多个 Git 仓库，用同名分支的 worktree 聚合到一个目录，并提供 CLI 与 Rust/NSH 原生 GUI。

## 解决什么问题

一个功能经常要同时改后端、控制台前端、管理后台甚至客户端。以前要在每个仓库分别建同名分支、分别开 worktree、再记住它们放在哪。

`feat` 把它变成一条流程：

```text
D:\code\seke\features\<项目组>\<功能名>\
  .feature.json / README.md / AGENTS.md
  <功能名>.code-workspace
  im-cloud\              hewei/<功能名>
  im-work-console-vue\   hewei/<功能名>
```

父目录不是 git 仓库，所以多个独立仓库可以平级共存；每个子目录仍是可单独提交和推送的 worktree。

## 动线

1. **选择项目组和功能名**：功能会放进 `<项目组>/<功能名>` 目录。
2. **勾选仓库和基线**：每个仓库可以选不同基线，也可以单独覆盖分支名。
3. **自动预检并创建**：表单变化时自动检查目标目录、基线、分支占用；创建后生成 VS Code 工作区并可直接打开。

侧边栏负责导航：已有功能、新建功能、历史体检、项目组与仓库。主区一次只做一件事。

## 构建

Windows（需要 VS Build Tools + Windows SDK）：

```powershell
.\build.ps1
```

macOS（需要 macOS 14+、Xcode Command Line Tools、Rust）：

```bash
./build.sh
```

产物：

- `bin/feat.exe` / `bin/feat`：CLI
- `bin/feat-gui.exe` / `bin/feat-gui`：NSH 原生窗口

## 使用

```powershell
feat gui
feat doctor
feat list
feat status im/mail-20261211
feat matrix im/mail-20261211 --refresh
feat new mail-20261211 --group im --repos im-cloud,im-work-console-vue
feat remove im/mail-20261211
```

所有读操作和主要写操作支持 `--json`，方便 AI/脚本调用。

## 配置

默认配置路径：`$env:FEAT_CONFIG`，否则系统配置目录下的 `feat/repos.json`。

```json
{
  "version": 2,
  "featuresRoot": "D:/code/seke/features",
  "branchTemplate": "hewei/{name}",
  "groups": [
    { "id": "im", "name": "书谱 IM", "repos": ["im-cloud", "im-work-console-vue"] }
  ],
  "repos": [
    {
      "name": "im-cloud",
      "path": "D:/code/seke/im/im-cloud",
      "base": "dev",
      "envBranches": { "dev": "dev", "test": "test", "pre": "pre", "master": "master" },
      "default": true
    }
  ],
  "adoptedDirs": []
}
```

旧的扁平 `repos.json` 会自动迁移：备份原文件，创建 `im` 项目组，保留仓库和默认基线。

## 开发参数

```powershell
feat-gui.exe --config <path> --view new        # 直接打开新建页
feat-gui.exe --config <path> --view manage     # 直接打开项目组/仓库管理
feat-gui.exe --config <path> --feature im/x    # 直接打开某个功能的状态页
feat-gui.exe --config <path> --view new --demo # 预填一份表单，检查自动预检
```

## 当前状态

已完成：

- Rust core：配置迁移、项目组/仓库、worktree 创建/状态/删除、推送合并矩阵、历史扫描/清理/接管。
- CLI：分组/仓库 CRUD、`new/status/matrix/list/open/remove/scan/clean/adopt/doctor`、`--json`。
- NSH GUI：欢迎页、三步新建、自动预检、功能状态页、历史体检、项目组与仓库管理。

待做：

- macOS 原生构建与 GUI 冒烟。
- 更多 GUI 自动化测试（NSH 自绘窗口的 UIA 不可用，当前以 core/CLI 测试和截图验收为主）。
- 二期 Git 操作（fetch/pull/commit/push/MR）不在当前范围。

## 目录

```text
crates/feat-core   # 配置、Git、功能、矩阵、扫描；不依赖 UI
crates/feat-app    # CLI + NSH GUI
```

