# 更新日志

本项目遵循语义化版本号。v0.1.0 是 Sylva 首个正式发布的语言原型版本，v0.1.1 为同日发布的问题修复版本；v0.2.0-test.1 至 test.4 为 Tensor CPU 正式版前测试预发布，v0.2.0 是首个 Tensor CPU 正式稳定版。**v0.2.1 是当前最新正式稳定版**（Tensor CPU 完整版，2026-12-21 发布，标签 `v0.2.1` 指向发布提交 `0a3eefb`）。`v0.3` 开发计划已冻结于 `docs/v0.3-plan.md`；当前 `beat/v0.3-dev` 分支以 **`0.3.0-test.1` 测试预发布**迭代协程调度、模块导入与内置 `sylva.http`，尚未合并到 `main` 或发布正式稳定版。（本文件在 v0.3 测试分支上同时保留 0.2.1 的发布记录：该记录已随 `main` 的 `v0.2.1` 正式版发布。）
本项目遵循语义化版本号。v0.1.0 是 Sylva 首个正式发布的语言原型版本，v0.1.1 为同日发布的问题修复版本；v0.2.0-test.1 至 test.4 为 Tensor CPU 正式版前测试预发布，v0.2.0 是首个 Tensor CPU 正式稳定版，v0.2.1 是 v0.2 系列完整稳定版。**v0.3.0 是当前最新正式稳定版**（2026-12-21 发布）：在 v0.2.1 的标量语言、借用检查、CPU Tensor 与独立 Windows 工具链之上，新增单线程协作式协程、顶层模块导入与编译器内置 `sylva.http` HTTP/1.1 服务器。`0.3.0-test.1` 是正式版前的测试预发布；正式版前完成了独立缺陷审计并修复下列问题。

## [0.3.0] - 2026-12-21（正式稳定版）

### 正式版范围

- 在 v0.2.1 的全部标量、借用检查、CPU Tensor（`f32`/`f64`、静态/符号/动态形状、广播、`@` 含一维点积、`.T`、归约、激活/数学、`randn`/`set_seed`、`to_f32`/`to_f64`）与独立 Windows 工具链之上，新增：顶层模块导入（`import sylva.http [as alias]`、`from sylva.http import Request, Response, Server, server [as alias]`，支持类型别名）、单线程协作式协程（`spawn`/`await`/`raise`/`sleep_ms`/`yield_now`，`Task[T]` 句柄与结果值语义、失败传播、引用逃逸编译期拒绝）、编译器内置 `sylva.http` HTTP/1.1 服务器（静态路由、`GET/POST/PUT/DELETE/PATCH/HEAD/OPTIONS`、`Request`/`Response` 访问器、`server` 配置与优雅停止、`debug_exchange` 内存交换、默认 keep-alive、`Content-Length` 请求体、`Expect: 100-continue`、请求行/头/体上限、408 超时、404/405/500/400/413/414/431/501/505 状态、处理器故障任务隔离与并发连接）。详细范围与测试预发布期间的全部交付见下一节 `0.3.0-test.1` 记录。
- 运行平台：Windows x64（`no_std + alloc`，`kernel32` fiber + `ws2_32.dll` Winsock；独立发布包内置固定 Rust 工具链子集）；Linux x64（宿主 `std`，`ucontext` 协程 + `std::net` 与专用 `accept` 线程；CI 实机运行全部测试）。C11 后端对协程内建、`sylva.http`、Tensor 与 `set_seed` 返回“仅支持默认 Rust 后端”的明确诊断，其余标量程序保持原有 C 后端。

### 正式版前修复（相对 0.3.0-test.1）

发布前对测试预发布做了独立审计（任务/协程代码生成、HTTP 运行时与语言/诊断/CLI 三个方向），以下真实缺陷已修复并加入回归测试：

