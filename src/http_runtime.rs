//! Source template of the v0.3 `sylva.http` runtime embedded into generated
//! programs that import the module. Wrapped in `mod sv_http_rt` by
//! `rust_codegen.rs`.
//!
//! Design constraints:
//! - Single-threaded cooperative server: every connection is a task; handlers
//!   run in a child task so that `raise(...)` / failed `await(...)` inside a
//!   handler turns into an HTTP 500 instead of killing the server.
//! - Windows uses Winsock through `raw-dylib` (`ws2_32.dll`) on the existing
//!   `no_std + alloc` generated runtime; Linux uses `std::net` non-blocking
//!   sockets. No third-party crates are involved.
//! - All request parsing is bounded: line length, header count, header bytes and
//!   body bytes have hard limits with checked arithmetic, and every failure maps
//!   to an explicit 4xx/5xx response plus a stderr diagnostic instead of a panic.

pub const HTTP_RUNTIME: &str = r####"
use alloc::boxed::Box;
use alloc::format;
use alloc::rc::Rc;
use alloc::string::{String, ToString};
use alloc::vec;
use alloc::vec::Vec;
use core::cell::{Cell, RefCell};
use super::sv_task_rt::{
    sv_now_ms, sv_task_drain, sv_task_fail_current, sv_task_pause, sv_task_run_round,
    sv_task_spawn, sv_task_wait,
};

const SV_HTTP_MAX_REQUEST_LINE: usize = 4096;
const SV_HTTP_MAX_HEADER_LINE: usize = 8192;
const SV_HTTP_MAX_HEADER_COUNT: usize = 100;
const SV_HTTP_MAX_HEADER_BYTES: usize = 32 * 1024;
const SV_HTTP_DEFAULT_MAX_BODY: usize = 64 * 1024;
const SV_HTTP_HARD_MAX_BODY: usize = 16 * 1024 * 1024;
const SV_HTTP_DEFAULT_TIMEOUT_MS: u64 = 5000;
const SV_HTTP_MAX_TIMEOUT_MS: i64 = 600_000;
const SV_HTTP_WRITE_TIMEOUT_MS: u64 = 15000;
const SV_HTTP_MAX_CONNECTIONS: usize = 256;
const SV_HTTP_RECV_CHUNK: usize = 4096;
const SV_HTTP_ALLOWED_METHODS: [&str; 7] = ["GET", "POST", "PUT", "DELETE", "PATCH", "HEAD", "OPTIONS"];

struct SvSync<T>(core::cell::UnsafeCell<T>);
unsafe impl<T> Sync for SvSync<T> {}

fn sv_http_log(message: &str) {
    super::sv_eprintln(&format!("Sylva http runtime error: {message}"));
}

/// Fails the current task (handler/connection) with an `sylva.http` diagnostic.
pub(crate) fn sv_http_raise(message: String) -> ! {
    sv_task_fail_current(format!("Sylva http runtime error: {message}"))
}

// ---------------------------------------------------------------------------
// Public value types used by generated code
// ---------------------------------------------------------------------------

#[derive(Clone)]
pub(crate) struct SvRequest {
    method: String,
    path: String,
    query: String,
    version: String,
    target: String,
    peer: String,
    headers: Vec<(String, String)>,
    body: Vec<u8>,
}

impl SvRequest {
    pub(crate) fn sv_method(&self) -> String {
        self.method.clone()
    }
    pub(crate) fn sv_path(&self) -> String {
        self.path.clone()
    }
    pub(crate) fn sv_query(&self) -> String {
        self.query.clone()
    }
    pub(crate) fn sv_version(&self) -> String {
        self.version.clone()
    }
    pub(crate) fn sv_target(&self) -> String {
        self.target.clone()
    }
    pub(crate) fn sv_peer(&self) -> String {
        self.peer.clone()
    }
    pub(crate) fn sv_header(&self, name: &str) -> String {
        let mut out = String::new();
        for (key, value) in &self.headers {
            if key.eq_ignore_ascii_case(name) {
                if !out.is_empty() {
                    out.push_str(", ");
                }
                out.push_str(value);
            }
        }
        out
    }
    pub(crate) fn sv_body(&self) -> String {
        String::from_utf8_lossy(&self.body).into_owned()
    }
    pub(crate) fn sv_body_hex(&self) -> String {
        sv_hex_encode(&self.body)
    }
    pub(crate) fn sv_body_len(&self) -> i64 {
        self.body.len() as i64
    }
}

#[derive(Clone)]
pub(crate) struct SvResponse {
    status: i64,
    headers: Vec<(String, String)>,
    body: Vec<u8>,
}

impl SvResponse {
    pub(crate) fn sv_new(status: i64, body: String) -> Self {
        Self {
            status,
            headers: Vec::new(),
            body: body.into_bytes(),
        }
    }
    pub(crate) fn sv_from_hex(status: i64, hex: &str) -> Self {
        match sv_hex_decode(hex) {
            Ok(body) => Self {
                status,
                headers: Vec::new(),
                body,
            },
            Err(message) => sv_http_raise(format!("Response body_hex 无效：{message}")),
        }
    }
    pub(crate) fn sv_status(&self) -> i64 {
        self.status
    }
    pub(crate) fn sv_body(&self) -> String {
        String::from_utf8_lossy(&self.body).into_owned()
    }
    pub(crate) fn sv_body_hex(&self) -> String {
        sv_hex_encode(&self.body)
    }
    pub(crate) fn sv_body_len(&self) -> i64 {
        self.body.len() as i64
    }
    pub(crate) fn sv_header(&self, name: &str) -> String {
        for (key, value) in &self.headers {
            if key.eq_ignore_ascii_case(name) {
                return value.clone();
            }
        }
        String::new()
    }
    pub(crate) fn sv_set_header(&mut self, name: String, value: String) {
        if let Err(message) = sv_validate_header(&name, &value) {
            sv_http_raise(format!("Response 响应头无效：{message}"));
        }
        for (key, existing) in self.headers.iter_mut() {
            if key.eq_ignore_ascii_case(&name) {
                *existing = value;
                return;
            }
        }
        self.headers.push((name, value));
    }
    /// Returns a copy of this response with the header added or replaced. The
    /// receiver is only borrowed: the original value keeps its headers and can
    /// still be used (value semantics for `Response`, as documented).
    pub(crate) fn sv_with_header(&self, name: String, value: String) -> Self {
        let mut copy = self.clone();
        copy.sv_set_header(name, value);
        copy
    }
}

#[derive(Clone, Copy)]
pub(crate) struct SvServer;

pub(crate) fn sv_hex_encode(bytes: &[u8]) -> String {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        out.push(DIGITS[(byte >> 4) as usize] as char);
        out.push(DIGITS[(byte & 0x0f) as usize] as char);
    }
    out
}

pub(crate) fn sv_hex_decode(text: &str) -> Result<Vec<u8>, String> {
    let bytes = text.as_bytes();
    if bytes.len() % 2 != 0 {
        return Err(format!("十六进制长度 {} 不是偶数", bytes.len()));
    }
    let mut out = Vec::with_capacity(bytes.len() / 2);
    let mut index = 0;
    while index < bytes.len() {
        let high = sv_hex_digit(bytes[index]).ok_or_else(|| {
            format!("位置 {index} 的字符 `{}` 不是十六进制数字", bytes[index] as char)
        })?;
        let low = sv_hex_digit(bytes[index + 1]).ok_or_else(|| {
            format!(
                "位置 {} 的字符 `{}` 不是十六进制数字",
                index + 1,
                bytes[index + 1] as char
            )
        })?;
        out.push((high << 4) | low);
        index += 2;
    }
    Ok(out)
}

fn sv_hex_digit(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

// ---------------------------------------------------------------------------
// Configuration, routes and server state
// ---------------------------------------------------------------------------

pub(crate) type SvHandler = Rc<dyn Fn(SvRequest) -> SvResponse>;

struct SvRoute {
    method: String,
    path: String,
    handler: SvHandler,
}

#[derive(Clone, Copy)]
struct SvHttpConfig {
    max_body: usize,
    timeout_ms: u64,
    keepalive: bool,
}

struct SvHttpState {
    routes: Vec<SvRoute>,
    config: SvHttpConfig,
    shutdown: bool,
    wsa_ready: bool,
    active: usize,
}

static SV_HTTP_STATE: SvSync<RefCell<SvHttpState>> = SvSync(core::cell::UnsafeCell::new(
    RefCell::new(SvHttpState {
        routes: Vec::new(),
        config: SvHttpConfig {
            max_body: SV_HTTP_DEFAULT_MAX_BODY,
            timeout_ms: SV_HTTP_DEFAULT_TIMEOUT_MS,
            keepalive: true,
        },
        shutdown: false,
        wsa_ready: false,
        active: 0,
    }),
));

fn sv_http_state() -> &'static mut SvHttpState {
    // Single-threaded cooperative runtime: state is only touched from whichever
    // task currently runs; no borrow is held across a yield point.
    unsafe { &mut *(*SV_HTTP_STATE.0.get()).as_ptr() }
}

