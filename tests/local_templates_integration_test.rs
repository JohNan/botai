use std::fs;
use std::path::Path;
use std::process::Command;
use std::time::Duration;

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use tempfile::tempdir;

use botai::config::Config;
use botai::session::{ProjectSession, PtyConfig, PtySession, SessionRegistry, VtScreen};
use botai::tui::dashboard::DashboardState;
use botai::tui::TuiApp;

fn key(code: KeyCode) -> KeyEvent {
    KeyEvent::new(code, KeyModifiers::NONE)
}

fn toml_path(p: &Path) -> String {
    p.to_string_lossy().replace('\\', "/")
}

fn botai_cmd(cwd: &Path) -> Command {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_botai"));
    cmd.current_dir(cwd)
        .env_remove("BOTAI_REPOS_DIR")
        .env("BOTAI_NO_UPDATE_CHECK", "1");
    cmd
}

fn init_git_repo(path: &Path) {
    fs::create_dir_all(path).expect("create git repo dir");

    let run_git = |args: &[&str]| {
        let out = Command::new("git")
            .args(args)
            .current_dir(path)
            .output()
            .expect("run git");
        assert!(
            out.status.success(),
            "git {:?} failed in {:?}: {}",
            args,
            path,
            String::from_utf8_lossy(&out.stderr)
        );
    };

    run_git(&["init", "-b", "main"]);
    run_git(&["config", "user.name", "Botai Test"]);
    run_git(&["config", "user.email", "test@botai.dev"]);
    fs::write(path.join("README.md"), "# Test Repo\n").expect("write README.md");
    run_git(&["add", "README.md"]);
    run_git(&["commit", "-m", "Initial commit"]);
}