- **协程调度**：任务内调用 `server.listen(...)` 等会驱动嵌套调度轮的 API 返回后，原先会丢失当前任务身份（`raise` 被误判为顶层错误直接终止进程、`sleep_ms` 阻塞整线程、`await` 不再登记等待者）。现在嵌套调度轮次结束恢复调用者上下文与当前任务编号，任务可在 `listen` 返回后继续 `sleep`/`await`/`raise`/再次 `listen` 并正确被外层 `await` 等待。
- **`spawn` 按值捕获**：`String`、`Tensor`、`Task`、`Response`、`Request` 变量原先被 `move ||` 闭包移走，调用方之后再使用会在 rustc 报 E0382/E0505（“后端编译器退出”）。现在在 `spawn` 时把被引用的引用计数变量克隆到任务私有快照，调用方原变量保持可用、后续修改互不影响；多个任务可共享同一 `Task` 句柄（结果仍只能成功取走一次）。含 `Task[Tensor]` 返回/参数的程序也会正确嵌入 Tensor 运行时。
- **`Response` 值语义**：`with_header` 改为借用 `&self` 并返回带新头的新值，原 `Response` 不变且可继续读取/修改/返回；`set_header` 仍原地修改变量。`Response`/`Request`/`Task` 变量读取按句柄克隆，修复了通过 `with_header` 链式使用后原值不可用的问题。
- **求值与副作用顺序**：`print` 的每个实参与 f-string 的每个插值现在严格按源码从左到右求值并绑定后再统一格式化；修复 f-string 中多个 `await` 被 `format!` 惰性求值重排（后一个任务先于前一个完成）、插值中的用户函数副作用晚于后续实参的问题。对“先显示张量、再经 `&mut` 修改”的写法保留快照语义。
- **返回与临时状态**：void 函数允许 `return await(task)`（等待 void 任务并返回，失败照常传播）；`raise(...)` 仍可作为 `never` 结尾。处理器返回 `1xx` 临时状态码原先会原样发出并让 keep-alive 客户端等待后续响应，现在按无效响应记录诊断并返回 `500`（`Expect: 100-continue` 的 `100 Continue` 仍由运行时自动发送）；`204`/`304` 行为不变。
- **HTTP 协议细节**：`HEAD` 请求的框架错误页（解析阶段 400/408/413/414/431/501/505 与序列化失败 500）不再携带消息体，只保留头部与 `Content-Length`；`GET` 错误页不变。状态原因短语补齐常见注册状态码（101/102/103、203/205/207/208/226、300/305、402/406/407/412/416/417/418/421/423/424/425/426/428/451、506/507/508/510/511 等）。
- **`server.debug_exchange`**：内存输入耗尽即视为 EOF。修复 keep-alive 响应（或已关闭的对端）要等满 `server.timeout_ms` 才返回的问题——默认 5 秒、`timeout_ms=600000` 时单次调用曾阻塞约 10 分钟；现在立即返回，同一字符串中的多个流水线请求仍依次得到响应。
- **导入与名称**：重复的 `import sylva.http as http` 与别名/类型/`server` 单例之间的冲突原先被静默接受，现在编译期报错；导入后的模块别名与 `server` 单例不能被后续 `let` 重新定义。`print`/f-string 输出 `Task[T]`、`Request`、`Response`、`server` 句柄原先通过 `check` 后在 rustc 失败（无 Display），现在给出针对性编译期提示（如先 `await(task)`、打印 `resp.status`/`server.routes`）；`&server`/`&mut server`/`&Server` 形参传 `&server` 原先触发“内部错误”，现在报“不能借用 `server` 单例”。
- **CLI**：未知子命令先报“未知命令”而不再先尝试读取源文件；`--help`/`--version` 拒绝多余参数；缺少源文件时提示对应命令用法；`check` 多余参数与 `run --emit-c` 的诊断保持明确。
- **回归测试**：`tests/http_tasks_cli.rs` 由 28 项增至 39 项（新增 11 项：嵌套调度轮次后的任务继续执行、引用计数变量按值快照捕获、`Response` 值语义、导入冲突与遮蔽、句柄打印与 `&server` 诊断、`HEAD` 错误页无体、`debug_exchange` keep-alive/流水线即时返回、原因短语全表、处理器 `1xx` 被拒、`print`/f-string 从左到右求值与 void `return await`、CLI 边界）。全量自动化测试共 **79 项**（6 单元/代码生成 + 16 编译器/CLI + 39 HTTP/协程 CLI + 18 Tensor CLI）。
- **未变更且已复核的已知设计限制**：单线程协作式、无抢占；任务表达式在首次被调度时求值；任务结果为一次性值；HTTP 仅 IPv4、不支持 TLS/HTTPS、HTTP/2、WebSocket、分块传输、路径参数模板、JSON 标准库、中间件或静态托管；响应头每个名称只保留一个值（不能发送多个 `Set-Cookie`）；处理器的 `1xx` 不作为最终响应；C 后端不支持协程/HTTP/Tensor。

### 验证

