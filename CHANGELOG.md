# 更新日志

本项目遵循语义化版本号。v0.1.0 是 Sylva 首个正式发布的语言原型版本，v0.1.1 为同日发布的问题修复版本，v0.2.0-test.1 为 Tensor CPU 测试预发布版。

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
