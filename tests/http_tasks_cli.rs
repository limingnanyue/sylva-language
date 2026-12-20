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

// ===========================================================================
// 6. Regression tests found while auditing 0.3.0-test.1
// ===========================================================================

#[test]
fn tasks_continue_correctly_after_driving_a_nested_scheduling_round() {
    // A task that calls `server.listen(...)` drives the scheduler itself. Once
    // it returns, the outer task must still be recognised as the current task:
    // otherwise `raise` is mistaken for a top-level failure, `sleep_ms` blocks
    // the whole thread and `await` parks without a waiter. Regression for the
    // nested `sv_task_run_one` clobbering `sched.current`.
    let program = r#"
from sylva.http import Request, Response, server

def stopper(millis: i64) -> i64:
    sleep_ms(millis)
    server.shutdown()
    return 7

def ticker() -> string:
    for i in range(3):
        print("tick", i)
        sleep_ms(15)
    return "ticker-done"

def serve() -> string:
    server.listen("127.0.0.1:18471")
    print("returned from listen")
    let tk = spawn(ticker())
    sleep_ms(70)
    let joined = await(tk)
    yield_now()
    print("serve done", joined)
    return f"serve:{joined}"

let s = spawn(stopper(120))
let t = spawn(serve())
print("RESULT", await(t), await(s))

def boom_after() -> i64:
    server.listen("127.0.0.1:18472")
    print("second server returned")
    raise("after-listen-failure")

let s2 = spawn(stopper(60))
let t2 = spawn(boom_after())
let value = await(t2)
print("never", value)
"#;
    let project = TempProject::new("post_listen");
    let (out, ok, err) = run_source(&project, program, "post_listen.exe");
    assert!(
        !ok,
        "the raise after the second listen must fail the task and exit non-zero:\nstdout:\n{out}\nstderr:\n{err}"
    );
    // First phase completed with the task sleep actually cooperating: the
    // ticker ran while `serve` was sleeping.
    assert!(out.contains("returned from listen"), "{out}");
    let ticks: Vec<&str> = out
        .lines()
        .filter(|line| line.starts_with("tick "))
        .collect();
    assert_eq!(ticks, ["tick 0", "tick 1", "tick 2"], "{out}");
    assert!(out.contains("serve done ticker-done"), "{out}");
    assert!(
        out.contains("RESULT serve:ticker-done 7"),
        "task after listen must return its own value and release its waiter:\n{out}"
    );
    // Second phase: the raise is attributed to the task (awaited failure), not
    // reported as an immediate top-level abort, and the value is never printed.
    assert!(!out.contains("never"), "{out}");
    assert!(
        err.contains("Sylva task runtime error") && err.contains("after-listen-failure"),
        "{err}"
    );
    assert!(
        !err.contains("程序退出，状态码 未知"),
        "the process must exit through the task failure path:\n{err}"
    );
}