- GitHub Actions CI（`windows-latest` 与 `ubuntu-latest`）：`cargo fmt --check`、`cargo clippy --all-targets -- -D warnings`、`cargo test --all-targets`（79 项全部通过，Linux 实机运行全部测试含真实回环 HTTP）与 `cargo build --release` 全部通过。测试预发布后修复轮次提交 `587a984`（版本 `0.3.0-test.2`）的 CI run 为 `50666043920`；正式版仅将版本号从 `0.3.0-test.2` 恢复为 `0.3.0` 并更新发布文档。
- 本机 Windows x64：`cargo fmt --check`、`cargo clippy --all-targets -- -D warnings`、`cargo test --all-targets`（79 项通过）、`cargo build --release`；`scripts/package-windows.ps1` 在纯系统 `PATH` 下完成便携验证（标量、Tensor、`tasks_demo.syl`、`http_hello.syl` 真实回环 GET `/`、`/health`、`/missing`）。
- 发布产物：`sylva-0.3.0-windows-x64.zip`、`sylva-0.3.0-source.zip`、`sylva-0.3.0-source.tar.gz` 及各自 `.sha256`；标签 `v0.3.0` 指向正式版提交；GitHub 正式 Release（`prerelease=false`，标记 Latest）。此前 `v0.3.0-test.1` 测试预发布保留为预发布记录。

## [0.3.0-test.1] - 2026-12-21（测试预发布）

### 协程与任务调度

- 新增单线程协作式协程：`spawn(expr)` 创建任务并入队并返回 `Task[T]` 句柄，`await(task)` 挂起当前任务直到目标任务完成并取回结果，`raise(message)` 使当前任务失败，`sleep_ms(ms)` 协作等待至少指定毫秒，`yield_now()` 让出到就绪队列末尾。内建函数不可重定义，`await` 为保留关键字。
- `Task[T]` 可作为变量、参数与返回类型；任务表达式为 `void` 时得到 `Task[void]`；结果按值移动，重复 `await` 同一已完成句柄会明确报错。任务句柄可直接丢弃（分离任务），调度器在程序退出前排空就绪队列。
- 失败传播：任务内 `raise` 或等待失败子任务会把当前任务标记为失败并唤醒等待者；`await` 链逐级传播原因，顶层 `await` 失败输出 `Sylva task runtime error: 等待任务失败：<原因>` 并以状态码 1 退出；未被等待的失败任务在退出清理时报告并以状态码 1 退出。
- 借用检查新增任务边界规则：`spawn(&x)`、`spawn(&mut x)`、`spawn(*r)`、`spawn(r)`、`spawn(f(&mut x))` 以及 `spawn` 表达式中对已捕获引用变量的读取都会在编译期报“任务边界只能按值捕获”；`Task[T]` 不允许引用结果类型。
- Windows 生成程序继续使用 `no_std + alloc`，在 `kernel32` 上以 fiber（`ConvertThreadToFiber`/`CreateFiber`/`SwitchToFiber`/`DeleteFiber`）实现上下文切换；Linux 生成程序使用 glibc `ucontext`（`getcontext`/`makecontext`/`swapcontext`）。调度器为每任务 1 MiB 独立栈、FIFO 就绪队列与每轮公平调度；驱动者上下文使用栈式记录，允许任务内部驱动调度轮次（例如 `spawn(server.listen(...))`）而不丢失外层 `await`。不引入第三方 crate、线程或抢占。

### 模块导入与 `sylva.http`

