# Sylva

**Read and write like Python, control like Rust, run like C++.**

Sylva 是一门 Windows 优先的静态编译语言。**当前最新正式稳定版是 `v0.3.0`**（2026-12-21 发布）：在 `v0.2.1` 的标量语言、引用/NLL 借用检查、独立 Windows 工具链与完整 CPU Tensor（`f32`/`f64`、静态/符号/动态形状、广播、`@` 含一维点积、`.T`、归约、激活/数学、`randn`/`set_seed`、`to_f32`/`to_f64`）之上，新增单线程协作式协程（`spawn`/`await`/`raise`/`sleep_ms`/`yield_now`）、顶层模块导入与编译器内置 `sylva.http` HTTP/1.1 服务器（静态路由、请求/响应访问器、默认 keep-alive、请求行/头/体上限与超时、404/405/500/400/408/413/414/431/501/505 状态、处理器故障隔离与优雅停止）。`v0.2.1` 与 `v0.2.0`、`v0.1.1` 作为历史稳定版继续保留。

## v0.3 正式稳定版范围（`0.3.0`）

- **顶层模块导入**：`import sylva.http`、`import sylva.http as http`、`from sylva.http import Request, Response, Server, server`（含 `as` 别名）。`v0.3` 仅提供编译器内置的 `sylva.http`，未实现磁盘模块或通用包管理；未知模块、未知导出、重复导入与别名冲突在编译期诊断，既有不带 `import` 的程序完全兼容。
- **轻量协程**：`spawn(expr)` 返回 `Task[T]` 句柄，`await(task)` 等待并取回结果，`raise(message)` 使当前任务失败，`sleep_ms(ms)` 协作等待，`yield_now()` 让出到队尾。Windows 生成程序保持 `no_std + alloc`，以 `kernel32` fiber 实现上下文切换；Linux 使用 `ucontext`。调度器单线程、FIFO、每轮公平；失败沿 `await` 链传播，顶层未等待的失败也会在退出清理时报告并以状态码 1 结束。
- **任务边界借用检查**：`spawn(&x)`、`spawn(&mut x)`、`spawn(*r)`、`spawn(r)`、`spawn(inc(&mut x))` 及表达式内对已捕获引用变量的读取均在编译期报“任务边界只能按值捕获”；`Task[T]` 不允许引用结果类型。
- **`sylva.http` 服务器**：`server.route("GET", "/", index)` 注册静态路由（处理器签名必须为 `(Request) -> Response`，未知方法/非法路径/重复路由编译期拒绝字面量错误）；`server.listen("127.0.0.1:8080")` 启动阻塞事件循环；`server.shutdown()` 优雅停止、`server.reset()` 清空配置、`server.debug_exchange(raw)` 内存交换、`server.routes`/`max_body`/`timeout_ms`/`keepalive`/`shutdown` 属性。
- **请求与响应**：`req.method`、`path`、`query`、`version`、`target`、`peer`、`body`、`body_hex`、`body_len`、`header(name)`；`Response(status=200, body="text")`、`Response(status=200, body_hex="00ff")`，`status`/`body`/`body_hex`/`body_len`/`header(name)` 访问与 `set_header`/`with_header` 修改。框架错误页为 `text/plain; charset=utf-8` 并带 `Content-Length`/`Connection`。
- **HTTP/1.1 有界解析**：`Content-Length` 请求体与 `Expect: 100-continue`；`Connection: keep-alive` 默认持久连接与 `close`；`HEAD` 自动映射到 `GET` 路由且无响应体；`404`、`405`（带 `Allow`）、`500`（处理器失败隔离且服务器继续运行）、`400`、`408`、`413`、`414`、`431`、`501`（未知方法与 `Transfer-Encoding`）、`505`。请求行 ≤ 4096 字节、单头行 ≤ 8192 字节、头数量 ≤ 100、头块 ≤ 32 KiB、请求体默认 65536 字节（`server.max_body` 可调，硬上限 16 MiB）。端口占用、畸形请求、提前断开与超时均给出明确诊断而不崩溃。
- **并发与协作**：每个连接是独立协作任务，处理器内 `sleep_ms`/`await` 不阻塞其他连接；`server.shutdown()` 在处理器内调用时当前响应仍完整送达，随后排空在途任务、输出停止消息并正常退出。Windows 服务端以非阻塞 Winsock + `WSAPoll` 轮询，Linux 以 `accept` 辅助线程把连接交给单线程协作调度器。
- **示例与测试**：新增 `examples/http_hello.syl`、`examples/http_routes.syl`、`examples/tasks_demo.syl`；新增 `tests/http_tasks_cli.rs` 28 项集成测试（导入/类型/保留名诊断、路由校验、任务结果与失败传播、引用逃逸、`debug_exchange` 各类请求与错误、处理器 500 隔离、真实回环端到端、并发连接、408 超时/413 限制/提前断开、端口占用与 C 后端诊断）。连同既有 40 项，自动化测试总数为 68 项。
- **正式版前修复**：测试预发布 `0.3.0-test.1` 经独立审计后修复了多项缺陷并加入回归测试——任务内 `server.listen(...)` 返回后丢失当前任务身份；`spawn` 对 `String`/`Tensor`/`Task`/`Response` 变量按移动捕获导致调用方变量不可再用（rustc E0382）；`Response.with_header` 消费原值违背值语义；`print`/f-string 中 `await` 与副作用被 `format!` 惰性重排；`HEAD` 的框架错误页带消息体；keep-alive 请求经 `server.debug_exchange` 会等满 `server.timeout_ms`；`1xx` 处理器状态未被拒绝；原因短语覆盖不全；重复别名/别名冲突、句柄打印与 `&server` 借用诊断不完善；void 函数不能 `return await(void_task)`；CLI 未知命令先报文件读取错误。详见[更新日志](CHANGELOG.md) `[0.3.0]`。
- **验证与限制**：自动化测试共 **79 项**（6 单元/代码生成、16 编译器/CLI、39 HTTP/协程 CLI、18 Tensor CLI）；GitHub Actions `windows-latest` 与 `ubuntu-latest` 上的 fmt、clippy `-D warnings`、`cargo test --all-targets`（Linux 实机运行全部测试，含真实回环 HTTP/并发/超时/优雅关闭）与 release 构建全部通过；Windows 独立包在纯系统 `PATH` 下完成便携验证。`v0.3.0` 不实现 TLS/HTTPS、HTTP/2、WebSocket、分块传输编码、路径参数模板、JSON 标准库、中间件、静态文件托管、IPv6、除 `sylva.http` 外的模块导入或包管理；响应头每个名称只保留一个值（不支持多个 `Set-Cookie`）；处理器的 `1xx` 返回按无效响应变为 `500`；任务结果为一次性值，协作式为单线程无抢占。C 后端（`--emit-c`/`--cc`）对协程、`sylva.http`、Tensor 与 `set_seed` 返回“仅支持默认 Rust 后端”的明确诊断。
## v0.2.1 正式稳定版范围

