//! v0.3 end-to-end tests: cooperative tasks (`spawn` / `await` / `raise` /
//! `sleep_ms` / `yield_now`) and the built-in `sylva.http` server.
//!
//! The file is split into three layers:
//! 1. compile-time diagnostics (`sylva check`) for imports, handlers and task
//!    capture rules;
//! 2. deterministic in-process HTTP behaviour through `server.debug_exchange`;
//! 3. live loopback servers driven over real TCP sockets (runs on Windows and
//!    Linux CI).

use std::fs;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::PathBuf;
use std::process::{Child, Command, Output, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

static TEMP_COUNTER: AtomicU64 = AtomicU64::new(0);
static PORT_COUNTER: AtomicU64 = AtomicU64::new(0);

struct TempProject(PathBuf);

impl TempProject {
    fn new(label: &str) -> Self {
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("system clock must be after UNIX_EPOCH")
            .as_nanos();
        let counter = TEMP_COUNTER.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "sylva_http_{}_{}_{}_{}",
            std::process::id(),
            label,
            stamp,
            counter
        ));
        fs::create_dir_all(&path).expect("temporary project directory should be created");
        Self(path)
    }

    fn source(&self, contents: &str) -> PathBuf {
        let source = self.0.join("main.syl");
        fs::write(&source, contents).expect("Sylva source should be written");
        source
    }
}

impl Drop for TempProject {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn sylva(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_sylva"))
        .args(args)
        .output()
        .expect("Sylva CLI should start")
}

fn stdout(output: &Output) -> String {
    String::from_utf8_lossy(&output.stdout).replace("\r\n", "\n")
}

fn stderr(output: &Output) -> String {
    String::from_utf8_lossy(&output.stderr).replace("\r\n", "\n")
}

fn assert_success(output: &Output) {
    assert!(
        output.status.success(),
        "stdout:\n{}\nstderr:\n{}",
        stdout(output),
        stderr(output)
    );
}

fn path_text(path: &std::path::Path) -> &str {
    path.to_str().expect("temporary path is UTF-8")
}

fn check_source(project: &TempProject, source: &str) -> Output {
    let path = project.source(source);
    sylva(&["check", path_text(&path)])
}

fn assert_check_fails(project: &TempProject, source: &str, expected: &[&str]) {
    let output = check_source(project, source);
    assert!(
        !output.status.success(),
        "expected compile failure for:\n{source}\nstdout:\n{}",
        stdout(&output)
    );
    let diagnostic = stderr(&output);
    for needle in expected {
        assert!(
            diagnostic.contains(needle),
            "expected `{needle}` in diagnostic for:\n{source}\ngot:\n{diagnostic}"
        );
    }
}

fn assert_check_ok(project: &TempProject, source: &str) {
    let output = check_source(project, source);
    assert!(
        output.status.success(),
        "expected check success for:\n{source}\nstderr:\n{}",
        stderr(&output)
    );
}

fn build(project: &TempProject, source: &str, name: &str) -> PathBuf {
    let path = project.source(source);
    let exe = project.0.join(name);
    let output = sylva(&["build", path_text(&path), "-o", path_text(&exe)]);
    assert_success(&output);
    assert!(exe.exists(), "expected executable {}", exe.display());
    #[cfg(windows)]
    assert!(
        exe.with_extension("pdb").exists(),
        "expected PDB next to {}",
        exe.display()
    );
    exe
}

/// Runs a program through `sylva run`, returning `(stdout, exit_success, stderr)`.
fn run_source(project: &TempProject, source: &str, exe_name: &str) -> (String, bool, String) {
    let path = project.source(source);
    let exe = project.0.join(exe_name);
    let output = sylva(&["run", path_text(&path), "-o", path_text(&exe)]);
    (stdout(&output), output.status.success(), stderr(&output))
}

fn run_ok(project: &TempProject, source: &str, exe_name: &str) -> String {
    let (out, ok, err) = run_source(project, source, exe_name);
    assert!(ok, "program failed:\nstdout:\n{out}\nstderr:\n{err}");
    out
}

fn run_fails(project: &TempProject, source: &str, exe_name: &str, expected: &[&str]) -> String {
    let (out, ok, err) = run_source(project, source, exe_name);
    assert!(
        !ok,
        "expected runtime failure:\nstdout:\n{out}\nstderr:\n{err}"
    );
    let combined = format!("{out}\n{err}");
    for needle in expected {
        assert!(
            combined.contains(needle),
            "expected `{needle}` in runtime output:\n{combined}"
        );
    }
    combined
}

/// Prints the raw response of one in-memory HTTP exchange between markers.
fn debug_response(program: &str, raw_request: &str) -> String {
    // The raw request becomes a normal (non-raw) Sylva string literal: escape
    // backslashes and quotes, and express CR as `\r` so the source stays on one
    // line. Other control bytes (if any) are passed through unchanged.
    let escaped = raw_request
        .replace('\\', "\\\\")
        .replace('"', "\\\"")
        .replace("\r\n", "\\r\\n");
    let project = TempProject::new("debug");
    let source = format!(
        "{program}\nprint(\"<<<BEGIN>>>\")\nprint(server.debug_exchange(\"{escaped}\"))\nprint(\"<<<END>>>\")\n"
    );
    let output = run_ok(&project, &source, "debug.exe");
    let start = output
        .find("<<<BEGIN>>>\n")
        .expect("begin marker should be printed");
    let rest = &output[start + "<<<BEGIN>>>\n".len()..];
    let end = rest
        .find("\n<<<END>>>")
        .expect("end marker should be printed");
    // `print` emits the response verbatim followed by a single newline; the
    // following `print("<<<END>>>")` contributes the newline before the marker.
    // Bytes are kept as-is so binary response bodies can be asserted exactly.
    // Response bodies may legitimately contain bare `\n` (for example the
    // framework error pages); only header line endings are normalised.
    let raw = &rest[..end];
    match raw.find("\r\n\r\n") {
        Some(split) => format!("{}{}", crlf(&raw[..split]), &raw[split..]),
        None => crlf(raw),
    }
}

/// Finds the header/body split of a normalised debug response. The debug
/// harness normalises headers and body line endings to CRLF, so error pages
/// that the server sends with bare LF appear with CRLF here as well.
fn split_body(response: &str) -> (&str, &str) {
    match response.find("\r\n\r\n") {
        Some(index) => (&response[..index + 4], &response[index + 4..]),
        None => (response, ""),
    }
}

/// Asserts the status line and that the body equals `expected` after CRLF
/// normalisation (used for framework error pages that end in a single `\n`).
fn assert_response(response: &str, status: &str, expected_body: &str) {
    assert_eq!(status_line(response), status, "{response:?}");
    let (_, body) = split_body(response);
    let normalized = body.replace("\r\n", "\n");
    let expected = expected_body.replace("\r\n", "\n");
    assert_eq!(
        normalized.trim_end_matches('\n'),
        expected.trim_end_matches('\n'),
        "body mismatch for {status}: {response:?}"
    );
}

fn pick_port() -> u16 {
    // The OS hands out a free ephemeral port when binding port 0.
    let listener = TcpListener::bind("127.0.0.1:0").expect("ephemeral port should bind");
    let port = listener.local_addr().expect("local addr").port();
    drop(listener);
    let _ = PORT_COUNTER.fetch_add(1, Ordering::Relaxed);
    port
}

struct ServerGuard {
    child: Child,
    lines: mpsc::Receiver<String>,
    stdout_seen: Vec<String>,
}

impl ServerGuard {
    /// Starts a built server executable and waits until it announces its
    /// listening address on stdout.
    fn start(exe: &PathBuf, expect: &str) -> Self {
        let mut child = Command::new(exe)
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("server executable should start");
        let stdout = child.stdout.take().expect("stdout pipe");
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            use std::io::{BufRead, BufReader};
            let reader = BufReader::new(stdout);
            for line in reader.lines().map_while(Result::ok) {
                if tx.send(line).is_err() {
                    break;
                }
            }
        });
        let mut guard = Self {
            child,
            lines: rx,
            stdout_seen: Vec::new(),
        };
        let started = Instant::now();
        loop {
            match guard.lines.recv_timeout(Duration::from_millis(50)) {
                Ok(line) => {
                    let matched = line.contains(expect);
                    guard.stdout_seen.push(line);
                    if matched {
                        break;
                    }
                }
                Err(mpsc::RecvTimeoutError::Timeout) => {
                    if started.elapsed() > Duration::from_secs(15) {
                        panic!(
                            "server did not start within 15s; stdout so far: {:?}",
                            guard.stdout_seen
                        );
                    }
                    if let Ok(Some(status)) = guard.child.try_wait() {
                        let mut err = String::new();
                        if let Some(mut pipe) = guard.child.stderr.take() {
                            let _ = pipe.read_to_string(&mut err);
                        }
                        panic!(
                            "server exited early with {status}; stdout: {:?}; stderr:\n{err}",
                            guard.stdout_seen
                        );
                    }
                }
                Err(mpsc::RecvTimeoutError::Disconnected) => {
                    panic!(
                        "server stdout closed before listening; seen: {:?}",
                        guard.stdout_seen
                    );
                }
            }
        }
        guard
    }

    fn wait_for_line(&mut self, needle: &str, timeout: Duration) -> bool {
        if self.stdout_seen.iter().any(|line| line.contains(needle)) {
            return true;
        }
        let deadline = Instant::now() + timeout;
        while Instant::now() < deadline {
            match self.lines.recv_timeout(Duration::from_millis(20)) {
                Ok(line) => {
                    let matched = line.contains(needle);
                    self.stdout_seen.push(line);
                    if matched {
                        return true;
                    }
                }
                Err(mpsc::RecvTimeoutError::Timeout) => {}
                Err(mpsc::RecvTimeoutError::Disconnected) => break,
            }
        }
        self.stdout_seen.iter().any(|line| line.contains(needle))
    }

    fn wait_exit(&mut self, timeout: Duration) -> Option<std::process::ExitStatus> {
        let deadline = Instant::now() + timeout;
        loop {
            if let Ok(Some(status)) = self.child.try_wait() {
                return Some(status);
            }
            if Instant::now() >= deadline {
                return None;
            }
            std::thread::sleep(Duration::from_millis(15));
        }
    }

    fn stderr_text(&mut self) -> String {
        let mut text = String::new();
        if let Some(mut pipe) = self.child.stderr.take() {
            let _ = pipe.read_to_string(&mut text);
        }
        text
    }
}