- 新增顶层模块导入语法：`import sylva.http`、`import sylva.http as http`、`from sylva.http import Request, Response, Server, server`，并支持 `as` 别名（含 `Response as R` 等类型别名与 `server as srv`）；`import` 仅允许出现在文件顶层。未知模块、未知导出、重复导入与别名冲突均有带源码位置的编译期诊断。v0.3 只内置 `sylva.http`，不实现磁盘模块或包解析。
- 新增 `Request`、`Response`、`Server` 句柄类型与 `server` 零大小单例；`server` 可访问 `route`、`listen`、`shutdown`、`reset`、`debug_exchange` 方法以及 `routes`、`max_body`、`timeout_ms`、`keepalive`、`shutdown` 属性，其中 `max_body`/`timeout_ms`/`keepalive` 可赋值（越界字面量编译期拒绝）。
- `server.route(method, path, handler)` 注册静态路由：方法限定为 `GET/POST/PUT/DELETE/PATCH/HEAD/OPTIONS`，路径必须以 `/` 开头且为静态；处理器必须是签名为 `(Request) -> Response` 的已定义函数名；字面量重复路由在 `check` 阶段报错，运行期注册冲突通过任务错误报告。
- `Request` 暴露 `method`、`path`（已分离查询串并解码百分号转义）、`query`、`version`、`target`、`peer`、`body`、`body_hex`、`body_len` 与 `header(name)`/`get_header(name)`；`Response` 支持关键字/位置构造 `Response(status=200, body="...")` 与二进制 `body_hex="..."`，提供 `status`、`body`、`body_hex`、`body_len`、`header(name)`、`set_header(name, value)`、`with_header(name, value)`。
- 实现 HTTP/1.1 最小服务器：`Content-Length` 请求体、`Connection: close`/`keep-alive`（默认保持，`5xx` 与框架错误页关闭连接）、`HEAD` 无体响应、`Expect: 100-continue`、`Host` 校验、静态路由匹配、`404 Not Found`、`405 Method Not Allowed`（带 `Allow`）、`500 Internal Server Error`、`400 Bad Request`、`408 Request Timeout`、`413 Payload Too Large`、`414 URI Too Long`、`431 Request Header Fields Too Large`、`501 Not Implemented`（未知方法、`Transfer-Encoding`）、`505 HTTP Version Not Supported`。框架错误页为 `text/plain; charset=utf-8`，状态文本覆盖常见状态码。
- 请求解析采用有界缓冲与显式上限：请求行 ≤ 4096 字节、单头行 ≤ 8192 字节、头数量 ≤ 100、头块总计 ≤ 32 KiB、请求体默认 65536 字节（`server.max_body` 可调，硬上限 16 MiB）；`Content-Length` 在读取请求体前校验，重复且不一致的值、非法字符、头名空白、控制字符、孤立 CR、百分号转义错误等畸形输入一律返回对应 4xx 诊断而非 panic。
- 每个连接由协作任务处理，每个请求的处理器在独立子任务中运行：处理器内 `raise(...)` 或失败 `await` 返回 `500`、把路由与原因写入标准错误并隔离故障任务，服务器继续服务其他连接；`sleep_ms` 等等待不阻塞其他连接；`server.shutdown()`（可在处理器内调用）停止接受新连接、排空在途请求后让 `listen` 正常返回并打印停止消息。
- `server.debug_exchange(raw_request)` 在内存中执行完整解析/路由/处理器/序列化流程，便于无套接字确定性测试；`server.reset()` 清空路由并恢复默认配置。
- Windows 运行时在 `no_std + alloc` 中通过 `raw-dylib` 链接 `ws2_32.dll`，以非阻塞套接字 + `WSAPoll` 轮询实现监听与连接读取/写入，并补充 `__chkstk` 栈探测例程；Linux 运行时使用 `std::net` 非阻塞流，`accept` 由辅助线程投递到协作调度器。绑定失败（端口占用、地址无效、权限等）输出包含地址与系统错误码的 `Sylva http runtime error: 无法监听 ...` 并以状态码 1 退出；空闲连接静默关闭、不完整请求头/体超时返回 `408`、发送中途断开不会崩溃。
- 可选 C11 后端对使用 `spawn`/`await`/`raise`/`sleep_ms`/`yield_now` 或 `sylva.http` 的程序返回“仅支持默认 Rust 后端”的明确诊断，不生成 C 文件；既有标量 C 后端路径保持不变。

### 示例、测试与文档

- 新增 `examples/http_hello.syl`（`GET /` 返回 `Hello Sylva`，`GET /health` 返回稳定状态与自定义响应头）、`examples/http_routes.syl`（GET/POST、查询串、请求头、请求体、URI 解码与 `server.max_body`/`timeout_ms` 配置、`shutdown` 路由）与 `examples/tasks_demo.syl`（`spawn`/`await`/`yield_now`/`sleep_ms`、Tensor 任务与分离任务）。
- 新增 `tests/http_tasks_cli.rs`：28 项 v0.3 集成测试覆盖导入与保留名诊断、路由注册校验、`Request`/`Response`/`server` 类型检查、任务结果与协作调度、嵌套 `await`、失败传播与未等待失败报告、引用逃逸拒绝、`debug_exchange` 路由/请求头/二进制与 UTF-8/`HEAD`/204/`set_header`/`with_header`、畸形请求与 408/413/414/431/501/505、处理器 500 隔离、真实回环套接字上的路由与优雅关闭、并发连接协作、超时/提前断开/大小上限、端口占用错误与 C 后端诊断。连同既有 40 项，自动化测试总数为 68 项（6 项单元/代码生成、16 项编译器/CLI、18 项 Tensor CLI、28 项 HTTP/协程 CLI）。
- `docs/language.md` 增补第 7–10 节：模块导入、协程任务（内建语义、借用边界、调度模型）、`sylva.http` API 与 HTTP/1.1 行为/限制；同步更新 `docs/stdlib.md`、`docs/targets.md`、`docs/release-checklist.md`、`docs/v0.3-plan.md`、`README.md`、`ROADMAP.md`、`examples/README.md` 与 CLI `--help`。
- 版本号进入 `0.3.0-test.1`；Windows 独立发布包脚本继续产出 `dist/sylva-0.3.0-test.1-windows-x64.zip`，并在纯系统 `PATH` 下验证标量、Tensor 与 v0.3 协程/HTTP 示例。