- `@` 支持一维向量点积 `(K) @ (K) -> f32/f64`，覆盖 `f32` / `f64`、符号维度和已知秩动态维度；空向量返回 `0`，内维不匹配在编译期或运行期给出明确诊断。
- 新增 `randn(d1, d2, ...)` CPU 标准正态初始化与 `set_seed(seed)` 可复现随机序列；未设置种子时每进程由系统熵初始化 xorshift64* PRNG，正态变换使用 Marsaglia polar，不引入额外 crate 或 DLL。
- 新增显式 `to_f32(x)` / `to_f64(x)`，同时支持标量与 Tensor；混用 dtype 时可通过转换参与算术、`@` 和函数调用。
- 新增 Tensor 数学/激活内建 `abs`、`sqrt`、`exp`、`log`、`sigmoid`、`tanh`，与 `relu/silu/softmax` 一起构成完整的 CPU 基础算子集。
- 修复 Tensor dtype 上下文传播：`reshape(full(...))`、带 `f64` 标注的二元表达式、`@` 两侧的转换/字面量推断及 `full` 中的一元 `+/-` 填充值均能正确选择或保留 dtype。
- 新增 `examples/tensor_math.syl`；自动化测试总数增至 40 项（6 项单元/代码生成、16 项编译器/CLI、18 项 Tensor CLI）。