impl Drop for ServerGuard {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// Sends raw bytes and reads until the peer closes the connection or `idle`
/// passes without further data (for keep-alive responses).
fn http_exchange(port: u16, request: &[u8], idle: Duration) -> String {
    let mut stream = TcpStream::connect(("127.0.0.1", port)).expect("loopback connect");
    stream
        .set_read_timeout(Some(Duration::from_millis(80)))
        .expect("read timeout");
    stream.write_all(request).expect("request write");
    stream.flush().ok();
    read_response(&mut stream, idle)
}

/// Like `http_exchange` but returns the exact bytes received from the server.
fn http_exchange_bytes(port: u16, request: &[u8], idle: Duration) -> Vec<u8> {
    let mut stream = TcpStream::connect(("127.0.0.1", port)).expect("loopback connect");
    stream
        .set_read_timeout(Some(Duration::from_millis(80)))
        .expect("read timeout");
    stream.write_all(request).expect("request write");
    stream.flush().ok();
    let mut collected: Vec<u8> = Vec::new();
    let mut last_data = Instant::now();
    let mut buffer = [0u8; 4096];
    loop {
        match stream.read(&mut buffer) {
            Ok(0) => break,
            Ok(count) => {
                collected.extend_from_slice(&buffer[..count]);
                last_data = Instant::now();
            }
            Err(_) => {
                if !collected.is_empty() && last_data.elapsed() >= idle {
                    break;
                }
                if last_data.elapsed() > Duration::from_secs(6) {
                    break;
                }
            }
        }
    }
    collected
}

fn read_response(stream: &mut TcpStream, idle: Duration) -> String {
    let mut collected: Vec<u8> = Vec::new();
    let mut last_data = Instant::now();
    let mut buffer = [0u8; 4096];
    loop {
        match stream.read(&mut buffer) {
            Ok(0) => break,
            Ok(count) => {
                collected.extend_from_slice(&buffer[..count]);
                last_data = Instant::now();
            }
            Err(error)
                if matches!(
                    error.kind(),
                    std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
                ) =>
            {
                if !collected.is_empty() && last_data.elapsed() >= idle {
                    break;
                }
                if last_data.elapsed() > Duration::from_secs(6) {
                    break;
                }
            }
            Err(_) => break,
        }
    }
    String::from_utf8_lossy(&collected).into_owned()
}

/// First line of a raw response. Accepts both the verbatim CRLF of socket
/// reads and the LF-normalised text returned through `print(debug_exchange())`
/// (Windows console printing translates `\n` to `\r\n`).
fn status_line(response: &str) -> &str {
    response
        .split(['\r', '\n'])
        .next()
        .unwrap_or_default()
        .trim()
}

/// Normalises response text to CRLF line endings for header/body assertions.
fn crlf(response: &str) -> String {
    response.replace("\r\n", "\n").replace('\n', "\r\n")
}

// ===========================================================================
// 1. Compile-time diagnostics
// ===========================================================================

#[test]
fn imports_resolve_builtin_http_module_and_reject_unknown_names() {
    let project = TempProject::new("imports_ok");
    assert_check_ok(
        &project,
        "from sylva.http import Request, Response, server\n\ndef h(req: Request) -> Response:\n    return Response(status=200, body=\"ok\")\n\nserver.route(\"GET\", \"/\", h)\n",
    );
    assert_check_ok(
        &project,
        "import sylva.http as http\n\ndef h(req: http.Request) -> http.Response:\n    return http.Response(status=200, body=\"ok\")\n\nhttp.server.route(\"GET\", \"/\", h)\n",
    );
    assert_check_ok(
        &project,
        "import sylva.http\n\ndef h(req: Request) -> Response:\n    return Response(status=200, body=\"ok\")\n",
    );
    // Existing import-free programs remain valid.
    assert_check_ok(&project, "let x = 1\nprint(x)\n");

    assert_check_fails(
        &project,
        "import sylva.foo\n",
        &["未知模块", "sylva.foo", "sylva.http"],
    );
    assert_check_fails(
        &project,
        "from sylva.http import Nope\n",
        &["sylva.http", "Nope", "Request"],
    );
    assert_check_fails(
        &project,
        "from sylva.http import Request, Request\n",
        &["重复"],
    );
    assert_check_fails(
        &project,
        "from sylva.http import server as dup\nfrom sylva.http import server as dup\n",
        &["重复"],
    );
    // A type alias and the server singleton share one namespace as well.
    assert_check_fails(
        &project,
        "from sylva.http import server as dup\nfrom sylva.http import Response as dup\nprint(dup)\n",
        &["重复"],
    );
    // HTTP handle types are unavailable without importing the module.
    assert_check_fails(
        &project,
        "def h(req: Request) -> Response:\n    return Response(status=200, body=\"x\")\n",
        &["Request", "sylva.http"],
    );
    assert_check_fails(
        &project,
        "def h(req: i64) -> i64:\n    return req\nlet r = Response(status=200, body=\"x\")\n",
        &["Response", "sylva.http"],
    );
    // Imports are only valid at the top level of a program.
    assert_check_fails(
        &project,
        "def f() -> void:\n    from sylva.http import server\n",
        &["顶层", "import"],
    );
}

#[test]
fn reserved_names_and_task_builtins_cannot_be_redefined() {
    let project = TempProject::new("reserved");
    for name in ["server", "Request", "Response", "Server"] {
        assert_check_fails(
            &project,
            &format!("def {name}() -> i64:\n    return 1\n"),
            &["不能用作函数名", name],
        );
    }
    for name in ["spawn", "raise", "sleep_ms", "yield_now"] {
        assert_check_fails(
            &project,
            &format!("def {name}() -> i64:\n    return 1\n"),
            &["不能重新定义", name],
        );
    }
    // `await` is a reserved keyword, so it cannot even be used as a function name.
    assert_check_fails(
        &project,
        "def await() -> i64:\n    return 1\n",
        &["保留关键字", "await"],
    );
}

#[test]
fn route_registration_is_validated_at_compile_time() {
    let project = TempProject::new("routes_check");
    let prelude = "from sylva.http import Request, Response, server\n\ndef h(req: Request) -> Response:\n    return Response(status=200, body=\"ok\")\n\n";
    // Duplicate method+path.
    assert_check_fails(
        &project,
        &format!("{prelude}server.route(\"GET\", \"/\", h)\nserver.route(\"GET\", \"/\", h)\n"),
        &["重复注册路由", "GET", "/"],
    );
    // Same path with a different method is allowed.
    assert_check_ok(
        &project,
        &format!("{prelude}server.route(\"GET\", \"/\", h)\nserver.route(\"POST\", \"/\", h)\n"),
    );
    // Unsupported method / non-static paths.
    assert_check_fails(
        &project,
        &format!("{prelude}server.route(\"FETCH\", \"/\", h)\n"),
        &["不支持的路由方法", "FETCH"],
    );
    assert_check_fails(
        &project,
        &format!("{prelude}server.route(\"GET\", \"no-slash\", h)\n"),
        &["必须以 `/` 开头"],
    );
    assert_check_fails(
        &project,
        &format!("{prelude}server.route(\"GET\", \"/a?x=1\", h)\n"),
        &["静态路径"],
    );
    // Handler must be a function name with the exact (Request) -> Response shape.
    let wrong_arity = "from sylva.http import Request, Response, server\n\ndef h(req: Request, extra: i64) -> Response:\n    return Response(status=200, body=\"ok\")\n\nserver.route(\"GET\", \"/\", h)\n";
    assert_check_fails(
        &project,
        wrong_arity,
        &["签名必须是", "Request", "Response"],
    );
    let wrong_return = "from sylva.http import Request, Response, server\n\ndef h(req: Request) -> i64:\n    return 1\n\nserver.route(\"GET\", \"/\", h)\n";
    assert_check_fails(&project, wrong_return, &["签名必须是", "Response"]);
    let wrong_param = "from sylva.http import Request, Response, server\n\ndef h(req: i64) -> Response:\n    return Response(status=200, body=\"ok\")\n\nserver.route(\"GET\", \"/\", h)\n";
    assert_check_fails(&project, wrong_param, &["签名必须是", "Request"]);
    assert_check_fails(
        &project,
        &format!("{prelude}server.route(\"GET\", \"/\", missing)\n"),
        &["尚未定义"],
    );
    let not_a_name = "from sylva.http import Request, Response, server\n\ndef h(req: Request) -> Response:\n    return Response(status=200, body=\"ok\")\n\ndef pick(req: Request) -> Response:\n    return h(req)\n\nserver.route(\"GET\", \"/\", pick(req))\n";
    assert_check_fails(&project, not_a_name, &["handler", "函数名"]);
    // Static listen address validation.
    assert_check_fails(
        &project,
        "from sylva.http import server\nserver.listen(\"8080\")\n",
        &["监听地址", "格式无效"],
    );
    assert_check_fails(
        &project,
        "from sylva.http import server\nserver.listen(\"127.0.0.1:70000\")\n",
        &["端口"],
    );
    assert_check_fails(
        &project,
        "from sylva.http import server\nserver.listen(\"[::1]:8080\")\n",
        &["IPv6"],
    );
}

#[test]
fn response_constructor_and_member_type_checks() {
    let project = TempProject::new("response_check");
    let wrap = |body: &str| {
        format!(
            "from sylva.http import Request, Response\n\ndef h(req: Request) -> Response:\n{body}\n"
        )
    };
    assert_check_ok(
        &project,
        &wrap("    return Response(status=200, body=\"ok\")"),
    );
    assert_check_ok(&project, &wrap("    return Response(200, \"ok\")"));
    assert_check_ok(
        &project,
        &wrap("    return Response(status=201, body_hex=\"00ff\")"),
    );
    assert_check_ok(
        &project,
        &wrap("    let r = Response(status=200, body=\"ok\")\n    return r.with_header(\"X-A\", \"b\")"),
    );
    assert_check_ok(
        &project,
        &wrap("    let r = Response(status=200, body=\"ok\")\n    r.set_header(\"X-A\", \"b\")\n    return r"),
    );
    assert_check_fails(
        &project,
        &wrap("    return Response(status=200, body=\"ok\", headers=\"x\")"),
        &["headers="],
    );
    assert_check_fails(
        &project,
        &wrap("    return Response(body=\"ok\")"),
        &["status"],
    );
    assert_check_fails(
        &project,
        &wrap("    return Response(status=200, body=\"ok\", body_hex=\"00\")"),
        &["只能指定"],
    );
    assert_check_fails(
        &project,
        &wrap("    return Response(status=200)"),
        &["只能指定"],
    );
    assert_check_fails(
        &project,
        &wrap("    return Response(status=\"200\", body=\"ok\")"),
        &["status", "类型不匹配"],
    );
    assert_check_fails(
        &project,
        &wrap("    return Response(status=200, body=42)"),
        &["body", "类型不匹配"],
    );
    assert_check_fails(
        &project,
        &wrap("    return Response(status=200, body=\"ok\", unknown=1)"),
        &["不支持参数", "unknown"],
    );
    assert_check_fails(
        &project,
        &wrap("    let r = Response(status=200, body=\"ok\")\n    r.status = 500\n    return r"),
        &["没有可赋值的成员", "status"],
    );
    assert_check_fails(
        &project,
        &wrap("    let r = Response(status=200, body=\"ok\")\n    return r.missing"),
        &["没有成员", "missing"],
    );
    assert_check_fails(
        &project,
        &wrap("    let r = Response(status=200, body=\"ok\")\n    return r.set_header(\"X\", 1)"),
        &["必须是 string"],
    );
    // Request is supplied by the server; it cannot be constructed by user code.
    assert_check_fails(
        &project,
        &wrap("    let fake = Request()\n    return Response(status=200, body=\"ok\")"),
        &["Request", "不能直接调用"],
    );
    assert_check_fails(
        &project,
        &wrap("    let n = req.unknown\n    return Response(status=200, body=\"ok\")"),
        &["Request", "没有成员"],
    );
}

#[test]
fn server_properties_are_type_checked() {
    let project = TempProject::new("server_props");
    let prelude = "from sylva.http import server\n";
    assert_check_ok(
        &project,
        &format!("{prelude}server.max_body = 1024\nserver.timeout_ms = 250\nserver.keepalive = false\nlet a = server.max_body\nlet b = server.timeout_ms\nlet c = server.keepalive\nlet d = server.routes\nlet e = server.shutdown\n"),
    );
    assert_check_fails(
        &project,
        &format!("{prelude}server.timeout_ms = \"fast\"\n"),
        &["timeout_ms", "i64"],
    );
    assert_check_fails(
        &project,
        &format!("{prelude}server.keepalive = 1\n"),
        &["keepalive", "bool"],
    );
    assert_check_fails(
        &project,
        &format!("{prelude}server.routes = 3\n"),
        &["只读属性", "routes"],
    );
    assert_check_fails(
        &project,
        &format!("{prelude}server.max_body = 0\n"),
        &["max_body", "1..=16777216"],
    );
    assert_check_fails(
        &project,
        &format!("{prelude}server.max_body += 1\n"),
        &["复合赋值"],
    );
    assert_check_fails(
        &project,
        &format!("{prelude}server.unknown = 1\n"),
        &["只读属性", "unknown"],
    );
}

// ===========================================================================
// 2. Cooperative tasks
// ===========================================================================

#[test]
fn tasks_produce_values_await_in_any_order_and_accept_void_work() {
    let project = TempProject::new("tasks_values");
    let program = r#"
def work(n: i64) -> i64:
    yield_now()
    return n * 10

def pure(n: i64) -> i64:
    return n + 1

let a = spawn(work(1))
let b = spawn(pure(41))
let c = spawn(work(3))
let label = spawn("hello")
print(await(c), await(b), await(label), await(a))
let square = spawn(12 * 12)
print(await(square))
"#;
    let output = run_ok(&project, program, "tasks_values.exe");
    assert!(output.contains("30 42 hello 10"), "{output}");
    assert!(output.contains("144"), "{output}");

    // Void task expressions are allowed; awaiting them only waits for completion.
    // (The spawned task starts on the next scheduler turn, i.e. at the `await`.)
    let void_program = r#"
def side_effect() -> void:
    print("side effect ran")
    return

let t = spawn(side_effect())
print("spawned")
await(t)
print("joined")
"#;
    let output = run_ok(&project, void_program, "tasks_void.exe");
    let lines: Vec<&str> = output.lines().collect();
    let tail = &lines[lines.len() - 3..];
    assert_eq!(tail, ["spawned", "side effect ran", "joined"], "{output}");
}

#[test]
fn tasks_call_functions_defined_later_and_handle_tensors_and_strings() {
    let project = TempProject::new("tasks_tensor");
    let program = r#"
let vector: Tensor[f32, (3)] = [1, 2, 3]
let scale = spawn(weighted_sum(vector, 10))

def weighted_sum(values: Tensor[f32, (N)], factor: i64) -> f32:
    return sum(values) * to_f32(factor)

print(await(scale))
"#;
    let output = run_ok(&project, program, "tasks_tensor.exe");
    // sum([1,2,3]) = 6; f32 * f32 => 60
    assert!(output.contains("60"), "{output}");

    let tensor_task = r#"
let a: Tensor[f32, (2, 2)] = [[1, 2], [3, 4]]
let b: Tensor[f32, (2, 2)] = [[1, 0], [0, 1]]
let product = spawn(a @ b)
let mapped = spawn(relu([[-1, 2], [3, -4]]))
print(await(product))
print(await(mapped))
"#;
    let output = run_ok(&project, tensor_task, "tasks_tensor2.exe");
    assert!(
        output.contains("tensor<f32, (2, 2)>\n[[1, 2],\n [3, 4]]"),
        "{output}"
    );
    assert!(
        output.contains("tensor<f32, (2, 2)>\n[[0, 2],\n [3, 0]]"),
        "{output}"
    );
}

#[test]
fn tasks_cooperate_through_yield_and_sleep_without_blocking_each_other() {
    let project = TempProject::new("tasks_coop");
    let program = r#"
def stamp(label: string, rounds: i64) -> string:
    for i in range(rounds):
        yield_now()
    return label

let first = spawn(stamp("A", 3))
let second = spawn(stamp("B", 1))
let third = spawn(stamp("C", 2))
print(await(first), await(second), await(third))

def nap() -> string:
    sleep_ms(30)
    return "awake"

let waiter = spawn(nap())
let other = spawn(7)
print(await(other), await(waiter))
"#;
    let output = run_ok(&project, program, "tasks_coop.exe");
    assert!(output.contains("A B C"), "{output}");
    assert!(output.contains("7 awake"), "{output}");
}

#[test]
fn detached_tasks_still_run_and_nested_awaits_complete() {
    let project = TempProject::new("tasks_detached");
    let program = r#"
def leaf(n: i64) -> i64:
    yield_now()
    return n * 2

def parent(n: i64) -> i64:
    let child = spawn(leaf(n))
    return await(child) + 1

let outer = spawn(parent(20))
print("nested", await(outer))

let detached = spawn(worker())
print("main continues")
yield_now()
print("main done")

def worker() -> i64:
    print("detached ran")
    return 99
"#;
    let output = run_ok(&project, program, "tasks_detached.exe");
    assert!(output.contains("nested 41"), "{output}");
    assert!(output.contains("detached ran"), "{output}");
    assert!(output.contains("main continues"), "{output}");
    assert!(output.contains("main done"), "{output}");
}

#[test]
fn await_checks_its_argument_type() {
    let project = TempProject::new("await_type");
    assert_check_fails(
        &project,
        "let x = 5\nlet y = await(x)\n",
        &["await", "Task"],
    );
    assert_check_fails(
        &project,
        "def f() -> i64:\n    return spawn(1)\nlet t = spawn(1)\nprint(await(f))\n",
        &["await", "Task"],
    );
    assert_check_fails(
        &project,
        "let t = spawn(1)\nlet x = await()\n",
        &["await", "恰好 1 个"],
    );
    assert_check_ok(
        &project,
        "let t = spawn(20 + 1)\nlet x: i64 = await(t)\nprint(x)\n",
    );
    // `f()` returns i64 (default) while `spawn` yields Task[i64]; ensure
    // passing a Task where a scalar is expected is a type error.
    assert_check_fails(
        &project,
        "let t = spawn(1)\nlet n: i64 = t\n",
        &["Task[i64]", "i64"],
    );
}

#[test]
fn awaited_task_failure_is_propagated_with_diagnostic() {
    let project = TempProject::new("tasks_fail");
    let program = r#"
def boom() -> i64:
    raise("bad worker")

let first = spawn(boom())
let second = spawn(7 * 6)
print("before", await(second))
let x = await(first)
print("never reached", x)
"#;
    let combined = run_fails(
        &project,
        program,
        "tasks_fail.exe",
        &["Sylva task runtime error", "bad worker"],
    );
    assert!(combined.contains("before 42"), "{combined}");
    assert!(!combined.contains("never reached"), "{combined}");
}

#[test]
fn failure_propagates_through_await_chains_and_unawaited_failures_are_reported() {
    let project = TempProject::new("tasks_chain");
    let chain = r#"
def leaf() -> i64:
    yield_now()
    raise("root cause: device offline")

def middle() -> i64:
    let child = spawn(leaf())
    return await(child) + 1

let top = spawn(middle())
print("chain result", await(top))
"#;
    let combined = run_fails(
        &project,
        chain,
        "tasks_chain.exe",
        &["Sylva task runtime error", "root cause: device offline"],
    );
    assert!(!combined.contains("chain result"), "{combined}");

    // A failure inside a returning function may be the final statement.
    let diverging = r#"
def guard(ok: bool) -> i64:
    if ok:
        return 1
    raise("guard rejected")

let good = spawn(guard(true))
print("good", await(good))
let bad = spawn(guard(false))
print("bad", await(bad))
"#;
    run_fails(
        &project,
        diverging,
        "tasks_guard.exe",
        &["Sylva task runtime error", "guard rejected"],
    );

    // An un-awaited failed task is reported at shutdown with non-zero exit.
    let orphan = r#"
def lonely() -> i64:
    raise("nobody awaited me")

let _ignored = spawn(lonely())
print("main finished")
"#;
    let combined = run_fails(
        &project,
        orphan,
        "tasks_orphan.exe",
        &["Sylva task runtime error", "nobody awaited me"],
    );
    assert!(combined.contains("main finished"), "{combined}");

    // `raise` at top level also exits non-zero with the message.
    run_fails(
        &project,
        "raise(\"top level failure\")\nprint(\"unreachable\")\n",
        "tasks_raise.exe",
        &["Sylva task runtime error", "top level failure"],
    );
    assert_check_fails(&project, "raise(42)\n", &["raise", "string"]);
}

#[test]
fn references_cannot_escape_into_spawned_tasks() {
    let project = TempProject::new("tasks_borrow");
    // Direct reference expressions.
    assert_check_fails(
        &project,
        "let x = 1\nlet t = spawn(&x)\n",
        &["任务边界", "按值捕获"],
    );
    assert_check_fails(
        &project,
        "let x = 1\nlet t = spawn(&mut x)\n",
        &["任务边界", "按值捕获"],
    );
    // Passing a reference to a function inside spawn.
    assert_check_fails(
        &project,
        "def inc(p: &mut i64) -> i64:\n    *p += 1\n    return *p\nlet x = 1\nlet t = spawn(inc(&mut x))\n",
        &["任务边界", "按值捕获"],
    );
    // Reborrowing an existing reference variable inside spawn.
    assert_check_fails(
        &project,
        "def read(p: &i64) -> i64:\n    return *p\nlet x = 1\nlet r = &x\nlet t = spawn(read(r))\n",
        &["任务边界", "按值捕获"],
    );
    // Dereferencing a reference variable inside spawn.
    assert_check_fails(
        &project,
        "let x = 1\nlet r = &x\nlet t = spawn(*r)\n",
        &["任务边界", "按值捕获"],
    );
    // A reference held in a variable captured by the spawned expression.
    // (`&x` may only be used to initialise a reference variable or as a
    // reference argument; the capture is rejected as soon as it is legal to
    // form the expression, e.g. as a reference-typed argument.)
    assert_check_fails(
        &project,
        "def read(p: &i64) -> i64:\n    return *p\nlet x = 1\nlet r = &x\nlet t = spawn(forward(r))\nprint(await(t))\ndef forward(q: &i64) -> i64:\n    return read(q)\n",
        &["任务边界"],
    );
    assert_check_fails(
        &project,
        "let x = 1\nlet r = &mut x\nlet t = spawn(*r + 1)\n",
        &["任务边界", "按值捕获"],
    );
    // By-value capture of ordinary scalars remains fine.
    assert_check_ok(
        &project,
        "let x = 10\nlet t = spawn(x * 2)\nprint(await(t))\n",
    );
}

// ===========================================================================
// 3. HTTP behaviour without sockets (`server.debug_exchange`)
// ===========================================================================

const BASIC_ROUTES: &str = r#"
from sylva.http import Request, Response, server

def index(req: Request) -> Response:
    return Response(status=200, body="Hello Sylva")

def health(req: Request) -> Response:
    let resp = Response(status=200, body="ok")
    return resp.with_header("X-Engine", "sylva-http")

def echo(req: Request) -> Response:
    return Response(status=201, body=req.body)

def info(req: Request) -> Response:
    let method = req.method
    let path = req.path
    let query = req.query
    let header = req.header("X-Trace")
    let version = req.version
    return Response(status=200, body=f"{method}|{path}|{query}|{header}|{version}")

def head_only(req: Request) -> Response:
    return Response(status=200, body="hello-head")

server.route("GET", "/", index)
server.route("GET", "/health", health)
server.route("POST", "/echo", echo)
server.route("POST", "/info", info)
server.route("GET", "/head", head_only)
"#;

#[test]
fn debug_exchange_serves_routes_headers_and_bodies() {
    let response = debug_response(
        BASIC_ROUTES,
        "GET / HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n",
    );
    assert_eq!(status_line(&response), "HTTP/1.1 200 OK", "{response}");
    assert!(response.contains("Content-Length: 11\r\n"), "{response}");
    assert!(
        response.contains("Content-Type: text/plain; charset=utf-8\r\n"),
        "{response}"
    );
    assert!(response.contains("Connection: close\r\n"), "{response}");
    assert!(response.ends_with("\r\n\r\nHello Sylva"), "{response}");

    let response = debug_response(
        BASIC_ROUTES,
        "GET /health?verbose=1 HTTP/1.1\r\nHost: localhost\r\n\r\n",
    );
    assert_eq!(status_line(&response), "HTTP/1.1 200 OK", "{response}");
    assert!(response.contains("X-Engine: sylva-http\r\n"), "{response}");
    assert!(
        response.contains("Connection: keep-alive\r\n"),
        "{response}"
    );
    assert!(response.ends_with("\r\n\r\nok"), "{response}");

    // Request accessors: method, path, query string, header and version.
    let response = debug_response(
        BASIC_ROUTES,
        "POST /info?tag=a&tag=b HTTP/1.1\r\nHost: localhost\r\nX-Trace: abc123\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
    );
    assert_eq!(status_line(&response), "HTTP/1.1 200 OK", "{response}");
    assert!(
        response.ends_with("\r\n\r\nPOST|/info|tag=a&tag=b|abc123|HTTP/1.1"),
        "{response}"
    );
}

#[test]
fn debug_exchange_reads_post_bodies_and_returns_binary_or_utf8_payloads() {
    let response = debug_response(
        BASIC_ROUTES,
        "POST /echo HTTP/1.1\r\nHost: localhost\r\nContent-Length: 11\r\nConnection: close\r\n\r\nhello world",
    );
    assert_eq!(status_line(&response), "HTTP/1.1 201 Created", "{response}");
    assert!(response.contains("Content-Length: 11\r\n"), "{response}");
    assert!(response.ends_with("\r\n\r\nhello world"), "{response}");

    // Empty POST body is legal with Content-Length: 0 or absent for POST.
    let response = debug_response(
        BASIC_ROUTES,
        "POST /echo HTTP/1.1\r\nHost: localhost\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
    );
    assert_eq!(status_line(&response), "HTTP/1.1 201 Created", "{response}");
    assert!(response.contains("Content-Length: 0\r\n"), "{response}");

    let binary_program = r#"
from sylva.http import Request, Response, server

def blob(req: Request) -> Response:
    return Response(status=200, body_hex="00ff0a41")

def inspect(req: Request) -> Response:
    return Response(status=200, body=req.body_hex)

server.route("GET", "/blob", blob)
server.route("POST", "/inspect", inspect)
"#;
    let response = debug_response(
        binary_program,
        "GET /blob HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n",
    );
    assert_eq!(status_line(&response), "HTTP/1.1 200 OK", "{response}");
    assert!(response.contains("Content-Length: 4\r\n"), "{response}");
    // `debug_exchange` returns the raw response as a lossy UTF-8 string, so the
    // non-UTF-8 byte 0xFF appears as U+FFFD here and bare LF in the binary body
    // is normalised with the other newlines; the live socket test below
    // verifies that the bytes on the wire are exactly 00 ff 0a 41.
    let (_, body) = split_body(&response);
    assert_eq!(
        body.replace("\r\n", "\n"),
        "\u{0}\u{fffd}\nA",
        "{response:?}"
    );

    let response = debug_response(
        binary_program,
        "POST /inspect HTTP/1.1\r\nHost: localhost\r\nContent-Length: 3\r\nConnection: close\r\n\r\nok!",
    );
    assert!(response.ends_with("\r\n\r\n6f6b21"), "{response}");
}

#[test]
fn debug_exchange_handles_utf8_head_requests_and_status_text() {
    let program = r#"
from sylva.http import Request, Response, server

def utf8(req: Request) -> Response:
    return Response(status=200, body="你好 Sylva")

def created(req: Request) -> Response:
    let resp = Response(status=201, body="made")
    resp.set_header("Location", "/items/1")
    resp.set_header("X-Custom", "a")
    resp.set_header("X-Custom", "b")
    return resp

def missing(req: Request) -> Response:
    return Response(status=404, body="nope")

def empty(req: Request) -> Response:
    return Response(status=204, body="")

server.route("GET", "/utf8", utf8)
server.route("POST", "/created", created)
server.route("GET", "/missing", missing)
server.route("GET", "/empty", empty)
"#;
    let response = debug_response(
        program,
        "GET /utf8 HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n",
    );
    assert_eq!(status_line(&response), "HTTP/1.1 200 OK", "{response}");
    // "你好 Sylva" is 3 + 3 + 1 + 5 = 12 UTF-8 bytes.
    assert!(response.contains("Content-Length: 12\r\n"), "{response}");
    assert!(response.ends_with("\r\n\r\n你好 Sylva"), "{response}");

    let response = debug_response(
        program,
        "POST /created HTTP/1.1\r\nHost: localhost\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
    );
    assert_eq!(status_line(&response), "HTTP/1.1 201 Created", "{response}");
    assert!(response.contains("Location: /items/1\r\n"), "{response}");
    // set_header replaces an existing header case-insensitively.
    assert!(response.contains("X-Custom: b\r\n"), "{response}");
    assert!(!response.contains("X-Custom: a\r\n"), "{response}");

    let response = debug_response(
        program,
        "GET /missing HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n",
    );
    assert_eq!(
        status_line(&response),
        "HTTP/1.1 404 Not Found",
        "{response}"
    );
    assert!(response.ends_with("\r\n\r\nnope"), "{response}");

    let response = debug_response(
        program,
        "GET /empty HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n",
    );
    assert_eq!(
        status_line(&response),
        "HTTP/1.1 204 No Content",
        "{response}"
    );
    assert!(!response.contains("Content-Length"), "{response}");
    assert!(response.ends_with("\r\n\r\n"), "{response}");
}

#[test]
fn debug_exchange_maps_method_mismatch_to_405_with_allow_header() {
    let response = debug_response(
        BASIC_ROUTES,
        "GET /echo HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n",
    );
    assert_eq!(
        status_line(&response),
        "HTTP/1.1 405 Method Not Allowed",
        "{response}"
    );
    assert!(response.contains("Allow: POST\r\n"), "{response}");
    assert!(response.contains("Content-Length: 23\r\n"), "{response}");
    assert_response(
        &response,
        "HTTP/1.1 405 Method Not Allowed",
        "405 Method Not Allowed\n",
    );

    let response = debug_response(
        BASIC_ROUTES,
        "DELETE / HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n",
    );
    assert_eq!(
        status_line(&response),
        "HTTP/1.1 405 Method Not Allowed",
        "{response}"
    );
    assert!(response.contains("Allow: GET, HEAD\r\n"), "{response}");
    assert_response(
        &response,
        "HTTP/1.1 405 Method Not Allowed",
        "405 Method Not Allowed\n",
    );

    let response = debug_response(
        BASIC_ROUTES,
        "GET /no-such-route HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n",
    );
    assert_response(&response, "HTTP/1.1 404 Not Found", "404 Not Found\n");
}

#[test]
fn debug_exchange_malformed_requests_produce_client_errors() {
    let cases: &[(&str, &str, &str)] = &[
        // Malformed request line (only two fields).
        ("GET /\r\n\r\n", "400 Bad Request", "400 Bad Request\n"),
        // Garbage text.
        (
            "not http at all\r\n\r\n",
            "400 Bad Request",
            "400 Bad Request\n",
        ),
        // Missing mandatory Host header for HTTP/1.1.
        (
            "GET / HTTP/1.1\r\nConnection: close\r\n\r\n",
            "400 Bad Request",
            "400 Bad Request\n",
        ),
        // Relative target not starting with `/`.
        (
            "GET index.html HTTP/1.1\r\nHost: x\r\n\r\n",
            "400 Bad Request",
            "400 Bad Request\n",
        ),
        // Request targets containing spaces cannot appear (split gives 4 fields).
        (
            "GET /a /b HTTP/1.1\r\nHost: x\r\n\r\n",
            "400 Bad Request",
            "400 Bad Request\n",
        ),
        // Lower-case method.
        (
            "get / HTTP/1.1\r\nHost: x\r\n\r\n",
            "400 Bad Request",
            "400 Bad Request\n",
        ),
        // Missing colon in header.
        (
            "GET / HTTP/1.1\r\nHost: x\r\nBrokenHeader\r\n\r\n",
            "400 Bad Request",
            "400 Bad Request\n",
        ),
        // Whitespace before header colon.
        (
            "GET / HTTP/1.1\r\nHost : x\r\n\r\n",
            "400 Bad Request",
            "400 Bad Request\n",
        ),
        // Invalid Content-Length.
        (
            "POST /echo HTTP/1.1\r\nHost: x\r\nContent-Length: abc\r\n\r\n",
            "400 Bad Request",
            "400 Bad Request\n",
        ),
        (
            "POST /echo HTTP/1.1\r\nHost: x\r\nContent-Length: -1\r\n\r\n",
            "400 Bad Request",
            "400 Bad Request\n",
        ),
        // Conflicting duplicate Content-Length values (smuggling attempt).
        (
            "POST /echo HTTP/1.1\r\nHost: x\r\nContent-Length: 3\r\nContent-Length: 4\r\n\r\nabc",
            "400 Bad Request",
            "400 Bad Request\n",
        ),
        // Unsupported HTTP version.
        (
            "GET / HTTP/2.0\r\nHost: x\r\n\r\n",
            "505 HTTP Version Not Supported",
            "505 HTTP Version Not Supported\n",
        ),
        // Unsupported transfer coding.
        (
            "POST /echo HTTP/1.1\r\nHost: x\r\nTransfer-Encoding: chunked\r\n\r\n0\r\n\r\n",
            "501 Not Implemented",
            "501 Not Implemented\n",
        ),
        // Unknown method.
        (
            "BREW / HTTP/1.1\r\nHost: x\r\n\r\n",
            "501 Not Implemented",
            "501 Not Implemented\n",
        ),
        // Percent-escape that is not valid hex.
        (
            "GET /%zz HTTP/1.1\r\nHost: x\r\n\r\n",
            "400 Bad Request",
            "400 Bad Request\n",
        ),
        // Control character inside header value.
        (
            "GET / HTTP/1.1\r\nHost: x\r\nX-Bad: a\x01b\r\n\r\n",
            "400 Bad Request",
            "400 Bad Request\n",
        ),
    ];
    for (raw, status, body_tail) in cases {
        let response = debug_response(BASIC_ROUTES, raw);
        assert_eq!(
            status_line(&response),
            format!("HTTP/1.1 {status}"),
            "request {:?} produced:\n{response:?}",
            raw
        );
        assert!(
            response.contains("Connection: close\r\n"),
            "rejected request {:?} must close the connection:\n{response:?}",
            raw
        );
        let (_, body) = split_body(&response);
        let expected_body = body_tail.trim_end_matches('\n');
        assert_eq!(
            body.replace("\r\n", "\n").trim_end_matches('\n'),
            expected_body,
            "request {raw:?} body mismatch:\n{response:?}"
        );
    }
}

#[test]
fn debug_exchange_enforces_request_line_header_and_body_limits() {
    // Body above configured server.max_body -> 413.
    let limited = r#"
from sylva.http import Request, Response, server

def echo(req: Request) -> Response:
    return Response(status=200, body=req.body)

server.route("POST", "/echo", echo)
server.max_body = 8
"#;
    let ok = debug_response(
        limited,
        "POST /echo HTTP/1.1\r\nHost: x\r\nContent-Length: 8\r\nConnection: close\r\n\r\n12345678",
    );
    assert_eq!(status_line(&ok), "HTTP/1.1 200 OK", "{ok}");
    let too_big = debug_response(
        limited,
        "POST /echo HTTP/1.1\r\nHost: x\r\nContent-Length: 9\r\nConnection: close\r\n\r\n123456789",
    );
    assert_eq!(
        status_line(&too_big),
        "HTTP/1.1 413 Payload Too Large",
        "{too_big}"
    );
    assert!(too_big.contains("Connection: close\r\n"), "{too_big}");
    assert_response(
        &too_big,
        "HTTP/1.1 413 Payload Too Large",
        "413 Payload Too Large\n",
    );

    // Oversized declared length is rejected before any body is read.
    let huge = debug_response(
        BASIC_ROUTES,
        "POST /echo HTTP/1.1\r\nHost: x\r\nContent-Length: 99999999\r\nConnection: close\r\n\r\n",
    );
    assert_eq!(
        status_line(&huge),
        "HTTP/1.1 413 Payload Too Large",
        "{huge}"
    );

    // Request line above 4096 bytes -> 414.
    let long_target = format!("/{}", "a".repeat(4200));
    let long_line = debug_response(
        BASIC_ROUTES,
        &format!("GET {long_target} HTTP/1.1\r\nHost: x\r\nConnection: close\r\n\r\n"),
    );
    assert_eq!(
        status_line(&long_line),
        "HTTP/1.1 414 URI Too Long",
        "{long_line}"
    );

    // A single header line above 8192 bytes -> 431.
    let long_header = debug_response(
        BASIC_ROUTES,
        &format!(
            "GET / HTTP/1.1\r\nHost: x\r\nX-Big: {}\r\nConnection: close\r\n\r\n",
            "v".repeat(8300)
        ),
    );
    assert_eq!(
        status_line(&long_header),
        "HTTP/1.1 431 Request Header Fields Too Large",
        "{long_header}"
    );

    // More than 100 header fields -> 431.
    let mut many = String::from("GET / HTTP/1.1\r\nHost: x\r\n");
    for i in 0..110 {
        many.push_str(&format!("X-H{i}: v\r\n"));
    }
    many.push_str("Connection: close\r\n\r\n");
    let too_many = debug_response(BASIC_ROUTES, &many);
    assert_eq!(
        status_line(&too_many),
        "HTTP/1.1 431 Request Header Fields Too Large",
        "{too_many}"
    );

    // Total header block above 32 KiB with individually small lines -> 431.
    // 90 headers x ~380 bytes stays below the count and per-line limits.
    let mut bulky = String::from("GET / HTTP/1.1\r\nHost: x\r\n");
    for i in 0..90 {
        bulky.push_str(&format!("X-Pad-{i}: {}\r\n", "p".repeat(380)));
    }
    bulky.push_str("Connection: close\r\n\r\n");
    let too_large = debug_response(BASIC_ROUTES, &bulky);
    assert_eq!(
        status_line(&too_large),
        "HTTP/1.1 431 Request Header Fields Too Large",
        "{too_large}"
    );
}

#[test]
fn failing_handler_returns_500_and_server_keeps_serving() {
    let program = r#"
from sylva.http import Request, Response, server

def boom(req: Request) -> Response:
    raise("kaboom from handler")

def via_task(req: Request) -> Response:
    let child = spawn(explode())
    let value = await(child)
    return Response(status=200, body=f"value={value}")

def explode() -> i64:
    raise("child task failed")

def ok(req: Request) -> Response:
    return Response(status=200, body="still alive")

server.route("GET", "/boom", boom)
server.route("GET", "/via-task", via_task)
server.route("GET", "/ok", ok)
print(server.debug_exchange("GET /boom HTTP/1.1\r\nHost: t\r\nConnection: close\r\n\r\n"))
print("<<<SEP>>>")
print(server.debug_exchange("GET /via-task HTTP/1.1\r\nHost: t\r\nConnection: close\r\n\r\n"))
print("<<<SEP>>>")
print(server.debug_exchange("GET /ok HTTP/1.1\r\nHost: t\r\nConnection: close\r\n\r\n"))
"#;
    let project = TempProject::new("http_500");
    let output_path = project.0.join("isolate.exe");
    let source_path = project.source(program);
    let output = sylva(&[
        "run",
        path_text(&source_path),
        "-o",
        path_text(&output_path),
    ]);
    let out = stdout(&output);
    let err = stderr(&output);
    // The server process itself keeps running: handler failures are isolated.
    assert!(
        output.status.success(),
        "handler failures must not kill the server:\nstdout:\n{out}\nstderr:\n{err}"
    );
    // `sylva run` echoes the compiler's "已生成可执行文件" lines first; only the
    // program's own output follows them.
    let program_start = out.find("HTTP/1.1 ").unwrap_or(0);
    let mut parts = out[program_start..].split("<<<SEP>>>");
    let boom = crlf(parts.next().expect("first exchange"));
    let via_task = crlf(parts.next().expect("second exchange"));
    let ok = crlf(parts.next().expect("third exchange"));
    assert!(
        boom.contains("HTTP/1.1 500 Internal Server Error"),
        "{boom}"
    );
    assert!(boom.contains("Connection: close\r\n"), "{boom}");
    // `print(raw)` appends one newline after the framework's error page.
    assert!(
        boom.ends_with("\r\n\r\n500 Internal Server Error\r\n\r\n"),
        "{boom:?}"
    );
    assert!(
        via_task.contains("HTTP/1.1 500 Internal Server Error"),
        "{via_task}"
    );
    assert!(
        via_task.ends_with("\r\n\r\n500 Internal Server Error\r\n\r\n"),
        "{via_task:?}"
    );
    assert!(ok.contains("HTTP/1.1 200 OK"), "{ok}");
    assert!(ok.contains("still alive"), "{ok}");
    // Diagnostics name the route and the original failure message on stderr.
    assert!(err.contains("Sylva http runtime error"), "{err}");
    assert!(err.contains("GET /boom"), "{err}");
    assert!(err.contains("kaboom from handler"), "{err}");
    assert!(err.contains("GET /via-task"), "{err}");
    assert!(err.contains("child task failed"), "{err}");
}

#[test]
fn server_reset_and_configuration_introspection_work_in_process() {
    let program = r#"
from sylva.http import Request, Response, server

def h(req: Request) -> Response:
    return Response(status=200, body="ok")

print(server.routes, server.max_body, server.timeout_ms, server.keepalive, server.shutdown)
server.route("GET", "/a", h)
server.route("GET", "/b", h)
server.max_body = 10
server.timeout_ms = 250
server.keepalive = false
print(server.routes, server.max_body, server.timeout_ms, server.keepalive)
server.reset()
print(server.routes, server.max_body, server.timeout_ms, server.keepalive, server.shutdown)
"#;
    let project = TempProject::new("server_state");
    let output = run_ok(&project, program, "server_state.exe");
    let lines: Vec<&str> = output.lines().collect();
    let tail = &lines[lines.len() - 3..];
    assert_eq!(tail[0], "0 65536 5000 true false", "{output}");
    assert_eq!(tail[1], "2 10 250 false", "{output}");
    assert_eq!(tail[2], "0 65536 5000 true false", "{output}");
}

// ===========================================================================
// 4. Live loopback servers
// ===========================================================================

#[test]
fn live_server_serves_routes_over_loopback_and_shuts_down_gracefully() {
    let port = pick_port();
    let program = format!(
        r#"
from sylva.http import Request, Response, server

def index(req: Request) -> Response:
    return Response(status=200, body="Hello Sylva")

def health(req: Request) -> Response:
    let resp = Response(status=200, body="ok")
    return resp.with_header("X-Health", "green")

def echo(req: Request) -> Response:
    return Response(status=201, body=req.body)

def echo_hex(req: Request) -> Response:
    return Response(status=200, body=req.body_hex)

def blob(req: Request) -> Response:
    return Response(status=200, body_hex="00ff0a41")

def stop(req: Request) -> Response:
    server.shutdown()
    return Response(status=200, body="stopping")

server.route("GET", "/", index)
server.route("GET", "/health", health)
server.route("POST", "/echo", echo)
server.route("POST", "/echo-hex", echo_hex)
server.route("GET", "/blob", blob)
server.route("POST", "/stop", stop)
server.listen("127.0.0.1:{port}")
"#
    );
    let project = TempProject::new("live_basic");
    let exe = build(&project, &program, "live.exe");
    let mut server = ServerGuard::start(&exe, &format!("http://127.0.0.1:{port}"));

    let get = |path: &str| {
        http_exchange(
            port,
            format!("GET {path} HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n")
                .as_bytes(),
            Duration::from_millis(150),
        )
    };
    let send_raw = |raw: &str| http_exchange(port, raw.as_bytes(), Duration::from_millis(150));

    let response = get("/");
    assert_eq!(status_line(&response), "HTTP/1.1 200 OK", "{response:?}");
    assert!(response.contains("Content-Length: 11\r\n"), "{response:?}");
    assert!(response.ends_with("\r\n\r\nHello Sylva"), "{response:?}");

    let response = get("/health");
    assert_eq!(status_line(&response), "HTTP/1.1 200 OK", "{response:?}");
    assert!(response.contains("X-Health: green\r\n"), "{response:?}");
    assert!(response.contains("Connection: close\r\n"), "{response:?}");

    // 404 and 405 over real sockets.
    assert_eq!(status_line(&get("/nope")), "HTTP/1.1 404 Not Found");
    let response = get("/echo");
    assert_eq!(status_line(&response), "HTTP/1.1 405 Method Not Allowed");
    assert!(response.contains("Allow: POST\r\n"), "{response:?}");

    // POST with Content-Length body.
    let response = send_raw(
        "POST /echo HTTP/1.1\r\nHost: 127.0.0.1\r\nContent-Length: 11\r\nConnection: close\r\n\r\nhello world",
    );
    assert_eq!(
        status_line(&response),
        "HTTP/1.1 201 Created",
        "{response:?}"
    );
    assert!(response.ends_with("\r\n\r\nhello world"), "{response:?}");

    // Binary request body is preserved byte-for-byte and readable as hex.
    let mut binary = Vec::from(
        "POST /echo-hex HTTP/1.1\r\nHost: x\r\nContent-Length: 4\r\nConnection: close\r\n\r\n"
            .as_bytes(),
    );
    binary.extend_from_slice(&[0x00, 0xff, 0x10, 0x41]);
    let mut stream = TcpStream::connect(("127.0.0.1", port)).expect("connect");
    stream
        .set_read_timeout(Some(Duration::from_millis(80)))
        .ok();
    stream.write_all(&binary).expect("write binary");
    let response = read_response(&mut stream, Duration::from_millis(150));
    assert_eq!(status_line(&response), "HTTP/1.1 200 OK", "{response:?}");
    // `req.body_hex` reports the received bytes as lowercase hex text.
    assert!(response.contains("Content-Length: 8\r\n"), "{response:?}");
    assert!(response.ends_with("\r\n\r\n00ff1041"), "{response:?}");

    // Binary response body survives the wire unchanged. `read_response` is
    // lossy for display only; inspect the raw bytes here instead.
    let raw = http_exchange_bytes(
        port,
        b"GET /blob HTTP/1.1\r\nHost: x\r\nConnection: close\r\n\r\n",
        Duration::from_millis(150),
    );
    let split = raw
        .windows(4)
        .position(|window| window == b"\r\n\r\n")
        .expect("response head terminator");
    let head = String::from_utf8_lossy(&raw[..split]);
    assert!(head.starts_with("HTTP/1.1 200 OK\r\n"), "{head}");
    assert!(head.contains("Content-Length: 4\r\n"), "{head}");
    assert_eq!(
        &raw[split + 4..],
        &[0x00, 0xff, 0x0a, 0x41],
        "binary body must be exact"
    );

    // Malformed request gets 400 over a real socket.
    let response = send_raw("BADREQUEST\r\n\r\n");
    assert_eq!(
        status_line(&response),
        "HTTP/1.1 400 Bad Request",
        "{response:?}"
    );

    // Keep-alive: two requests on one connection.
    let mut stream = TcpStream::connect(("127.0.0.1", port)).expect("connect");
    stream
        .set_read_timeout(Some(Duration::from_millis(80)))
        .ok();
    stream
        .write_all(b"GET /health HTTP/1.1\r\nHost: x\r\n\r\n")
        .expect("first keep-alive write");
    let first = read_response(&mut stream, Duration::from_millis(180));
    assert_eq!(status_line(&first), "HTTP/1.1 200 OK", "{first:?}");
    assert!(first.contains("Connection: keep-alive\r\n"), "{first:?}");
    assert!(first.ends_with("ok"), "{first:?}");
    stream
        .write_all(b"GET /health HTTP/1.1\r\nHost: x\r\nConnection: close\r\n\r\n")
        .expect("second keep-alive write");
    let second = read_response(&mut stream, Duration::from_millis(180));
    assert_eq!(status_line(&second), "HTTP/1.1 200 OK", "{second:?}");
    assert!(second.contains("Connection: close\r\n"), "{second:?}");
    assert!(second.ends_with("ok"), "{second:?}");

    // Graceful shutdown from inside a handler: the in-flight response arrives,
    // the loop reports the stop and the process exits cleanly.
    let response = send_raw(
        "POST /stop HTTP/1.1\r\nHost: x\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
    );
    assert_eq!(status_line(&response), "HTTP/1.1 200 OK", "{response:?}");
    assert!(response.ends_with("\r\n\r\nstopping"), "{response:?}");
    assert!(
        server.wait_for_line("Sylva HTTP server stopped", Duration::from_secs(5)),
        "missing stop message; stdout: {:?}",
        server.stdout_seen
    );
    let status = server
        .wait_exit(Duration::from_secs(5))
        .expect("server should exit after shutdown");
    assert!(status.success(), "server exited with {status}");
    let err = server.stderr_text();
    assert!(!err.contains("Sylva task runtime error"), "{err}");
}

#[test]
fn live_server_handles_concurrent_connections_cooperatively() {
    let port = pick_port();
    let program = format!(
        r#"
from sylva.http import Request, Response, server

def slow(req: Request) -> Response:
    sleep_ms(250)
    return Response(status=200, body="slow-done")

def fast(req: Request) -> Response:
    return Response(status=200, body="fast-done")

def stop(req: Request) -> Response:
    server.shutdown()
    return Response(status=200, body="bye")

server.route("GET", "/slow", slow)
server.route("GET", "/fast", fast)
server.route("POST", "/stop", stop)
server.listen("127.0.0.1:{port}")
"#
    );
    let project = TempProject::new("live_concurrent");
    let exe = build(&project, &program, "concurrent.exe");
    let mut server = ServerGuard::start(&exe, &format!("http://127.0.0.1:{port}"));

    // Slow request starts first and parks in sleep_ms; the fast request must
    // complete while the slow handler is still waiting.
    let slow_port = port;
    let slow = std::thread::spawn(move || {
        http_exchange(
            slow_port,
            b"GET /slow HTTP/1.1\r\nHost: x\r\nConnection: close\r\n\r\n",
            Duration::from_millis(200),
        )
    });
    std::thread::sleep(Duration::from_millis(40));
    let fast_started = Instant::now();
    let fast = http_exchange(
        port,
        b"GET /fast HTTP/1.1\r\nHost: x\r\nConnection: close\r\n\r\n",
        Duration::from_millis(200),
    );
    let fast_elapsed = fast_started.elapsed();
    assert_eq!(status_line(&fast), "HTTP/1.1 200 OK", "{fast:?}");
    assert!(fast.ends_with("fast-done"), "{fast:?}");
    assert!(
        fast_elapsed < Duration::from_millis(220),
        "fast request was blocked behind the sleeping handler: {fast_elapsed:?}"
    );
    let slow_response = slow.join().expect("slow request thread");
    assert_eq!(
        status_line(&slow_response),
        "HTTP/1.1 200 OK",
        "{slow_response:?}"
    );
    assert!(slow_response.ends_with("slow-done"), "{slow_response:?}");

    // Several simultaneous clients each get their own response.
    let mut workers = Vec::new();
    for _ in 0..6 {
        workers.push(std::thread::spawn(move || {
            http_exchange(
                port,
                b"GET /fast HTTP/1.1\r\nHost: x\r\nConnection: close\r\n\r\n",
                Duration::from_millis(200),
            )
        }));
    }
    for worker in workers {
        let response = worker.join().expect("client thread");
        assert_eq!(status_line(&response), "HTTP/1.1 200 OK", "{response:?}");
        assert!(response.ends_with("fast-done"), "{response:?}");
    }

    let response = http_exchange(
        port,
        b"POST /stop HTTP/1.1\r\nHost: x\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
        Duration::from_millis(150),
    );
    assert_eq!(status_line(&response), "HTTP/1.1 200 OK");
    assert!(server.wait_for_line("Sylva HTTP server stopped", Duration::from_secs(5)));
    assert!(server
        .wait_exit(Duration::from_secs(5))
        .is_some_and(|status| status.success()));
}

#[test]
fn live_server_enforces_timeouts_early_disconnects_and_body_limits() {
    let port = pick_port();
    let program = format!(
        r#"
from sylva.http import Request, Response, server

server.timeout_ms = 160
server.max_body = 16

def echo(req: Request) -> Response:
    return Response(status=200, body=req.body)

def stop(req: Request) -> Response:
    server.shutdown()
    return Response(status=200, body="bye")

server.route("POST", "/echo", echo)
server.route("POST", "/stop", stop)
server.listen("127.0.0.1:{port}")
"#
    );
    let project = TempProject::new("live_limits");
    let exe = build(&project, &program, "limits.exe");
    let mut server = ServerGuard::start(&exe, &format!("http://127.0.0.1:{port}"));

    // Incomplete header block -> 408 after roughly timeout_ms.
    let started = Instant::now();
    let response = http_exchange(
        port,
        b"POST /echo HTTP/1.1\r\nHost: x\r\n",
        Duration::from_millis(120),
    );
    let elapsed = started.elapsed();
    assert_eq!(
        status_line(&response),
        "HTTP/1.1 408 Request Timeout",
        "{response:?}"
    );
    assert!(
        elapsed >= Duration::from_millis(120),
        "408 arrived too early: {elapsed:?}"
    );
    assert!(
        elapsed < Duration::from_secs(3),
        "408 arrived too late: {elapsed:?}"
    );

    // Header complete but body stalls -> 408 for the body phase.
    let response = http_exchange(
        port,
        b"POST /echo HTTP/1.1\r\nHost: x\r\nContent-Length: 10\r\n\r\nab",
        Duration::from_millis(120),
    );
    assert_eq!(
        status_line(&response),
        "HTTP/1.1 408 Request Timeout",
        "{response:?}"
    );

    // Declared body above configured max_body -> 413.
    let response = http_exchange(
        port,
        b"POST /echo HTTP/1.1\r\nHost: x\r\nContent-Length: 17\r\nConnection: close\r\n\r\n0123456789abcdefg",
        Duration::from_millis(120),
    );
    assert_eq!(
        status_line(&response),
        "HTTP/1.1 413 Payload Too Large",
        "{response:?}"
    );
    assert!(
        response.ends_with("413 Payload Too Large\n"),
        "{response:?}"
    );

    // Client that disconnects mid-body must not crash or wedge the server.
    {
        let mut stream = TcpStream::connect(("127.0.0.1", port)).expect("connect");
        stream
            .write_all(b"POST /echo HTTP/1.1\r\nHost: x\r\nContent-Length: 10\r\n\r\nabc")
            .expect("partial write");
        drop(stream);
    }
    // Client that connects and closes without sending anything.
    {
        let stream = TcpStream::connect(("127.0.0.1", port)).expect("connect");
        drop(stream);
    }
    std::thread::sleep(Duration::from_millis(60));

    // Server is still healthy for a normal request within the limits.
    let response = http_exchange(
        port,
        b"POST /echo HTTP/1.1\r\nHost: x\r\nContent-Length: 16\r\nConnection: close\r\n\r\n0123456789abcdef",
        Duration::from_millis(150),
    );
    assert_eq!(status_line(&response), "HTTP/1.1 200 OK", "{response:?}");
    assert!(
        response.ends_with("\r\n\r\n0123456789abcdef"),
        "{response:?}"
    );

    let response = http_exchange(
        port,
        b"POST /stop HTTP/1.1\r\nHost: x\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
        Duration::from_millis(120),
    );
    assert_eq!(status_line(&response), "HTTP/1.1 200 OK");
    assert!(server.wait_for_line("Sylva HTTP server stopped", Duration::from_secs(5)));
    assert!(server
        .wait_exit(Duration::from_secs(5))
        .is_some_and(|status| status.success()));
    let err = server.stderr_text();
    assert!(err.contains("408 Request Timeout"), "{err}");
    assert!(err.contains("413 Payload Too Large"), "{err}");
    assert!(!err.contains("Sylva task runtime error"), "{err}");
    assert!(!err.contains("Sylva runtime panic"), "{err}");
}

#[test]
fn live_server_reports_port_in_use_and_recovers_from_handler_failures() {
    let port = pick_port();
    let occupied = TcpListener::bind(("127.0.0.1", port)).expect("test occupies the port");
    let program = format!(
        r#"
from sylva.http import Request, Response, server

def boom(req: Request) -> Response:
    raise("handler exploded")

def ok(req: Request) -> Response:
    return Response(status=200, body="recovered")

server.route("GET", "/boom", boom)
server.route("GET", "/ok", ok)
server.listen("127.0.0.1:{port}")
"#
    );
    let project = TempProject::new("live_port");
    let exe = build(&project, &program, "port.exe");
    let output = Command::new(&exe).output().expect("server should start");
    assert!(
        !output.status.success(),
        "binding an occupied port must fail"
    );
    let err = String::from_utf8_lossy(&output.stderr);
    assert!(err.contains("Sylva http runtime error"), "{err}");
    assert!(err.contains("无法监听"), "{err}");
    assert!(err.contains("地址已被占用"), "{err}");
    assert!(err.contains(&port.to_string()), "{err}");
    drop(occupied);

    // Now start for real on the freed port.
    let mut server = ServerGuard::start(&exe, &format!("http://127.0.0.1:{port}"));
    let response = http_exchange(
        port,
        b"GET /boom HTTP/1.1\r\nHost: x\r\nConnection: close\r\n\r\n",
        Duration::from_millis(150),
    );
    assert_eq!(
        status_line(&response),
        "HTTP/1.1 500 Internal Server Error",
        "{response:?}"
    );
    assert!(response.contains("Connection: close\r\n"), "{response:?}");
    // The worker task failed, the accept loop and server survived.
    assert!(
        server.wait_exit(Duration::from_millis(120)).is_none(),
        "server must stay alive after a 500"
    );
    let response = http_exchange(
        port,
        b"GET /ok HTTP/1.1\r\nHost: x\r\nConnection: close\r\n\r\n",
        Duration::from_millis(150),
    );
    assert_eq!(status_line(&response), "HTTP/1.1 200 OK", "{response:?}");
    assert!(response.ends_with("recovered"), "{response:?}");
    let _ = &mut server;
}

#[test]
fn void_helpers_and_module_alias_import_forms_run_live() {
    let port = pick_port();
    let program = format!(
        r#"
import sylva.http as http

def index(req: http.Request) -> http.Response:
    return http.Response(status=200, body="alias form")

def shutdown(req: http.Request) -> http.Response:
    http.server.shutdown()
    return http.Response(status=200, body="alias stop")

http.server.route("GET", "/", index)
http.server.route("POST", "/stop", shutdown)
http.server.listen("127.0.0.1:{port}")
"#
    );
    let project = TempProject::new("live_alias");
    let exe = build(&project, &program, "alias.exe");
    let mut server = ServerGuard::start(&exe, &format!("http://127.0.0.1:{port}"));
    let response = http_exchange(
        port,
        b"GET / HTTP/1.1\r\nHost: x\r\nConnection: close\r\n\r\n",
        Duration::from_millis(150),
    );
    assert_eq!(status_line(&response), "HTTP/1.1 200 OK", "{response:?}");
    assert!(response.ends_with("alias form"), "{response:?}");
    let response = http_exchange(
        port,
        b"POST /stop HTTP/1.1\r\nHost: x\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
        Duration::from_millis(150),
    );
    assert_eq!(status_line(&response), "HTTP/1.1 200 OK");
    assert!(server.wait_for_line("Sylva HTTP server stopped", Duration::from_secs(5)));
    assert!(server
        .wait_exit(Duration::from_secs(5))
        .is_some_and(|status| status.success()));
}

// ===========================================================================
// 5. Optional C backend diagnostics and CLI surface
// ===========================================================================

#[test]
fn c_backend_rejects_tasks_and_http_with_clear_diagnostics() {
    let project = TempProject::new("c_backend");
    let task_source = project.source("let t = spawn(40 + 2)\nprint(await(t))\n");
    let out = project.0.join("task.c");
    let output = sylva(&[
        "build",
        path_text(&task_source),
        "--emit-c",
        "-o",
        path_text(&out),
    ]);
    assert!(
        !output.status.success(),
        "C export must reject cooperative tasks"
    );
    let diagnostic = stderr(&output);
    assert!(
        diagnostic.contains("仅支持默认 Rust 后端") || diagnostic.contains("仅支持默认 Rust"),
        "{diagnostic}"
    );
    assert!(
        diagnostic.contains("协程") || diagnostic.contains("spawn"),
        "{diagnostic}"
    );
    assert!(
        !out.exists(),
        "no C file should be produced for unsupported features"
    );

    let http_source = project.source(
        "from sylva.http import Request, Response, server\n\ndef h(req: Request) -> Response:\n    return Response(status=200, body=\"ok\")\n\nserver.route(\"GET\", \"/\", h)\n",
    );
    let out = project.0.join("http.c");
    let output = sylva(&[
        "build",
        path_text(&http_source),
        "--emit-c",
        "-o",
        path_text(&out),
    ]);
    assert!(!output.status.success(), "C export must reject sylva.http");
    let diagnostic = stderr(&output);
    assert!(
        diagnostic.contains("仅支持默认 Rust 后端") || diagnostic.contains("仅支持默认 Rust"),
        "{diagnostic}"
    );
    assert!(
        diagnostic.contains("HTTP") || diagnostic.contains("sylva.http"),
        "{diagnostic}"
    );
    assert!(
        !out.exists(),
        "no C file should be produced for HTTP programs"
    );
}

#[test]
fn help_and_version_describe_v03_capabilities() {
    let version = sylva(&["--version"]);
    assert_success(&version);
    assert_eq!(
        stdout(&version).trim(),
        format!("sylva {}", env!("CARGO_PKG_VERSION"))
    );
    let help = sylva(&["--help"]);
    assert_success(&help);
    let text = stdout(&help);
    assert!(text.contains("sylva.http"), "{text}");
    assert!(text.contains("spawn") || text.contains("协程"), "{text}");
}