### 已知限制

- `sylva.http` 为单线程协作式最小服务器：不实现 TLS/HTTPS、HTTP/2、WebSocket、分块请求/响应编码、反向代理、路径参数模板、JSON 标准库、中间件、静态文件托管与跨进程共享监听。
- Linux 运行时通过 `x86_64-unknown-linux-gnu` 目标的交叉类型检查与 GitHub Actions `ubuntu-latest` 实机验证：CI run 50659029895 在 Linux 内核上运行全部 68 项测试（含真实回环 HTTP、并发连接、超时与优雅关闭）通过；Windows `windows-latest` 任务同样通过。GitHub pre-release 与正式版发布状态见更新日志末尾的发布记录。
- `spawn(expr)` 在任务首次被调度时求值；没有显式捕获列表，闭包不能作为值传递。除 `sylva.http` 外尚无其它模块导入。
- 处理器不能直接读取原始套接字或进行流式读写；响应体在内存中完整构造（发送超时 15 秒）。`Response` 构造暂不支持 `headers=` 参数，需用 `with_header`/`set_header`。

## [0.2.1] - 2026-12-21（正式稳定版）

> 本版本已于 2026-12-21 发布：注释标签 `v0.2.1` 指向发布提交 `0a3eefb`（其后为更新发布状态文案的收尾提交 `c104ba4`）；GitHub 正式 Release 标记 Latest，提供 `sylva-0.2.1-windows-x64.zip`（133242674 bytes，SHA-256 `6a92e9eecf1980355434ba6873683098ad50a6e44022085f011254acc55141cd`）、`sylva-0.2.1-source.zip` 与 `sylva-0.2.1-source.tar.gz` 及各自 `.sha256`。

### 完整版范围

- 一维向量 `@` 点积：`(K) @ (K) -> f32/f64`，支持符号维度及已知秩的动态维度；空向量返回与 dtype 一致的 `0`，静态或运行期内维不匹配时给出诊断。完全未知秩 `Tensor[f32, *]` 的 `@` 仍按动态 Tensor 结果处理，运行时若实际为两个向量会明确拒绝标量点积。
- `randn(d1, d2, ...)` CPU 标准正态初始化：默认 `f32`，可由 `Tensor[f64, ...]` 标注选择 `f64`。Windows `no_std` 与 Linux `std` 运行时使用 xorshift64* 与 Marsaglia polar 变换，所需 `sqrt`/`ln` 在生成运行时内自包含实现，不引入第三方 crate 或额外 DLL。
- 新增 `set_seed(seed)`：为当前进程锁定随机序列，同一种子的随后 `randn` 调用可复现；未调用时继续使用每进程系统熵初始化。
- 新增显式 `to_f32(x)` / `to_f64(x)`：同时支持数值标量与 Tensor，Tensor 转换保持形状、值语义和动态维度；`to_f32`/`to_f64` 可参与普通算术、`@` 与函数调用。
- 新增 Tensor 数学/激活内建：`abs`、`sqrt`、`exp`、`log`、`sigmoid`、`tanh`，均支持 `f32`/`f64`、保持形状，并处理 `NaN`/`±inf`/空 Tensor 边界。
- 修复 Tensor dtype 上下文传播：`reshape(full(...))`、带 `f64` 标注的二元表达式（如 `ones(2, 2) * 2.0`、`randn(2, 2) * 0.5`）与 `@` 两侧的显式转换/字面量推断均能正确选择 dtype；`full` 填充值经一元 `+`/`-` 表达式时也可推断 dtype。
- 新增 `examples/tensor_math.syl`，展示转换、数学/激活与 `set_seed` + `randn`；自动化测试总数增至 40 项（6 项单元/代码生成、16 项编译器/CLI、18 项 Tensor CLI）。

## [0.2.0] - 2026-12-16

### 正式稳定版

- `v0.2.0` 在 `v0.2.0-test.4` 基础上完成正式发布前稳定性审计，将原生 `f32` / `f64` CPU Tensor、静态/符号/动态形状、广播、逐元素运算、矩阵乘、转置、归约与激活纳入稳定范围；v0.1 标量语言、引用借用检查与 C11 标量后端保持兼容。
- 集成 test.2–test.4 的全部性能与语义修复：Tensor 不可变数据/形状 `Rc` 共享、循环广播快路径、引用实参独立符号维度绑定、打印副作用快照、动态引用形状核验与 Windows `SmallestSize` 发布压缩。