#[test]
fn spawn_captures_reference_counted_values_by_clone_snapshot() {
    // Strings, tensors and Task handles are reference-counted. The `move ||`
    // closure used to move the caller's variables into the task, so any later
    // use of the original failed in rustc with E0382/E0505. They must be
    // cloned into shadow captures at spawn time instead.
    let program = r#"
def shout(s: string) -> string:
    return s

def ident(s: string) -> string:
    return s

let label = "hello"
let t = spawn(shout(label))
print("label still:", label)
print("task:", await(t))
let twice = spawn(ident(label))
print("label reuse:", label, await(twice))

let dyn_text = "one"
let snapshot = spawn(dyn_text)
dyn_text = "two"
print("snapshot:", await(snapshot), "now:", dyn_text)

let vec: Tensor[f32, (3)] = [1, 2, 3]
let sum_task = spawn(sum(vec))
print("vec:", vec)
print("sum:", await(sum_task))

let doubled = spawn(double_all(vec))
print("doubled:", await(doubled))
print("vec after:", vec)

def double_all(values: Tensor[f32, (N)]) -> Tensor[f32, (N)]:
    return values + values
"#;
    let project = TempProject::new("capture_clone");
    let out = run_ok(&project, program, "capture_clone.exe");
    assert!(out.contains("label still: hello"), "{out}");
    assert!(out.contains("task: hello"), "{out}");
    assert!(out.contains("label reuse: hello hello"), "{out}");
    assert!(out.contains("snapshot: one now: two"), "{out}");
    assert!(out.contains("vec: tensor<f32, (3)>\n[1, 2, 3]"), "{out}");
    assert!(out.contains("sum: 6"), "{out}");
    assert!(
        out.contains("doubled: tensor<f32, (3)>\n[2, 4, 6]"),
        "{out}"
    );
    assert!(
        out.contains("vec after: tensor<f32, (3)>\n[1, 2, 3]"),
        "{out}"
    );
    // Task-handle captures are cloned as well, so a handle kept by the caller
    // can be passed by value into a spawned function call expression and still
    // be awaited by the caller afterwards. (A task result is moved out on its
    // first successful await, so the two awaits happen in a defined order.)
    let shared_handle = r#"
def slow() -> i64:
    yield_now()
    return 41

def plus_one(t: Task[i64]) -> i64:
    return await(t) + 1

let h = spawn(slow())
let w = spawn(plus_one(h))
print("waiter", await(w))
print("caller again:", await(h))
"#;
    let out = run_fails(
        &project,
        shared_handle,
        "capture_handle.exe",
        &["任务结果已经被取走", "不能重复 await"],
    );
    assert!(out.contains("waiter 42"), "{out}");
    assert!(!out.contains("caller again"), "{out}");

    // Passing the same Task handle to two spawned function calls compiles and
    // runs: each child task receives a cloned handle (they share one result).
    let two_waiters = r#"
def slow() -> i64:
    yield_now()
    return 41

def plus_one(t: Task[i64]) -> i64:
    return await(t) + 1

let h = spawn(slow())
let first = spawn(plus_one(h))
let second = spawn(plus_one(h))
print("first", await(first))
print("second", await(second))
print("caller", await(h))
"#;
    let out = run_fails(
        &project,
        two_waiters,
        "capture_two_waiters.exe",
        &["任务结果已经被取走"],
    );
    assert!(out.contains("first 42"), "{out}");
    assert!(!out.contains("caller 41"), "{out}");

    // A reference borrowed from a tensor variable stays valid across spawn
    // because the task captures a snapshot instead of moving the variable.
    let borrowed = r#"
let x: Tensor[f32, (2)] = [1, 2]
let r = &x
let t = spawn(x + x)
print("through ref:", *r)
print("task:", await(t))
print("original:", x)
"#;
    let out = run_ok(&project, borrowed, "capture_borrow.exe");
    assert!(
        out.contains("through ref: tensor<f32, (2)>\n[1, 2]"),
        "{out}"
    );
    assert!(out.contains("task: tensor<f32, (2)>\n[2, 4]"), "{out}");
    assert!(out.contains("original: tensor<f32, (2)>\n[1, 2]"), "{out}");
}

#[test]
fn response_values_follow_value_semantics_and_can_be_read_repeatedly() {
    let program = r#"
from sylva.http import Request, Response, server

def handler(req: Request) -> Response:
    let original = Response(status=201, body="created")
    let with_a = original.with_header("X-A", "1")
    original.set_header("X-B", "2")
    let st = original.status
    let body = original.body
    let n = original.body_len
    let hex = original.body_hex
    print("original:", st, body, n, hex)
    print("with_a A/B:", with_a.header("X-A"), with_a.header("X-B"))
    print("original B/A:", original.header("X-B"), original.header("X-A"))
    return with_a

server.route("POST", "/items", handler)
print(server.debug_exchange("POST /items HTTP/1.1\r\nHost: x\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"))
"#;
    let project = TempProject::new("response_value");
    let out = run_ok(&project, program, "response_value.exe");
    assert!(
        out.contains("original: 201 created 7 63726561746564"),
        "{out}"
    );
    assert!(out.contains("with_a A/B: 1 "), "{out}");
    assert!(out.contains("original B/A: 2 "), "{out}");
    let normalized = crlf(&out);
    assert!(normalized.contains("HTTP/1.1 201 Created"), "{out}");
    assert!(normalized.contains("X-A: 1\r\n"), "{out:?}");
    assert!(
        !normalized.contains("X-B: 2\r\n"),
        "with_header copy must not inherit later mutations of the original: {out:?}"
    );
}

#[test]
fn http_import_conflicts_and_shadowing_are_rejected() {
    let project = TempProject::new("import_conflicts");
    assert_check_fails(
        &project,
        "import sylva.http as http\nimport sylva.http as http\nprint(1)\n",
        &["模块别名", "http", "重复"],
    );
    assert_check_fails(
        &project,
        "import sylva.http as s\nfrom sylva.http import server as s\nprint(1)\n",
        &["重复", "s"],
    );
    assert_check_fails(
        &project,
        "from sylva.http import server as s\nimport sylva.http as s\nprint(1)\n",
        &["模块别名", "重复", "s"],
    );
    assert_check_fails(
        &project,
        "import sylva.http as R\nfrom sylva.http import Response as R\nprint(1)\n",
        &["重复", "R"],
    );
    assert_check_fails(
        &project,
        "import sylva.http as http\nlet http = 1\nprint(http)\n",
        &["模块别名", "http"],
    );
    assert_check_fails(
        &project,
        "from sylva.http import server\nlet server = 1\nprint(server)\n",
        &["服务器单例", "server"],
    );
    // Unrelated names and two different aliases remain valid.
    assert_check_ok(
        &project,
        "import sylva.http as h1\nfrom sylva.http import server as srv\nprint(h1.server.routes, srv.routes)\n",
    );
    assert_check_ok(
        &project,
        "from sylva.http import server as first\nfrom sylva.http import server as second\nprint(first.routes, second.routes)\n",
    );
}