fn sv_http_config() -> SvHttpConfig {
    sv_http_state().config
}

pub(crate) fn sv_http_add_route(
    method: &str,
    path: &str,
    handler: Box<dyn Fn(SvRequest) -> SvResponse>,
) -> Result<(), String> {
    if !SV_HTTP_ALLOWED_METHODS.contains(&method) {
        return Err(format!(
            "不支持的路由方法 `{method}`；可用方法：{}",
            SV_HTTP_ALLOWED_METHODS.join("、")
        ));
    }
    if !path.starts_with('/') {
        return Err(format!("路由路径 `{path}` 必须以 `/` 开头"));
    }
    if path.contains('?') || path.contains('#') || path.contains(' ') {
        return Err(format!(
            "路由路径 `{path}` 不能包含查询串、片段或空格；请只注册静态路径"
        ));
    }
    let state = sv_http_state();
    if let Some(existing) = state
        .routes
        .iter()
        .find(|route| route.method == method && route.path == path)
    {
        return Err(format!(
            "重复注册路由 {} {}（首次注册位置已存在同方法同路径的处理器）",
            existing.method, existing.path
        ));
    }
    state.routes.push(SvRoute {
        method: method.to_string(),
        path: path.to_string(),
        handler: Rc::from(handler),
    });
    Ok(())
}

pub(crate) fn sv_server_set_max_body(bytes: i64) {
    if bytes <= 0 || bytes as usize > SV_HTTP_HARD_MAX_BODY {
        sv_http_raise(format!(
            "server.max_body 需要 1..={SV_HTTP_HARD_MAX_BODY} 之间的字节数，收到 {bytes}"
        ));
    }
    sv_http_state().config.max_body = bytes as usize;
}

pub(crate) fn sv_server_set_timeout_ms(ms: i64) {
    if ms <= 0 || ms > SV_HTTP_MAX_TIMEOUT_MS {
        sv_http_raise(format!(
            "server.timeout_ms 需要 1..={SV_HTTP_MAX_TIMEOUT_MS} 之间的毫秒数，收到 {ms}"
        ));
    }
    sv_http_state().config.timeout_ms = ms as u64;
}

pub(crate) fn sv_server_set_keepalive(enabled: bool) {
    sv_http_state().config.keepalive = enabled;
}

pub(crate) fn sv_server_shutdown() {
    sv_http_state().shutdown = true;
}

pub(crate) fn sv_server_reset() {
    let state = sv_http_state();
    state.routes.clear();
    state.shutdown = false;
    state.config = SvHttpConfig {
        max_body: SV_HTTP_DEFAULT_MAX_BODY,
        timeout_ms: SV_HTTP_DEFAULT_TIMEOUT_MS,
        keepalive: true,
    };
    state.active = 0;
}

pub(crate) fn server_routes() -> i64 {
    sv_http_state().routes.len() as i64
}

pub(crate) fn server_max_body() -> i64 {
    sv_http_state().config.max_body as i64
}

pub(crate) fn server_timeout_ms() -> i64 {
    sv_http_state().config.timeout_ms as i64
}

pub(crate) fn server_keepalive() -> bool {
    sv_http_state().config.keepalive
}

pub(crate) fn server_shutdown() -> bool {
    sv_http_state().shutdown
}

/// Returns the registered route for `method`+`path`, the list of methods
/// allowed on `path` (for 405) and whether the path exists at all.
fn sv_lookup_route(method: &str, path: &str) -> (Option<SvHandler>, Vec<String>) {
    let state = sv_http_state();
    let mut handler = None;
    let mut methods: Vec<String> = Vec::new();
    for route in &state.routes {
        if route.path == path {
            if !methods.contains(&route.method) {
                methods.push(route.method.clone());
            }
            if route.method == method {
                handler = Some(route.handler.clone());
            }
        }
    }
    if handler.is_none() && method == "HEAD" {
        for route in &state.routes {
            if route.path == path && route.method == "GET" {
                handler = Some(route.handler.clone());
                break;
            }
        }
    }
    if methods.iter().any(|m| m == "GET") && !methods.iter().any(|m| m == "HEAD") {
        methods.push("HEAD".into());
    }
    (handler, methods)
}

// ---------------------------------------------------------------------------
// Winsock / POSIX socket abstraction (non-blocking)
// ---------------------------------------------------------------------------

#[cfg(windows)]
mod sv_platform {
    use super::*;
    use core::ffi::c_void;

    #[repr(C)]
    struct WsaData {
        version: u16,
        high_version: u16,
        description: [u8; 257],
        system_status: [u8; 129],
        max_sockets: u16,
        max_udp_dg: u16,
        vendor_info: *mut u8,
    }

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct SockAddrIn {
        family: u16,
        port: u16,
        addr: [u8; 4],
        zero: [u8; 8],
    }

    #[repr(C)]
    struct WsPollFd {
        fd: usize,
        events: i16,
        revents: i16,
    }

    #[link(name = "ws2_32", kind = "raw-dylib")]
    extern "system" {
        fn WSAStartup(version: u16, data: *mut WsaData) -> i32;
        fn socket(af: i32, kind: i32, protocol: i32) -> usize;
        fn bind(sock: usize, name: *const u8, len: i32) -> i32;
        fn listen(sock: usize, backlog: i32) -> i32;
        fn accept(sock: usize, addr: *mut u8, len: *mut i32) -> usize;
        fn closesocket(sock: usize) -> i32;
        fn ioctlsocket(sock: usize, cmd: i32, arg: *mut u32) -> i32;
        fn recv(sock: usize, buf: *mut u8, len: i32, flags: i32) -> i32;
        fn send(sock: usize, buf: *const u8, len: i32, flags: i32) -> i32;
        fn WSAGetLastError() -> i32;
        fn WSAPoll(fds: *mut WsPollFd, count: u32, timeout: i32) -> i32;
    }

    const AF_INET: i32 = 2;
    const SOCK_STREAM: i32 = 1;
    const IPPROTO_TCP: i32 = 6;
    const INVALID_SOCKET: usize = usize::MAX;
    const FIONBIO: i32 = 0x8004_667E_u32 as i32;
    const WSAEWOULDBLOCK: i32 = 10035;
    const WSAEINTR: i32 = 10004;
    const POLLRDNORM: i16 = 0x0100;
    const POLLHUP: i16 = 0x0002;
    const POLLERR: i16 = 0x0001;
    const POLLNVAL: i16 = 0x0004;

    pub(crate) fn wsa_startup() -> Result<(), String> {
        let mut data = WsaData {
            version: 0,
            high_version: 0,
            description: [0; 257],
            system_status: [0; 129],
            max_sockets: 0,
            max_udp_dg: 0,
            vendor_info: core::ptr::null_mut(),
        };
        let code = unsafe { WSAStartup(0x0202, &mut data) };
        if code != 0 {
            return Err(format!("WSAStartup 失败（Winsock 错误码 {code}）"));
        }
        Ok(())
    }

