use super::*;
use serde_json::json;
use tokio_util::sync::CancellationToken;

struct Fixture {
    _dir: tempfile::TempDir,
    env: Arc<ToolEnv>,
    ctx: ToolCallContext,
    root: PathBuf,
}

fn fixture() -> Fixture {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("ws");
    std::fs::create_dir_all(&root).unwrap();
    let env = Arc::new(ToolEnv {
        default_root: root.clone(),
        max_output: 100_000,
        unrestricted_write: false,
        ..ToolEnv::new(root.clone())
    });
    let ctx = ToolCallContext {
        chat_id: "c".into(),
        session_id: "s".into(),
        flow_id: "f".into(),
        input: String::new(),
        state: Default::default(),
        project_dir: None,
        cancel: CancellationToken::new(),
        artifacts: Default::default(),
        sink: std::sync::Arc::new(vibeflow_node_api::runtime::NullSink),
    };
    Fixture {
        _dir: dir,
        env,
        ctx,
        root,
    }
}

impl Fixture {
    async fn call(&self, node: &str, args: Value) -> Result<String, NodeError> {
        create_tool(node, &self.env, &Map::new())
            .unwrap()
            .call(args, &self.ctx)
            .await
    }
}

#[test]
fn every_declared_tool_exists() {
    let f = fixture();
    for (node, function, _) in NATIVE_TOOLS {
        let t = create_tool(node, &f.env, &Map::new()).unwrap_or_else(|| panic!("{node}"));
        assert_eq!(&t.name(), function);
        assert_eq!(t.schema()["type"], "object");
    }
}

#[tokio::test]
async fn write_read_edit_delete() {
    let f = fixture();
    f.call(
        "writeTool",
        json!({"path": "src/a.txt", "content": "one\ntwo\nthree\n"}),
    )
    .await
    .unwrap();
    let r = f
        .call(
            "readTool",
            json!({"paths": ["src/**/*.txt"], "offset": 2, "limit": 1}),
        )
        .await
        .unwrap();
    assert!(
        r.contains("(3 lines)") && r.contains("2\ttwo") && !r.contains("one"),
        "{r}"
    );

    let d = f
        .call(
            "editTool",
            json!({"op": "replace", "path": "src/a.txt", "old_text": "two", "new_text": "2"}),
        )
        .await
        .unwrap();
    assert!(d.contains("-two") && d.contains("+2"), "{d}");
    assert!(
        f.call(
            "editTool",
            json!({"op": "replace", "path": "src/a.txt", "old_text": "zzz", "new_text": ""})
        )
        .await
        .is_err()
    );
    f.call(
        "editTool",
        json!({"op": "insert", "path": "src/a.txt", "line": 1, "text": "zero"}),
    )
    .await
    .unwrap();
    f.call(
        "editTool",
        json!({"op": "delete_lines", "path": "src/a.txt", "start": 2, "end": 3}),
    )
    .await
    .unwrap();
    assert_eq!(
        std::fs::read_to_string(f.root.join("src/a.txt")).unwrap(),
        "zero\nthree\n"
    );

    assert!(
        f.call("deleteTool", json!({"paths": ["src"]}))
            .await
            .is_err(),
        "non-empty directory needs recursive"
    );
    f.call("deleteTool", json!({"paths": ["src"], "recursive": true}))
        .await
        .unwrap();
    assert!(!f.root.join("src").exists());
}

#[tokio::test]
async fn ambiguous_replace_is_refused() {
    let f = fixture();
    f.call("writeTool", json!({"path": "a", "content": "x x"}))
        .await
        .unwrap();
    let e = f
        .call(
            "editTool",
            json!({"op": "replace", "path": "a", "old_text": "x", "new_text": "y"}),
        )
        .await
        .unwrap_err();
    assert!(e.to_string().contains("2 times"));
    f.call("editTool", json!({"op": "replace", "path": "a", "old_text": "x", "new_text": "y", "replace_all": true})).await.unwrap();
    assert_eq!(std::fs::read_to_string(f.root.join("a")).unwrap(), "y y");
}