#[test]
fn handle_values_cannot_be_printed_or_borrowed_as_server() {
    let project = TempProject::new("handles_diagnostics");
    let header = "from sylva.http import Request, Response, Server, server\n\n";
    let cases: &[(&str, &str, &[&str])] = &[
        (
            "print(server)\n",
            "print server",
            &["print", "server", "server.routes"],
        ),
        (
            "def h(req: Request) -> Response:\n    print(req)\n    return Response(status=200, body=\"x\")\n",
            "print Request",
            &["print", "Request", "req.method"],
        ),
        (
            "def h(req: Request) -> Response:\n    let r = Response(status=200, body=\"x\")\n    print(r)\n    return r\n",
            "print Response",
            &["print", "Response", "resp.status"],
        ),
        (
            "def h(req: Request) -> Response:\n    let r = Response(status=200, body=\"x\")\n    print(f\"got {r}\")\n    return r\n",
            "f-string Response",
            &["f-string", "Response", "resp.status"],
        ),
        (
            "let r = &server\nprint(1)\n",
            "borrow server",
            &["不能借用", "server"],
        ),
        (
            "let r = &mut server\nprint(1)\n",
            "mut borrow server",
            &["不能借用", "server"],
        ),
        (
            "def count(s: &Server) -> i64:\n    return 1\nprint(count(&server))\n",
            "server ref arg",
            &["不能借用", "server"],
        ),
    ];
    for (body, label, expected) in cases {
        let source = format!("{header}{body}");
        let output = check_source(&project, &source);
        assert!(
            !output.status.success(),
            "{label}: expected a compile-time diagnostic, got success:\n{source}"
        );
        let diagnostic = stderr(&output);
        assert!(
            !diagnostic.contains("内部错误") && !diagnostic.contains("后端编译器退出"),
            "{label}: diagnostic must be user-facing, got:\n{diagnostic}"
        );
        for needle in *expected {
            assert!(
                diagnostic.contains(needle),
                "{label}: expected `{needle}` in:\n{diagnostic}"
            );
        }
    }
    // `print(server)`/`print(req)` need a top-level program without the handler
    // for the first case; the task-handle equivalents are platform-independent.
    assert_check_fails(
        &project,
        "let t = spawn(1)\nprint(t)\n",
        &["print", "Task[i64]", "await"],
    );
    assert_check_fails(
        &project,
        "let t = spawn(1)\nprint(f\"t={t}\")\n",
        &["f-string", "Task[i64]", "await"],
    );
    // Printing values derived from handles stays valid.
    assert_check_ok(
        &project,
        &format!(
            "{header}def h(req: Request) -> Response:\n    let r = Response(status=201, body=\"xy\")\n    print(r.status, r.body, r.body_len)\n    return r\n"
        ),
    );
    assert_check_ok(
        &project,
        "let t = spawn(2 + 2)\nprint(\"result\", await(t))\n",
    );
}