## v0.2.0 更新亮点

- 原生 Tensor 类型：`Tensor[f32, (2, 3)]`、`Tensor[f64, (M, N)]` 与完全动态形状 `Tensor[f32, *]`。
- 嵌套数值列表张量字面量；`zeros`、`ones`、`full`、`reshape` 创建/变形内建。
- 逐元素 `+ - * /`、一元 `-`、复合赋值 `+= -= *= /=`，支持 NumPy 风格广播及 Tensor-标量运算。
- `@` 矩阵乘（二维矩阵及一维向量/二维矩阵组合）、`.T` 二维转置。
- `sum`、`mean`、`relu`、`silu`、`softmax`（最后一维，减最大值稳定实现）。
- 静态/动态形状分析：静态维度在 `check` 阶段报错，动态形状在运行时输出 `Sylva tensor runtime error` 并以状态码 1 退出。
- 默认 Rust 后端 CPU 运行时：row-major 连续 `Vec<f32>` / `Vec<f64>`；Tensor 数据缓冲与形状元数据通过不可变 `Rc` 共享，赋值、传参、返回与 `reshape` 仅增加引用计数，写入运算生成新缓冲以保持值语义。
- 常见“矩阵 + 行偏置 / 向量”连续循环广播使用无坐标推进快路径；大矩阵转置采用分块访问，矩阵乘按 8 行输出块复用右侧矩阵行，`relu` 按 IEEE 语义保留 `NaN`。
- Windows 发布包在 PowerShell 7 下使用 `SmallestSize` 压缩，较测试预发布基线缩小约 5 MB；编译失败时不会在用户目录遗留 `.rcgu.o` 等中间文件，也不会破坏已有 `.exe` / `.pdb`。
- `examples/tensor_demo.syl` 完整 MLP 前向 Demo；`bench/` 提供矩阵乘、值复制、函数传参/返回、广播与分块转置 5 组可复现 CPU 基线。
- 原有 v0.1 标量语言、区域借用检查、raw string、f-string、`.exe` + `.pdb` 与可选 C11 后端全部保留；C11 后端遇到 Tensor 时返回明确的不支持诊断。

`v0.3.0` 是当前最新正式稳定版；`v0.2.1`（v0.2 系列完整版）、`v0.2.0` 与 `v0.1.1` 作为历史稳定基线继续保留供已有项目使用。`v0.3.0-test.1` 测试预发布保留为预发布记录。v0.2 的稳定范围是 `f32` / `f64` CPU Tensor 与 v0.1 标量语言，不包含设备后端或自动微分。

## 下载与使用（Windows x64）

