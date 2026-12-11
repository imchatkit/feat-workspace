use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;
use std::sync::{Once, OnceLock};

use feat_core::config::{Config, Repo, default_config_path, default_env_branches, valid_group_id};
use feat_core::error::FeatError;
use feat_core::feature::{
    CreatePlan, CreateRequest, FeatureStatus, FeatureSummary, RepoSpec, feature_branch,
    list_features, load_meta, preflight, resolve_feature, status as feature_status,
    write_workspace,
};
use feat_core::git::{BranchInfo, Git};
use feat_core::matrix::{self, MatrixReport};
use feat_core::scan::{self, ScanReport};
use nsh_base::{SelectItem, button, input, select, theme};
use nsh_core::element::FontWeight;
use nsh_core::file_dialog::OpenDialog;
use nsh_core::{element::desktop::window as app_window, prelude::*};

static CONFIG_PATH: OnceLock<PathBuf> = OnceLock::new();
static THEME_INIT: Once = Once::new();
static INITIAL_VIEW: OnceLock<Tab> = OnceLock::new();
static DEMO: OnceLock<bool> = OnceLock::new();
static INITIAL_FEATURE: OnceLock<String> = OnceLock::new();

pub fn set_config_path(path: PathBuf) {
    let _ = CONFIG_PATH.set(path);
}

pub fn config_path() -> PathBuf {
    CONFIG_PATH
        .get()
        .cloned()
        .unwrap_or_else(default_config_path)
}

pub fn set_initial_view(view: &str) {
    let tab = match view {
        "new" => Tab::New,
        "status" => Tab::Status,
        "history" => Tab::History,
        "manage" => Tab::Manage,
        _ => Tab::Welcome,
    };
    let _ = INITIAL_VIEW.set(tab);
}

pub fn set_demo() {
    let _ = DEMO.set(true);
}