#[test]
fn head_error_responses_are_bodyless_and_reason_phrases_cover_common_statuses() {
    // RFC 9110: a response to HEAD never contains a message body — this also
    // holds for framework-generated 4xx/5xx pages produced before routing, and
    // for handler responses that fail serialization. Content-Length keeps
    // announcing the size of the equivalent GET error page.
    let project = TempProject::new("head_errors");
    let program = r#"
from sylva.http import Request, Response, server

def ok(req: Request) -> Response:
    return Response(status=200, body="ok-body")

def bad_status(req: Request) -> Response:
    return Response(status=9999, body="never")

server.route("GET", "/ok", ok)
server.route("GET", "/bad", bad_status)
let a = server.debug_exchange("HEAD /ok HTTP/1.1\r\nHost : x\r\n\r\n")
let b = server.debug_exchange("GET /ok HTTP/1.1\r\nHost : x\r\n\r\n")
let c = server.debug_exchange("HEAD /ok HTTP/1.2\r\nHost: x\r\n\r\n")
let d = server.debug_exchange("HEAD /ok HTTP/1.1\r\nHost: x\r\nTransfer-Encoding: chunked\r\n\r\n")
let e = server.debug_exchange("HEAD /ok HTTP/1.1\r\nConnection: close\r\n\r\n")
let f = server.debug_exchange("HEAD /nope HTTP/1.1\r\nHost: x\r\nConnection: close\r\n\r\n")
let g = server.debug_exchange("HEAD /bad HTTP/1.1\r\nHost: x\r\nConnection: close\r\n\r\n")
let hh = server.debug_exchange("HEAD /ok HTTP/1.1\r\nHost: x\r\nConnection: close\r\n\r\n")
print("<<<A>>>", a)
print("<<<B>>>", b)
print("<<<C>>>", c)
print("<<<D>>>", d)
print("<<<E>>>", e)
print("<<<F>>>", f)
print("<<<G>>>", g)
print("<<<H>>>", hh)
"#;
    let out = run_ok(&project, program, "head_errors.exe");
    let normalized = crlf(&out);
    let section = |tag: &str| -> String {
        let start = normalized
            .find(&format!("<<<{tag}>>> "))
            .unwrap_or_else(|| panic!("section {tag} missing in output:\n{out}"))
            + format!("<<<{tag}>>> ").len();
        let rest = &normalized[start..];
        let end = rest.find("<<<").unwrap_or(rest.len());
        rest[..end].trim_end_matches(['\r', '\n']).to_string()
    };
    let body_of = |response: &str| -> String {
        match response.find("\r\n\r\n") {
            Some(index) => response[index + 4..].to_string(),
            None => String::new(),
        }
    };
    // A: HEAD with malformed header -> 400 without message body.
    let a = section("A");
    assert!(a.starts_with("HTTP/1.1 400 Bad Request\r\n"), "{a:?}");
    assert!(a.contains("Content-Length: 16\r\n"), "{a:?}");
    assert!(
        body_of(&a).is_empty(),
        "HEAD 400 must not carry a body: {a:?}"
    );
    // B: the equivalent GET still receives the error page body.
    let b = section("B");
    assert!(b.starts_with("HTTP/1.1 400 Bad Request\r\n"), "{b:?}");
    assert_eq!(body_of(&b), "400 Bad Request", "{b:?}");
    // C: unsupported HTTP version on HEAD -> 505, no body.
    let c = section("C");
    assert!(
        c.starts_with("HTTP/1.1 505 HTTP Version Not Supported\r\n"),
        "{c:?}"
    );
    assert!(
        body_of(&c).is_empty(),
        "HEAD 505 must not carry a body: {c:?}"
    );
    // D: Transfer-Encoding -> 501, no body on HEAD.
    let d = section("D");
    assert!(d.starts_with("HTTP/1.1 501 Not Implemented\r\n"), "{d:?}");
    assert!(
        body_of(&d).is_empty(),
        "HEAD 501 must not carry a body: {d:?}"
    );
    // E: missing Host -> 400, no body on HEAD.
    let e = section("E");
    assert!(e.starts_with("HTTP/1.1 400 Bad Request\r\n"), "{e:?}");
    assert!(
        body_of(&e).is_empty(),
        "HEAD 400 must not carry a body: {e:?}"
    );
    // F: routed 404 on HEAD -> headers only.
    let f = section("F");
    assert!(f.starts_with("HTTP/1.1 404 Not Found\r\n"), "{f:?}");
    assert!(f.contains("Content-Length: 14\r\n"), "{f:?}");
    assert!(
        body_of(&f).is_empty(),
        "HEAD 404 must not carry a body: {f:?}"
    );
    // G: handler returns out-of-range status -> serialization fails -> 500 on
    // HEAD is headers-only as well.
    let g = section("G");
    assert!(
        g.starts_with("HTTP/1.1 500 Internal Server Error\r\n"),
        "{g:?}"
    );
    assert!(
        body_of(&g).is_empty(),
        "HEAD 500 must not carry a body: {g:?}"
    );
    // H: a successful HEAD keeps Content-Length of the GET body, no body.
    let hh = section("H");
    assert!(hh.starts_with("HTTP/1.1 200 OK\r\n"), "{hh:?}");
    assert!(hh.contains("Content-Length: 7\r\n"), "{hh:?}");
    assert!(
        body_of(&hh).is_empty(),
        "HEAD 200 must not carry a body: {hh:?}"
    );
}