#[tokio::test]
async fn writes_stay_inside_the_workspace() {
    let f = fixture();
    let outside = f.root.parent().unwrap().join("outside.txt");
    std::fs::write(&outside, "keep").unwrap();
    for p in [
        "../outside.txt".to_string(),
        "a/../../outside.txt".into(),
        outside.display().to_string(),
    ] {
        for (tool, args) in [
            ("writeTool", json!({"path": p, "content": "x"})),
            (
                "editTool",
                json!({"op": "overwrite", "path": p, "content": "x"}),
            ),
            (
                "editTool",
                json!({"op": "rename", "from": p, "to": "in.txt"}),
            ),
            ("deleteTool", json!({"paths": [p]})),
        ] {
            let e = f.call(tool, args).await.unwrap_err();
            assert_eq!(e.to_string(), "Path outside the workspace", "{tool} {p}");
        }
    }
    assert_eq!(std::fs::read_to_string(&outside).unwrap(), "keep");
    let e = f
        .call("deleteTool", json!({"paths": ["."], "recursive": true}))
        .await
        .unwrap_err();
    assert!(e.to_string().contains("root cannot be deleted"));
    assert!(f.root.exists());
}

#[tokio::test]
async fn ls_and_grep() {
    let f = fixture();
    std::fs::write(f.root.join("a.rs"), "fn main() {}\n// TODO x\n").unwrap();
    std::fs::write(f.root.join(".hidden"), "TODO").unwrap();
    std::fs::write(f.root.join("bin"), [0u8, 1, 2]).unwrap();
    let l = f.call("lsTool", json!({})).await.unwrap();
    assert!(l.contains("a.rs") && !l.contains(".hidden"));
    assert!(
        f.call("lsTool", json!({"args": "-la"}))
            .await
            .unwrap()
            .contains(".hidden")
    );
    let g = f
        .call(
            "grepTool",
            json!({"pattern": "todo", "ignore_case": true, "glob": "*.rs"}),
        )
        .await
        .unwrap();
    assert_eq!(g.trim(), "a.rs:2:// TODO x");
    let g = f.call("grepTool", json!({"pattern": "\\.rs$", "line_number": false, "stdin_from": {"tool": "ls", "args": {}}})).await.unwrap();
    assert_eq!(g.trim(), "a.rs");
    assert!(
        f.call("readTool", json!({"paths": ["bin"]}))
            .await
            .unwrap()
            .contains("[binary file: 3 bytes]")
    );
}

#[tokio::test]
async fn bash_returns_output_and_exit_code() {
    let f = fixture();
    let r: Value = serde_json::from_str(
        &f.call("bashTool", json!({"command": "echo hello; exit 3"}))
            .await
            .unwrap(),
    )
    .unwrap();
    assert_eq!(r["stdout"].as_str().unwrap().trim(), "hello");
    assert_eq!(r["exit_code"], 3);
}

/// The test program, started again with a secret, lists the variables that a command can read.
#[tokio::test]
async fn bash_cannot_read_the_secrets_of_the_server() {
    if std::env::var_os("DATABASE_PASSWORD").is_none() {
        let name = "tests::bash_cannot_read_the_secrets_of_the_server";
        let r = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", name])
            .env("DATABASE_PASSWORD", "leak-test")
            .env("JWT_AUTH_TOKEN_SECRET", "leak-test")
            .env("MY_REGION", "eu")
            .output()
            .unwrap();
        let text = String::from_utf8_lossy(&r.stdout);
        assert!(r.status.success() && text.contains("1 passed"), "{text}");
        return;
    }
    let f = fixture();
    let command = if cfg!(windows) {
        "Get-ChildItem env: | ForEach-Object { $_.Name + '=' + $_.Value }"
    } else {
        "env"
    };
    let r = f.call("bashTool", json!({"command": command})).await;
    let r = r.unwrap();
    assert!(r.contains("MY_REGION=eu"), "{r}");
    assert!(!r.contains("leak-test"));
}