### 正式版前补充修复与优化

- 修复 `relu` 对 `NaN` 的语义：`f32` / `f64` Tensor 的 `NaN` 现在按 IEEE 传播，不再被错误归零；负无穷仍归零，正无穷保持。
- 大矩阵 `.T` 改为 16×16 分块转置并递增目标索引；512×512 `f32` 转置循环基准由约 71 ms 改善至约 56–60 ms（约 1.2×）。
- 2D×2D 矩阵乘按 8 行输出块组织 i-k-j 循环，让同一右侧矩阵行在多个输出行间复用，改善较大矩阵的缓存局部性；128×128 基线保持稳定。
- 构建过程把 Rust 最终产物先写入临时目录，成功后再复制到目标路径：链接/编译失败不会在用户工作目录残留 `.rcgu.o` 或 `.obj`，也不会损坏已有 `.exe` / `.pdb`。MSVC C 后端显式把中间对象写入临时目录，`--emit-c` 自动创建目标父目录。
- 新增失败构建工作目录隔离与旧产物保留、`relu(NaN)`、非分块整数倍边界转置/矩阵乘及嵌套 C 导出目录回归测试；自动化测试总数增至 36 项（6 项单元/代码生成、16 项编译器/CLI、14 项 Tensor CLI）。
- 除既有 89 组差分用例外，补充 20 组奇数/空维度分块转置差分验证，并新增 `bench/tensor_transpose.syl` 可复现转置基准；最终 Windows 独立包继续使用 `SmallestSize` 压缩并通过纯系统 `PATH` 便携验证。

## [0.2.0-test.4] - 2026-12-16

### 性能与体积

- Tensor 数据缓冲改为不可变 `Rc<Vec<f32>>` / `Rc<Vec<f64>>`，形状元数据改为 `Rc<Vec<usize>>`；赋值、函数传参/返回与 `reshape` 只增加引用计数，写运算分配新缓冲并保持值语义。1024×1024 Tensor 循环复制基准由约 295 ms 降至约 97–106 ms（约 3×），100 万次小 Tensor 函数传参/返回基准由约 250 ms 降至约 21 ms（约 11×）。
- 广播逐元素运算增加连续循环快路径：当一元操作数与输出同形且另一元操作数是可线性循环的连续后缀广播时，直接用递增索引重复读取，无需逐元素推进坐标；1024×1024 矩阵加 1024 行偏置的循环基准由约 175 ms 降至约 128 ms（约 1.37×）。同形、标量及一元运算改用切片迭代/`extend`，减少显式边界检查。
- Windows 发布脚本在支持新版 Deflate 的 .NET（PowerShell 7）下使用 `SmallestSize` 压缩，并在 Windows PowerShell 5.1 的 .NET Framework 下自动回退 `Optimal`。最终发布包 zip 由约 138.43 MB（132.02 MiB）降至约 133.22 MB（127.05 MiB），减少约 5.21 MB（约 4.97 MiB / 3.76%）。
- 新增 `bench/tensor_copy.syl`、`bench/tensor_alias_dispatch.syl` 与 `bench/tensor_broadcast.syl`，与原有 `tensor_matmul.syl` 一起纳入性能基线文档。

### 逻辑修复与验证

- 修复引用实参的函数调用形状检查：每个被调用函数的符号维度现在按调用独立绑定，不再与调用者同名符号冲突；Tensor 值实参与引用实参共享同一次调用的形状绑定，引用参数不再丢失返回形状信息，并能对静态引用实参间的维度冲突直接报编译期错误。
- 新增共享缓冲值语义回归测试（覆盖普通复制、`reshape` 与函数传参/返回）、左右循环广播及空维广播测试、引用参数独立符号与跨参数/返回形状绑定测试；自动化测试总数增至 34 项（6 项单元/代码生成、15 项编译器/CLI、13 项 Tensor CLI）。
- 修复 `scripts/package-windows.ps1` 在 Windows PowerShell 5.1 下因 UTF-8 无 BOM 中文内容导致解析失败的问题；现在 Windows PowerShell 5.1 与 PowerShell 7 均可正常运行发布脚本。
- 额外以确定性随机生成的 89 组广播、矩阵乘、转置、reshape、relu、取负用例与 `softmax`、`silu` 数值结果做差分核验，全部通过。

## [0.2.0-test.3] - 2026-12-16

### 逻辑与内容修复