#[test]
fn debug_exchange_returns_immediately_for_keep_alive_and_pipelined_requests() {
    // `debug_exchange` runs against an EOF-terminated in-memory stream. A
    // keep-alive response used to wait for the whole `server.timeout_ms` idle
    // budget after the final (or only) request; with a large timeout that
    // looked like a hang. The exchange must finish as soon as the buffered
    // input is exhausted, and a second pipelined request in the same buffer
    // must still be answered.
    let program = r#"
from sylva.http import Request, Response, server

def ok(req: Request) -> Response:
    return Response(status=200, body="ok-body")

server.route("GET", "/ok", ok)
server.timeout_ms = 600000
let single = server.debug_exchange("GET /ok HTTP/1.1\r\nHost: x\r\n\r\n")
let pipelined = server.debug_exchange("GET /ok HTTP/1.1\r\nHost: x\r\n\r\nGET /ok HTTP/1.1\r\nHost: x\r\nConnection: close\r\n\r\n")
let idle = server.debug_exchange("")
print("<<<SINGLE>>>", single)
print("<<<PIPE>>>", pipelined)
print("<<<IDLE>>>", idle, "<<<END>>>")
"#;
    let project = TempProject::new("debug_keepalive");
    let started = Instant::now();
    let out = run_ok(&project, program, "debug_keepalive.exe");
    let elapsed = started.elapsed();
    assert!(
        elapsed < Duration::from_secs(20),
        "debug_exchange must not wait for the 600 s idle timeout (took {elapsed:?})"
    );
    let normalized = crlf(&out);
    assert!(
        normalized.contains("Connection: keep-alive\r\n") && normalized.contains("ok-body"),
        "{out}"
    );
    let single_start = normalized.find("<<<SINGLE>>> ").expect("single") + "<<<SINGLE>>> ".len();
    let single_rest = &normalized[single_start..];
    let single = &single_rest[..single_rest.find("<<<PIPE>>>").expect("pipe marker")];
    assert_eq!(
        single.matches("HTTP/1.1 200 OK").count(),
        1,
        "single keep-alive request answered exactly once:\n{single}"
    );
    assert!(single.contains("Connection: keep-alive\r\n"), "{single}");
    assert!(
        single.trim_end_matches(['\r', '\n']).ends_with("ok-body"),
        "{single}"
    );
    let pipe_start = normalized.find("<<<PIPE>>> ").expect("pipe") + "<<<PIPE>>> ".len();
    let pipe_rest = &normalized[pipe_start..];
    let pipelined = &pipe_rest[..pipe_rest.find("<<<IDLE>>>").expect("idle marker")];
    assert_eq!(
        pipelined.matches("HTTP/1.1 200 OK").count(),
        2,
        "both pipelined requests answered:\n{pipelined}"
    );
    assert!(
        pipelined.contains("Connection: keep-alive\r\n"),
        "{pipelined}"
    );
    assert!(pipelined.contains("Connection: close\r\n"), "{pipelined}");
    assert_eq!(pipelined.matches("ok-body").count(), 2, "{pipelined}");
    // An empty input is a closed connection: no response and no idle wait.
    assert!(
        normalized.contains("<<<IDLE>>>  <<<END>>>") || normalized.contains("<<<IDLE>>> <<<END>>>"),
        "{normalized:?}"
    );
}