Windows x64 用户可下载当前最新正式稳定版 [v0.3.0 发布页](https://github.com/limingnanyue/sylva-language/releases/tag/v0.3.0)：

- `sylva-0.3.0-windows-x64.zip`：独立可用的编译器、CPU Tensor 运行时、协程调度与内置 `sylva.http` 服务器（Windows 只链接系统自带的 `kernel32.dll` 与 `ws2_32.dll`）及内置编译工具链。
- `sylva-0.3.0-windows-x64.zip.sha256`：压缩包 SHA-256。
- `sylva-0.3.0-source.zip` / `.tar.gz`：正式版源码归档与校验文件。

解压后无需安装 Rust、Cargo、Visual Studio 或 Windows SDK：

```powershell
.\sylva.exe --version
.\sylva.exe check .\examples\tensor_demo.syl
.\sylva.exe run .\examples\tensor_demo.syl
.\sylva.exe run .\examples\language_tour.syl
.\sylva.exe run .\examples\tasks_demo.syl
.\sylva.exe build .\examples\http_hello.syl -o .\http_hello.exe
```

历史稳定版本仍可查看 [v0.2.1 Release](https://github.com/limingnanyue/sylva-language/releases/tag/v0.2.1)、[v0.2.0 Release](https://github.com/limingnanyue/sylva-language/releases/tag/v0.2.0) 与 [v0.1.1 Release](https://github.com/limingnanyue/sylva-language/releases/tag/v0.1.1)。

## v0.3 快速上手：协程与 HTTP 服务

```sylva
from sylva.http import Request, Response, server

def index(req: Request) -> Response:
    return Response(status=200, body="Hello Sylva")

def health(req: Request) -> Response:
    let resp = Response(status=200, body="ok")
    return resp.with_header("X-Sylva-Health", "ok")

server.route("GET", "/", index)
server.route("GET", "/health", health)
server.listen("127.0.0.1:8080")
```

```powershell
.\sylva.exe check .\examples\http_hello.syl
.\sylva.exe build .\examples\http_hello.syl -o .\http_hello.exe
.\http_hello.exe          # 另一终端：curl -i http://127.0.0.1:8080/health
.\sylva.exe run .\examples\tasks_demo.syl
.\sylva.exe build .\examples\http_hello.syl -o .\http_hello.exe
```

协程任务用 `spawn(expr)` 创建、`await(task)` 取回结果；任务失败由 `raise("原因")` 触发并沿 `await` 传播。`server.debug_exchange("GET / HTTP/1.1\r\nHost: t\r\n\r\n")` 可不打开端口执行一次内存 HTTP 交换；`server.shutdown()` 可让 `server.listen(...)` 优雅返回。`Response(status=200, body_hex="00ff")` 返回二进制响应体，`req.body_hex`/`req.header(name)`/`req.query` 读取请求。完整 API、HTTP 状态与上限见[语言手册](docs/language.md)第 7–9 节与 [docs/stdlib.md](docs/stdlib.md)。

## Tensor 快速上手

```sylva
let x: Tensor[f32, (2, 3)] = [[1, 2, 3], [4, 5, 6]]
let w: Tensor[f32, (3, 2)] = [[1, 0], [0, 1], [1, 1]]
let bias: Tensor[f32, (2)] = [1, 2]

let hidden = relu(x @ w + bias)
print(hidden)
print(hidden.T)
print(sum(hidden), mean(hidden))

let probabilities = softmax([[0.0, 0.0], [0.0, 1.0]])
print(probabilities)
```

打印采用稳定的可读格式：

```text
tensor<f32, (2, 2)>
[[5, 7],
 [11, 13]]
```

一维向量点积直接返回与 Tensor dtype 一致的标量；`randn(3, 2)` 生成标准正态分布的 CPU Tensor；`set_seed` 可固定随机序列，`to_f32`/`to_f64` 可显式转换 dtype：

```sylva
let score: f32 = [1, 2, 3] @ [4, 5, 6]     # 32
set_seed(2026)
let weights: Tensor[f32, (3, 2)] = randn(3, 2)
let normalized = tanh(to_f64([-1.0, 0.0, 1.0]))
print(weights, normalized)
```

`randn` 默认在每次进程启动时从系统熵源初始化随机状态；调用 `set_seed` 后，随后的 `randn` 序列可复现。`abs/sqrt/exp/log/sigmoid/tanh` 与 `relu/silu/softmax` 共同提供 CPU 基础数学与激活算子。

完整 Tensor 语法、dtype 规则、广播/矩阵乘规则和动态形状错误行为见[语言手册](docs/language.md)，v0.2 范围与实现记录见 [docs/v0.2-plan.md](docs/v0.2-plan.md)。

## v0.1 基础能力（保留）

- 缩进语法、`#`/`/* ... */` 注释、UTF-8/BOM 与 Unicode 标识符。
- `i32`、`i64`、`u32`、`u64`、`f32`、`f64`、`bool`、`string`、`void`。
- 函数、递归、`if/elif/else`、`while`、带步长的 `range`、`break`、`continue`。
- `&T` / `&mut T`、解引用读写、函数引用参数、重借用与 NLL 风格借用检查。
- 转义字符串、raw string、f-string、十进制/十六进制/八进制/二进制整数。
- Windows 默认生成原生 `.exe` 与 `.pdb`；可选 C11 后端与 `--emit-c`（Tensor 仅支持默认 Rust 后端）。

## 从源码构建

需要 Rust stable 与 Cargo：

```powershell
./scripts/build.ps1
# 或
cargo build --release
```

本地质量门禁：

```powershell
cargo fmt --check
cargo clippy --all-targets -- -D warnings
cargo test
cargo build --release
```

Windows 发布包：

```powershell
pwsh -NoProfile -File .\scripts\package-windows.ps1
```

脚本会打包编译器与最小 Rust 工具链子集，并在清空 Rust/Cargo/MSVC 环境变量的纯系统 `PATH` 下解压验证标量示例、Tensor Demo、Tensor 数学、v0.3 协程示例以及 `http_hello.syl` 的真实回环 HTTP 请求（`GET /`、`GET /health`、`GET /missing`）。

## 平台支持

- **Windows x64**：主要支持与发布目标，生成 `.exe` 与 `.pdb`。
- **Linux x64**：源码构建与 CI 验证；不提供独立 Linux 二进制发布包。
- **macOS / Wasm**：v0.3 不支持。

详见 [docs/targets.md](docs/targets.md) 与 [docs/windows.md](docs/windows.md)。

## v0.2 已实现范围与边界

- Tensor 仅支持 `f32` 与 `f64`；整数/布尔 Tensor、稀疏张量、复杂切片与视图别名尚未实现。
- Tensor/随机运算仅支持默认 Rust CPU 后端；可选 C11 后端会返回明确诊断。
- `.T` 仅支持二维 Tensor；`@` 支持 1D×1D 点积、2D×2D、1D×2D、2D×1D，不支持高维批量矩阵乘。一维点积要求两侧静态秩为 1（维度本身可为符号或运行期动态）；完全未知秩 `Tensor[f32, *]` 的 `@` 仍按动态 Tensor 结果处理，运行期若实际为两个向量会明确拒绝标量点积。
- 尚未实现 GPU/NPU、`backward` 自动微分、算子融合、MLIR/LLVM 内建后端、设备参数、Wasm、GUI、HTTP、数据库、FFI、包管理与 LSP。
- 编译器仍由 Rust 引导实现；中长期目标为 Sylva 自举与 LLVM/MLIR 后端。

完整限制见[更新日志](CHANGELOG.md)与[语言手册](docs/language.md)。v0.3 的 HTTP 服务器不实现 TLS/HTTPS、HTTP/2、WebSocket、分块传输、路径参数模板、JSON 标准库、中间件或静态托管，仅支持 IPv4，响应头每个名称只保留一个值；协程为单线程协作式，不含抢占或多线程执行器，任务结果为一次性值。

## 项目结构

- `src/`：词法/解析、Tensor AST 与形状代数、类型/借用检查、Rust/C 代码生成、任务调度与 HTTP 运行时（`task_runtime.rs`、`http_runtime.rs`、`runtime_windows.rs`、`runtime_linux.rs`）。
- `examples/`：`hello.syl`、`language_tour.syl`、`tensor_demo.syl`、`tensor_math.syl`、`http_hello.syl`、`http_routes.syl`、`tasks_demo.syl`。
- `bench/`：CPU Tensor 性能基线。
- `tests/`：v0.1/v0.2/v0.3 CLI 与回环集成测试（`compiler_cli.rs`、`tensor_cli.rs`、`http_tasks_cli.rs`）。
- `docs/`：语言手册、v0.2/v0.3 计划、平台、标准库状态、自举与发布清单。
- `scripts/`：构建与 Windows 发布包脚本。

## 贡献、安全与许可证

请先阅读[贡献指南](CONTRIBUTING.md)、[行为准则](CODE_OF_CONDUCT.md)与[安全策略](SECURITY.md)。变更记录见[更新日志](CHANGELOG.md)，方向见[路线图](ROADMAP.md)。

Sylva 源码以 Apache License 2.0 发布，完整文本见 [`LICENSE`](LICENSE)。Windows 发布包含未修改的 Rust 工具链子集，其许可证与声明见 [`THIRD_PARTY_NOTICES.md`](THIRD_PARTY_NOTICES.md) 与包内 `licenses/`。

- 仓库主页：<https://github.com/limingnanyue/sylva-language>
- Releases：<https://github.com/limingnanyue/sylva-language/releases>
- Issues：<https://github.com/limingnanyue/sylva-language/issues>
