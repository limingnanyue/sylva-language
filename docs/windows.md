# Windows 使用与开发说明

Windows x64 是 Sylva 的一等支持平台。**当前最新正式稳定版 `v0.3.0`** 在 GitHub Release 提供解压即用的 `sylva-0.3.0-windows-x64.zip`，上一稳定版本为 `v0.2.1`、`v0.2.0` 与 `v0.1.1`。`0.3.0-test.1` 测试预发布保留为预发布记录。

## 终端用户：使用正式版发布包

1. 下载并校验 `sylva-0.3.0-windows-x64.zip` 及其 `.sha256` 文件。
2. 解压到任意包含普通字符或 Unicode/空格路径的目录。
3. 在该目录打开 PowerShell 或命令提示符：

```powershell
.\sylva.exe --version
.\sylva.exe check .\examples\tensor_demo.syl
.\sylva.exe run .\examples\tensor_demo.syl
.\sylva.exe check .\examples\language_tour.syl
.\sylva.exe run .\examples\language_tour.syl
.\sylva.exe run .\examples\tasks_demo.syl
```

不需要单独安装 Rust、Cargo、Visual Studio 或 Windows SDK（`v0.3` 的 HTTP 服务器直接链接系统自带的 `ws2_32.dll`，协程使用 `kernel32.dll` 的 fiber，无需额外 DLL）。发布包根目录包含编译器 `sylva.exe`，`tools/bin/` 与 `tools/lib/` 包含生成原生标量、CPU Tensor、协程与 `sylva.http` 程序所需的固定版本 Rust 工具链子集：

- `rustc.exe`、`rustc_driver-*.dll`：将编译器生成的临时 Rust 源码静态编译为原生程序。
- `rust-lld.exe`：PE/COFF 链接器，不依赖 MSVC `link.exe`。
- `libcore`、`liballoc`、`libcompiler_builtins` 的 `.rlib` / `.rmeta`：Windows `no_std + alloc` 标量、字符串与 `SvTensor` CPU 运行时所需库。
- `licenses/`：Rust/LLVM 与相关库的许可证原文及版本说明。

默认后端生成的程序只链接 Windows 系统自带的 `kernel32.dll`（含 `sylva.http` 时另链接系统 `ws2_32.dll`），并输出同名的 `.exe` 与 `.pdb`。编译器会为生成的程序设置 UTF-8 控制台代码页，支持中文源码、Unicode 标识符、中文输出与 Tensor 打印。`v0.3.0` 正式版修复了测试预发布中发现的协程调度、`spawn` 按值捕获、`Response` 值语义、`print`/f-string 求值顺序与 HTTP `HEAD`/keep-alive/`1xx` 等缺陷，详见更新日志 `[0.3.0]`。

校验压缩包：

```powershell
Get-FileHash .\sylva-0.3.0-windows-x64.zip -Algorithm SHA256
Get-Content .\sylva-0.3.0-windows-x64.zip.sha256
```

## 从源码构建编译器

需要 Rust stable 工具链、Cargo 与 Windows x64 MSVC 目标：

```powershell
scripts\build.ps1
# 或
cargo build --release
```

Windows 下 `.cargo/config.toml` 默认使用 `+crt-static` 静态链接 C 运行库。源码构建的 `target\release\sylva.exe` 在编译 Sylva 程序时会查找：

1. `SYLVA_RUSTC` 指定的 `rustc`；
2. 与 `sylva.exe` 同级的 `tools\bin\rustc.exe`（发布包布局）；
3. `RUSTC` 环境变量；
4. `PATH` 中的 `rustc.exe`。

同时查找 `rust-lld.exe`：`SYLVA_RUST_LLD`、`rustc.exe` 同目录、或 `rustc --print sysroot` 下 `lib\rustlib\<host>\bin\rust-lld.exe`。常规 rustup 工具链自带兼容的 `rust-lld.exe`。

发布前运行：

```powershell
cargo fmt --check
cargo clippy --all-targets -- -D warnings
cargo test
pwsh -NoProfile -File .\scripts\package-windows.ps1
```