#[test]
fn response_reason_phrases_cover_registered_status_codes() {
    let program = r#"
from sylva.http import Request, Response, server

def respond(code: i64) -> Response:
    return Response(status=code, body="B")

def handler(req: Request) -> Response:
    return respond(418)

server.route("GET", "/tea", handler)
let tea = server.debug_exchange("GET /tea HTTP/1.1\r\nHost: x\r\nConnection: close\r\n\r\n")
let created = server.debug_exchange("GET /x HTTP/1.1\r\nHost: x\r\nConnection: close\r\n\r\n")
print("<<<TEA>>>", tea)
"#;
    let _ = program;
    // Drive the mapping through a single generic handler is not possible with
    // static routes per status, so exercise a representative set of statuses
    // returned by distinct handlers.
    let mut source = String::from("from sylva.http import Request, Response, server\n\n");
    let statuses: &[(&str, i64, &str)] = &[
        ("ok", 200, "OK"),
        ("created", 201, "Created"),
        ("accepted", 202, "Accepted"),
        ("non_authoritative", 203, "Non-Authoritative Information"),
        ("no_content", 204, "No Content"),
        ("reset", 205, "Reset Content"),
        ("partial", 206, "Partial Content"),
        ("multi_status", 207, "Multi-Status"),
        ("multiple_choices", 300, "Multiple Choices"),
        ("moved", 301, "Moved Permanently"),
        ("found", 302, "Found"),
        ("see_other", 303, "See Other"),
        ("not_modified", 304, "Not Modified"),
        ("temporary", 307, "Temporary Redirect"),
        ("permanent", 308, "Permanent Redirect"),
        ("bad_request", 400, "Bad Request"),
        ("unauthorized", 401, "Unauthorized"),
        ("payment", 402, "Payment Required"),
        ("forbidden", 403, "Forbidden"),
        ("not_found", 404, "Not Found"),
        ("not_allowed", 405, "Method Not Allowed"),
        ("not_acceptable", 406, "Not Acceptable"),
        ("proxy_auth", 407, "Proxy Authentication Required"),
        ("timeout", 408, "Request Timeout"),
        ("conflict", 409, "Conflict"),
        ("gone", 410, "Gone"),
        ("length_required", 411, "Length Required"),
        ("precondition", 412, "Precondition Failed"),
        ("too_large", 413, "Payload Too Large"),
        ("uri_too_long", 414, "URI Too Long"),
        ("unsupported_media", 415, "Unsupported Media Type"),
        ("range", 416, "Range Not Satisfiable"),
        ("expectation", 417, "Expectation Failed"),
        ("teapot", 418, "I'm a Teapot"),
        ("misdirected", 421, "Misdirected Request"),
        ("unprocessable", 422, "Unprocessable Entity"),
        ("locked", 423, "Locked"),
        ("failed_dependency", 424, "Failed Dependency"),
        ("too_early", 425, "Too Early"),
        ("upgrade", 426, "Upgrade Required"),
        ("precondition_required", 428, "Precondition Required"),
        ("too_many", 429, "Too Many Requests"),
        ("header_large", 431, "Request Header Fields Too Large"),
        ("legal", 451, "Unavailable For Legal Reasons"),
        ("internal", 500, "Internal Server Error"),
        ("not_implemented", 501, "Not Implemented"),
        ("bad_gateway", 502, "Bad Gateway"),
        ("unavailable", 503, "Service Unavailable"),
        ("gateway_timeout", 504, "Gateway Timeout"),
        ("version", 505, "HTTP Version Not Supported"),
        ("variant", 506, "Variant Also Negotiates"),
        ("storage", 507, "Insufficient Storage"),
        ("loop", 508, "Loop Detected"),
        ("not_extended", 510, "Not Extended"),
        ("network_auth", 511, "Network Authentication Required"),
    ];
    for (name, code, _) in statuses {
        source.push_str(&format!(
            "def st_{name}(req: Request) -> Response:\n    return Response(status={code}, body=\"B\")\n\n"
        ));
    }
    for (name, code, _) in statuses {
        source.push_str(&format!("server.route(\"GET\", \"/{code}\", st_{name})\n"));
    }
    for (_, code, _) in statuses {
        source.push_str(&format!(
            "print(\"STATUS {code}:\", server.debug_exchange(\"GET /{code} HTTP/1.1\\r\\nHost: x\\r\\nConnection: close\\r\\n\\r\\n\"))\n"
        ));
    }
    let project = TempProject::new("reason_phrases");
    let out = run_ok(&project, &source, "reason_phrases.exe");
    for (name, code, phrase) in statuses {
        let marker = format!("STATUS {code}:");
        let line_start = out
            .find(&marker)
            .unwrap_or_else(|| panic!("missing status {code} ({name}) in output:\n{out}"));
        let status_line = out[line_start..]
            .lines()
            .next()
            .unwrap_or_default()
            .trim_start_matches(&marker)
            .trim();
        assert_eq!(
            status_line,
            format!("HTTP/1.1 {code} {phrase}"),
            "unexpected reason phrase for {code} ({name})"
        );
    }
}