- 修复 Tensor 打印 / f-string 的只读借用优化与后续用户函数副作用冲突的问题：当后续参数/插值可能调用用户函数时，先克隆当前 Tensor 作为左到右求值快照，避免 `print(a, bump(&mut a), a)` 在 `rustc` 阶段报 `E0502`，同时保持纯输出 `print(tensor)` 不克隆数据。
- 支持带动态/符号形状标注的 Tensor 引用：`&Tensor[f32,*]` / `&mut Tensor[f32,*]` 可借用任意具体形状的 Tensor；带静态或符号形状的 Tensor 引用参数与局部引用绑定在入口/初始化处执行运行期形状核验。
- 修正 [README.md](README.md) Tensor 快速上手示例的期望输出：`x @ w + bias` 的结果应为 `[[5, 7], [11, 13]]`，不是 `[[5, 6], [11, 13]]`。
- 新增 Tensor 打印 / f-string 副作用快照与动态 Tensor 引用回归测试；自动化测试总数增至 32 项（6 项单元/代码生成、15 项编译器/CLI、11 项 Tensor CLI）。

## [0.2.0-test.2] - 2026-12-16

### 性能改进

- CPU 矩阵乘内核由按 `col` 逐个内积的缓存不友好循环改为 i-k-j 顺序，并按行切片使用无额外边界检查的 zip 迭代，提升缓存局部性与自动向量化机会；128×128 `f32` 基准中位耗时由约 15–20 ms 降至约 8 ms（含进程启动，本机测量）。
- Tensor 逐元素同形运算增加直接逐元素快路径；广播路径由逐元素整除/取模坐标计算改为增量 odometer 索引，避免每个元素重复做整数除法。
- `print(tensor)` 与 f-string 插值中的 Tensor 变量改为借用 Display，不再为只读输出克隆整块 Tensor 数据。
- `softmax` 在所有行之间复用指数临时缓冲区，避免每行重复分配 `Vec<f64>`。
- 纯标量程序不再生成未使用的 Tensor 运行时模板，减少生成源码体积与 Rust 编译工作量。

### 逻辑与覆盖改进

- 函数调用形状绑定在后续参数为完全动态形状时保留先前已绑定的静态符号维度，不再把已知维度退化为动态，从而保持更精确的返回形状推导。
- 修复空的 `CC` / `SYLVA_CC` 环境变量被误当作 C 编译器路径、导致默认 Rust 后端构建失败的 CLI 逻辑问题。
- 新增 3D 广播索引回归断言、符号形状绑定精度、“仅在需要时生成 Tensor 运行时 / 打印不克隆 Tensor”代码生成测试与空 `CC` 环境变量测试；总测试数增至 30 项且全部通过。
- 重新执行 Windows 便携包验证、Linux/Windows CI 与矩阵乘性能基线。

## [0.2.0-test.1] - 2026-12-16

### 新增

- 原生 Tensor 类型 `Tensor[f32|f64, (…)]`：静态维度、符号维度、部分动态维度与完全动态 `Tensor[f32, *]`。
- 规则嵌套数值列表张量字面量，支持一维到任意静态 rank；不规则/非数值/混合深度字面量在编译期诊断。
- Tensor 创建与变形内建：`zeros`、`ones`、`full`、`reshape`，支持上下文 dtype 推断、静态元素数校验与动态运行期校验。
- Tensor 逐元素 `+ - * /`、一元 `+/-`、Tensor-标量运算、`+= -= *= /=` 与 NumPy 风格右对齐广播；静态广播错误编译期诊断，动态广播运行期诊断。
- `@` 矩阵乘（2D×2D、1D×2D、2D×1D）、二维 `.T` 转置、`sum`/`mean` 标量归约、`relu`/`silu`/`softmax` 激活，`softmax` 沿最后维并使用减最大值稳定实现。
- `Tensor` 的 `print` 与 f-string Display 格式；Tensor 值语义、函数参数/返回值及 `&Tensor`/`&mut Tensor` 引用支持。
- 符号形状函数：跨参数与返回值统一符号维度，调用时绑定实参形状并推导返回形状；动态实参在函数入口核验符号维度一致性。
- 默认 Rust 后端的 CPU Tensor 运行时：Windows `no_std + alloc` 与 Linux `std` 共用 row-major `SvTensor` 实现，包含广播、矩阵乘、转置、reshape、归约、激活与稳定 `exp`，无第三方 crate。
- C11 后端遇到 Tensor 时返回明确“仅支持默认 Rust 后端”诊断，不生成无效 C 代码。
- `examples/tensor_demo.syl` 小型 MLP 前向 Demo、`bench/tensor_matmul.syl` 128×128 CPU 基线、9 项 Tensor CLI 端到端测试与 5 项形状代数单元测试。