pub fn set_initial_feature(id: &str) {
    let _ = INITIAL_FEATURE.set(id.to_string());
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Tab {
    Welcome,
    New,
    Status,
    History,
    Manage,
}

#[derive(Clone, Copy)]
enum Tone {
    Neutral,
    Primary,
    Success,
    Warning,
    Danger,
}

#[derive(Clone)]
struct UiState {
    config_path: PathBuf,
    config: Config,
    features: Vec<FeatureSummary>,
    branches: BTreeMap<String, Vec<BranchInfo>>,
    selected_group: Option<String>,
    selected_feature: Option<String>,
    tab: Tab,
    new_feature: String,
    new_branch: String,
    new_branch_touched: bool,
    fetch: bool,
    open_code: bool,
    selected_repos: BTreeSet<String>,
    repo_bases: BTreeMap<String, String>,
    repo_branches: BTreeMap<String, String>,
    plan: Option<CreatePlan>,
    status: Option<FeatureStatus>,
    matrix: Option<MatrixReport>,
    scan: Option<ScanReport>,
    new_group_id: String,
    new_group_name: String,
    new_group_repos: BTreeSet<String>,
    new_repo_name: String,
    new_repo_path: String,
    new_repo_base: String,
    new_repo_groups: BTreeSet<String>,
    busy: bool,
    message: Option<String>,
    error: Option<String>,
    confirm_remove: bool,
    force_remove: bool,
}

impl UiState {
    fn load(path: PathBuf) -> Self {
        let config = Config::load(&path).unwrap_or_else(|_| Config::default_for(&path));
        let features = list_features(&config).unwrap_or_default();
        let selected_group = config.groups.first().map(|group| group.id.clone());
        let mut state = Self {
            config_path: path,
            config,
            features,
            branches: BTreeMap::new(),
            selected_group,
            selected_feature: None,
            tab: INITIAL_VIEW.get().copied().unwrap_or(Tab::Welcome),
            new_feature: String::new(),
            new_branch: String::new(),
            new_branch_touched: false,
            fetch: true,
            open_code: true,
            selected_repos: BTreeSet::new(),
            repo_bases: BTreeMap::new(),
            repo_branches: BTreeMap::new(),
            plan: None,
            status: None,
            matrix: None,
            scan: None,
            new_group_id: String::new(),
            new_group_name: String::new(),
            new_group_repos: BTreeSet::new(),
            new_repo_name: String::new(),
            new_repo_path: String::new(),
            new_repo_base: "dev".to_string(),
            new_repo_groups: BTreeSet::new(),
            busy: false,
            message: None,
            error: None,
            confirm_remove: false,
            force_remove: false,
        };
        state.reset_form();
        if DEMO.get().copied().unwrap_or(false) {
            state.new_feature = "demo-20261211".to_string();
            state.new_branch = feature_branch(&state.config, &state.new_feature);
            state.plan = build_request(&state)
                .ok()
                .and_then(|request| preflight(&state.config, &request).ok());
        }
        if let Some(id) = INITIAL_FEATURE.get() {
            if let Ok(summary) = resolve_feature(&state.config, id) {
                state.selected_feature = Some(summary.id.clone());
                state.tab = Tab::Status;
                if let Ok(status) = feature_status(&state.config, &summary) {
                    state.matrix = matrix::compute(&state.config, &summary, false, &status).ok();
                    state.status = Some(status);
                }
            }
        }
        state
    }

    fn reset_form(&mut self) {
        let repos = group_repos(self);
        self.selected_repos = repos
            .iter()
            .filter(|repo| repo.is_default)
            .map(|repo| repo.name.clone())
            .collect();
        if self.selected_repos.is_empty() {
            self.selected_repos = repos.iter().map(|repo| repo.name.clone()).collect();
        }
        self.repo_bases = repos
            .iter()
            .map(|repo| (repo.name.clone(), repo.base.clone()))
            .collect();
        self.repo_branches.clear();
        self.new_feature.clear();
        self.new_branch.clear();
        self.new_branch_touched = false;
        self.plan = None;
        self.load_branches();
    }

    fn load_branches(&mut self) {
        let repos = group_repos(self);
        let mut branches = BTreeMap::new();
        for repo in repos {
            if let Ok(list) = Git::new(&repo.path).branch_list() {
                branches.insert(repo.name.clone(), list);
            }
        }
        self.branches = branches;
    }

    fn reload(&mut self) {
        self.config = Config::load(&self.config_path)
            .unwrap_or_else(|_| Config::default_for(&self.config_path));
        self.features = list_features(&self.config).unwrap_or_default();
        if self
            .selected_group
            .as_ref()
            .is_none_or(|id| self.config.group(id).is_none())
        {
            self.selected_group = self.config.groups.first().map(|group| group.id.clone());
        }
        self.load_branches();
    }
}

fn group_repos(state: &UiState) -> Vec<Repo> {
    state
        .selected_group
        .as_deref()
        .and_then(|id| state.config.group_repos(id).ok())
        .unwrap_or_default()
        .into_iter()
        .cloned()
        .collect()
}

#[component]
pub fn App() -> impl IntoElement {
    THEME_INIT.call_once(|| {
        if let Ok(tokens) = nsh_base::tokens_of(Some(include_str!("../theme.json"))) {
            set_tokens(tokens);
        }
    });
    let state = signal_with(UiState::load(config_path()), SignalEquals::Never);
    app_window()
        .id("main")
        .title("Feat 工作区")
        .content(move || {
            view()
                .flex_1()
                .flex_row()
                .bg(move || theme().background)
                .text_color(move || theme().foreground)
                .child(sidebar(state))
                .child(main_panel(state))
        })
}

fn sidebar(state: Signal<UiState>) -> impl IntoElement {
    view()
        .w(px(300.0))
        .h_full()
        .p_4()
        .gap_4()
        .bg(move || theme().sidebar)
        .border_r_1()
        .border_color(move || theme().sidebar_border)
        .child(brand())
        .child(group_field(state))
        .child(
            view()
                .flex_1()
                .gap_2()
                .child(
                    view()
                        .flex_row()
                        .items_center()
                        .justify_between()
                        .child(label("功能工作区"))
                        .child(badge(
                            state
                                .get()
                                .features
                                .iter()
                                .filter(|feature| {
                                    state
                                        .get()
                                        .selected_group
                                        .as_ref()
                                        .is_none_or(|group| &feature.group == group)
                                })
                                .count()
                                .to_string(),
                            Tone::Neutral,
                        )),
                )
                .child(scroll().flex_1().gap_1().child(feature_list(state))),
        )
        .child(
            view()
                .gap_2()
                .child(block_primary("新建功能", move || {
                    state.update(|s| {
                        s.tab = Tab::New;
                        s.reset_form();
                    });
                }))
                .child(block_ghost("历史体检", move || {
                    state.update(|s| s.tab = Tab::History);
                    refresh_scan(state);
                }))
                .child(block_ghost("项目组与仓库", move || {
                    state.update(|s| {
                        s.tab = Tab::Manage;
                        s.error = None;
                    });
                })),
        )
}

fn brand() -> impl IntoElement {
    view()
        .flex_row()
        .items_center()
        .gap_3()
        .child(
            view()
                .size(px(36.0))
                .rounded(move || theme().radius)
                .bg(move || theme().sidebar_primary)
                .items_center()
                .justify_center()
                .child(
                    text("F")
                        .text_size(px(20.0))
                        .font_weight(FontWeight(700))
                        .text_color(move || theme().sidebar_primary_foreground),
                ),
        )
        .child(
            view()
                .gap_1()
                .child(
                    text("Feat")
                        .text_size(px(20.0))
                        .font_weight(FontWeight(700))
                        .text_color(move || theme().sidebar_foreground),
                )
                .child(
                    text("多仓库功能工作区")
                        .text_size(px(12.0))
                        .text_color(move || theme().sidebar_foreground.opacity(0.7)),
                ),
        )
}

fn group_field(state: Signal<UiState>) -> impl IntoElement {
    view()
        .gap_2()
        .child(
            view()
                .flex_row()
                .items_center()
                .justify_between()
                .child(label("项目组"))
                .child(
                    button()
                        .on_press(move || {
                            state.update(|s| {
                                s.tab = Tab::Manage;
                                s.error = None;
                            });
                        })
                        .px_1()
                        .py_1()
                        .rounded_sm()
                        .hover(|style| style.bg(move || theme().sidebar_accent))
                        .child(
                            text("新建项目组")
                                .text_size(px(11.0))
                                .font_weight(FontWeight(500))
                                .text_color(move || theme().sidebar_primary),
                        ),
                ),
        )
        .child(
            select()
                .items(
                    state
                        .get()
                        .config
                        .groups
                        .iter()
                        .map(|group| {
                            SelectItem::new(
                                group.id.clone(),
                                format!("{}  ·  {} repos", group.name, group.repos.len()),
                            )
                        })
                        .collect::<Vec<_>>(),
                )
                .value(move || state.get().selected_group.clone().map(SharedString::from))
                .on_change(move |next: &Option<SharedString>| {
                    let Some(group) = next.as_ref().map(|value| value.to_string()) else {
                        return;
                    };
                    state.update(|s| {
                        s.selected_group = Some(group);
                        s.selected_feature = None;
                        s.status = None;
                        s.matrix = None;
                        s.reset_form();
                    });
                })
                .offset(px(4.0))
                .popup_style(|style| {
                    style
                        .p_1()
                        .rounded(move || theme().radius)
                        .border_1()
                        .border_color(move || theme().border)
                        .bg(move || theme().popover)
                        .shadow_md()
                })
                .item_class("rounded-md px-2 py-2 text-sm focus:bg-accent selected:font-medium")
                .accessibility_label("项目组")
                .trigger(
                    view()
                        .h(px(40.0))
                        .px_3()
                        .flex_row()
                        .items_center()
                        .justify_between()
                        .rounded(move || theme().radius)
                        .border_1()
                        .border_color(move || theme().sidebar_border)
                        .bg(move || theme().card)
                        .hover(|style| style.bg(move || theme().sidebar_accent))
                        .child(
                            text(move || {
                                let snapshot = state.get();
                                snapshot
                                    .selected_group
                                    .as_ref()
                                    .and_then(|id| snapshot.config.group(id))
                                    .map(|group| group.name.clone())
                                    .unwrap_or_else(|| "选择项目组".to_string())
                            })
                            .text_size(px(14.0))
                            .font_weight(FontWeight(500))
                            .text_color(move || theme().sidebar_accent_foreground),
                        )
                        .child(chevron()),
                ),
        )
}

fn feature_list(state: Signal<UiState>) -> impl IntoElement {
    when(
        move || {
            state.get().features.iter().any(|feature| {
                state
                    .get()
                    .selected_group
                    .as_ref()
                    .is_none_or(|group| &feature.group == group)
            })
        },
        move || {
            each(
                move || {
                    let snapshot = state.get();
                    snapshot
                        .features
                        .iter()
                        .filter(|feature| {
                            snapshot
                                .selected_group
                                .as_ref()
                                .is_none_or(|group| &feature.group == group)
                        })
                        .cloned()
                        .collect::<Vec<_>>()
                },
                |feature: &FeatureSummary| feature.id.clone(),
                move |feature, _| {
                    let feature = feature.get();
                    let id = feature.id.clone();
                    let selected = state
                        .get()
                        .selected_feature
                        .as_deref()
                        .is_some_and(|value| value == id)
                        && state.get().tab == Tab::Status;
                    button()
                        .w_full()
                        .selected(selected)
                        .selected_style(|style| style.bg(move || theme().sidebar_accent))
                        .hover(|style| style.bg(move || theme().sidebar_accent.opacity(0.55)))
                        .on_press(move || {
                            state.update(|s| {
                                s.selected_feature = Some(id.clone());
                                s.tab = Tab::Status;
                                s.status = None;
                                s.matrix = None;
                                s.confirm_remove = false;
                            });
                            refresh_status(state, false);
                        })
                        .child(
                            view()
                                .w_full()
                                .p_3()
                                .rounded(move || theme().radius)
                                .gap_1()
                                .child(
                                    text(feature.feature.clone())
                                        .text_size(px(14.0))
                                        .font_weight(FontWeight(600))
                                        .text_color(move || theme().sidebar_accent_foreground),
                                )
                                .child(
                                    text(feature.branch.clone()).text_size(px(12.0)).text_color(
                                        move || theme().sidebar_foreground.opacity(0.7),
                                    ),
                                )
                                .child(
                                    text(format!("{} 个仓库", feature.repo_count))
                                        .text_size(px(12.0))
                                        .text_color(move || {
                                            theme().sidebar_foreground.opacity(0.55)
                                        }),
                                ),
                        )
                },
            )
        },
    )
    .otherwise(move || {
        text("还没有功能工作区")
            .text_size(px(13.0))
            .text_color(move || theme().sidebar_foreground.opacity(0.6))
            .p_3()
    })
}

fn main_panel(state: Signal<UiState>) -> impl IntoElement {
    view()
        .flex_1()
        .h_full()
        .p_6()
        .gap_5()
        .bg(move || theme().background)
        .child(header_row(state))
        .child(
            view().flex_1().child(
                when(
                    move || state.get().tab == Tab::Welcome,
                    move || welcome_view(state),
                )
                .otherwise(move || {
                    when(move || state.get().tab == Tab::New, move || new_tab(state)).otherwise(
                        move || {
                            when(
                                move || state.get().tab == Tab::Status,
                                move || status_tab(state),
                            )
                            .otherwise(move || {
                                when(
                                    move || state.get().tab == Tab::History,
                                    move || history_tab(state),
                                )
                                .otherwise(move || manage_tab(state))
                            })
                        },
                    )
                }),
            ),
        )
        .child(banner(state))
}

fn header_row(state: Signal<UiState>) -> impl IntoElement {
    let snapshot = state.get();
    let (title, subtitle) = match snapshot.tab {
        Tab::Welcome => (
            "工作区".to_string(),
            "选择左侧功能查看状态，或从「新建功能」开始。".to_string(),
        ),
        Tab::New => (
            "新建功能".to_string(),
            "把多个仓库的 worktree 聚合到同一个功能目录。".to_string(),
        ),
        Tab::Status => match &snapshot.status {
            Some(status) => (
                status.feature.clone(),
                format!("{} · {}", status.branch, status.dir.display()),
            ),
            None => ("状态".to_string(), "从左侧选择一个功能工作区。".to_string()),
        },
        Tab::History => (
            "历史体检".to_string(),
            "扫描现有 worktree，找出未登记、失效和脏工作区。".to_string(),
        ),
        Tab::Manage => (
            "管理".to_string(),
            "添加仓库和项目组，维护工作区的基础配置。".to_string(),
        ),
    };
    let title_block = view()
        .gap_1()
        .child(
            text(title)
                .text_size(px(28.0))
                .font_weight(FontWeight(700))
                .text_color(move || theme().foreground),
        )
        .child(
            text(subtitle)
                .text_size(px(13.0))
                .text_color(move || theme().muted_foreground),
        );
    if snapshot.tab == Tab::Status {
        view()
            .gap_3()
            .child(title_block)
            .child(header_actions(state))
    } else {
        view()
            .flex_row()
            .items_start()
            .justify_between()
            .gap_4()
            .child(title_block)
            .child(header_actions(state))
    }
}

fn header_actions(state: Signal<UiState>) -> impl IntoElement {
    when(
        move || state.get().tab == Tab::Status && state.get().selected_feature.is_some(),
        move || {
            view()
                .flex_row()
                .gap_2()
                .items_center()
                .child(secondary_button("刷新本地", move || {
                    refresh_status(state, false)
                }))
                .child(secondary_button("刷新远端", move || {
                    refresh_status(state, true)
                }))
                .child(ghost_button("VS Code", move || open_code(state)))
                .child(ghost_button("目录", move || open_folder(state)))
                .child(danger_button(
                    if state.get().confirm_remove {
                        "确认删除"
                    } else {
                        "删除"
                    },
                    move || {
                        if state.get().confirm_remove {
                            remove_feature(state);
                        } else {
                            state.update(|s| s.confirm_remove = true);
                        }
                    },
                ))
                .child(when(
                    move || state.get().confirm_remove,
                    move || {
                        check_box(
                            state.get().force_remove,
                            "丢弃未提交改动",
                            move || {
                                state.update(|s| s.force_remove = !s.force_remove);
                            },
                        )
                    },
                ))
        },
    )
    .otherwise(move || {
        when(
            move || matches!(state.get().tab, Tab::New | Tab::History | Tab::Manage),
            move || {
                view()
                    .flex_row()
                    .gap_2()
                    .child(secondary_button("返回", move || {
                        state.update(|s| s.tab = Tab::Welcome);
                    }))
            },
        )
    })
}

fn welcome_view(state: Signal<UiState>) -> impl IntoElement {
    scroll()
        .flex_1()
        .gap_5()
        .child(card(
            "开始一个功能",
            Some("三步把多个仓库聚合成一个功能工作区。"),
            view()
                .gap_4()
                .child(
                    view()
                        .flex_row()
                        .gap_3()
                        .child(step_card(
                            "1",
                            "选择项目组和功能名",
                            "功能会放进 <项目组>/<功能名> 目录。",
                        ))
                        .child(step_card(
                            "2",
                            "勾选仓库和基线",
                            "每个仓库会创建同名分支的 worktree。",
                        ))
                        .child(step_card(
                            "3",
                            "确认并创建",
                            "自动预检，创建后直接打开 VS Code。",
                        )),
                )
                .child(
                    view()
                        .flex_row()
                        .gap_2()
                        .child(primary_button("新建功能", state, move || {
                            state.update(|s| {
                                s.tab = Tab::New;
                                s.reset_form();
                            });
                        }))
                        .child(secondary_button("历史体检", move || {
                            state.update(|s| s.tab = Tab::History);
                            refresh_scan(state);
                        })),
                ),
        ))
        .child(when(
            move || !state.get().features.is_empty(),
            move || {
                card(
                    "最近功能",
                    Some("选择已有功能查看仓库状态和合并矩阵。"),
                    view().gap_1().child(each(
                        move || state.get().features.clone(),
                        |feature: &FeatureSummary| feature.id.clone(),
                        move |feature, _| {
                            let feature = feature.get();
                            let id = feature.id.clone();
                            button()
                                .w_full()
                                .on_press(move || {
                                    state.update(|s| {
                                        s.selected_feature = Some(id.clone());
                                        s.tab = Tab::Status;
                                        s.status = None;
                                        s.matrix = None;
                                    });
                                    refresh_status(state, false);
                                })
                                .px_3()
                                .py_2()
                                .rounded(move || theme().radius)
                                .hover(|style| style.bg(move || theme().accent.opacity(0.35)))
                                .child(
                                    view()
                                        .flex_row()
                                        .items_center()
                                        .justify_between()
                                        .child(
                                            view()
                                                .gap_1()
                                                .child(
                                                    text(feature.feature.clone())
                                                        .text_size(px(13.0))
                                                        .font_weight(FontWeight(600)),
                                                )
                                                .child(
                                                    text(feature.branch.clone())
                                                        .text_size(px(11.0))
                                                        .text_color(move || {
                                                            theme().muted_foreground
                                                        }),
                                                ),
                                        )
                                        .child(badge(
                                            format!("{} 个仓库", feature.repo_count),
                                            Tone::Neutral,
                                        )),
                                )
                        },
                    )),
                )
            },
        ))
}

fn step_card(number: &'static str, title: &'static str, body: &'static str) -> impl IntoElement {
    view()
        .flex_1()
        .p_4()
        .gap_2()
        .rounded(move || theme().radius)
        .bg(move || theme().muted)
        .child(
            view()
                .size(px(26.0))
                .rounded_full()
                .bg(move || theme().primary)
                .items_center()
                .justify_center()
                .child(
                    text(number)
                        .text_size(px(12.0))
                        .font_weight(FontWeight(700))
                        .text_color(move || theme().primary_foreground),
                ),
        )
        .child(text(title).text_size(px(13.0)).font_weight(FontWeight(600)))
        .child(
            text(body)
                .text_size(px(11.0))
                .text_color(move || theme().muted_foreground),
        )
}

fn new_tab(state: Signal<UiState>) -> impl IntoElement {
    scroll()
        .flex_1()
        .gap_5()
        .child(card(
            "1  基本信息",
            Some("选择项目组、功能名和统一分支。"),
            view()
                .gap_4()
                .child(
                    view()
                        .flex_row()
                        .gap_4()
                        .child(
                            view()
                                .w(px(220.0))
                                .gap_2()
                                .child(label("项目组"))
                                .child(form_group_select(state)),
                        )
                        .child(
                            view()
                                .flex_1()
                                .gap_2()
                                .child(label("功能名"))
                                .child(text_input(
                                    move || state.get().new_feature.clone(),
                                    move |value| {
                                        update_and_replan(state, |s| {
                                            s.new_feature = value.clone();
                                            if !s.new_branch_touched {
                                                s.new_branch = feature_branch(&s.config, &value);
                                            }
                                        });
                                    },
                                    "例如 mail-20261211",
                                )),
                        )
                        .child(
                            view()
                                .flex_1()
                                .gap_2()
                                .child(label("统一分支"))
                                .child(text_input(
                                    move || state.get().new_branch.clone(),
                                    move |value| {
                                        update_and_replan(state, |s| {
                                            s.new_branch = value;
                                            s.new_branch_touched = true;
                                        });
                                    },
                                    "例如 hewei/mail-20261211",
                                )),
                        ),
                )
                .child(
                    view()
                        .flex_row()
                        .gap_5()
                        .child(check_box(state.get().fetch, "创建前 fetch", move || {
                            update_and_replan(state, |s| s.fetch = !s.fetch);
                        }))
                        .child(check_box(
                            state.get().open_code,
                            "创建后打开 VS Code",
                            move || {
                                update_and_replan(state, |s| s.open_code = !s.open_code);
                            },
                        )),
                ),
        ))
        .child(card(
            "2  选择仓库",
            Some("勾选参与本功能的仓库；每个仓库会创建同名分支的 worktree。"),
            repo_selector(state),
        ))
        .child(plan_view(state))
}

fn form_group_select(state: Signal<UiState>) -> impl IntoElement {
    select()
        .items(
            state
                .get()
                .config
                .groups
                .iter()
                .map(|group| SelectItem::new(group.id.clone(), group.name.clone()))
                .collect::<Vec<_>>(),
        )
        .value(move || state.get().selected_group.clone().map(SharedString::from))
        .on_change(move |next: &Option<SharedString>| {
            let Some(group) = next.as_ref().map(|value| value.to_string()) else {
                return;
            };
            state.update(|s| {
                s.selected_group = Some(group);
                s.selected_feature = None;
                s.status = None;
                s.matrix = None;
                s.reset_form();
            });
        })
        .offset(px(4.0))
        .popup_style(|style| {
            style
                .p_1()
                .rounded(move || theme().radius)
                .border_1()
                .border_color(move || theme().border)
                .bg(move || theme().popover)
                .shadow_md()
        })
        .item_class("rounded-md px-2 py-2 text-sm focus:bg-accent selected:font-medium")
        .accessibility_label("项目组")
        .trigger(
            view()
                .h(px(36.0))
                .px_3()
                .flex_row()
                .items_center()
                .justify_between()
                .rounded(move || theme().radius)
                .border_1()
                .border_color(move || theme().input)
                .bg(move || theme().background)
                .child(
                    text(move || {
                        let snapshot = state.get();
                        snapshot
                            .selected_group
                            .as_ref()
                            .and_then(|id| snapshot.config.group(id))
                            .map(|group| group.name.clone())
                            .unwrap_or_else(|| "选择项目组".to_string())
                    })
                    .text_size(px(13.0))
                    .text_color(move || theme().foreground),
                )
                .child(chevron()),
        )
}

fn update_and_replan(state: Signal<UiState>, edit: impl FnOnce(&mut UiState)) {
    state.update(|s| {
        edit(s);
        s.plan = build_request(s)
            .ok()
            .and_then(|request| preflight(&s.config, &request).ok());
    });
}

fn repo_selector(state: Signal<UiState>) -> impl IntoElement {
    view()
        .gap_2()
        .child(
            view()
                .flex_row()
                .items_center()
                .gap_3()
                .px_3()
                .py_2()
                .rounded(move || theme().radius)
                .bg(move || theme().muted)
                .child(view().w(px(24.0)))
                .child(
                    view().flex_1().child(
                        text("仓库")
                            .text_size(px(11.0))
                            .font_weight(FontWeight(600))
                            .text_color(move || theme().muted_foreground),
                    ),
                )
                .child(
                    text("基线")
                        .w(px(150.0))
                        .text_size(px(11.0))
                        .font_weight(FontWeight(600))
                        .text_color(move || theme().muted_foreground),
                )
                .child(
                    text("单独分支")
                        .w(px(200.0))
                        .text_size(px(11.0))
                        .font_weight(FontWeight(600))
                        .text_color(move || theme().muted_foreground),
                )
                .child(
                    text("状态")
                        .w(px(90.0))
                        .text_size(px(11.0))
                        .font_weight(FontWeight(600))
                        .text_color(move || theme().muted_foreground),
                ),
        )
        .child(each(
            move || group_repos(&state.get()),
            |repo: &Repo| repo.name.clone(),
            move |repo, _| repo_row(state, repo.get()),
        ))
}

fn repo_row(state: Signal<UiState>, repo: Repo) -> impl IntoElement {
    let name = repo.name.clone();
    let checked = state.get().selected_repos.contains(&name);
    let plan = state
        .get()
        .plan
        .as_ref()
        .and_then(|plan| plan.repos.iter().find(|item| item.name == name).cloned());
    let (action_label, tone) = plan
        .as_ref()
        .map(|item| plan_action(&item.action))
        .unwrap_or(("待预检", Tone::Neutral));
    let error = plan
        .as_ref()
        .map(|item| item.errors.join("；"))
        .unwrap_or_default();
    view()
        .flex_row()
        .items_center()
        .gap_3()
        .px_3()
        .py_2()
        .border_b_1()
        .border_color(move || theme().border)
        .hover(|style| style.bg(move || theme().accent.opacity(0.35)))
        .child(check_box_icon(checked, "选择仓库", {
            let name = name.clone();
            move || {
                update_and_replan(state, |s| {
                    if !s.selected_repos.remove(&name) {
                        s.selected_repos.insert(name.clone());
                    }
                });
            }
        }))
        .child(
            view()
                .flex_1()
                .gap_1()
                .child(
                    text(name.clone())
                        .text_size(px(14.0))
                        .font_weight(FontWeight(600))
                        .text_color(move || theme().foreground),
                )
                .child(
                    text(repo.path.display().to_string())
                        .text_size(px(11.0))
                        .text_color(move || theme().muted_foreground),
                )
                .child(when(
                    {
                        let has_error = !error.is_empty();
                        move || has_error
                    },
                    {
                        let error = error.clone();
                        move || {
                            text(error.clone())
                                .text_size(px(11.0))
                                .text_color(move || theme().destructive)
                        }
                    },
                )),
        )
        .child(base_select(state, name.clone()))
        .child(view().w(px(200.0)).child(text_input(
            {
                let name = name.clone();
                move || {
                    state
                        .get()
                        .repo_branches
                        .get(&name)
                        .cloned()
                        .unwrap_or_default()
                }
            },
            {
                let name = name.clone();
                move |value| {
                    update_and_replan(state, |s| {
                        s.repo_branches.insert(name.clone(), value);
                    });
                }
            },
            "留空则使用统一分支",
        )))
        .child(view().w(px(90.0)).child(badge(action_label, tone)))
}

fn base_select(state: Signal<UiState>, repo_name: String) -> impl IntoElement {
    let items = state
        .get()
        .branches
        .get(&repo_name)
        .cloned()
        .unwrap_or_default()
        .into_iter()
        .map(|branch| SelectItem::new(branch.name.clone(), branch.name))
        .collect::<Vec<_>>();
    select()
        .items(items)
        .value({
            let repo_name = repo_name.clone();
            move || {
                state
                    .get()
                    .repo_bases
                    .get(&repo_name)
                    .cloned()
                    .map(SharedString::from)
            }
        })
        .on_change({
            let repo_name = repo_name.clone();
            move |next: &Option<SharedString>| {
                let Some(value) = next.as_ref() else {
                    return;
                };
                update_and_replan(state, |s| {
                    s.repo_bases.insert(repo_name.clone(), value.to_string());
                });
            }
        })
        .offset(px(4.0))
        .popup_style(|style| {
            style
                .p_1()
                .rounded(move || theme().radius)
                .border_1()
                .border_color(move || theme().border)
                .bg(move || theme().popover)
                .shadow_md()
        })
        .item_class("rounded-md px-2 py-2 text-sm focus:bg-accent selected:font-medium")
        .accessibility_label("基线分支")
        .trigger(
            view()
                .h(px(34.0))
                .w(px(150.0))
                .px_3()
                .flex_row()
                .items_center()
                .justify_between()
                .rounded(move || theme().radius)
                .border_1()
                .border_color(move || theme().input)
                .bg(move || theme().background)
                .child(
                    text(move || {
                        state
                            .get()
                            .repo_bases
                            .get(&repo_name)
                            .cloned()
                            .unwrap_or_else(|| "选择基线".to_string())
                    })
                    .text_size(px(12.0))
                    .text_color(move || theme().foreground),
                )
                .child(chevron()),
        )
}

fn plan_view(state: Signal<UiState>) -> impl IntoElement {
    when(
        move || state.get().plan.is_some(),
        move || {
            let plan = state.get().plan.clone().unwrap();
            card(
                "3  确认创建",
                Some("自动预检结果；有阻止项时不能创建。"),
                view()
                    .gap_3()
                    .child(
                        view()
                            .flex_row()
                            .items_center()
                            .gap_2()
                            .child(badge(
                                if plan.can_create {
                                    "可以创建"
                                } else {
                                    "存在阻止项"
                                },
                                if plan.can_create {
                                    Tone::Success
                                } else {
                                    Tone::Danger
                                },
                            ))
                            .child(
                                text(format!("将创建 {} 个 worktree", plan.repos.len()))
                                    .text_size(px(12.0))
                                    .text_color(move || theme().muted_foreground),
                            )
                            .child(
                                text(plan.branch.clone())
                                    .text_size(px(12.0))
                                    .text_color(move || theme().muted_foreground),
                            ),
                    )
                    .child(each(
                        move || plan.repos.clone(),
                        |repo: &feat_core::feature::RepoPreflight| repo.name.clone(),
                        |repo, _| {
                            let repo = repo.get();
                            let (label, tone) = plan_action(&repo.action);
                            view()
                                .flex_row()
                                .items_center()
                                .gap_3()
                                .py_1()
                                .child(
                                    text(repo.name.clone())
                                        .w(px(180.0))
                                        .text_size(px(13.0))
                                        .text_color(move || theme().foreground),
                                )
                                .child(badge(label, tone))
                                .child(
                                    text(repo.errors.join("；"))
                                        .text_size(px(11.0))
                                        .text_color(move || theme().destructive),
                                )
                        },
                    ))
                    .child(
                        view()
                            .flex_row()
                            .justify_end()
                            .gap_2()
                            .child(create_button(state)),
                    ),
            )
        },
    )
    .otherwise(move || {
        card(
            "3  确认创建",
            Some("填写功能名并选择仓库后会自动预检。"),
            view().gap_2().child(
                text("还没有可创建的内容")
                    .text_size(px(13.0))
                    .text_color(move || theme().muted_foreground),
            ),
        )
    })
}

fn create_button(state: Signal<UiState>) -> impl IntoElement {
    button()
        .disabled(move || {
            state.get().busy
                || !state
                    .get()
                    .plan
                    .as_ref()
                    .is_some_and(|plan| plan.can_create)
        })
        .disabled_style(|style| style.opacity(0.4))
        .on_press(move || create_feature(state))
        .px_5()
        .py_2()
        .rounded(move || theme().radius)
        .bg(move || theme().primary)
        .hover(|style| style.bg(move || theme().primary.opacity(0.9)))
        .child(
            text("创建")
                .text_size(px(13.0))
                .font_weight(FontWeight(600))
                .text_color(move || theme().primary_foreground),
        )
}

fn status_tab(state: Signal<UiState>) -> impl IntoElement {
    when(
        move || state.get().selected_feature.is_some(),
        move || {
            scroll()
                .flex_1()
                .gap_5()
                .child(stat_row(state))
                .child(card(
                    "仓库状态",
                    Some("每个仓库的当前分支、与远端的差距和未提交文件。"),
                    status_table(state),
                ))
                .child(card(
                    "推送 / 合并矩阵",
                    Some("以远端功能分支为准，对比 origin/dev、test、pre、master。"),
                    matrix_table(state),
                ))
        },
    )
    .otherwise(|| empty_state("还没有选择功能", "从左侧选择一个功能工作区，或新建一个。"))
}

fn stat_row(state: Signal<UiState>) -> impl IntoElement {
    let dirty = state
        .get()
        .status
        .as_ref()
        .map(|status| status.repos.iter().map(|repo| repo.dirty).sum::<usize>())
        .unwrap_or(0);
    let unpushed = state
        .get()
        .matrix
        .as_ref()
        .map(|matrix| matrix.repos.iter().map(|repo| repo.unpushed).sum::<usize>())
        .unwrap_or(0);
    view()
        .flex_row()
        .gap_4()
        .child(stat_card(
            "仓库",
            state
                .get()
                .status
                .as_ref()
                .map(|status| status.repos.len())
                .unwrap_or(0)
                .to_string(),
            Tone::Primary,
        ))
        .child(stat_card(
            "未提交",
            dirty.to_string(),
            if dirty > 0 {
                Tone::Warning
            } else {
                Tone::Success
            },
        ))
        .child(stat_card(
            "未推送",
            unpushed.to_string(),
            if unpushed > 0 {
                Tone::Danger
            } else {
                Tone::Success
            },
        ))
}

fn stat_card(label_text: &'static str, value: String, tone: Tone) -> View {
    surface()
        .flex_1()
        .p_4()
        .gap_1()
        .child(
            text(value)
                .text_size(px(28.0))
                .font_weight(FontWeight(700))
                .text_color(tone_color(tone)),
        )
        .child(
            text(label_text)
                .text_size(px(12.0))
                .text_color(move || theme().muted_foreground),
        )
}

fn status_table(state: Signal<UiState>) -> impl IntoElement {
    view()
        .gap_1()
        .child(table_head(&[
            ("仓库", 200.0),
            ("分支", 260.0),
            ("同步", 150.0),
            ("未提交", 110.0),
            ("最后提交", 120.0),
        ]))
        .child(each(
            move || {
                state
                    .get()
                    .status
                    .as_ref()
                    .map(|status| status.repos.clone())
                    .unwrap_or_default()
            },
            |repo: &feat_core::feature::RepoStatus| repo.name.clone(),
            |repo, _| {
                let repo = repo.get();
                let sync = if repo.ahead == 0 && repo.behind == 0 {
                    "已同步".to_string()
                } else {
                    format!("领先 {} / 落后 {}", repo.ahead, repo.behind)
                };
                let (dirty_label, dirty_tone) = if repo.dirty > 0 {
                    (format!("{} 个文件", repo.dirty), Tone::Warning)
                } else {
                    ("干净".to_string(), Tone::Neutral)
                };
                view()
                    .flex_row()
                    .items_center()
                    .gap_3()
                    .px_3()
                    .py_2()
                    .border_b_1()
                    .border_color(move || theme().border)
                    .hover(|style| style.bg(move || theme().accent.opacity(0.35)))
                    .child(table_cell(repo.name.clone(), 200.0, true))
                    .child(table_cell(repo.branch.clone(), 260.0, false))
                    .child(table_cell(sync, 150.0, false))
                    .child(view().w(px(110.0)).child(badge(dirty_label, dirty_tone)))
                    .child(table_cell_muted(repo.last_date.clone(), 120.0))
                    .child(
                        text(repo.error.clone().unwrap_or_default())
                            .text_size(px(10.0))
                            .text_color(move || theme().destructive),
                    )
            },
        ))
}

fn matrix_table(state: Signal<UiState>) -> impl IntoElement {
    view()
        .gap_1()
        .child(table_head(&[
            ("仓库", 180.0),
            ("未推送", 90.0),
            ("dev", 110.0),
            ("test", 110.0),
            ("pre", 110.0),
            ("master", 110.0),
        ]))
        .child(each(
            move || {
                state
                    .get()
                    .matrix
                    .as_ref()
                    .map(|matrix| matrix.repos.clone())
                    .unwrap_or_default()
            },
            |repo: &feat_core::matrix::RepoMatrix| repo.name.clone(),
            |repo, _| {
                let repo = repo.get();
                let envs = repo.envs.clone();
                let remote = repo.remote_tip.is_some();
                let (unpushed_label, unpushed_tone) = if repo.unpushed > 0 {
                    (format!("{} 个", repo.unpushed), Tone::Danger)
                } else {
                    ("已推送".to_string(), Tone::Success)
                };
                view()
                    .flex_row()
                    .items_center()
                    .gap_3()
                    .px_3()
                    .py_2()
                    .border_b_1()
                    .border_color(move || theme().border)
                    .hover(|style| style.bg(move || theme().accent.opacity(0.35)))
                    .child(table_cell(repo.name.clone(), 180.0, true))
                    .child(
                        view()
                            .w(px(90.0))
                            .child(badge(unpushed_label, unpushed_tone)),
                    )
                    .child(env_badge(&envs, "dev", remote, 110.0))
                    .child(env_badge(&envs, "test", remote, 110.0))
                    .child(env_badge(&envs, "pre", remote, 110.0))
                    .child(env_badge(&envs, "master", remote, 110.0))
            },
        ))
}

fn env_badge(
    envs: &[feat_core::matrix::EnvStatus],
    name: &str,
    remote_exists: bool,
    width: f32,
) -> impl IntoElement {
    let (label, tone) = match envs.iter().find(|env| env.name == name) {
        None => ("-".to_string(), Tone::Neutral),
        Some(env) if !env.exists => ("-".to_string(), Tone::Neutral),
        Some(_) if !remote_exists => ("未推送".to_string(), Tone::Danger),
        Some(env) if env.merged => ("已合并".to_string(), Tone::Success),
        Some(env) => (format!("差 {}", env.missing), Tone::Warning),
    };
    view().w(px(width)).child(badge(label, tone))
}

fn history_tab(state: Signal<UiState>) -> impl IntoElement {
    card(
        "历史 worktree 体检",
        Some("只读扫描；接管和清理请使用 feat adopt / feat clean --apply。"),
        view()
            .gap_3()
            .child(
                view()
                    .flex_row()
                    .items_center()
                    .gap_2()
                    .child(secondary_button("重新扫描", move || {
                        refresh_scan(state)
                    }))
                    .child(when(
                        move || state.get().scan.is_some(),
                        move || {
                            let scan = state.get().scan.clone().unwrap();
                            view()
                                .flex_row()
                                .gap_2()
                                .child(badge(
                                    format!("未登记 {}", scan.unregistered),
                                    if scan.unregistered > 0 {
                                        Tone::Warning
                                    } else {
                                        Tone::Success
                                    },
                                ))
                                .child(badge(
                                    format!("失效登记 {}", scan.stale.len()),
                                    if scan.stale.is_empty() {
                                        Tone::Success
                                    } else {
                                        Tone::Danger
                                    },
                                ))
                        },
                    )),
            )
            .child(when(
                move || state.get().scan.is_some(),
                move || {
                    view()
                        .gap_1()
                        .child(table_head(&[
                            ("仓库", 140.0),
                            ("分支", 240.0),
                            ("未提交", 80.0),
                            ("登记", 160.0),
                            ("路径", 360.0),
                        ]))
                        .child(each(
                            move || {
                                state
                                    .get()
                                    .scan
                                    .as_ref()
                                    .map(|scan| scan.rows.clone())
                                    .unwrap_or_default()
                            },
                            |row: &feat_core::scan::WorktreeRow| row.path.display().to_string(),
                            |row, _| {
                                let row = row.get();
                                let (dirty_label, dirty_tone) = if row.dirty > 0 {
                                    (row.dirty.to_string(), Tone::Warning)
                                } else {
                                    ("0".to_string(), Tone::Neutral)
                                };
                                view()
                                    .flex_row()
                                    .items_center()
                                    .gap_3()
                                    .px_3()
                                    .py_2()
                                    .border_b_1()
                                    .border_color(move || theme().border)
                                    .hover(|style| style.bg(move || theme().accent.opacity(0.35)))
                                    .child(table_cell(row.repo.clone(), 140.0, true))
                                    .child(table_cell(
                                        row.branch
                                            .clone()
                                            .unwrap_or_else(|| "(detached)".to_string()),
                                        240.0,
                                        false,
                                    ))
                                    .child(view().w(px(80.0)).child(badge(dirty_label, dirty_tone)))
                                    .child(table_cell(
                                        row.registered.clone().unwrap_or_else(|| "-".to_string()),
                                        160.0,
                                        false,
                                    ))
                                    .child(table_cell_muted(row.path.display().to_string(), 360.0))
                            },
                        ))
                },
            )),
    )
}

fn manage_tab(state: Signal<UiState>) -> impl IntoElement {
    scroll()
        .flex_1()
        .gap_5()
        .child(
            view().flex_row().gap_5().items_start().child(card(
                "新建项目组",
                Some("组 id 用小写英文；功能会放在该组目录下。"),
                view()
                    .gap_3()
                    .child(text_input(
                        move || state.get().new_group_id.clone(),
                        move |value| state.update(|s| s.new_group_id = value),
                        "组 id，例如 im",
                    ))
                    .child(text_input(
                        move || state.get().new_group_name.clone(),
                        move |value| state.update(|s| s.new_group_name = value),
                        "显示名，例如 书谱 IM",
                    ))
                    .child(
                        view()
                            .gap_2()
                            .child(label("选择仓库"))
                            .child(repo_toggles(state)),
                    )
                    .child(primary_button("创建项目组", state, move || {
                        add_group(state)
                    })),
            )),
        )
        .child(
            view().flex_row().gap_5().items_start().child(card(
                "添加仓库",
                Some("路径必须是已存在的 git 仓库。"),
                view()
                    .gap_3()
                    .child(text_input(
                        move || state.get().new_repo_name.clone(),
                        move |value| state.update(|s| s.new_repo_name = value),
                        "仓库名，例如 im-web-client",
                    ))
                    .child(
                        view()
                            .flex_row()
                            .gap_2()
                            .items_center()
                            .child(view().flex_1().child(text_input(
                                move || state.get().new_repo_path.clone(),
                                move |value| state.update(|s| s.new_repo_path = value),
                                "仓库绝对路径",
                            )))
                            .child(secondary_button("浏览…", move || pick_folder(state))),
                    )
                    .child(text_input(
                        move || state.get().new_repo_base.clone(),
                        move |value| state.update(|s| s.new_repo_base = value),
                        "默认基线，例如 dev",
                    ))
                    .child(
                        view()
                            .gap_2()
                            .child(label("加入项目组"))
                            .child(group_toggles(state)),
                    )
                    .child(primary_button("添加仓库", state, move || {
                        add_repo(state)
                    })),
            )),
        )
        .child(card(
            "当前项目组",
            None,
            view().gap_1().child(each(
                move || state.get().config.groups.clone(),
                |group: &feat_core::config::Group| group.id.clone(),
                |group, _| {
                    let group = group.get();
                    view()
                        .flex_row()
                        .items_center()
                        .gap_3()
                        .py_2()
                        .child(
                            text(group.id.clone())
                                .w(px(80.0))
                                .text_size(px(13.0))
                                .font_weight(FontWeight(600)),
                        )
                        .child(
                            text(group.name.clone())
                                .w(px(200.0))
                                .text_size(px(13.0))
                                .text_color(move || theme().foreground),
                        )
                        .child(
                            text(format!("{} 个仓库", group.repos.len()))
                                .text_size(px(12.0))
                                .text_color(move || theme().muted_foreground),
                        )
                },
            )),
        ))
}

fn group_toggles(state: Signal<UiState>) -> impl IntoElement {
    view().flex_row().gap_2().child(each(
        move || state.get().config.groups.clone(),
        |group: &feat_core::config::Group| group.id.clone(),
        move |group, _| {
            let group = group.get();
            let id = group.id.clone();
            let selected = state.get().new_repo_groups.contains(&id);
            chip(group.name.clone(), selected, move || {
                state.update(|s| {
                    if !s.new_repo_groups.remove(&id) {
                        s.new_repo_groups.insert(id.clone());
                    }
                });
            })
        },
    ))
}

fn repo_toggles(state: Signal<UiState>) -> impl IntoElement {
    view().flex_row().gap_2().child(each(
        move || state.get().config.repos.clone(),
        |repo: &Repo| repo.name.clone(),
        move |repo, _| {
            let repo = repo.get();
            let name = repo.name.clone();
            let selected = state.get().new_group_repos.contains(&name);
            chip(repo.name.clone(), selected, move || {
                state.update(|s| {
                    if !s.new_group_repos.remove(&name) {
                        s.new_group_repos.insert(name.clone());
                    }
                });
            })
        },
    ))
}

fn chip(label_text: String, selected: bool, on_press: impl Fn() + 'static) -> impl IntoElement {
    button()
        .selected(selected)
        .on_press(on_press)
        .px_3()
        .py_1()
        .rounded_full()
        .border_1()
        .border_color(move || {
            if selected {
                theme().primary
            } else {
                theme().border
            }
        })
        .bg(move || {
            if selected {
                theme().primary
            } else {
                theme().background
            }
        })
        .child(
            text(label_text)
                .text_size(px(12.0))
                .font_weight(FontWeight(500))
                .text_color(move || {
                    if selected {
                        theme().primary_foreground
                    } else {
                        theme().foreground
                    }
                }),
        )
}

fn surface() -> View {
    view()
        .bg(move || theme().card)
        .rounded(move || theme().radius)
        .border_1()
        .border_color(move || theme().border)
        .shadow_sm()
}

fn card(title: &'static str, subtitle: Option<&'static str>, body: impl IntoElement) -> View {
    let mut header = view().gap_1().child(
        text(title)
            .text_size(px(18.0))
            .font_weight(FontWeight(600))
            .text_color(move || theme().foreground),
    );
    if let Some(subtitle) = subtitle {
        header = header.child(
            text(subtitle)
                .text_size(px(13.0))
                .text_color(move || theme().muted_foreground),
        );
    }
    surface().p_5().gap_4().child(header).child(body)
}

fn label(text_value: &'static str) -> impl IntoElement {
    text(text_value)
        .text_size(px(12.0))
        .font_weight(FontWeight(500))
        .text_color(move || theme().muted_foreground)
}

fn text_input(
    value: impl Fn() -> String + 'static,
    on_change: impl Fn(String) + 'static,
    placeholder: &'static str,
) -> impl IntoElement {
    input()
        .value(move || value())
        .on_change(move |text: &str| on_change(text.to_string()))
        .placeholder(placeholder)
        .text_size(px(13.0))
        .h(px(36.0))
        .px_3()
        .rounded(move || theme().radius)
        .border_1()
        .border_color(move || theme().input)
        .bg(move || theme().background)
        .text_color(move || theme().foreground)
}

fn check_box(
    checked: bool,
    label_text: &'static str,
    on_press: impl Fn() + 'static,
) -> impl IntoElement {
    button()
        .on_press(on_press)
        .accessibility_label(label_text)
        .child(
            view()
                .flex_row()
                .items_center()
                .gap_2()
                .child(
                    view()
                        .size(px(16.0))
                        .rounded_sm()
                        .border_1()
                        .border_color(move || {
                            if checked {
                                theme().primary
                            } else {
                                theme().input
                            }
                        })
                        .bg(move || {
                            if checked {
                                theme().primary
                            } else {
                                theme().background
                            }
                        })
                        .items_center()
                        .justify_center()
                        .child(when(
                            move || checked,
                            || {
                                view()
                                    .size(px(7.0))
                                    .rounded_sm()
                                    .bg(move || theme().primary_foreground)
                            },
                        )),
                )
                .child(
                    text(label_text)
                        .text_size(px(13.0))
                        .text_color(move || theme().foreground),
                ),
        )
}

fn check_box_icon(
    checked: bool,
    label_text: &'static str,
    on_press: impl Fn() + 'static,
) -> impl IntoElement {
    button()
        .on_press(on_press)
        .accessibility_label(label_text)
        .child(
            view()
                .size(px(16.0))
                .rounded_sm()
                .border_1()
                .border_color(move || {
                    if checked {
                        theme().primary
                    } else {
                        theme().input
                    }
                })
                .bg(move || {
                    if checked {
                        theme().primary
                    } else {
                        theme().background
                    }
                })
                .items_center()
                .justify_center()
                .child(when(
                    move || checked,
                    || {
                        view()
                            .size(px(7.0))
                            .rounded_sm()
                            .bg(move || theme().primary_foreground)
                    },
                )),
        )
}

fn chevron() -> impl IntoElement {
    view()
        .w(px(7.0))
        .h(px(7.0))
        .border_r_1()
        .border_b_1()
        .border_color(move || theme().muted_foreground)
        .rotate(Radians(0.785398))
}

fn tone_color(tone: Tone) -> AdaptiveColor {
    match tone {
        Tone::Neutral => theme().muted_foreground,
        Tone::Primary => theme().primary,
        Tone::Success => theme().color("success").unwrap_or(theme().muted_foreground),
        Tone::Warning => theme().color("warning").unwrap_or(theme().muted_foreground),
        Tone::Danger => theme().destructive,
    }
}

fn badge(label_text: impl Into<String>, tone: Tone) -> impl IntoElement {
    let color = tone_color(tone);
    view()
        .px_2()
        .py_1()
        .rounded_full()
        .bg(color.opacity(0.12))
        .child(
            text(label_text.into())
                .text_size(px(11.0))
                .font_weight(FontWeight(500))
                .text_color(color),
        )
}

fn plan_action(action: &str) -> (&'static str, Tone) {
    match action {
        "create" => ("新建", Tone::Primary),
        "reuse" => ("复用", Tone::Success),
        "track" => ("跟踪", Tone::Success),
        "skip" => ("已存在", Tone::Neutral),
        _ => ("阻止", Tone::Danger),
    }
}

fn table_head(cells: &[(&'static str, f32)]) -> impl IntoElement {
    let mut row = view()
        .flex_row()
        .items_center()
        .gap_3()
        .px_3()
        .py_2()
        .rounded(move || theme().radius)
        .bg(move || theme().muted);
    for (label_text, width) in cells {
        row = row.child(
            text(*label_text)
                .w(px(*width))
                .text_size(px(11.0))
                .font_weight(FontWeight(600))
                .text_color(move || theme().muted_foreground),
        );
    }
    row
}

fn table_cell(value: String, width: f32, strong: bool) -> impl IntoElement {
    text(value)
        .w(px(width))
        .text_size(px(13.0))
        .font_weight(if strong {
            FontWeight(600)
        } else {
            FontWeight(400)
        })
        .text_color(move || theme().foreground)
}

fn table_cell_muted(value: String, width: f32) -> impl IntoElement {
    text(value)
        .w(px(width))
        .text_size(px(12.0))
        .text_color(move || theme().muted_foreground)
}

fn primary_button(
    label_text: &'static str,
    state: Signal<UiState>,
    on_press: impl Fn() + 'static,
) -> impl IntoElement {
    button()
        .disabled(move || state.get().busy)
        .disabled_style(|style| style.opacity(0.4))
        .on_press(on_press)
        .px_4()
        .py_2()
        .rounded(move || theme().radius)
        .bg(move || theme().primary)
        .hover(|style| style.bg(move || theme().primary.opacity(0.9)))
        .child(
            text(label_text)
                .text_size(px(13.0))
                .font_weight(FontWeight(600))
                .text_color(move || theme().primary_foreground),
        )
}

fn secondary_button(label_text: &'static str, on_press: impl Fn() + 'static) -> impl IntoElement {
    button()
        .on_press(on_press)
        .px_3()
        .py_2()
        .rounded(move || theme().radius)
        .bg(move || theme().secondary)
        .hover(|style| style.bg(move || theme().accent))
        .child(
            text(label_text)
                .text_size(px(13.0))
                .font_weight(FontWeight(500))
                .text_color(move || theme().secondary_foreground),
        )
}

fn ghost_button(label_text: &'static str, on_press: impl Fn() + 'static) -> impl IntoElement {
    button()
        .on_press(on_press)
        .px_3()
        .py_2()
        .rounded(move || theme().radius)
        .hover(|style| style.bg(move || theme().accent))
        .child(
            text(label_text)
                .text_size(px(13.0))
                .text_color(move || theme().foreground),
        )
}

fn danger_button(label_text: &'static str, on_press: impl Fn() + 'static) -> impl IntoElement {
    button()
        .on_press(on_press)
        .px_3()
        .py_2()
        .rounded(move || theme().radius)
        .bg(move || theme().destructive)
        .hover(|style| style.bg(move || theme().destructive.opacity(0.9)))
        .child(
            text(label_text)
                .text_size(px(13.0))
                .font_weight(FontWeight(500))
                .text_color(move || theme().primary_foreground),
        )
}

fn block_primary(label_text: &'static str, on_press: impl Fn() + 'static) -> impl IntoElement {
    button()
        .w_full()
        .on_press(on_press)
        .px_3()
        .py_2()
        .rounded(move || theme().radius)
        .bg(move || theme().sidebar_primary)
        .hover(|style| style.bg(move || theme().sidebar_primary.opacity(0.9)))
        .child(
            view().w_full().items_center().child(
                text(label_text)
                    .text_size(px(13.0))
                    .font_weight(FontWeight(600))
                    .text_color(move || theme().sidebar_primary_foreground),
            ),
        )
}

fn block_ghost(label_text: &'static str, on_press: impl Fn() + 'static) -> impl IntoElement {
    button()
        .w_full()
        .on_press(on_press)
        .px_3()
        .py_2()
        .rounded(move || theme().radius)
        .hover(|style| style.bg(move || theme().sidebar_accent))
        .child(
            text(label_text)
                .text_size(px(13.0))
                .text_color(move || theme().sidebar_foreground),
        )
}

fn empty_state(title: &'static str, body: &'static str) -> View {
    surface()
        .flex_1()
        .items_center()
        .justify_center()
        .p_10()
        .gap_2()
        .child(text(title).text_size(px(18.0)).font_weight(FontWeight(600)))
        .child(
            text(body)
                .text_size(px(13.0))
                .text_color(move || theme().muted_foreground),
        )
}

fn banner(state: Signal<UiState>) -> impl IntoElement {
    when(
        move || state.get().error.is_some() || state.get().message.is_some(),
        move || {
            let error = state.get().error.clone();
            let message = state.get().message.clone();
            let is_error = error.is_some();
            let text_value = error.or(message).unwrap_or_default();
            let color = if is_error {
                theme().destructive
            } else {
                theme().color("success").unwrap_or(theme().foreground)
            };
            view()
                .p_3()
                .rounded(move || theme().radius)
                .border_1()
                .border_color(color.opacity(0.25))
                .bg(color.opacity(0.08))
                .child(text(text_value).text_size(px(13.0)).text_color(color))
        },
    )
}

// ---- state and actions -------------------------------------------------

fn build_request(state: &UiState) -> Result<CreateRequest, FeatError> {
    let group = state
        .selected_group
        .clone()
        .ok_or_else(|| FeatError::Validation("请选择项目组".to_string()))?;
    if state.new_feature.trim().is_empty() {
        return Err(FeatError::Validation("请输入功能名".to_string()));
    }
    if state.selected_repos.is_empty() {
        return Err(FeatError::Validation("请至少选择一个仓库".to_string()));
    }
    let repos = state
        .selected_repos
        .iter()
        .map(|name| RepoSpec {
            name: name.clone(),
            base: state.repo_bases.get(name).cloned(),
            branch: state
                .repo_branches
                .get(name)
                .cloned()
                .filter(|value| !value.trim().is_empty()),
        })
        .collect();
    Ok(CreateRequest {
        group,
        feature: state.new_feature.trim().to_string(),
        branch: if state.new_branch.trim().is_empty() {
            None
        } else {
            Some(state.new_branch.trim().to_string())
        },
        repos,
        fetch: state.fetch,
    })
}

fn create_feature(state: Signal<UiState>) {
    let snapshot = state.get();
    let request = match build_request(&snapshot) {
        Ok(request) => request,
        Err(error) => {
            state.update(|s| s.error = Some(error.to_string()));
            return;
        }
    };
    let config = snapshot.config.clone();
    let open_code = snapshot.open_code;
    state.update(|s| {
        s.busy = true;
        s.error = None;
        s.message = None;
    });
    spawn(async move {
        let result = feat_core::feature::create(&config, &request);
        match result {
            Ok(result) => {
                let workspace = result.workspace.clone();
                let id = result.meta.as_ref().map(|meta| meta.feature_ref().id());
                state.update(|s| {
                    s.busy = false;
                    s.features = list_features(&s.config).unwrap_or_default();
                    s.selected_feature = id.clone();
                    s.tab = Tab::Status;
                    s.confirm_remove = false;
                    s.plan = None;
                    s.message = Some(format!(
                        "已创建 {}（{} 个仓库）",
                        result.dir.display(),
                        result.added.len()
                    ));
                    s.error = if result.ok {
                        None
                    } else {
                        Some("部分仓库创建失败，查看 CLI 输出".to_string())
                    };
                });
                if open_code {
                    let _ = open_path(workspace).await;
                }
                refresh_status(state, false);
            }
            Err(error) => {
                state.update(|s| {
                    s.busy = false;
                    s.error = Some(error.to_string());
                });
            }
        }
    });
}

fn refresh_status(state: Signal<UiState>, refresh_remote: bool) {
    let snapshot = state.get();
    let Some(id) = snapshot.selected_feature.clone() else {
        return;
    };
    let config = snapshot.config.clone();
    state.update(|s| {
        s.busy = true;
        s.error = None;
    });
    spawn(async move {
        let result = (|| -> feat_core::Result<(FeatureStatus, MatrixReport)> {
            let summary = resolve_feature(&config, &id)?;
            let status = feature_status(&config, &summary)?;
            let matrix = matrix::compute(&config, &summary, refresh_remote, &status)?;
            Ok((status, matrix))
        })();
        state.update(|s| {
            s.busy = false;
            match result {
                Ok((status, matrix)) => {
                    s.status = Some(status);
                    s.matrix = Some(matrix);
                    s.error = None;
                }
                Err(error) => s.error = Some(error.to_string()),
            }
        });
    });
}

fn refresh_scan(state: Signal<UiState>) {
    let config = state.get().config.clone();
    state.update(|s| {
        s.busy = true;
        s.error = None;
    });
    spawn(async move {
        let result = scan::scan(&config);
        state.update(|s| {
            s.busy = false;
            match result {
                Ok(report) => s.scan = Some(report),
                Err(error) => s.error = Some(error.to_string()),
            }
        });
    });
}

fn remove_feature(state: Signal<UiState>) {
    let snapshot = state.get();
    let Some(id) = snapshot.selected_feature.clone() else {
        return;
    };
    let config = snapshot.config.clone();
    let force = snapshot.force_remove;
    state.update(|s| {
        s.busy = true;
        s.error = None;
    });
    spawn(async move {
        let result = (|| -> feat_core::Result<()> {
            let summary = resolve_feature(&config, &id)?;
            feat_core::feature::remove(
                &config,
                &summary,
                &feat_core::feature::RemoveOptions {
                    force,
                    keep_branch: false,
                },
            )?;
            Ok(())
        })();
        state.update(|s| {
            s.busy = false;
            match result {
                Ok(()) => {
                    s.selected_feature = None;
                    s.status = None;
                    s.matrix = None;
                    s.confirm_remove = false;
                    s.features = list_features(&s.config).unwrap_or_default();
                    s.message = Some(format!("已删除 {id}"));
                    s.tab = Tab::New;
                }
                Err(error) => s.error = Some(error.to_string()),
            }
        });
    });
}

fn open_code(state: Signal<UiState>) {
    let snapshot = state.get();
    let Some(id) = snapshot.selected_feature.clone() else {
        return;
    };
    spawn(async move {
        if let Ok(summary) = resolve_feature(&snapshot.config, &id) {
            if let Ok(Some(meta)) = load_meta(&summary.dir) {
                if let Ok(workspace) = write_workspace(&summary.dir, &meta) {
                    let _ = open_path(workspace).await;
                }
            }
        }
    });
}

fn open_folder(state: Signal<UiState>) {
    let snapshot = state.get();
    let Some(id) = snapshot.selected_feature.clone() else {
        return;
    };
    spawn(async move {
        if let Ok(summary) = resolve_feature(&snapshot.config, &id) {
            let _ = reveal_path(summary.dir).await;
        }
    });
}

fn pick_folder(state: Signal<UiState>) {
    let picked = pick_paths(OpenDialog::folders().button_label("选择仓库目录"));
    spawn(async move {
        if let Ok(Some(paths)) = picked.await {
            if let Some(path) = paths.first() {
                state.update(|s| s.new_repo_path = path.display().to_string());
            }
        }
    });
}

fn add_repo(state: Signal<UiState>) {
    let snapshot = state.get();
    let name = snapshot.new_repo_name.trim().to_string();
    let path = PathBuf::from(snapshot.new_repo_path.trim());
    let base = snapshot.new_repo_base.trim().to_string();
    if name.is_empty() || path.as_os_str().is_empty() {
        state.update(|s| s.error = Some("仓库名和路径不能为空".to_string()));
        return;
    }
    let git = Git::new(&path);
    if !path.exists() || !git.is_repo() {
        state.update(|s| s.error = Some(format!("不是 git 仓库：{}", path.display())));
        return;
    }
    let groups = snapshot.new_repo_groups.clone();
    let result = Config::mutate(&snapshot.config_path, |config| {
        if config.repo(&name).is_some() {
            return Err(FeatError::Conflict(format!("仓库已存在：{name}")));
        }
        config.repos.push(Repo {
            name: name.clone(),
            path: path.clone(),
            base: if base.is_empty() {
                "dev".to_string()
            } else {
                base.clone()
            },
            env_branches: default_env_branches(),
            is_default: true,
        });
        let groups = if groups.is_empty() {
            config
                .groups
                .first()
                .map(|group| vec![group.id.clone()])
                .unwrap_or_default()
        } else {
            groups.iter().cloned().collect()
        };
        for group_id in groups {
            if let Some(group) = config.group_mut(&group_id) {
                if !group.repos.contains(&name) {
                    group.repos.push(name.clone());
                }
            }
        }
        Ok(())
    });
    state.update(|s| match result {
        Ok(_) => {
            s.reload();
            s.new_repo_name.clear();
            s.new_repo_path.clear();
            s.new_repo_groups.clear();
            s.message = Some(format!("已添加仓库 {name}"));
            s.error = None;
        }
        Err(error) => s.error = Some(error.to_string()),
    });
}

fn add_group(state: Signal<UiState>) {
    let snapshot = state.get();
    let id = snapshot.new_group_id.trim().to_string();
    let name = if snapshot.new_group_name.trim().is_empty() {
        id.clone()
    } else {
        snapshot.new_group_name.trim().to_string()
    };
    let repos: Vec<String> = snapshot.new_group_repos.iter().cloned().collect();
    let result = Config::mutate(&snapshot.config_path, |config| {
        if config.group(&id).is_some() {
            return Err(FeatError::Conflict(format!("项目组已存在：{id}")));
        }
        if !valid_group_id(&id) {
            return Err(FeatError::Validation(format!("项目组 id 不合法：{id}")));
        }
        config.groups.push(feat_core::config::Group {
            id: id.clone(),
            name: name.clone(),
            repos: repos.clone(),
        });
        Ok(())
    });
    state.update(|s| match result {
        Ok(_) => {
            s.reload();
            s.selected_group = Some(id.clone());
            s.new_group_id.clear();
            s.new_group_name.clear();
            s.new_group_repos.clear();
            s.message = Some(format!("已添加项目组 {id}"));
            s.error = None;
        }
        Err(error) => s.error = Some(error.to_string()),
    });
}

#[cfg(test)]
mod theme_tests {
    #[test]
    fn theme_file_parses_and_changes_primary() {
        let theme = nsh_base::Theme::from_json(include_str!("../theme.json"))
            .expect("theme.json should parse");
        let default = nsh_base::Theme::default();
        assert_ne!(
            format!("{:?}", theme.primary),
            format!("{:?}", default.primary)
        );
        assert!(theme.color("success").is_some());
        assert!(theme.color("warning").is_some());
    }
}
