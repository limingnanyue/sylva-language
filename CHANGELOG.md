# 更新日志

本项目遵循语义化版本号。v0.1.0 是 Sylva 首个正式发布的语言原型版本。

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