    pub(crate) fn win_error_text(code: i32) -> &'static str {
        match code {
            10004 => "操作被中断",
            10013 => "访问权限不足（端口被保留或受防火墙策略限制）",
            10014 => "地址无效",
            10022 => "参数无效",
            10024 => "打开的文件过多",
            10035 => "资源暂时不可用（非阻塞操作尚未就绪）",
            10038 => "套接字无效",
            10048 => "地址已被占用（端口被其他程序监听）",
            10049 => "请求的地址不可用",
            10053 => "连接被宿主软件中止",
            10054 => "连接被对端重置",
            10055 => "缓冲区空间不足",
            10057 => "套接字未连接",
            10058 => "套接字已关闭",
            10060 => "连接超时",
            10061 => "目标积极拒绝连接",
            10065 => "无法到达主机",
            _ => "Winsock 错误",
        }
    }

    pub(crate) enum SvRawListener {
        Socket(usize),
    }

    pub(crate) enum SvRawSocket {
        Socket(usize),
    }

    pub(crate) fn sv_listen(addr: &str, backlog: i32) -> Result<(SvRawListener, String), String> {
        let (ip, port) = sv_parse_ipv4(addr)?;
        let sock = unsafe { socket(AF_INET, SOCK_STREAM, IPPROTO_TCP) };
        if sock == INVALID_SOCKET {
            let code = unsafe { WSAGetLastError() };
            return Err(format!("创建 TCP 套接字失败：{}({code})", win_error_text(code)));
        }
        let sa = SockAddrIn {
            family: AF_INET as u16,
            port: port.to_be(),
            addr: ip,
            zero: [0; 8],
        };
        let bound = unsafe { bind(sock, &sa as *const SockAddrIn as *const u8, 16) };
        if bound != 0 {
            let code = unsafe { WSAGetLastError() };
            unsafe { closesocket(sock) };
            return Err(format!(
                "无法监听 {addr}：{}({code})；请确认端口未被占用且地址属于本机",
                win_error_text(code)
            ));
        }
        if unsafe { listen(sock, backlog) } != 0 {
            let code = unsafe { WSAGetLastError() };
            unsafe { closesocket(sock) };
            return Err(format!("listen {addr} 失败：{}({code})", win_error_text(code)));
        }
        // The accept loop is the scheduler: it must never block the OS thread,
        // otherwise ready tasks (handlers, awaiting requests) would starve.
        let mut nonblocking: u32 = 1;
        if unsafe { ioctlsocket(sock, FIONBIO, &mut nonblocking) } != 0 {
            let code = unsafe { WSAGetLastError() };
            unsafe { closesocket(sock) };
            return Err(format!(
                "设置监听套接字非阻塞模式失败：{}({code})",
                win_error_text(code)
            ));
        }
        Ok((SvRawListener::Socket(sock), addr.to_string()))
    }

    pub(crate) fn sv_accept(listener: &mut SvRawListener) -> Result<Option<(SvRawSocket, String)>, String> {
        let SvRawListener::Socket(sock) = listener;
        let mut sa = SockAddrIn {
            family: 0,
            port: 0,
            addr: [0; 4],
            zero: [0; 8],
        };
        let mut len = 16i32;
        let client = unsafe { accept(*sock, &mut sa as *mut SockAddrIn as *mut u8, &mut len) };
        if client == INVALID_SOCKET {
            let code = unsafe { WSAGetLastError() };
            if code == WSAEWOULDBLOCK {
                return Ok(None);
            }
            if code == WSAEINTR {
                return Ok(None);
            }
            return Err(format!(
                "accept 失败：{}({code})",
                win_error_text(code)
            ));
        }
        let mut nonblocking: u32 = 1;
        if unsafe { ioctlsocket(client, FIONBIO, &mut nonblocking) } != 0 {
            let code = unsafe { WSAGetLastError() };
            unsafe { closesocket(client) };
            return Err(format!(
                "设置非阻塞模式失败：{}({code})",
                win_error_text(code)
            ));
        }
        let peer = format!("{}.{}.{}.{}:{}", sa.addr[0], sa.addr[1], sa.addr[2], sa.addr[3], u16::from_be(sa.port));
        Ok(Some((SvRawSocket::Socket(client), peer)))
    }

    impl SvRawSocket {
        pub(crate) fn sv_read(&mut self, buf: &mut [u8]) -> SvIoRead {
            let SvRawSocket::Socket(sock) = self;
            let len = buf.len().min(i32::MAX as usize) as i32;
            let received = unsafe { recv(*sock, buf.as_mut_ptr(), len, 0) };
            if received > 0 {
                SvIoRead::Data(received as usize)
            } else if received == 0 {
                SvIoRead::Eof
            } else {
                let code = unsafe { WSAGetLastError() };
                match code {
                    WSAEWOULDBLOCK | WSAEINTR => SvIoRead::WouldBlock,
                    10054 | 10053 | 10058 => SvIoRead::Eof,
                    other => SvIoRead::Error(format!("{}({other})", win_error_text(other))),
                }
            }
        }
        pub(crate) fn sv_write(&mut self, data: &[u8]) -> SvIoSend {
            let SvRawSocket::Socket(sock) = self;
            let len = data.len().min(i32::MAX as usize) as i32;
            let sent = unsafe { send(*sock, data.as_ptr(), len, 0) };
            if sent >= 0 {
                SvIoSend::Sent(sent as usize)
            } else {
                let code = unsafe { WSAGetLastError() };
                match code {
                    WSAEWOULDBLOCK | WSAEINTR => SvIoSend::WouldBlock,
                    other => SvIoSend::Error(format!("{}({other})", win_error_text(other))),
                }
            }
        }
        pub(crate) fn sv_readable(&mut self) -> bool {
            let SvRawSocket::Socket(sock) = self;
            let mut poll = WsPollFd {
                fd: *sock,
                events: POLLRDNORM,
                revents: 0,
            };
            let ready = unsafe { WSAPoll(&mut poll, 1, 0) };
            ready > 0 && (poll.revents & (POLLRDNORM | POLLHUP | POLLERR | POLLNVAL)) != 0
        }
        pub(crate) fn sv_close(&mut self) {
            let SvRawSocket::Socket(sock) = self;
            if *sock != INVALID_SOCKET {
                unsafe { closesocket(*sock) };
                *sock = INVALID_SOCKET;
            }
        }
    }

    impl Drop for SvRawListener {
        fn drop(&mut self) {
            let SvRawListener::Socket(sock) = self;
            if *sock != INVALID_SOCKET {
                unsafe { closesocket(*sock) };
                *sock = INVALID_SOCKET;
            }
        }
    }

    fn sv_parse_ipv4(addr: &str) -> Result<([u8; 4], u16), String> {
        let Some((host, port_text)) = addr.rsplit_once(':') else {
            return Err(format!(
                "监听地址 `{addr}` 格式无效；应为 IPv4:端口，例如 127.0.0.1:8080"
            ));
        };
        if host.starts_with('[') || host.contains(':') {
            return Err(format!(
                "监听地址 `{addr}` 使用 IPv6；v0.3 的 sylva.http 仅支持 IPv4 地址"
            ));
        }
        let host = if host.eq_ignore_ascii_case("localhost") {
            "127.0.0.1"
        } else {
            host
        };
        let mut octets = [0u8; 4];
        let parts: Vec<&str> = host.split('.').collect();
        if parts.len() != 4 {
            return Err(format!(
                "监听地址 `{addr}` 的主机 `{host}` 不是点分十进制 IPv4 地址"
            ));
        }
        for (index, part) in parts.iter().enumerate() {
            if part.is_empty() || part.len() > 3 || !part.bytes().all(|b| b.is_ascii_digit()) {
                return Err(format!("监听地址 `{addr}` 的 IPv4 段 `{part}` 无效"));
            }
            let value: u16 = part
                .parse()
                .map_err(|_| format!("监听地址 `{addr}` 的 IPv4 段 `{part}` 无效"))?;
            if value > 255 {
                return Err(format!("监听地址 `{addr}` 的 IPv4 段 `{part}` 超出 0..255"));
            }
            octets[index] = value as u8;
        }
        if port_text.is_empty() || port_text.len() > 5 || !port_text.bytes().all(|b| b.is_ascii_digit()) {
            return Err(format!("监听地址 `{addr}` 的端口 `{port_text}` 无效"));
        }
        let port: u32 = port_text
            .parse()
            .map_err(|_| format!("监听地址 `{addr}` 的端口无效"))?;
        if port > 65535 {
            return Err(format!("监听地址 `{addr}` 的端口超出 1..65535"));
        }
        Ok((octets, port as u16))
    }
}

#[cfg(not(windows))]
mod sv_platform {
    use super::*;
    use std::io::{Read, Write};
    use std::net::{TcpListener, TcpStream};

    pub(crate) struct SvRawListener(pub(crate) TcpListener);
    pub(crate) struct SvRawSocket(pub(crate) TcpStream);