#[test]
fn test_cli_list_merges_local_templates_first_with_badges_and_overrides() {
    let tmp = tempdir().expect("tempdir");
    let cwd = tmp.path().join("workspace");
    fs::create_dir_all(&cwd).expect("create cwd");

    let global_shared_repo = tmp.path().join("global-shared-repo");
    let local_shared_repo = tmp.path().join("local-shared-repo");
    let global_config_path = tmp.path().join("global-config.toml");

    let global_toml = format!(
        r#"
default_agent = "claude"
repos_dir = "{}"

[repos.shared]
url = "{}"

[templates.alpha]
description = "Global Alpha"
repos = ["shared"]

[templates.shared-tpl]
description = "Global Version"
repos = ["shared"]
"#,
        toml_path(&tmp.path().join("repos_cache")),
        toml_path(&global_shared_repo),
    );
    fs::write(&global_config_path, global_toml).expect("write global config");

    let local_toml = format!(
        r#"
[repos.shared]
url = "{}"

[templates.shared-tpl]
description = "Local Override"
repos = ["shared"]

[templates.zebra]
description = "Local Zebra"
repos = ["shared"]
"#,
        toml_path(&local_shared_repo),
    );
    fs::write(cwd.join("botai.toml"), local_toml).expect("write local botai.toml");

    let output = botai_cmd(&cwd)
        .arg("--config")
        .arg(&global_config_path)
        .arg("list")
        .output()
        .expect("run botai list");

    assert!(
        output.status.success(),
        "botai list failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );

    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(
        stdout.contains("Local Template File:"),
        "Expected 'Local Template File:' in stdout:\n{stdout}"
    );

    // Local templates sort first alphabetically, followed by global-only templates
    let shared_pos = stdout
        .find("Template: shared-tpl")
        .expect("shared-tpl should be listed");
    let zebra_pos = stdout
        .find("Template: zebra")
        .expect("zebra should be listed");
    let alpha_pos = stdout
        .find("Template: alpha")
        .expect("alpha should be listed");
    assert!(
        shared_pos < zebra_pos && zebra_pos < alpha_pos,
        "Expected local templates (shared-tpl, zebra) before global (alpha):\n{stdout}"
    );

    let shared_line = stdout
        .lines()
        .find(|l| l.contains("Template: shared-tpl"))
        .unwrap();
    let zebra_line = stdout
        .lines()
        .find(|l| l.contains("Template: zebra"))
        .unwrap();
    let alpha_line = stdout
        .lines()
        .find(|l| l.contains("Template: alpha"))
        .unwrap();

    assert!(
        shared_line.contains("[local]"),
        "Overridden local template should have [local]: {shared_line}"
    );
    assert!(
        zebra_line.contains("[local]"),
        "Local template should have [local]: {zebra_line}"
    );
    assert!(
        !alpha_line.contains("[local]"),
        "Global template must not have [local]: {alpha_line}"
    );

    // Overridden template description and repo URL must take precedence over global
    assert!(
        stdout.contains("Local Override"),
        "Expected overridden template description in stdout:\n{stdout}"
    );
    assert!(
        !stdout.contains("Global Version"),
        "Overridden global description should not appear in stdout:\n{stdout}"
    );
    assert!(
        stdout.contains("local-shared-repo"),
        "Expected overridden repo path in stdout:\n{stdout}"
    );
    assert!(
        !stdout.contains("global-shared-repo"),
        "Overridden global repo path should not appear in stdout:\n{stdout}"
    );
}

#[test]
fn test_cli_list_with_missing_global_config_uses_local_botai_toml() {
    let tmp = tempdir().expect("tempdir");
    let cwd = tmp.path().join("workspace");
    fs::create_dir_all(&cwd).expect("create cwd");

    let missing_global = tmp.path().join("does-not-exist.toml");
    fs::write(
        cwd.join("botai.toml"),
        r#"
[templates.cwd-only]
description = "CWD Only Template"
repos = []
"#,
    )
    .expect("write local botai.toml");

    let output = botai_cmd(&cwd)
        .arg("--config")
        .arg(&missing_global)
        .arg("list")
        .output()
        .expect("run botai list");

    assert!(
        output.status.success(),
        "botai list should succeed with missing global config and valid ./botai.toml: {}",
        String::from_utf8_lossy(&output.stderr)
    );

    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(stdout.contains("Local Template File:"));
    let tpl_line = stdout
        .lines()
        .find(|l| l.contains("Template: cwd-only"))
        .expect("cwd-only should be listed");
    assert!(
        tpl_line.contains("[local]"),
        "cwd-only should be marked [local]: {tpl_line}"
    );
}

#[test]
fn test_cli_list_with_config_pointing_to_local_botai_toml_deduplicates_overlay() {
    let tmp = tempdir().expect("tempdir");
    let cwd = tmp.path().join("workspace");
    fs::create_dir_all(&cwd).expect("create cwd");

    let full_config = format!(
        r#"
default_agent = "claude"
repos_dir = "{}"

[templates.direct-tpl]
description = "Direct Config Template"
repos = []
"#,
        toml_path(&tmp.path().join("repos")),
    );
    fs::write(cwd.join("botai.toml"), full_config).expect("write ./botai.toml as full config");

    let output = botai_cmd(&cwd)
        .args(["--config", "./botai.toml", "list"])
        .output()
        .expect("run botai --config ./botai.toml list");

    assert!(
        output.status.success(),
        "botai --config ./botai.toml list should not trigger deny_unknown_fields: {}",
        String::from_utf8_lossy(&output.stderr)
    );

    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(
        stdout.contains("Template: direct-tpl"),
        "Expected direct-tpl in stdout:\n{stdout}"
    );
}

#[test]
fn test_cli_list_fails_on_invalid_or_disallowed_local_botai_toml() {
    let tmp = tempdir().expect("tempdir");
    let cwd = tmp.path().join("workspace");
    fs::create_dir_all(&cwd).expect("create cwd");

    let global_config = tmp.path().join("global.toml");
    fs::write(
        &global_config,
        format!(
            "default_agent = \"claude\"\nrepos_dir = \"{}\"\n",
            toml_path(&tmp.path().join("repos"))
        ),
    )
    .expect("write global config");

    // 1. Invalid TOML syntax in ./botai.toml
    fs::write(cwd.join("botai.toml"), "[templates.broken\nrepos = [").expect("write invalid toml");
    let invalid_out = botai_cmd(&cwd)
        .arg("--config")
        .arg(&global_config)
        .arg("list")
        .output()
        .expect("run botai list with invalid botai.toml");
    assert!(
        !invalid_out.status.success(),
        "Invalid ./botai.toml should fail"
    );
    let invalid_err = String::from_utf8_lossy(&invalid_out.stderr);
    assert!(
        invalid_err.contains("botai.toml"),
        "Stderr should mention botai.toml for invalid TOML: {invalid_err}"
    );

    // 2. Disallowed global field in ./botai.toml
    fs::write(cwd.join("botai.toml"), "repos_dir = \"/tmp\"\n").expect("write disallowed field");
    let disallowed_out = botai_cmd(&cwd)
        .arg("--config")
        .arg(&global_config)
        .arg("list")
        .output()
        .expect("run botai list with disallowed field in botai.toml");
    assert!(
        !disallowed_out.status.success(),
        "Disallowed global field in ./botai.toml should fail"
    );
    let disallowed_err = String::from_utf8_lossy(&disallowed_out.stderr);
    assert!(
        disallowed_err.contains("botai.toml"),
        "Stderr should mention botai.toml for disallowed field: {disallowed_err}"
    );
}

#[test]
fn test_cli_create_from_local_template_creates_workspace_and_worktree() {
    let tmp = tempdir().expect("tempdir");
    let cwd = tmp.path().join("workspace");
    fs::create_dir_all(&cwd).expect("create cwd");

    let source_repo = tmp.path().join("repos").join("svc-local");
    init_git_repo(&source_repo);

    let global_config = tmp.path().join("global.toml");
    fs::write(
        &global_config,
        format!(
            r#"
default_agent = "claude"
repos_dir = "{}"
"#,
            toml_path(&tmp.path().join("repos_cache"))
        ),
    )
    .expect("write global config");

    fs::write(
        cwd.join("botai.toml"),
        format!(
            r#"
[repos.svc-local]
url = "{}"

[templates.local-stack]
description = "Local Stack Template"
repos = ["svc-local"]
"#,
            toml_path(&source_repo)
        ),
    )
    .expect("write local botai.toml");

    let output = botai_cmd(&cwd)
        .arg("--config")
        .arg(&global_config)
        .args(["create", "local-stack", "feat-local"])
        .output()
        .expect("run botai create");

    assert!(
        output.status.success(),
        "botai create failed.\nstdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );

    let project_dir = cwd.join("feat-local");
    assert!(project_dir.is_dir(), "Project directory should exist");
    let agents_md = project_dir.join("AGENTS.md");
    assert!(agents_md.is_file(), "AGENTS.md should be generated");
    let agents_content = fs::read_to_string(&agents_md).expect("read AGENTS.md");
    assert!(
        agents_content.contains("local-stack"),
        "AGENTS.md should reference local-stack template"
    );

    let worktree_dir = project_dir.join("svc-local");
    assert!(
        worktree_dir.is_dir(),
        "Worktree directory svc-local should exist"
    );
    assert!(
        worktree_dir.join("README.md").is_file(),
        "Worktree should contain checked-out README.md"
    );
    assert!(
        worktree_dir.join(".git").exists(),
        "Worktree should have .git entry"
    );
}

#[test]
fn test_tui_dynamic_reload_create_modify_corrupt_delete_local_botai_toml() {
    let tmp = tempdir().expect("tempdir");
    let cwd = tmp.path().join("workspace");
    fs::create_dir_all(&cwd).expect("create cwd");
    let global_config_path = tmp.path().join("global-config.toml");
    let local_path = Config::local_template_path(&cwd);

    fs::write(
        &global_config_path,
        format!(
            r#"
default_agent = "claude"
repos_dir = "{}"

[templates.global-alpha]
description = "Global Alpha"
repos = []
"#,
            toml_path(&tmp.path().join("repos"))
        ),
    )
    .expect("write global config");

    let config = Config::load_with_local_templates(Some(&global_config_path), &cwd)
        .expect("load initial config");
    let dashboard = DashboardState::from_env(&config, &cwd).with_config_path(&global_config_path);
    let mut app = TuiApp::new(SessionRegistry::new())
        .with_dashboard(dashboard)
        .with_config(config)
        .with_config_path(&global_config_path)
        .with_cwd(cwd.clone());

    assert_eq!(
        app.dashboard.as_ref().unwrap().templates,
        vec!["global-alpha".to_string()]
    );
    assert!(matches!(app.reload_config(), Ok(false)));

    // 1. Create ./botai.toml while TUI is open
    std::thread::sleep(Duration::from_millis(25));
    fs::write(
        &local_path,
        r#"
[templates.local-zeta]
description = "Local v1"
repos = ["repo-one"]
"#,
    )
    .expect("create local botai.toml");

    assert!(matches!(app.reload_config(), Ok(true)));
    assert!(matches!(app.reload_config(), Ok(false)));
    assert!(app.config.is_local_template("local-zeta"));
    assert!(!app.config.is_local_template("global-alpha"));
    assert_eq!(
        app.dashboard.as_ref().unwrap().templates,
        vec!["local-zeta".to_string(), "global-alpha".to_string()]
    );

    // Open creation modal via 'n' and verify local template is first and marked local
    app.handle_dashboard_key(key(KeyCode::Char('n')));
    {
        let modal = app
            .dashboard
            .as_ref()
            .unwrap()
            .creation_modal
            .as_ref()
            .expect("creation modal should open");
        assert_eq!(
            modal.templates,
            vec!["local-zeta".to_string(), "global-alpha".to_string()]
        );
        assert!(modal.config.is_local_template("local-zeta"));
    }
    app.handle_dashboard_key(key(KeyCode::Esc));

    // 2. Modify ./botai.toml -> reload returns Ok(true) and updates description/repos; immediate next returns Ok(false)
    std::thread::sleep(Duration::from_millis(25));
    fs::write(
        &local_path,
        r#"
[templates.local-zeta]
description = "Local v2 Updated Description"
repos = ["repo-one", "repo-two"]
"#,
    )
    .expect("modify local botai.toml");

    assert!(matches!(app.reload_config(), Ok(true)));
    assert!(matches!(app.reload_config(), Ok(false)));
    let updated_tpl = app
        .config
        .get_template("local-zeta")
        .expect("local-zeta should exist");
    assert_eq!(
        updated_tpl.description.as_deref(),
        Some("Local v2 Updated Description")
    );
    assert_eq!(updated_tpl.repo_names(), vec!["repo-one", "repo-two"]);
    assert_eq!(
        app.dashboard
            .as_ref()
            .unwrap()
            .config
            .get_template("local-zeta")
            .and_then(|t| t.description.as_deref()),
        Some("Local v2 Updated Description")
    );

    // 3. Corrupt ./botai.toml -> reload returns Err(...), and opening creation modal retains last valid config
    std::thread::sleep(Duration::from_millis(25));
    fs::write(&local_path, "repos_dir = \"/disallowed/global/field\"\n")
        .expect("corrupt local botai.toml");

    let err = app
        .reload_config()
        .expect_err("corrupt ./botai.toml should return Err");
    assert!(
        err.to_string().contains("botai.toml"),
        "Error should mention botai.toml: {err}"
    );

    // Pressing 'n' on dashboard retains last valid merged configuration without crashing
    app.handle_dashboard_key(key(KeyCode::Char('n')));
    {
        let modal = app
            .dashboard
            .as_ref()
            .unwrap()
            .creation_modal
            .as_ref()
            .expect("creation modal should still open when botai.toml is corrupt");
        assert_eq!(
            modal.templates,
            vec!["local-zeta".to_string(), "global-alpha".to_string()]
        );
        assert_eq!(
            modal
                .config
                .get_template("local-zeta")
                .and_then(|t| t.description.as_deref()),
            Some("Local v2 Updated Description")
        );
        assert!(modal.config.is_local_template("local-zeta"));
    }
    app.handle_dashboard_key(key(KeyCode::Esc));

    // TuiApp::open_creation_modal() also retains last valid merged configuration without crashing
    app.open_creation_modal();
    {
        let modal = app
            .creation_modal
            .as_ref()
            .expect("in-session creation modal should open when botai.toml is corrupt");
        assert_eq!(
            modal.templates,
            vec!["local-zeta".to_string(), "global-alpha".to_string()]
        );
        assert_eq!(
            modal
                .config
                .get_template("local-zeta")
                .and_then(|t| t.description.as_deref()),
            Some("Local v2 Updated Description")
        );
    }
    app.creation_modal = None;

    // 4. Delete ./botai.toml -> reload returns Ok(true) and reverts cleanly to global templates only
    fs::remove_file(&local_path).expect("delete local botai.toml");
    assert!(matches!(app.reload_config(), Ok(true)));
    assert!(matches!(app.reload_config(), Ok(false)));
    assert!(!app.config.templates.contains_key("local-zeta"));
    assert!(!app.config.is_local_template("local-zeta"));
    assert!(app.config.templates.contains_key("global-alpha"));
    assert!(!app.config.is_local_template("global-alpha"));
    assert_eq!(
        app.dashboard.as_ref().unwrap().templates,
        vec!["global-alpha".to_string()]
    );

    app.handle_dashboard_key(key(KeyCode::Char('n')));
    let modal = app
        .dashboard
        .as_ref()
        .unwrap()
        .creation_modal
        .as_ref()
        .expect("creation modal should open after deleting botai.toml");
    assert_eq!(modal.templates, vec!["global-alpha".to_string()]);
    assert!(!modal.config.is_local_template("global-alpha"));
}

#[test]
fn test_tui_standalone_dashboard_and_in_session_launcher_reload_local_templates() {
    let tmp = tempdir().expect("tempdir");
    let cwd = tmp.path().join("workspace");
    fs::create_dir_all(&cwd).expect("create cwd");
    let global_config_path = tmp.path().join("global-config.toml");
    let local_path = Config::local_template_path(&cwd);

    fs::write(
        &global_config_path,
        format!(
            r#"
default_agent = "claude"
repos_dir = "{}"

[templates.base-tpl]
description = "Base Global"
repos = []
"#,
            toml_path(&tmp.path().join("repos"))
        ),
    )
    .expect("write global config");

    // 1. Standalone DashboardState reload lifecycle
    let initial_cfg = Config::load_with_local_templates(Some(&global_config_path), &cwd).unwrap();
    let mut dashboard =
        DashboardState::from_env(&initial_cfg, &cwd).with_config_path(&global_config_path);
    assert_eq!(dashboard.templates, vec!["base-tpl".to_string()]);
    assert!(matches!(dashboard.reload_config(), Ok(false)));

    std::thread::sleep(Duration::from_millis(25));
    fs::write(
        &local_path,
        r#"
[templates.local-first]
description = "Local First"
repos = []
"#,
    )
    .expect("write local botai.toml");

    assert!(matches!(dashboard.reload_config(), Ok(true)));
    assert!(matches!(dashboard.reload_config(), Ok(false)));
    assert_eq!(
        dashboard.templates,
        vec!["local-first".to_string(), "base-tpl".to_string()]
    );
    assert!(dashboard.config.is_local_template("local-first"));

    dashboard.open_creation_modal();
    assert_eq!(
        dashboard.creation_modal.as_ref().unwrap().templates,
        vec!["local-first".to_string(), "base-tpl".to_string()]
    );
    dashboard.close_creation_modal();

    // Corrupt local file on standalone dashboard -> Err, retains last valid config
    std::thread::sleep(Duration::from_millis(25));
    fs::write(&local_path, "[unclosed").expect("corrupt local botai.toml");
    assert!(dashboard.reload_config().is_err());
    dashboard.open_creation_modal();
    assert_eq!(
        dashboard.creation_modal.as_ref().unwrap().templates,
        vec!["local-first".to_string(), "base-tpl".to_string()]
    );
    dashboard.close_creation_modal();

    // Delete local file -> Ok(true), reverts to base-tpl only
    fs::remove_file(&local_path).expect("remove local botai.toml");
    assert!(matches!(dashboard.reload_config(), Ok(true)));
    assert_eq!(dashboard.templates, vec!["base-tpl".to_string()]);

    // 2. In-session TuiApp launcher picks up newly created ./botai.toml
    #[cfg(windows)]
    let (init_cmd, init_args) = ("cmd.exe", vec!["/c", "exit 0"]);
    #[cfg(not(windows))]
    let (init_cmd, init_args) = ("sh", vec!["-c", "true"]);

    let pty_config = PtyConfig::new(init_cmd, cwd.clone())
        .with_args(init_args)
        .with_dimensions(80, 24);
    let pty = PtySession::spawn(pty_config).expect("spawn initial pty");
    let vt = VtScreen::new(80, 24);
    let ps = ProjectSession::new("active-session", "base-tpl", "claude");

    let mut registry = SessionRegistry::new();
    registry.add(ps, pty, vt).expect("add session");
    registry.set_active_index(0).expect("set active");

    let cfg = Config::load_with_local_templates(Some(&global_config_path), &cwd).unwrap();
    let mut app = TuiApp::new(registry)
        .with_config(cfg)
        .with_config_path(&global_config_path)
        .with_cwd(cwd.clone());

    assert!(matches!(app.reload_config(), Ok(false)));

    std::thread::sleep(Duration::from_millis(25));
    fs::write(
        &local_path,
        r#"
[templates.session-local]
description = "Session Local"
repos = []
"#,
    )
    .expect("write session local botai.toml");

    app.open_creation_modal();
    let modal = app
        .creation_modal
        .as_ref()
        .expect("in-session modal should open");
    assert_eq!(
        modal.templates,
        vec!["session-local".to_string(), "base-tpl".to_string()]
    );
    assert!(modal.config.is_local_template("session-local"));
    assert!(matches!(app.reload_config(), Ok(false)));
}
