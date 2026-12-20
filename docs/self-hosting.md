# 引导与自举路线

## v0.2 引导阶段（v0.2.1 完整版，待发布）

编译器本身由 Rust 编写。经过词法分析、缩进解析、Tensor 类型/形状分析与静态类型检查、活跃性借用检查后，默认代码生成器将 Sylva 程序转换为单个 Rust 源文件，再调用固定的 `rustc` 静态编译成原生程序。

- **Windows x64**：生成的程序使用 `#![no_std]` + `alloc`，入口为 `mainCRTStartup`，通过 `raw-dylib` 只调用 `kernel32.dll` 的少量 Win32 API；链接由 `rust-lld.exe` 完成并输出 PDB。发布包内置最小工具链子集，因此终端用户无需安装 Rust 或 MSVC。
- **Linux x64**：生成的程序使用宿主 `std` 与 `rustc` 编译，用于 CI 验证语言语义、CPU Tensor 与代码生成。
- **Tensor CPU 运行时**：`SvTensor` 在 row-major 连续布局上使用 `Rc` 共享的不可变数据缓冲与形状元数据；值复制、传参、返回与 `reshape` 仅增加引用计数，写入运算分配新缓冲以维持值语义。广播、矩阵乘、一维点积、转置、归约、显式 dtype 转换、`abs`/`sqrt`/`exp`/`log`/`sigmoid`/`tanh`、`silu`/`softmax` 与可复现 `randn` 等由生成 Rust 运行时执行，不引入第三方 crate、不依赖 `std` 数学库；`randn`/`set_seed` 的 PRNG 从 Windows `QueryPerformanceCounter`/进程线程标识或 Linux `SystemTime`/进程标识获取每进程种子，正态变换与数学函数所需的 `sqrt`/`ln`/`exp` 由生成运行时自包含实现。
- **可选 C11 后端**：可输出独立 C 源码或调用用户本机 C 编译器，但目前仅支持标量程序；遇到 Tensor 或 `set_seed` 时返回明确诊断。

v0.1 起采用的“区域内存”以词法块为生命周期区域，引用绑定受活跃性分析和借用规则约束，禁止返回引用与嵌套引用；标量、字符串与 Tensor 运行时由 Rust/alloc 与生成程序负责，尚未实现自定义区域分配器、`own`、`unsafe` 或内存手工回收。v0.2 的 Tensor 形状检查在语义阶段完成静态/符号部分，动态维度在生成运行时核验；v0.2.1 增量继续沿用该引导架构。

## 后续阶段

1. 稳定 Tensor 语法、形状推导、诊断与前端 IR，并继续扩展 CPU 算子与运行时性能。
2. 设计目标无关 IR，逐步用 LLVM/MLIR 替换 Rust/C 过渡代码生成；在后续里程碑接入 GPU/NPU、自动微分与算子融合。
3. 以 Sylva 实现编译器组件，先由 Rust 引导编译器编译，再实现完整自举。
4. 在 CI 中验证引导编译器、自举编译器和生成产物的一致性，并提供独立工具链包与许可证清单。

自举完成前，`src/` 下的 Rust 源码仍是编译器的权威实现。