    fn sv_parse_ipv4_literal(normalized: &str) -> Result<u16, String> {
        let template = "监听地址 `{addr}` 的主机不是有效的 IPv4 地址或缺少端口";
        let Some((host, port_text)) = normalized.rsplit_once(':') else {
            return Err("监听地址 `{addr}` 格式无效；应为 IPv4:端口，例如 127.0.0.1:8080".into());
        };
        let address: std::net::Ipv4Addr = host
            .parse()
            .map_err(|_| template.to_string())?;
        if address.is_unspecified() && host == "0" {
            return Err(template.to_string());
        }
        if port_text.is_empty()
            || port_text.len() > 5
            || !port_text.bytes().all(|b| b.is_ascii_digit())
        {
            return Err("监听地址 `{addr}` 的端口无效".into());
        }
        let port: u32 = port_text
            .parse()
            .map_err(|_| "监听地址 `{addr}` 的端口无效".to_string())?;
        if port > 65535 {
            return Err("监听地址 `{addr}` 的端口超出 1..65535".into());
        }
        Ok(port as u16)
    }

    pub(crate) fn sv_listen(addr: &str, _backlog: i32) -> Result<(SvRawListener, String), String> {
        if addr.contains('[') {
            return Err(format!(
                "监听地址 `{addr}` 使用 IPv6；v0.3 的 sylva.http 仅支持 IPv4 地址"
            ));
        }
        let normalized = if let Some(port) = addr.strip_prefix("localhost:") {
            format!("127.0.0.1:{port}")
        } else {
            addr.to_string()
        };
        // Only IPv4 literals are supported (mirrors the Windows parser).
        if let Err(message) = sv_parse_ipv4_literal(&normalized) {
            return Err(message.replace("{addr}", addr));
        }
        let listener = TcpListener::bind(&normalized).map_err(|error| {
            let hint = match error.kind() {
                std::io::ErrorKind::AddrInUse => "地址已被占用（端口被其他程序监听）",
                std::io::ErrorKind::PermissionDenied => "访问权限不足（端口被保留或受策略限制）",
                std::io::ErrorKind::AddrNotAvailable => "请求的地址不可用",
                _ => "绑定失败",
            };
            format!("无法监听 {addr}：{hint}（{error}）")
        })?;
        // The listener stays blocking: `sv_server_listen_linux` runs accept on
        // a helper thread. Accepted streams are switched to non-blocking mode.
        Ok((SvRawListener(listener), normalized))
    }

    pub(crate) fn sv_accept(listener: &mut SvRawListener) -> Result<Option<(SvRawSocket, String)>, String> {
        match listener.0.accept() {
            Ok((stream, peer)) => {
                stream
                    .set_nonblocking(true)
                    .map_err(|error| format!("设置连接非阻塞模式失败：{error}"))?;
                Ok(Some((SvRawSocket(stream), peer.to_string())))
            }
            Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => Ok(None),
            Err(error) if error.kind() == std::io::ErrorKind::Interrupted => Ok(None),
            Err(error) => Err(format!("accept 失败：{error}")),
        }
    }

    impl SvRawSocket {
        pub(crate) fn sv_read(&mut self, buf: &mut [u8]) -> SvIoRead {
            match self.0.read(buf) {
                Ok(0) => SvIoRead::Eof,
                Ok(count) => SvIoRead::Data(count),
                Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => SvIoRead::WouldBlock,
                Err(error) if error.kind() == std::io::ErrorKind::Interrupted => SvIoRead::WouldBlock,
                Err(error) if matches!(error.kind(), std::io::ErrorKind::ConnectionReset | std::io::ErrorKind::ConnectionAborted | std::io::ErrorKind::BrokenPipe) => SvIoRead::Eof,
                Err(error) => SvIoRead::Error(error.to_string()),
            }
        }
        pub(crate) fn sv_write(&mut self, data: &[u8]) -> SvIoSend {
            match self.0.write(data) {
                Ok(count) => SvIoSend::Sent(count),
                Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => SvIoSend::WouldBlock,
                Err(error) if error.kind() == std::io::ErrorKind::Interrupted => SvIoSend::WouldBlock,
                Err(error) => SvIoSend::Error(error.to_string()),
            }
        }
        pub(crate) fn sv_readable(&mut self) -> bool {
            let mut probe = [0u8; 1];
            match self.0.peek(&mut probe) {
                Ok(_) => true,
                Err(error) => error.kind() != std::io::ErrorKind::WouldBlock,
            }
        }
        pub(crate) fn sv_close(&mut self) {
            let _ = self.0.shutdown(std::net::Shutdown::Both);
        }
    }
}

use sv_platform::SvRawListener;
use sv_platform::SvRawSocket;

pub(crate) enum SvIoRead {
    Data(usize),
    WouldBlock,
    Eof,
    Error(String),
}

pub(crate) enum SvIoSend {
    Sent(usize),
    WouldBlock,
    Error(String),
}

trait SvIo {
    fn read(&mut self, buf: &mut [u8]) -> SvIoRead;
    fn write(&mut self, data: &[u8]) -> SvIoSend;
    fn readable(&mut self) -> bool;
}

struct SvSocketIo {
    socket: SvRawSocket,
}

impl SvIo for SvSocketIo {
    fn read(&mut self, buf: &mut [u8]) -> SvIoRead {
        self.socket.sv_read(buf)
    }
    fn write(&mut self, data: &[u8]) -> SvIoSend {
        self.socket.sv_write(data)
    }
    fn readable(&mut self) -> bool {
        self.socket.sv_readable()
    }
}

impl Drop for SvSocketIo {
    fn drop(&mut self) {
        self.socket.sv_close();
    }
}

// ---------------------------------------------------------------------------
// In-memory transport used by `server.debug_exchange` for deterministic tests
// ---------------------------------------------------------------------------

struct SvMemBuffer {
    input: Vec<u8>,
    pos: usize,
    output: Vec<u8>,
    limit: usize,
}

struct SvMemIo {
    buffer: Rc<RefCell<SvMemBuffer>>,
}

impl SvIo for SvMemIo {
    fn read(&mut self, buf: &mut [u8]) -> SvIoRead {
        let mut state = self.buffer.borrow_mut();
        if state.pos >= state.input.len() {
            return SvIoRead::Eof;
        }
        let available = state.input.len() - state.pos;
        let count = available.min(buf.len());
        buf[..count].copy_from_slice(&state.input[state.pos..state.pos + count]);
        state.pos += count;
        SvIoRead::Data(count)
    }
    fn write(&mut self, data: &[u8]) -> SvIoSend {
        let mut state = self.buffer.borrow_mut();
        if state.output.len() + data.len() > state.limit {
            return SvIoSend::Error("内存响应缓冲超过上限".into());
        }
        state.output.extend_from_slice(data);
        SvIoSend::Sent(data.len())
    }
    fn readable(&mut self) -> bool {
        let state = self.buffer.borrow();
        state.pos < state.input.len()
    }
}

// ---------------------------------------------------------------------------
// HTTP parsing primitives
// ---------------------------------------------------------------------------

fn sv_reason_phrase(status: u16) -> &'static str {
    match status {
        100 => "Continue",
        101 => "Switching Protocols",
        102 => "Processing",
        103 => "Early Hints",
        200 => "OK",
        201 => "Created",
        202 => "Accepted",
        203 => "Non-Authoritative Information",
        204 => "No Content",
        205 => "Reset Content",
        206 => "Partial Content",
        207 => "Multi-Status",
        208 => "Already Reported",
        226 => "IM Used",
        300 => "Multiple Choices",
        301 => "Moved Permanently",
        302 => "Found",
        303 => "See Other",
        304 => "Not Modified",
        305 => "Use Proxy",
        307 => "Temporary Redirect",
        308 => "Permanent Redirect",
        400 => "Bad Request",
        401 => "Unauthorized",
        402 => "Payment Required",
        403 => "Forbidden",
        404 => "Not Found",
        405 => "Method Not Allowed",
        406 => "Not Acceptable",
        407 => "Proxy Authentication Required",
        408 => "Request Timeout",
        409 => "Conflict",
        410 => "Gone",
        411 => "Length Required",
        412 => "Precondition Failed",
        413 => "Payload Too Large",
        414 => "URI Too Long",
        415 => "Unsupported Media Type",
        416 => "Range Not Satisfiable",
        417 => "Expectation Failed",
        418 => "I'm a Teapot",
        421 => "Misdirected Request",
        422 => "Unprocessable Entity",
        423 => "Locked",
        424 => "Failed Dependency",
        425 => "Too Early",
        426 => "Upgrade Required",
        428 => "Precondition Required",
        429 => "Too Many Requests",
        431 => "Request Header Fields Too Large",
        451 => "Unavailable For Legal Reasons",
        500 => "Internal Server Error",
        501 => "Not Implemented",
        502 => "Bad Gateway",
        503 => "Service Unavailable",
        504 => "Gateway Timeout",
        505 => "HTTP Version Not Supported",
        506 => "Variant Also Negotiates",
        507 => "Insufficient Storage",
        508 => "Loop Detected",
        510 => "Not Extended",
        511 => "Network Authentication Required",
        _ => "Unknown",
    }
}