fn sleep_command() -> &'static str {
    if cfg!(windows) {
        "Start-Sleep -Seconds 30"
    } else {
        "sleep 30"
    }
}

#[tokio::test]
async fn bash_timeout_and_cancel() {
    let f = fixture();
    let t = std::time::Instant::now();
    let r: Value = serde_json::from_str(
        &f.call(
            "bashTool",
            json!({"command": sleep_command(), "timeout_ms": 500}),
        )
        .await
        .unwrap(),
    )
    .unwrap();
    assert!(r["error"].as_str().unwrap().contains("timed out"));
    let cancel = f.ctx.cancel.clone();
    tokio::spawn(async move {
        tokio::time::sleep(std::time::Duration::from_millis(300)).await;
        cancel.cancel();
    });
    let e = f
        .call("bashTool", json!({"command": sleep_command()}))
        .await
        .unwrap_err();
    assert!(matches!(e, NodeError::Aborted));
    assert!(t.elapsed().as_secs() < 25);
}

#[tokio::test]
async fn bash_background_is_private_to_its_session() {
    let f = fixture();
    let r: Value = serde_json::from_str(
        &f.call(
            "bashTool",
            json!({"command": sleep_command(), "background": true}),
        )
        .await
        .unwrap(),
    )
    .unwrap();
    let id = r["id"].as_str().unwrap().to_string();
    let mut other = f.ctx.clone();
    other.session_id = "other".into();
    let tool = create_tool("bashTool", &f.env, &Map::new()).unwrap();
    assert!(
        tool.call(json!({"action": "kill", "id": id}), &other)
            .await
            .is_err()
    );
    f.call("bashTool", json!({"action": "kill", "id": id}))
        .await
        .unwrap();
    for _ in 0..50 {
        let s: Value = serde_json::from_str(
            &f.call("bashTool", json!({"action": "output", "id": id}))
                .await
                .unwrap(),
        )
        .unwrap();
        if s["running"] == false {
            return;
        }
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    }
    panic!("background process still running");
}

#[tokio::test]
async fn git_allow_list() {
    let f = fixture();
    for sub in [
        "push",
        "pull",
        "merge",
        "config",
        "-c",
        "--exec-path=x",
        "rebase",
    ] {
        let e = f
            .call("gitTool", json!({"subcommand": sub}))
            .await
            .unwrap_err();
        assert_eq!(
            e.to_string(),
            format!("git {sub} is not allowed by the Git tool")
        );
    }
    assert!(
        f.call(
            "gitTool",
            json!({"subcommand": "clone", "args": ["-c", "a.b=c", "x"]})
        )
        .await
        .is_err()
    );
    f.call("gitTool", json!({"subcommand": "init"}))
        .await
        .unwrap();
    std::fs::write(f.root.join("n.txt"), "n").unwrap();
    let s = f
        .call(
            "gitTool",
            json!({"subcommand": "status", "args": ["--short"]}),
        )
        .await
        .unwrap();
    assert!(s.contains("n.txt"), "{s}");
}

#[test]
fn calculator_expressions() {
    for (e, v) in [
        ("1+2*3", 7.0),
        ("(1+2)*3", 9.0),
        ("-2^2", -4.0),
        ("2^3^2", 512.0),
        ("2**3", 8.0),
        ("10 % 4", 2.0),
        ("sqrt(16)+max(1,5)", 9.0),
        ("1.5e3/3", 500.0),
    ] {
        assert_eq!(evaluate_expression(e).unwrap(), v, "{e}");
    }
    for bad in ["", "1+", "(1", "foo(1)", "1 2"] {
        assert!(evaluate_expression(bad).is_err(), "{bad}");
    }
}

