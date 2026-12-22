//! Starts the real programs, with a stand-in for the model, and checks what
//! clients rely on: status codes, field names, scopes and the MCP tools.
#![cfg(feature = "fake-embedder")]

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use serde_json::{json, Value};

struct Server {
    dir: tempfile::TempDir,
    process: Child,
    port: u16,
}

impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.process.kill();
        let _ = self.process.wait();
    }
}

fn start(dir: &Path) -> (Child, u16) {
    let port = TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    let log = std::fs::File::create(dir.join("server.log")).unwrap();
    let process = Command::new(env!("CARGO_BIN_EXE_semantic-search-http"))
        .args(["--port", &port.to_string()])
        .env("SEMANTIC_SEARCH_FAKE", "1")
        .env("HOME", dir)
        .env_remove("XDG_CACHE_HOME")
        .env("SEMANTIC_SCOPE_MAP", dir.join("scopes.yaml"))
        .stderr(log)
        .spawn()
        .unwrap();
    (process, port)
}

impl Server {
    fn new() -> Self {
        // Not hidden: changes below a folder with a leading dot are not followed.
        let dir = tempfile::Builder::new().prefix("notes").tempdir().unwrap();
        let base = dir.path().canonicalize().unwrap();
        for (name, text) in [
            ("vault/kafka.md", "kafka broker backup"),
            ("vault/apple.md", "apple tart recipe"),
            ("vault/tart.md", "apple tart recipe baking"),
            ("vault/skipped.md", "kafka broker backup"),
            ("vault/.semanticignore", "skipped.md\n"),
            ("other/zebra.md", "zebra stripes savanna"),
            ("secret.md", "secret"),
        ] {
            let path = base.join(name);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, text).unwrap();
        }
        let map = format!(
            "scopes:\n  main:\n    - {0}/vault\n  other:\n    - {0}/other\n",
            base.display()
        );
        std::fs::write(base.join("scopes.yaml"), map).unwrap();
        let (process, port) = start(dir.path());
        let server = Self { dir, process, port };
        server.wait_ready();
        server
    }

    fn path(&self, name: &str) -> PathBuf {
        self.dir.path().canonicalize().unwrap().join(name)
    }

    fn wait_ready(&self) {
        eventually("the server is ready", || {
            TcpStream::connect(("127.0.0.1", self.port)).is_ok()
                && self.get("/health").1["ready"] == true
        });
    }

    fn request(&self, method: &str, target: &str, headers: &str, body: &str) -> (u16, String) {
        let mut stream = TcpStream::connect(("127.0.0.1", self.port)).unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(20)))
            .unwrap();
        write!(
            stream,
            "{method} {target} HTTP/1.1\r\nHost: test\r\nConnection: close\r\n{headers}Content-Length: {}\r\n\r\n{body}",
            body.len()
        )
        .unwrap();
        let mut answer = String::new();
        stream.read_to_string(&mut answer).unwrap();
        let status = answer[9..12].parse().unwrap();
        (status, answer)
    }

    fn get(&self, target: &str) -> (u16, Value) {
        let (status, answer) = self.request("GET", target, "", "");
        let body = answer.split_once("\r\n\r\n").unwrap().1;
        (status, serde_json::from_str(body).unwrap_or(json!(body)))
    }

    /// Call an MCP method in a new session.
    fn mcp(&self, scope: &str, method: &str, params: &Value) -> Value {
        let target = format!("/mcp?scope={scope}");
        let accept =
            "Content-Type: application/json\r\nAccept: application/json, text/event-stream\r\n";
        let hello = json!({"jsonrpc": "2.0", "id": 0, "method": "initialize", "params": {
            "protocolVersion": "2025-06-18", "capabilities": {},
            "clientInfo": {"name": "test", "version": "1"}}});
        let (_, answer) = self.request("POST", &target, accept, &hello.to_string());
        let session = answer
            .lines()
            .find_map(|line| line.strip_prefix("mcp-session-id: "))
            .unwrap();
        let headers = format!("{accept}Mcp-Session-Id: {session}\r\n");
        let ready = json!({"jsonrpc": "2.0", "method": "notifications/initialized"});
        self.request("POST", &target, &headers, &ready.to_string());
        let call = json!({"jsonrpc": "2.0", "id": 1, "method": method, "params": params});
        let (_, answer) = self.request("POST", &target, &headers, &call.to_string());
        let data = answer
            .lines()
            .filter_map(|line| line.strip_prefix("data: "))
            .find(|data| data.starts_with('{'))
            .unwrap();
        serde_json::from_str::<Value>(data).unwrap()["result"].clone()
    }

    fn best(&self, words: &str) -> String {
        let (_, found) = self.get(&format!("/search?q={words}&scope=main&top_k=1"));
        let path = found["results"][0]["path"].as_str().unwrap_or_default();
        let name = Path::new(path).file_name().unwrap_or_default();
        name.to_string_lossy().into_owned()
    }
}