fn sv_is_token_byte(byte: u8) -> bool {
    byte.is_ascii_alphanumeric()
        || matches!(
            byte,
            b'!' | b'#' | b'$' | b'%' | b'&' | b'\'' | b'*' | b'+' | b'-' | b'.' | b'^' | b'_' | b'`' | b'|' | b'~'
        )
}

fn sv_is_token(text: &str) -> bool {
    !text.is_empty() && text.bytes().all(sv_is_token_byte)
}

fn sv_validate_header(name: &str, value: &str) -> Result<(), String> {
    if !sv_is_token(name) {
        return Err(format!("名称 `{name}` 含非法字符"));
    }
    for byte in value.bytes() {
        if byte == b'\r' || byte == b'\n' || byte == 0 || (byte < 0x20 && byte != b'\t') || byte == 0x7f {
            return Err(format!("`{name}` 的值含控制字符"));
        }
    }
    Ok(())
}

fn sv_find_crlf(data: &[u8], from: usize) -> Option<usize> {
    let mut index = from;
    while index + 1 < data.len() {
        if data[index] == b'\r' && data[index + 1] == b'\n' {
            return Some(index);
        }
        index += 1;
    }
    None
}

enum SvHeadReject {
    Closed,
    Reject { status: u16, detail: String },
}

/// Bounds-checks the portion of the header block buffered so far so that
/// oversized or malformed input is rejected before the whole block arrives.
fn sv_check_head_prefix(buf: &[u8]) -> Option<(u16, String)> {
    if buf.len() > SV_HTTP_MAX_HEADER_BYTES {
        return Some((
            431,
            format!("请求头总字节数超过上限 {SV_HTTP_MAX_HEADER_BYTES}"),
        ));
    }
    let mut line_start = 0usize;
    let mut line_index = 0usize;
    let mut index = 0usize;
    while index < buf.len() {
        let byte = buf[index];
        if byte == 0 || (byte < 0x20 && byte != b'\t' && byte != b'\r' && byte != b'\n') || byte == 0x7f {
            return Some((400, format!("请求头包含非法控制字节 0x{byte:02x}")));
        }
        if byte == b'\n' {
            if index == 0 || buf[index - 1] != b'\r' {
                return Some((400, "请求行与请求头必须使用 CRLF 换行".into()));
            }
            let line_len = index - 1 - line_start;
            if line_len == 0 {
                return None;
            }
            if line_index == 0 {
                if line_len > SV_HTTP_MAX_REQUEST_LINE {
                    return Some((
                        414,
                        format!("请求行长度 {line_len} 超过上限 {SV_HTTP_MAX_REQUEST_LINE}"),
                    ));
                }
            } else {
                if line_len > SV_HTTP_MAX_HEADER_LINE {
                    return Some((
                        431,
                        format!("单条请求头长度 {line_len} 超过上限 {SV_HTTP_MAX_HEADER_LINE}"),
                    ));
                }
                if line_index > SV_HTTP_MAX_HEADER_COUNT {
                    return Some((
                        431,
                        format!("请求头数量超过上限 {SV_HTTP_MAX_HEADER_COUNT}"),
                    ));
                }
            }
            line_index += 1;
            line_start = index + 1;
        } else if byte == b'\r' {
            if index + 1 < buf.len() && buf[index + 1] != b'\n' {
                return Some((400, "请求头中出现孤立的回车符".into()));
            }
        }
        index += 1;
    }
    // Partial trailing line (no CRLF yet): enforce the per-line limits early.
    let partial_len = buf.len() - line_start;
    if line_index == 0 {
        if partial_len > SV_HTTP_MAX_REQUEST_LINE + 1 {
            return Some((
                414,
                format!("请求行长度超过上限 {SV_HTTP_MAX_REQUEST_LINE}"),
            ));
        }
    } else if line_index > SV_HTTP_MAX_HEADER_COUNT {
        return Some((
            431,
            format!("请求头数量超过上限 {SV_HTTP_MAX_HEADER_COUNT}"),
        ));
    } else if partial_len > SV_HTTP_MAX_HEADER_LINE + 1 {
        return Some((
            431,
            format!("单条请求头长度超过上限 {SV_HTTP_MAX_HEADER_LINE}"),
        ));
    }
    None
}

fn sv_percent_decode_path(raw: &str) -> Result<String, String> {
    let bytes = raw.as_bytes();
    let mut out: Vec<u8> = Vec::with_capacity(bytes.len());
    let mut index = 0usize;
    while index < bytes.len() {
        let byte = bytes[index];
        if byte == b'%' {
            let high = bytes.get(index + 1).copied().and_then(sv_hex_digit);
            let low = bytes.get(index + 2).copied().and_then(sv_hex_digit);
            let (Some(high), Some(low)) = (high, low) else {
                let shown = raw.get(index + 1..(index + 3).min(raw.len())).unwrap_or("");
                return Err(format!("路径中的百分号转义 `%{shown}` 无效或不完整"));
            };
            let decoded = (high << 4) | low;
            if decoded == 0 || decoded < 0x20 || decoded == 0x7f {
                return Err("路径中的百分号转义解码出控制字符".into());
            }
            out.push(decoded);
            index += 3;
        } else {
            out.push(byte);
            index += 1;
        }
    }
    String::from_utf8(out).map_err(|_| "路径百分号转义后不是有效的 UTF-8".to_string())
}

struct SvReqHead {
    method: String,
    target: String,
    path: String,
    query: String,
    version: String,
    headers: Vec<(String, String)>,
    body: Vec<u8>,
    keep_alive: bool,
}

fn sv_read_more(io: &mut dyn SvIo, pending: &mut Vec<u8>, deadline: u64) -> Result<(), &'static str> {
    let mut chunk = [0u8; SV_HTTP_RECV_CHUNK];
    loop {
        match io.read(&mut chunk) {
            SvIoRead::Data(count) => {
                pending.extend_from_slice(&chunk[..count]);
                return Ok(());
            }
            SvIoRead::WouldBlock => {
                if sv_now_ms() >= deadline {
                    return Err("读取超时");
                }
                sv_task_pause();
            }
            SvIoRead::Eof => return Err("连接已关闭"),
            SvIoRead::Error(_) => return Err("读取错误"),
        }
    }
}