#[test]
fn truncation_reports_the_remainder() {
    assert_eq!(
        truncate("abcdef".into(), 4),
        "abcd\n[truncated: 2 more characters]"
    );
}

#[tokio::test]
async fn code_is_read_and_changed_by_symbol() {
    let f = fixture();
    std::fs::write(f.root.join("a.rs"), "struct Cart;\nimpl Cart {\n    /// Sum.\n    fn total(&self) -> u32 {\n        1\n    }\n}\nfn main() {\n    // total\n    Cart.total();\n}\n").unwrap();
    let tools = crate::serena::tools("", &f.env);
    let call = async |name: &str, args: Value| {
        let t = tools.iter().find(|t| t.name() == name).unwrap();
        t.call(args, &f.ctx).await.unwrap_or_else(|e| format!("Error: {e}"))
    };
    let r = call("get_symbols_overview", json!({"relative_path": "a.rs"})).await;
    assert!(r.contains("Cart") && r.contains("main"), "{r}");
    let r = call("find_symbol", json!({"name_path": "Cart/total", "name_path_pattern": "Cart/total", "include_body": true})).await;
    assert!(r.contains("-> u32"), "{r}");
    let r = call("replace_symbol_body", json!({"name_path": "Cart/total", "relative_path": "a.rs", "body": "fn total(&self) -> u32 {\n        2\n    }"})).await;
    let text = || std::fs::read_to_string(f.root.join("a.rs")).unwrap();
    assert!(text().contains("        2\n") && !text().contains("        1\n"), "{r}\n{}", text());
    let r = call("rename_symbol", json!({"name_path": "Cart/total", "relative_path": "a.rs", "new_name": "sum"})).await;
    assert!(text().contains("Cart.sum()") && text().contains("// total"), "{r}\n{}", text());
    let r = call("read_file", json!({"relative_path": "../x"})).await;
    assert!(r.starts_with("Error"), "{r}");
}

#[tokio::test(flavor = "multi_thread")]
async fn agents_test_a_page_in_the_integrated_browser() {
    if vibeflow_browser::installed().is_none() {
        eprintln!("no browser on this computer");
        return;
    }
    let app = axum::Router::new().route("/", axum::routing::get(|| async {
        axum::response::Html("<title>App</title><button onclick=\"this.textContent='Saved'\">Save</button>")
    }));
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}/", l.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(l, app).await.unwrap() });
    let f = fixture();
    f.env.browsers.allow_private(true);
    let tools = browser_companions(&f.env);
    let call = async |name: &str, args: Value| {
        let t = tools.iter().find(|t| t.name() == name).unwrap();
        t.call(args, &f.ctx).await.unwrap()
    };
    call("browser_navigate", json!({"url": url})).await;
    call("browser_click", json!({"ref": "button"})).await;
    let r = call("browser_snapshot", json!({})).await;
    assert!(r.contains("Saved"), "{r}");
    f.env.browsers.close("c").await;
}

/// The agent may finish at once: the server must be known in the answer of the tool.
#[tokio::test]
async fn a_server_started_in_the_background_is_awaited() {
    if std::process::Command::new("python").arg("--version").output().is_err() {
        eprintln!("python is missing");
        return;
    }
    let f = fixture();
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = l.local_addr().unwrap().port();
    drop(l);
    let command = format!("python -m http.server {port} --bind 127.0.0.1");
    let r = f.call("bashTool", json!({"command": command, "background": true})).await.unwrap();
    let r: Value = serde_json::from_str(&r).unwrap();
    f.call("bashTool", json!({"action": "kill", "id": r["id"]})).await.unwrap();
    assert_eq!(r["url"], format!("http://localhost:{port}/"), "{r}");
    let s = f.env.browsers.policy(&f.ctx.chat_id).recent_server().unwrap();
    assert_eq!(s.port, port);
}