#[test]
fn handler_returned_interim_1xx_status_is_rejected_and_mapped_to_500() {
    // RFC 9110: 1xx statuses are interim responses, not final results. The
    // runtime itself emits `100 Continue` when `Expect: 100-continue` is used;
    // a handler returning 100/101/102/103 must not leave a client waiting for a
    // final response. Such responses are treated as invalid and become 500.
    let program = r#"
from sylva.http import Request, Response, server

def make(code: i64) -> Response:
    return Response(status=code, body="interim")

def h100(req: Request) -> Response:
    return make(100)

def h101(req: Request) -> Response:
    return make(101)

def h102(req: Request) -> Response:
    return make(102)

def h103(req: Request) -> Response:
    return make(103)

def final_204(req: Request) -> Response:
    return Response(status=204, body="")

def final_304(req: Request) -> Response:
    return Response(status=304, body="ignored")

server.route("GET", "/100", h100)
server.route("GET", "/101", h101)
server.route("GET", "/102", h102)
server.route("GET", "/103", h103)
server.route("GET", "/204", final_204)
server.route("GET", "/304", final_304)
print("<<<100>>>", server.debug_exchange("GET /100 HTTP/1.1\r\nHost: x\r\nConnection: close\r\n\r\n"))
print("<<<101>>>", server.debug_exchange("GET /101 HTTP/1.1\r\nHost: x\r\nConnection: close\r\n\r\n"))
print("<<<102>>>", server.debug_exchange("GET /102 HTTP/1.1\r\nHost: x\r\nConnection: close\r\n\r\n"))
print("<<<103>>>", server.debug_exchange("GET /103 HTTP/1.1\r\nHost: x\r\nConnection: close\r\n\r\n"))
print("<<<204>>>", server.debug_exchange("GET /204 HTTP/1.1\r\nHost: x\r\nConnection: close\r\n\r\n"))
print("<<<304>>>", server.debug_exchange("GET /304 HTTP/1.1\r\nHost: x\r\nConnection: close\r\n\r\n"))
"#;
    let project = TempProject::new("interim_status");
    let (out, ok, err) = run_source(&project, program, "interim_status.exe");
    assert!(
        ok,
        "handler 1xx responses are isolated as 500, the program itself succeeds:\nstdout:\n{out}\nstderr:\n{err}"
    );
    let normalized = crlf(&out);
    for code in [100, 101, 102, 103] {
        let marker = format!("<<<{code}>>> ");
        let start = normalized
            .find(&marker)
            .unwrap_or_else(|| panic!("section {code} missing:\n{out}"))
            + marker.len();
        let rest = &normalized[start..];
        let end = rest.find("<<<").unwrap_or(rest.len());
        let section = &rest[..end];
        assert!(
            section.starts_with("HTTP/1.1 500 Internal Server Error\r\n"),
            "handler status {code} must become 500, got:\n{section}"
        );
        assert!(
            section.contains("Connection: close\r\n"),
            "invalid response must close the connection:\n{section}"
        );
        assert!(
            !section.contains("interim"),
            "the handler body must not be sent with the 500:\n{section}"
        );
        let needle = format!("不能返回 1xx 临时状态码 {code}");
        assert!(
            err.contains(&needle),
            "expected diagnostic `{needle}` in stderr:\n{err}"
        );
    }
    // 204 and 304 remain valid bodyless final statuses.
    for (code, status) in [(204, "204 No Content"), (304, "304 Not Modified")] {
        let marker = format!("<<<{code}>>> ");
        let start = normalized.find(&marker).expect("final section") + marker.len();
        let rest = &normalized[start..];
        let end = rest.find("<<<").unwrap_or(rest.len());
        let section = &rest[..end];
        assert!(
            section.starts_with(&format!("HTTP/1.1 {status}\r\n")),
            "{section}"
        );
        assert!(!section.contains("Content-Length"), "{section}");
        assert!(
            !section.contains("interim") && !section.contains("ignored"),
            "{section}"
        );
    }
    // A real `Expect: 100-continue` request still gets the interim 100 followed
    // by the handler's final response.
    let expect_program = r#"
from sylva.http import Request, Response, server

def echo(req: Request) -> Response:
    return Response(status=200, body=req.body)

server.route("POST", "/echo", echo)
print(server.debug_exchange("POST /echo HTTP/1.1\r\nHost: x\r\nExpect: 100-continue\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok"))
"#;
    let expect_out = run_ok(&project, expect_program, "expect_continue.exe");
    let expect_norm = crlf(&expect_out);
    let first = expect_norm
        .find("HTTP/1.1 100 Continue\r\n\r\n")
        .expect("interim 100 Continue");
    let after = &expect_norm[first + "HTTP/1.1 100 Continue\r\n\r\n".len()..];
    assert!(after.contains("HTTP/1.1 200 OK\r\n"), "{expect_out}");
    assert!(
        after.trim_end_matches(['\r', '\n']).ends_with("ok"),
        "{expect_out}"
    );
}