/// Reads, validates and parses one HTTP/1.x request. Any bytes that belong to a
/// pipelined next request remain in `*pending`.
fn sv_read_request(
    io: &mut dyn SvIo,
    pending: &mut Vec<u8>,
    cfg: &SvHttpConfig,
    head_only: &mut bool,
) -> Result<SvReqHead, SvHeadReject> {
    let mut buf = core::mem::take(pending);
    // Track whether the request being parsed is a HEAD request from the very
    // first bytes, so parse-stage rejects can be sent without a message body.
    *head_only = buf.starts_with(b"HEAD ");
    // Phase 0: wait for the first byte of a new request without consuming state.
    // A readable probe may report false when the peer has already closed (EOF):
    // read one chunk to distinguish "idle but open" from "closed without data".
    let idle_deadline = sv_now_ms().saturating_add(cfg.timeout_ms);
    while buf.is_empty() {
        if io.readable() {
            break;
        }
        // Try a non-blocking read so an already-terminated peer is noticed now
        // rather than after the whole idle budget (socket recv/send return 0 on
        // orderly close; the in-memory transport returns Eof at end of input).
        let mut probe = [0u8; SV_HTTP_RECV_CHUNK];
        match io.read(&mut probe) {
            SvIoRead::Data(count) => {
                buf.extend_from_slice(&probe[..count]);
                *head_only = buf.starts_with(b"HEAD ");
                break;
            }
            SvIoRead::Eof => return Err(SvHeadReject::Closed),
            SvIoRead::Error(_) => {
                return Err(SvHeadReject::Reject {
                    status: 400,
                    detail: "读取请求头时套接字出错".into(),
                });
            }
            SvIoRead::WouldBlock => {}
        }
        if sv_now_ms() >= idle_deadline {
            return Err(SvHeadReject::Closed);
        }
        sv_task_pause();
    }
    let head_deadline = sv_now_ms().saturating_add(cfg.timeout_ms);
    // Phase 1: accumulate until the CRLFCRLF terminator is present.
    let head_end = loop {
        if let Some(end) = sv_find_crlf(buf.as_slice(), 0) {
            let mut scan = end + 2;
            let mut found = None;
            loop {
                if scan + 1 < buf.len() && buf[scan] == b'\r' && buf[scan + 1] == b'\n' {
                    found = Some(scan);
                    break;
                }
                match sv_find_crlf(buf.as_slice(), scan) {
                    Some(next) if next == scan => {
                        found = Some(scan);
                        break;
                    }
                    Some(next) => scan = next + 2,
                    None => break,
                }
            }
            if let Some(end) = found {
                break end;
            }
        }
        if let Some((status, detail)) = sv_check_head_prefix(&buf) {
            return Err(SvHeadReject::Reject { status, detail });
        }
        if sv_now_ms() >= head_deadline {
            return Err(SvHeadReject::Reject {
                status: 408,
                detail: format!(
                    "在 {} ms 内未接收完整请求头（已收到 {} 字节）",
                    cfg.timeout_ms,
                    buf.len()
                ),
            });
        }
        match sv_read_more(io, &mut buf, head_deadline) {
            Ok(()) => {
                *head_only = buf.starts_with(b"HEAD ");
            }
            Err("读取超时") => {
                return Err(SvHeadReject::Reject {
                    status: 408,
                    detail: format!(
                        "在 {} ms 内未接收完整请求头（已收到 {} 字节）",
                        cfg.timeout_ms,
                        buf.len()
                    ),
                });
            }
            Err("连接已关闭") => {
                if buf.is_empty() {
                    return Err(SvHeadReject::Closed);
                }
                return Err(SvHeadReject::Reject {
                    status: 400,
                    detail: "客户端在发送完整请求头之前关闭了连接".into(),
                });
            }
            Err(_) => {
                return Err(SvHeadReject::Reject {
                    status: 400,
                    detail: "读取请求头时套接字出错".into(),
                });
            }
        }
        if let Some((status, detail)) = sv_check_head_prefix(&buf) {
            return Err(SvHeadReject::Reject { status, detail });
        }
        if buf.len() > SV_HTTP_MAX_HEADER_BYTES {
            return Err(SvHeadReject::Reject {
                status: 431,
                detail: format!("请求头总字节数超过上限 {SV_HTTP_MAX_HEADER_BYTES}"),
            });
        }
    };
    // head_end indexes the CR of the final blank line; the preceding bytes
    // include the last header's CRLF, which split(\"\\r\\n\") ignores as an empty tail.
    let head = buf[..head_end].to_vec();
    buf.drain(..head_end + 2);

    // ---- request line ----
    let text = match core::str::from_utf8(&head) {
        Ok(text) => text,
        Err(_) => {
            return Err(SvHeadReject::Reject {
                status: 400,
                detail: "请求头不是有效的 UTF-8/ASCII 文本".into(),
            });
        }
    };
    let mut lines = text.split("\r\n");
    let request_line = lines.next().unwrap_or("");
    let mut parts = request_line.split(' ');
    let (Some(method), Some(target), Some(version), None) =
        (parts.next(), parts.next(), parts.next(), parts.next())
    else {
        return Err(SvHeadReject::Reject {
            status: 400,
            detail: format!("请求行 `{request_line}` 不是 `方法 目标 HTTP/版本` 三部分格式"),
        });
    };
    *head_only = method == "HEAD";
    if method.is_empty() || method.len() > 16 || !method.bytes().all(|b| b.is_ascii_uppercase()) {
        return Err(SvHeadReject::Reject {
            status: 400,
            detail: format!("请求方法 `{method}` 无效"),
        });
    }
    let supported_method = SV_HTTP_ALLOWED_METHODS.contains(&method);
    if target.is_empty() || !target.starts_with('/') {
        return Err(SvHeadReject::Reject {
            status: 400,
            detail: format!("请求目标 `{target}` 必须是以 `/` 开头的源路径"),
        });
    }
    if target.len() > SV_HTTP_MAX_REQUEST_LINE {
        return Err(SvHeadReject::Reject {
            status: 414,
            detail: format!(
                "请求目标长度 {} 超过上限 {SV_HTTP_MAX_REQUEST_LINE}",
                target.len()
            ),
        });
    }
    if target.bytes().any(|byte| byte <= 0x20 || byte == 0x7f) {
        return Err(SvHeadReject::Reject {
            status: 400,
            detail: "请求目标包含空格或控制字符".into(),
        });
    }
    let (http10, http11) = match version {
        "HTTP/1.1" => (false, true),
        "HTTP/1.0" => (true, false),
        other if other.starts_with("HTTP/") => {
            return Err(SvHeadReject::Reject {
                status: 505,
                detail: format!("不支持的 HTTP 版本 `{other}`；仅支持 HTTP/1.0 与 HTTP/1.1"),
            });
        }
        other => {
            return Err(SvHeadReject::Reject {
                status: 400,
                detail: format!("无效的 HTTP 版本标记 `{other}`"),
            });
        }
    };
    let (raw_path, query) = match target.split_once('?') {
        Some((path, query)) => (path, query),
        None => (target, ""),
    };
    let path = match sv_percent_decode_path(raw_path) {
        Ok(path) => path,
        Err(message) => {
            return Err(SvHeadReject::Reject {
                status: 400,
                detail: message,
            });
        }
    };

    // ---- header fields ----
    let mut headers: Vec<(String, String)> = Vec::new();
    let mut content_length: Option<usize> = None;
    let mut saw_transfer_encoding = false;
    let mut connection_close = false;
    let mut connection_keep_alive = false;
    let mut expect_continue = false;
    for line in lines {
        if line.is_empty() {
            continue;
        }
        let Some((name, value)) = line.split_once(':') else {
            return Err(SvHeadReject::Reject {
                status: 400,
                detail: format!("请求头 `{line}` 缺少冒号分隔"),
            });
        };
        if !sv_is_token(name) {
            return Err(SvHeadReject::Reject {
                status: 400,
                detail: format!("请求头名称 `{name}` 含非法字符或冒号前有空白"),
            });
        }
        let value = value.trim_matches(|c| c == ' ' || c == '\t');
        if value
            .bytes()
            .any(|b| b == 0 || (b < 0x20 && b != b'\t') || b == 0x7f)
        {
            return Err(SvHeadReject::Reject {
                status: 400,
                detail: format!("请求头 `{name}` 的值含控制字符"),
            });
        }
        if name.eq_ignore_ascii_case("content-length") {
            if value.is_empty() || !value.bytes().all(|b| b.is_ascii_digit()) {
                return Err(SvHeadReject::Reject {
                    status: 400,
                    detail: format!("Content-Length `{value}` 不是非负十进制整数"),
                });
            }
            let parsed = match value.parse::<u64>() {
                Ok(parsed) => parsed,
                Err(_) => {
                    return Err(SvHeadReject::Reject {
                        status: 400,
                        detail: format!("Content-Length `{value}` 超出可解析范围"),
                    });
                }
            };
            if let Some(previous) = content_length {
                if previous as u64 != parsed {
                    return Err(SvHeadReject::Reject {
                        status: 400,
                        detail: format!("重复的 Content-Length 值不一致（{previous} 与 {parsed}）"),
                    });
                }
            } else {
                if parsed > SV_HTTP_HARD_MAX_BODY as u64 {
                    return Err(SvHeadReject::Reject {
                        status: 413,
                        detail: format!(
                            "请求体 {parsed} 字节超过服务器最大限制 {SV_HTTP_HARD_MAX_BODY}"
                        ),
                    });
                }
                content_length = Some(parsed as usize);
            }
        } else if name.eq_ignore_ascii_case("transfer-encoding") {
            saw_transfer_encoding = true;
        } else if name.eq_ignore_ascii_case("connection") {
            for token in value.split(',') {
                let token = token.trim();
                if token.eq_ignore_ascii_case("close") {
                    connection_close = true;
                } else if token.eq_ignore_ascii_case("keep-alive") {
                    connection_keep_alive = true;
                }
            }
        } else if name.eq_ignore_ascii_case("expect") && value.eq_ignore_ascii_case("100-continue") {
            expect_continue = true;
        }
        headers.push((name.to_string(), value.to_string()));
    }
    if http11 && !headers.iter().any(|(name, _)| name.eq_ignore_ascii_case("host")) {
        return Err(SvHeadReject::Reject {
            status: 400,
            detail: "HTTP/1.1 请求缺少必需的 Host 请求头".into(),
        });
    }
    if !supported_method {
        return Err(SvHeadReject::Reject {
            status: 501,
            detail: format!("服务器未实现请求方法 `{method}`"),
        });
    }
    if saw_transfer_encoding {
        return Err(SvHeadReject::Reject {
            status: 501,
            detail: "v0.3 的 sylva.http 不支持 Transfer-Encoding（包括分块传输）".into(),
        });
    }
    let body_len = content_length.unwrap_or(0);
    if body_len > cfg.max_body {
        return Err(SvHeadReject::Reject {
            status: 413,
            detail: format!(
                "请求体 {body_len} 字节超过服务器上限 {} 字节",
                cfg.max_body
            ),
        });
    }
    let keep_alive = if http11 {
        !connection_close
    } else {
        connection_keep_alive && !connection_close && cfg.keepalive
    };

    // ---- body ----
    if body_len > 0 && expect_continue {
        let _ = sv_send_all(io, b"HTTP/1.1 100 Continue\r\n\r\n", SV_HTTP_WRITE_TIMEOUT_MS);
    }
    let body_deadline = sv_now_ms().saturating_add(cfg.timeout_ms);
    while buf.len() < body_len {
        let have = buf.len();
        match sv_read_more(io, &mut buf, body_deadline) {
            Ok(()) => {}
            Err("读取超时") => {
                return Err(SvHeadReject::Reject {
                    status: 408,
                    detail: format!(
                        "在 {} ms 内未接收完整请求体（需要 {body_len} 字节，已收到 {have}）",
                        cfg.timeout_ms
                    ),
                });
            }
            Err("连接已关闭") => {
                return Err(SvHeadReject::Reject {
                    status: 400,
                    detail: format!(
                        "客户端在发送完整请求体之前关闭了连接（需要 {body_len} 字节，已收到 {have}）"
                    ),
                });
            }
            Err(_) => {
                return Err(SvHeadReject::Reject {
                    status: 400,
                    detail: "读取请求体时套接字出错".into(),
                });
            }
        }
    }
    let body: Vec<u8> = buf[..body_len].to_vec();
    buf.drain(..body_len);
    *pending = buf;
    Ok(SvReqHead {
        method: method.to_string(),
        target: target.to_string(),
        path,
        query: query.to_string(),
        version: version.to_string(),
        headers,
        body,
        keep_alive: keep_alive && cfg.keepalive,
    })
}