fn eventually(what: &str, check: impl Fn() -> bool) {
    let start = Instant::now();
    while !check() {
        assert!(start.elapsed() < Duration::from_secs(30), "never: {what}");
        std::thread::sleep(Duration::from_millis(100));
    }
}

#[test]
fn rest_answers_keep_their_form() {
    let server = Server::new();
    let (status, health) = server.get("/health");
    assert_eq!(status, 200);
    assert_eq!(health["status"], "ok");
    assert_eq!(health["indexed_files"], 4);
    assert_eq!(
        health["paths"],
        json!([server.path("vault"), server.path("other")])
    );

    let (status, found) = server.get("/search?q=kafka+backup&scope=main");
    assert_eq!(status, 200);
    assert_eq!(found["query"], "kafka backup");
    assert_eq!(found["count"], 3);
    assert_eq!(
        found["results"][0]["path"],
        json!(server.path("vault/kafka.md"))
    );
    assert!(found["results"][0]["score"].is_f64());

    let apple = server.path("vault/apple.md");
    let (_, similar) = server.get(&format!(
        "/duplicates?file={}&scope=main&threshold=0.4",
        apple.display()
    ));
    assert_eq!(similar["count"], 1);
    assert_eq!(similar["threshold"], 0.4);
    assert_eq!(
        similar["duplicates"][0]["path"],
        json!(server.path("vault/tart.md"))
    );

    let (_, note) = server.get(&format!("/content?path={}&scope=main", apple.display()));
    assert_eq!(
        note,
        json!({"path": apple, "content": "apple tart recipe", "mode": "full"})
    );

    let (status, done) = server.get("/reindex");
    assert_eq!((status, &done["status"]), (200, &json!("ok")));
    assert_eq!(done["indexed_files"], 4);
}

#[test]
fn bad_requests_are_refused() {
    let server = Server::new();
    let secret = server.path("secret.md");
    let other = server.path("other/zebra.md");
    let gone = server.path("vault/no.md");
    for (target, status, error) in [
        ("/search?q=a".into(), 400, json!("MISSING_SCOPE")),
        ("/search?q=a&scope=zz".into(), 400, json!("UNKNOWN_SCOPE")),
        (
            "/search?q=a&scope=main&scope=zz".into(),
            400,
            json!("UNKNOWN_SCOPE"),
        ),
        ("/mcp".into(), 400, json!("MISSING_SCOPE")),
        (
            "/search?scope=main".into(),
            400,
            json!("Missing 'q' parameter"),
        ),
        (
            format!("/content?scope=main&path={}", secret.display()),
            400,
            json!("PATH_OUTSIDE_ROOTS"),
        ),
        // A note of another scope is as unreachable as any other file.
        (
            format!("/content?scope=main&path={}", other.display()),
            400,
            json!("PATH_OUTSIDE_ROOTS"),
        ),
        (
            format!("/content?scope=main&path={}", gone.display()),
            404,
            json!("FILE_NOT_FOUND"),
        ),
    ] {
        let (got, body) = server.get(&target);
        let found = if body["error"]["code"].is_string() {
            &body["error"]["code"]
        } else {
            &body["error"]
        };
        assert_eq!((got, found), (status, &error), "{target}");
    }
    assert_eq!(server.get("/nope").0, 404);
    let (_, both) = server.get("/search?q=zebra&scope=main&scope=other&top_k=9");
    assert_eq!(both["count"], 4);
    let (_, one) = server.get("/search?q=zebra&scope=main&top_k=9");
    assert_eq!(one["count"], 3);
}