### 测试版限制

- Tensor 仅支持 `f32`/`f64` 与默认 Rust CPU 后端；不支持整数/布尔 Tensor、GPU/NPU、自动微分、MLIR/LLVM、随机初始化、复杂切片/视图别名、一维点积与高维批量矩阵乘。
- `.T` 仅支持二维；`@` 仅支持 2D×2D、1D×2D、2D×1D；C11 后端仅支持标量。
- 这是 pre-release 测试版；稳定 v0.2 正式版仍需测试反馈与后续 CPU 优化。

## [0.1.1] - 2026-12-16

### 修复

- 修复 f-string 插值表达式包含字符串字面量花括号（如 `f"{'{'}-{'}'}"`）时括号匹配错误的问题。
- 修复 Rust 后端将 `print` / f-string 参数直接嵌入 `format!` 导致合法借用程序在 `rustc` 阶段报 `E0502` 的问题；现在按源码从左到右用独立临时量求值。
- 修复 C 后端把超出有符号 64 位范围的负整数字面量转换为浮点常量时的后缀问题。
- 增加上述场景的端到端回归测试，测试总数增至 14 项；同步记录 C11 后端的求值顺序边界。

## [0.1.0] - 2026-12-16

### 新增

- 完整的 Rust 引导编译器 CLI：`check`、`build`、`run`、`--version`、`--help`。
- 缩进敏感的 `.syl` 词法/语法前端：UTF-8 BOM、Unicode 标识符、`#` 与可嵌套 `/* ... */` 注释、Python 风格缩进与制表符诊断。
- 八种标量类型：`i32`、`i64`、`u32`、`u64`、`f32`、`f64`、`bool`、`string`；`void` 仅用于函数返回。
- 上下文数值字面量、范围检查与数值提升；十进制/十六进制/八进制/二进制整数、下划线分隔、科学计数法浮点数。
- 转义字符串、raw string（`r"..."`、`r#"..."#`）与 f-string（含 `{{`/`}}`、百分号文本与 Unicode 输出）。
- 函数、递归、显式返回路径检查、`if/elif/else`、`while`、`range` 一至三参数循环、正负步长、`break`、`continue`。
- `&T` / `&mut T` 共享与可变引用、解引用读写、函数引用参数、隐式重借用与基于 CFG 活跃性的 NLL 风格借用检查；禁止悬垂引用返回与冲突借用。
- 默认 Rust 代码生成的后端支持：Windows x64 生成仅依赖 `kernel32.dll` 的 `no_std + alloc` 原生程序并输出 `.exe` / `.pdb`；Linux 宿主使用标准库后端通过 CI。
- Windows 发布包内置最小固定 Rust 工具链子集（`rustc`、`rustc_driver`、`rust-lld`、`libcore`/`liballoc`/`libcompiler_builtins`），终端用户无需安装 Rust 或 MSVC。
- 可选 C11 后端与 `--emit-c` 源码导出，同步支持新类型、引用、range 步长与 f-string。
- 面向类型推断、借用冲突、运行时边界、Unicode/空格路径、CLI 与 C 后端的自动化测试及 Windows 打包脚本。

### 修复与改进

- 临时编译文件名使用进程内原子计数，避免并行测试/构建时碰撞。
- 统一 `run` 的输出定位与嵌套输出目录创建；Windows 下默认校验 PDB 是否生成。
- 诊断覆盖行列定位、f-string 内部表达式位置、无效字面量、缺失返回、引用规则与借用冲突。
- Windows 编译器本体默认静态链接 C 运行库，减少发布包对外部 DLL 的依赖。
- 文档、示例、贡献指南、第三方声明与 Release 清单更新至 v0.1.0 实际能力。

### 已知限制

- 仍是基础语言原型：无模块导入、集合、`struct`/`enum`/`match`、泛型、trait、闭包、`own`、`unsafe`、FFI、异步、Tensor、GUI、HTTP、Wasm、LSP 或内置测试框架。
- 无函数返回类型/参数类型自动推导：未标注函数签名按 `i64` 处理，无返回值函数需写 `-> void`。
- 引用仅支持一层、不能返回、不能复制/重新绑定，且不能直接打印。
- 默认后端生成程序依赖随包分发的 Rust 工具链子集；完整 LLVM/MLIR 后端与自举尚未实现。
- 不正式支持 macOS；Linux 仅提供源码构建与 CI 验证，不发布独立二进制包。