// ---------------------------------------------------------------------------
// Response serialization and transport helpers
// ---------------------------------------------------------------------------

fn sv_send_all(io: &mut dyn SvIo, data: &[u8], timeout_ms: u64) -> Result<(), String> {
    let deadline = sv_now_ms().saturating_add(timeout_ms);
    let mut offset = 0usize;
    while offset < data.len() {
        match io.write(&data[offset..]) {
            SvIoSend::Sent(0) => return Err("连接已关闭，无法继续发送".into()),
            SvIoSend::Sent(count) => offset += count,
            SvIoSend::WouldBlock => {
                if sv_now_ms() >= deadline {
                    return Err(format!(
                        "在 {timeout_ms} ms 内未能发送完 {} 字节",
                        data.len() - offset
                    ));
                }
                sv_task_pause();
            }
            SvIoSend::Error(message) => return Err(message),
        }
    }
    Ok(())
}

/// Serializes a response. Returns `(head, body_bytes)` where `body_bytes` is
/// empty for HEAD requests and bodyless statuses.
fn sv_serialize_response(
    response: &SvResponse,
    close: bool,
    head_only: bool,
) -> Result<(Vec<u8>, Vec<u8>), String> {
    let status = response.status;
    if !(100..=999).contains(&status) {
        return Err(format!("响应状态码 {status} 超出 100..999"));
    }
    let status = status as u16;
    for (name, value) in &response.headers {
        sv_validate_header(name, value)?;
    }
    let bodyless_status = status == 204 || status == 304 || (100..200).contains(&status);
    let mut head = String::new();
    head.push_str(&format!(
        "HTTP/1.1 {status} {}\r\n",
        sv_reason_phrase(status)
    ));
    let mut has_content_type = false;
    for (name, value) in &response.headers {
        if name.eq_ignore_ascii_case("content-length")
            || name.eq_ignore_ascii_case("connection")
            || name.eq_ignore_ascii_case("transfer-encoding")
        {
            // Framing headers are owned by the runtime.
            continue;
        }
        if name.eq_ignore_ascii_case("content-type") {
            has_content_type = true;
        }
        head.push_str(&format!("{name}: {value}\r\n"));
    }
    if !bodyless_status && !response.body.is_empty() && !has_content_type {
        head.push_str("Content-Type: text/plain; charset=utf-8\r\n");
    }
    if !bodyless_status {
        head.push_str(&format!("Content-Length: {}\r\n", response.body.len()));
    }
    head.push_str(if close {
        "Connection: close\r\n"
    } else {
        "Connection: keep-alive\r\n"
    });
    head.push_str("\r\n");
    if (100..200).contains(&status) {
        // An interim 1xx status is not a final response: the server never sends
        // a handler's 1xx as the result of a request, while `Expect:
        // 100-continue` interim responses are emitted by the parser itself.
        return Err(format!(
            "处理器不能返回 1xx 临时状态码 {status}；请返回 200..999 的最终状态码（100 Continue 由运行时自动处理）"
        ));
    }
    let body = if bodyless_status || head_only {
        Vec::new()
    } else {
        response.body.clone()
    };
    Ok((head.into_bytes(), body))
}

/// Sends a framework-generated error response (always `Connection: close`).
/// A response to a `HEAD` request never carries a message body (RFC 9110
/// §9.3.2), including framework-generated error pages; the `Content-Length`
/// still announces the size the equivalent `GET` error page would have.
fn sv_send_error_response(io: &mut dyn SvIo, status: u16, allow: Option<&str>, head_only: bool) {
    let reason = sv_reason_phrase(status);
    let body = format!("{status} {reason}\n");
    let mut head = format!("HTTP/1.1 {status} {reason}\r\n");
    head.push_str("Content-Type: text/plain; charset=utf-8\r\n");
    if let Some(allow) = allow {
        head.push_str(&format!("Allow: {allow}\r\n"));
    }
    head.push_str(&format!("Content-Length: {}\r\n", body.len()));
    head.push_str("Connection: close\r\n\r\n");
    let mut payload = head.into_bytes();
    if !head_only {
        payload.extend_from_slice(body.as_bytes());
    }
    let _ = sv_send_all(io, &payload, SV_HTTP_WRITE_TIMEOUT_MS);
}

// ---------------------------------------------------------------------------
// Connection loop
// ---------------------------------------------------------------------------

fn sv_http_connection_loop(io: &mut dyn SvIo, peer: &str) {
    let mut pending: Vec<u8> = Vec::new();
    let mut first_request = true;
    loop {
        let cfg = sv_http_config();
        // A HEAD request must get no message body even when parsing fails or a
        // handler returns an unserializable response. `sv_read_request` reports
        // the method it saw through `head_only` on both success and failure.
        let mut head_only = pending.starts_with(b"HEAD ");
        let head = match sv_read_request(io, &mut pending, &cfg, &mut head_only) {
            Ok(head) => head,
            Err(SvHeadReject::Closed) => {
                if first_request {
                    // The peer connected and closed without sending any bytes.
                    sv_http_log(&format!("来自 {peer} 的连接在发送请求前已关闭"));
                }
                break;
            }
            Err(SvHeadReject::Reject { status, detail }) => {
                sv_http_log(&format!(
                    "来自 {peer} 的请求被拒绝：{status} {}（{detail}）",
                    sv_reason_phrase(status)
                ));
                sv_send_error_response(io, status, None, head_only);
                break;
            }
        };
        head_only = head.method == "HEAD";
        let (handler, allowed) = sv_lookup_route(&head.method, &head.path);
        let mut close_after = !head.keep_alive;
        let mut response = if let Some(handler) = handler {
            let request = SvRequest {
                method: head.method.clone(),
                path: head.path.clone(),
                query: head.query.clone(),
                version: head.version.clone(),
                target: head.target.clone(),
                peer: peer.to_string(),
                headers: head.headers.clone(),
                body: head.body.clone(),
            };
            let task = sv_task_spawn(move || handler(request));
            match sv_task_wait(&task) {
                Ok(response) => response,
                Err(message) => {
                    sv_http_log(&format!(
                        "路由 {} {} 的处理器执行失败（返回 500，故障任务已隔离）：{message}",
                        head.method, head.path
                    ));
                    close_after = true;
                    SvResponse::sv_new(500, format!("500 {}\n", sv_reason_phrase(500)))
                }
            }
        } else if allowed.is_empty() {
            SvResponse::sv_new(404, format!("404 {}\n", sv_reason_phrase(404)))
        } else {
            let mut response = SvResponse::sv_new(405, format!("405 {}\n", sv_reason_phrase(405)));
            response.sv_set_header("Allow".into(), allowed.join(", "));
            response
        };
        if response.sv_header("connection").eq_ignore_ascii_case("close") {
            close_after = true;
        }
        if (500..600).contains(&response.status) {
            close_after = true;
        }
        match sv_serialize_response(&response, close_after, head_only) {
            Ok((mut head_bytes, body)) => {
                head_bytes.extend_from_slice(&body);
                if let Err(message) = sv_send_all(io, &head_bytes, SV_HTTP_WRITE_TIMEOUT_MS) {
                    sv_http_log(&format!("向 {peer} 发送响应 {} 失败：{message}", response.status));
                    break;
                }
            }
            Err(message) => {
                sv_http_log(&format!(
                    "来自 {peer} 的响应无效（已改为返回 500）：{message}"
                ));
                sv_send_error_response(io, 500, None, head_only);
                break;
            }
        }
        if close_after || !cfg.keepalive {
            break;
        }
        first_request = false;
    }
}