#[test]
fn mcp_tools_keep_their_form() {
    let server = Server::new();
    let tools = server.mcp("main", "tools/list", &json!({}));
    let tools: Vec<_> = tools["tools"].as_array().unwrap().iter().collect();
    let form = |tool: &Value| {
        let input = &tool["inputSchema"];
        let mut names: Vec<_> = input["properties"].as_object().unwrap().keys().collect();
        names.sort();
        json!([tool["name"], names, input["required"]])
    };
    assert_eq!(
        json!(tools.iter().map(|t| form(t)).collect::<Vec<_>>()),
        json!([
            ["search_related", ["query", "top_k"], ["query"]],
            ["check_duplicates", ["file_path"], ["file_path"]],
            [
                "get_content",
                ["context_lines", "path", "query", "snippet"],
                ["path"]
            ],
        ])
    );
    assert_eq!(tools[0]["inputSchema"]["properties"]["top_k"]["default"], 5);

    let call = |scope: &str, name: &str, arguments: Value| {
        server.mcp(
            scope,
            "tools/call",
            &json!({"name": name, "arguments": arguments}),
        )
    };
    let found = call("other", "search_related", json!({"query": "kafka"}));
    let hits = found["structuredContent"]["result"].as_array().unwrap();
    assert_eq!(hits.len(), 1, "only the scope of the URL is searched");
    assert_eq!(hits[0]["path"], json!(server.path("other/zebra.md")));
    let refused = call(
        "main",
        "get_content",
        json!({"path": server.path("secret.md")}),
    );
    assert_eq!(refused["isError"], true);
    assert_eq!(
        refused["content"][0]["text"],
        "Error calling tool 'get_content': path not in indexed roots"
    );
}

#[test]
fn follows_changes_and_keeps_them_when_stopped() {
    let mut server = Server::new();
    let (note, moved) = (server.path("vault/new.md"), server.path("vault/moved.md"));
    std::fs::write(&note, "volcano lava eruption").unwrap();
    eventually("a new note is found", || {
        server.best("volcano+lava") == "new.md"
    });
    std::fs::rename(&note, &moved).unwrap();
    eventually("a renamed note is found", || {
        server.best("volcano+lava") == "moved.md"
    });
    std::fs::remove_file(server.path("vault/kafka.md")).unwrap();
    eventually("a deleted note is gone", || {
        server.get("/health").1["indexed_files"] == 4
    });

    let stopped = Command::new("kill")
        .arg(server.process.id().to_string())
        .status()
        .unwrap();
    assert!(stopped.success());
    assert!(server.process.wait().unwrap().success());
    let mut files = vec![server.dir.path().to_owned()];
    let mut saved = None;
    while let Some(path) = files.pop() {
        if path.is_dir() {
            files.extend(std::fs::read_dir(&path).unwrap().map(|e| e.unwrap().path()));
        } else if path.ends_with("rust/index.bin") {
            saved = Some(std::fs::read(&path).unwrap());
        }
    }
    let saved = String::from_utf8_lossy(&saved.expect("the index is saved")).into_owned();
    assert!(saved.contains("moved.md") && !saved.contains("kafka.md"));

    (server.process, server.port) = start(server.dir.path());
    server.wait_ready();
    assert_eq!(server.best("volcano+lava"), "moved.md");
}

#[test]
fn stdio_server_writes_only_messages_to_stdout() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir(dir.path().join("content")).unwrap();
    std::fs::write(dir.path().join("content/a.md"), "apple tart").unwrap();
    // Without CONTENT_PATH the folder ./content is used.
    let mut process = Command::new(env!("CARGO_BIN_EXE_semantic-search-mcp"))
        .arg("serve")
        .current_dir(dir.path())
        .env("SEMANTIC_SEARCH_FAKE", "1")
        .env("HOME", dir.path())
        .env_remove("CONTENT_PATH")
        .env_remove("XDG_CACHE_HOME")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let mut input = process.stdin.take().unwrap();
    for message in [
        json!({"jsonrpc": "2.0", "id": 0, "method": "initialize", "params": {
            "protocolVersion": "2025-06-18", "capabilities": {},
            "clientInfo": {"name": "test", "version": "1"}}}),
        json!({"jsonrpc": "2.0", "method": "notifications/initialized"}),
        json!({"jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": {
            "name": "search_related", "arguments": {"query": "apple"}}}),
    ] {
        writeln!(input, "{message}").unwrap();
    }
    let mut lines = BufReader::new(process.stdout.take().unwrap()).lines();
    let mut next = || serde_json::from_str::<Value>(&lines.next().unwrap().unwrap()).unwrap();
    assert_eq!(next()["result"]["serverInfo"]["name"], "semantic-search");
    let hits = next()["result"]["structuredContent"]["result"].clone();
    assert_eq!(hits.as_array().unwrap().len(), 1);
    drop(input);
    assert!(process.wait().unwrap().success());
}
