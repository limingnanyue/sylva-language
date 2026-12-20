# 路线图

路线图描述开发方向，不代表未来功能已经可用。v0.1.1 完成了基础语言原型里程碑；v0.2.0 是首个 Tensor CPU 正式稳定版，**v0.2.1 是当前最新正式稳定版**（Tensor CPU 完整版）。`v0.3` 的协程、模块导入与后端服务尚未发布稳定版，其开发计划已冻结于 `docs/v0.3-plan.md`。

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

## v0.3：并发与后端服务（计划已冻结，尚未发布稳定版）

- 轻量协程调度、`sylva.http`、路由与最小 Web 服务示例。
- 完整范围、语法基线、M0–M5 里程碑与验收矩阵见 [`docs/v0.3-plan.md`](docs/v0.3-plan.md)。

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