## v0.3 协程与 HTTP 服务（Windows）

```powershell
.\sylva.exe check .\examples\http_hello.syl
.\sylva.exe build .\examples\http_hello.syl -o .\http_hello.exe
.\http_hello.exe
```

启动后 ``http_hello.exe`` 打印 ``Sylva HTTP server listening on http://127.0.0.1:8080`` 并保持运行；在另一终端执行 ``curl.exe -i http://127.0.0.1:8080/health`` 可看到 ``X-Sylva-Health: ok``。示例不自动退出，验证完毕后用 ``Ctrl+C`` 或结束进程即可。``http_routes.syl`` 提供 ``POST /shutdown`` 路由用于触发 ``server.shutdown()`` 优雅停止。``tasks_demo.syl`` 不需要端口，直接 ``sylva run`` 即可观察协程调度。

- 协程调度器运行在单线程主上下文内，每个任务是一个 Windows fiber（1 MiB 栈）；``await``/``sleep_ms``/``yield_now`` 是协作让出点。``sleep_ms`` 空闲时在调度上下文使用 ``Sleep`` 短暂等待，不忙等占满 CPU。
- HTTP 服务端使用 Winsock 非阻塞套接字：监听套接字以 ``FIONBIO`` 设为非阻塞，每轮 ``WSAPoll`` 或非阻塞 ``accept`` 推进就绪连接；每个连接是独立的协作任务，处理器在子任务中运行。读写有 15 秒单次发送预算，请求读取预算由 ``server.timeout_ms`` 控制。
- 处理器 ``raise(...)`` 或失败 ``await`` 时，客户端收到 ``500 Internal Server Error``（连接关闭），标准错误输出 ``Sylva http runtime error: 路由 ... 的处理器执行失败（返回 500，故障任务已隔离）：...``，服务器继续运行。畸形/超限请求输出 ``Sylva http runtime error: 来自 <peer> 的请求被拒绝：...`` 诊断并返回对应状态。
- 绑定失败（如端口被占用）时进程打印 ``Sylva http runtime error: 无法监听 <地址>：地址已被占用（端口被其他程序监听）(10048)；请确认端口未被占用且地址属于本机`` 并以状态码 1 退出。
## 可选 C11 后端与 Tensor 限制

`--emit-c` 只导出 C 源码，不需要 C 编译器。`--cc <compiler>`（或 `SYLVA_CC` / `CC`）可改用本机 C 编译器：

```powershell
.\sylva.exe build .\examples\hello.syl --emit-c -o .\hello.c
# 在已加载 MSVC 开发环境的终端中：
.\sylva.exe build .\examples\hello.syl --cc cl -o .\hello-c.exe
```

支持 `cl.exe`、`clang-cl.exe` 及类 Unix `clang`/`gcc` 参数形式。C 后端是标量程序的辅助能力，默认 Rust CPU 后端才是 Tensor 的主路径：

Tensor/随机“Tensor/随机 CPU 运行时在 v0.2 仅支持默认 Rust 后端”的明确诊断。
- C 后端尚未进行不同编译器版本之间的完整语义一致性认证，并沿用 C 编译器对函数实参/二元操作数的求值顺序。涉及同一变量副作用且依赖顺序的程序请使用默认 Rust 后端。

## 已知平台边界

- v0.3 面向现代 64 位 Windows（开发环境为 Windows x64）；不承诺 Windows 7/8 等已停止支持的旧系统。`sylva.http` 仅支持 IPv4 地址（`127.0.0.1`/`localhost`/`0.0.0.0` 等），不支持 IPv6。
- 不提供 ARM64 Windows、32 位 x86、macOS 或 Wasm 产物。
- Tensor 仅提供 CPU `f32`/`f64` 实现，不含 GPU/NPU、自动微分或 MLIR/LLVM 后端。
- 暂不支持窗口程序子系统（GUI）；生成程序为控制台程序。
- 反病毒软件可能对刚生成但尚未签名的 `.exe` 进行扫描；本项目未对发布包做代码签名。