#[test]
fn print_and_fstring_evaluate_arguments_and_interpolations_left_to_right() {
    // `print` arguments and f-string interpolations are evaluated strictly
    // left to right (docs/language.md §3). Awaited tasks used to be evaluated
    // lazily inside the single `format!` call, which started the second task
    // before the first had finished, and a tensor interpolation could reorder
    // side effects relative to later arguments.
    let program = r#"
def step(tag: string, v: i64) -> i64:
    print("step", tag)
    yield_now()
    return v

let a = spawn(step("A", 1))
let b = spawn(step("B", 2))
print("joined", f"{await(a)}-{await(b)}")
"#;
    let project = TempProject::new("eval_order");
    let out = run_ok(&project, program, "eval_order.exe");
    let lines: Vec<&str> = out
        .lines()
        .filter(|line| !line.starts_with("已生成"))
        .collect();
    assert_eq!(
        lines,
        ["step A", "step B", "joined 1-2"],
        "the first await must finish task A before the second await resumes task B:\n{out}"
    );

    let side_effects = r#"
def side(tag: string, v: i64) -> i64:
    print("side", tag)
    return v

print("plain:", side("one", 1), side("two", 2), side("three", 3))
print(f"interp: {side('x', 10)} {side('y', 20)} {side('z', 30)}")
let t = spawn(side("task", 100))
print("mixed:", side("before", 1), await(t), side("after", 2))
print(f"mixed-f: {side('p', 1)} {await(spawn(side('inner', 7)))} {side('q', 2)}")
"#;
    let out = run_ok(&project, side_effects, "eval_order_side.exe");
    let lines: Vec<&str> = out
        .lines()
        .filter(|line| !line.starts_with("已生成"))
        .collect();
    assert_eq!(
        lines,
        [
            "side one",
            "side two",
            "side three",
            "plain: 1 2 3",
            "side x",
            "side y",
            "side z",
            "interp: 10 20 30",
            "side before",
            "side task",
            "side after",
            "mixed: 1 100 2",
            "side p",
            "side inner",
            "side q",
            "mixed-f: 1 7 2",
        ],
        "side effects must follow source order:\n{out}"
    );

    // A tensor shown before a later argument that mutates it through a user
    // function is printed as the value at that point (snapshot), while a
    // tensor with no later mutating call is displayed without cloning.
    let tensors = r#"
def mutate(x: &mut Tensor[f32, (2)]) -> i64:
    *x = [9, 9]
    return 7

let v: Tensor[f32, (2)] = [1, 2]
print(f"v={v} m={mutate(&mut v)}")
print("after:", v)
let w: Tensor[f32, (2)] = [3, 4]
print("before", w, "mutated", mutate(&mut w))
print("after:", w)
"#;
    let out = run_ok(&project, tensors, "eval_order_tensor.exe");
    let compact: String = out.split_whitespace().collect::<Vec<_>>().join(" ");
    assert!(compact.contains("v=tensor<f32, (2)> [1, 2] m=7"), "{out}");
    assert!(compact.contains("after: tensor<f32, (2)> [9, 9]"), "{out}");
    assert!(
        compact.contains("before tensor<f32, (2)> [3, 4] mutated 7"),
        "{out}"
    );
    assert_eq!(compact.matches("[9, 9]").count(), 2, "{out}");

    // `return await(void_task)` in a void function waits for the task and then
    // returns; any other returned value in a void function stays rejected.
    let void_return = r#"
def work(tag: string) -> void:
    print("working", tag)
    yield_now()
    return

def join_void(t: Task[void]) -> void:
    print("join start")
    return await(t)

let t = spawn(work("a"))
join_void(t)
print("after join")
"#;
    let out = run_ok(&project, void_return, "void_return.exe");
    let lines: Vec<&str> = out
        .lines()
        .filter(|line| !line.starts_with("已生成"))
        .collect();
    assert_eq!(lines, ["join start", "working a", "after join"], "{out}");
    assert_check_fails(
        &project,
        "def f() -> void:\n    return 5\n",
        &["void 函数不能返回值"],
    );
    assert_check_fails(
        &project,
        "def g() -> i64:\n    return 1\ndef f(t: Task[i64]) -> void:\n    return await(t)\n",
        &["void 函数不能返回值"],
    );
}

#[test]
fn cli_rejects_unknown_commands_and_extra_options_before_touching_files() {
    let project = TempProject::new("cli_edges");
    let ok_source = project.source("print(1)\n");
    let missing = project.0.join("does_not_exist.syl");

    let unknown = sylva(&["frobnicate", path_text(&missing)]);
    assert!(!unknown.status.success());
    let message = stderr(&unknown);
    assert!(
        message.contains("未知命令") && message.contains("frobnicate"),
        "{message}"
    );
    assert!(
        !message.contains("无法读取"),
        "unknown command must not be reported as a file error: {message}"
    );

    let version_extra = sylva(&["--version", "extra"]);
    assert!(!version_extra.status.success());
    assert!(
        stderr(&version_extra).contains("不接受参数"),
        "{}",
        stderr(&version_extra)
    );

    let help_extra = sylva(&["--help", "extra"]);
    assert!(!help_extra.status.success());
    assert!(
        stderr(&help_extra).contains("不接受参数"),
        "{}",
        stderr(&help_extra)
    );

    let missing_arg = sylva(&["check"]);
    assert!(!missing_arg.status.success());
    let message = stderr(&missing_arg);
    assert!(
        message.contains("缺少 .syl 源文件") && message.contains("sylva check"),
        "{message}"
    );

    let check_ok = sylva(&["check", path_text(&ok_source)]);
    assert_success(&check_ok);
    // `run` still rejects `--emit-c` explicitly.
    let bad_run = sylva(&["run", path_text(&ok_source), "--emit-c"]);
    assert!(!bad_run.status.success());
    assert!(
        stderr(&bad_run).contains("--emit-c"),
        "{}",
        stderr(&bad_run)
    );
}