fn sv_http_serve_connection(socket: SvRawSocket, peer: String) {
    let mut io = SvSocketIo { socket };
    sv_http_connection_loop(&mut io, &peer);
    drop(io);
    let state = sv_http_state();
    state.active = state.active.saturating_sub(1);
}

// ---------------------------------------------------------------------------
// Public entry points used by generated code
// ---------------------------------------------------------------------------

/// Serves HTTP on the calling (scheduler) context. Cooperation: every
/// connection becomes a task, and each accept-loop pass runs one scheduling
/// round so requests make progress while polling for new connections.
pub(crate) fn sv_server_listen(_server: &SvServer, address: &str) -> Result<(), String> {
    #[cfg(windows)]
    {
        let state = sv_http_state();
        if !state.wsa_ready {
            sv_platform::wsa_startup()?;
            state.wsa_ready = true;
        }
    }
    sv_http_state().shutdown = false;
    #[cfg(not(windows))]
    {
        // Linux: blocking accept on a helper thread feeding the cooperative
        // scheduler (see `sv_server_listen_linux`).
        let (listener, bound) = sv_platform::sv_listen(address, 128)?;
        return sv_server_listen_linux(listener, bound);
    }
    #[cfg(windows)]
    {
        let (mut listener, bound) = sv_platform::sv_listen(address, 128)?;
        super::sv_println(&format!("Sylva HTTP server listening on http://{bound}"));
        loop {
            if sv_http_state().shutdown {
                break;
            }
            if sv_http_state().active >= SV_HTTP_MAX_CONNECTIONS {
                super::sv_task_rt::sv_task_pause();
                super::sv_task_rt::sv_task_run_round();
                continue;
            }
            match sv_platform::sv_accept(&mut listener) {
                Ok(Some((socket, peer))) => {
                    sv_http_state().active += 1;
                    let peer_for_task = peer.clone();
                    let _detached = sv_task_spawn(move || {
                        sv_http_serve_connection(socket, peer_for_task);
                    });
                    // Let the freshly spawned connection task run promptly.
                    let _ = super::sv_task_rt::sv_task_run_round();
                }
                Ok(None) => {
                    let processed = super::sv_task_rt::sv_task_run_round();
                    if processed == 0 && sv_http_state().active == 0 {
                        // Idle: sleep briefly so the busy accept loop does not burn CPU.
                        super::sv_task_rt::sv_sleep_ms(1);
                    }
                }
                Err(message) => {
                    if sv_http_state().shutdown {
                        break;
                    }
                    sv_http_log(&format!("监听 {bound} 时 {message}"));
                    drop(listener);
                    return Err(format!("监听 {bound} 失败：{message}"));
                }
            }
        }
        drop(listener);
        // Graceful shutdown: finish every in-flight connection task before returning.
        super::sv_task_rt::sv_task_drain();
        super::sv_println(&format!("Sylva HTTP server stopped ({bound})"));
        Ok(())
    }
}

/// Linux serving loop: `accept` runs blocking on a dedicated helper thread
/// (POSIX has no portable non-blocking accept for `std::net::TcpListener`) and
/// hands connected sockets to the cooperative scheduler through a channel. The
/// scheduler context keeps running ready connection tasks, and every idle pass
/// checks the shutdown flag with a short timeout so `server.shutdown()` ends
/// the loop promptly.
#[cfg(not(windows))]
fn sv_server_listen_linux(listener: SvRawListener, bound: String) -> Result<(), String> {
    use std::sync::mpsc;
    use std::time::Duration;

    super::sv_println(&format!("Sylva HTTP server listening on http://{bound}"));
    enum SvAccepted {
        Connection(SvRawSocket, String),
        Failed(String),
    }
    let (sender, receiver) = mpsc::channel::<SvAccepted>();
    let accepting = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(true));
    let accepting_thread = accepting.clone();
    std::thread::spawn(move || {
        // `listener` moves into the thread; closing it happens when the thread
        // observes `accepting == false` after its next accept returns.
        let mut listener = listener;
        while accepting_thread.load(std::sync::atomic::Ordering::SeqCst) {
            match sv_platform::sv_accept(&mut listener) {
                Ok(Some((socket, peer))) => {
                    if sender.send(SvAccepted::Connection(socket, peer)).is_err() {
                        break;
                    }
                }
                Ok(None) => std::thread::sleep(Duration::from_millis(2)),
                Err(message) => {
                    let _ = sender.send(SvAccepted::Failed(message));
                    break;
                }
            }
        }
    });
    loop {
        if sv_http_state().shutdown {
            break;
        }
        if sv_http_state().active < SV_HTTP_MAX_CONNECTIONS {
            match receiver.recv_timeout(Duration::from_millis(1)) {
                Ok(SvAccepted::Connection(socket, peer)) => {
                    sv_http_state().active += 1;
                    let _detached = sv_task_spawn(move || {
                        sv_http_serve_connection(socket, peer);
                    });
                }
                Ok(SvAccepted::Failed(message)) => {
                    if sv_http_state().shutdown {
                        break;
                    }
                    sv_http_log(&format!("监听 {bound} 时 {message}"));
                    accepting.store(false, std::sync::atomic::Ordering::SeqCst);
                    return Err(format!("监听 {bound} 失败：{message}"));
                }
                Err(mpsc::RecvTimeoutError::Timeout) => {}
                Err(mpsc::RecvTimeoutError::Disconnected) => {
                    if !sv_http_state().shutdown {
                        sv_http_log(&format!("监听 {bound} 的接受线程意外退出"));
                    }
                    break;
                }
            }
        } else {
            super::sv_task_rt::sv_task_pause();
        }
        let _ = super::sv_task_rt::sv_task_run_round();
    }
    // Graceful shutdown: stop accepting, then finish in-flight connection tasks.
    accepting.store(false, std::sync::atomic::Ordering::SeqCst);
    while let Ok(SvAccepted::Connection(socket, peer)) = receiver.try_recv() {
        sv_http_state().active += 1;
        let _detached = sv_task_spawn(move || {
            sv_http_serve_connection(socket, peer);
        });
    }
    super::sv_task_rt::sv_task_drain();
    super::sv_println(&format!("Sylva HTTP server stopped ({bound})"));
    Ok(())
}


/// Runs one request/response exchange entirely in memory and returns the raw
/// HTTP response bytes as text. Intended for deterministic tests and examples.
pub(crate) fn sv_server_debug_exchange(_server: &SvServer, request_text: &str) -> String {
    let buffer = Rc::new(RefCell::new(SvMemBuffer {
        input: request_text.as_bytes().to_vec(),
        pos: 0,
        output: Vec::new(),
        limit: 16 * 1024 * 1024,
    }));
    let task_buffer = buffer.clone();
    let task = sv_task_spawn(move || {
        let mut io = SvMemIo {
            buffer: task_buffer,
        };
        sv_http_connection_loop(&mut io, "memory");
    });
    if let Err(message) = sv_task_wait(&task) {
        sv_http_log(&format!("debug_exchange task failed: {message}"));
    }
    let output = buffer.borrow().output.clone();
    String::from_utf8_lossy(&output).into_owned()
}
"####;
