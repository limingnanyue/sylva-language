# 路线图

路线图描述开发方向，不代表未来功能已经可用。v0.1.1 完成了基础语言原型里程碑；v0.2.0 是首个 Tensor CPU 正式稳定版，**v0.2.1 是当前最新正式稳定版**（Tensor CPU 完整版）并作为 v0.3 的兼容基线；当前 `beat/v0.3-dev` 分支发布 `0.3.0-test.1` 测试预发布，已完成 v0.3 的协程调度、`sylva.http` 与最小 Web 服务示例，Windows 本机验证与 Linux 实机 CI 均已通过，待验收后确定正式稳定版。

## v0.1：语言原型（v0.1.1 已完成）

- [x] 缩进敏感词法分析、解析、注释、raw string 与 f-string。
- [x] `i32/i64/u32/u64/f32/f64/bool/string` 标量类型、字面量上下文推断与数值提升。
- [x] 函数、显式返回检查、条件、循环、range 步长、break/continue 与复合赋值。
- [x] 词法区域、共享/可变引用、活跃性分析与冲突借用诊断（NLL 风格）。
- [x] Windows x64 原生 `.exe` + PDB 输出与独立解压版发布包。
- [x] 可选 C11 导出/后端、自动化测试、文档与许可证清单。

## v0.2：Tensor 基础（v0.2.0 正式版已完成）

- [x] `Tensor[f32|f64, 形状]` 原生类型、静态/符号/动态形状与诊断。
- [x] 张量字面量、`zeros/ones/full/reshape` 创建与变形。
- [x] CPU 逐元素运算、NumPy 风格广播、`@` 矩阵乘、`.T`、归约与激活。
- [x] 默认 Rust 后端的 Windows/Linux CPU 运行时与动态形状运行期校验。
- [x] `examples/tensor_demo.syl`、CPU 基准与 Windows 独立发布包。
- [x] v0.2.0 正式版：值语义共享存储、广播/转置/矩阵乘优化、边界与发布稳定性测试。

### v0.2.1 完整版（已发布为正式稳定版）

- [x] `@` 一维向量点积：`(K) @ (K) -> f32/f64`，覆盖符号/已知秩动态维度、空向量与内维错误诊断。
- [x] `randn(d1, d2, ...)` CPU 标准正态初始化与 `set_seed(seed)` 可复现随机序列：默认 `f32`、支持 `f64` 上下文，每进程由系统熵初始化 PRNG。
- [x] 显式 `to_f32`/`to_f64` 标量与 Tensor 转换，以及 `abs/sqrt/exp/log/sigmoid/tanh` 数学/激活内建。
- [x] `reshape(full(...))`、`full` 一元填充值、二元表达式与 `@` 操作数的 dtype 传播修复。
- [x] `examples/tensor_math.syl` 与回归测试扩展至 40 项（6 项单元/代码生成、16 项编译器/CLI、18 项 Tensor CLI）。

v0.2 范围、语法、迭代里程碑和验收记录见 [`docs/v0.2-plan.md`](docs/v0.2-plan.md)。

## v0.3：并发与后端服务（`0.3.0-test.1` 测试预发布，M1–M5 已实现，待转正式版）

- [x] 顶层模块导入最小闭环：`import sylva.http [as alias]`、`from sylva.http import Request, Response, Server, server [as alias]`，未知模块/导出/重复导入诊断，既有无模块程序兼容。
- [x] 轻量协程：`spawn(expr)`、`await(task)`、`raise(message)`、`sleep_ms(ms)`、`yield_now()`；`Task[T]` 句柄/结果按值移动、单线程 FIFO 就绪队列、协作式调度与公平轮次；Windows `kernel32` fiber（`no_std + alloc`）与 Linux `ucontext` 双平台实现；任务失败传播、未等待失败报告与引用逃逸编译期拒绝。
- [x] `sylva.http`：`Request`/`Response`/`server` 类型与内建；`server.route/listen/shutdown/reset/debug_exchange` 与 `max_body`/`timeout_ms`/`keepalive`/`routes`/`shutdown` 属性；静态路由、`GET/POST/...` 方法与 `HEAD` 自动支持、404/405/500、框架错误页、`Content-Length`、`Connection: close`/`keep-alive`、UTF-8 文本与二进制响应体。
- [x] HTTP/1.1 有界解析：请求行/头行/头数量/头总量/请求体硬上限、`Content-Length` 校验、`Transfer-Encoding` 拒绝、超时 408、畸形请求 400/414/431/501/505、端口占用与套接字错误诊断；单线程协作式多连接处理与处理器故障隔离。
- [x] `examples/http_hello.syl`、`examples/http_routes.syl`、`examples/tasks_demo.syl`；`tests/http_tasks_cli.rs` 28 项集成测试（含真实回环 HTTP 端到端、并发连接、超时与优雅关闭）。
- [x] 文档、CHANGELOG、语言手册与版本号进入 `0.3.0-test.1`；Windows 独立发布包脚本与便携验证覆盖 v0.3 示例；Linux 运行时通过交叉目标类型检查，并在 GitHub Actions `ubuntu-latest` 实机运行全部 68 项测试通过（CI run 50659029895），`windows-latest` 同样通过。
- [x] M5（测试预发布）：Linux 实机 CI 门禁通过，发布 `v0.3.0-test.1` GitHub pre-release（`prerelease=true`，不设为 Latest），上传 Windows 独立包、源码归档与校验文件。
- [ ] 完成全部验收与后续缺陷收敛后整理稳定改动到 `main` 并发布 `v0.3.0` 正式版。

完整范围、语法基线、M0–M5 里程碑与验收矩阵见 [`docs/v0.3-plan.md`](docs/v0.3-plan.md)。

## v0.4：Wasm 与 Web 前端

- Wasm 编译目标、`sylva.web.dom`、事件与 Canvas 基础绑定。

## v0.5：原生 GUI

- `sylva.gui`、Windows 优先的桌面控件、事件与独立窗口程序打包。

## v0.6：包与系统集成

- 包管理器、`Sylva.toml`、C FFI、数据库客户端与更多标准库。

## v0.7：开发工具与生态

- LSP、调试器、Profiler、文档站点、内置测试框架与 VS Code 扩展。

## 中长期

- 以 Sylva 实现编译器并完成自举，由 Rust 引导编译器过渡。
- 接入 LLVM/MLIR、目标无关 IR、优化 Pass，以及可选 GPU/NPU 后端。
- 欢迎通过 GitHub Issues 提交使用场景和设计建议。
