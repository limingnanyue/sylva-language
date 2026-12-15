# 更新日志

本项目遵循语义化版本号。尚未发布正式版本；以下记录当前 v0.1 原型基线。

## [0.1.0] - 未发布

### 新增

- Rust 引导编译器 CLI：`check`、`build`、`run`。
- `.syl` 缩进词法分析与解析，基础数值、字符串、函数和控制流。
- 基础静态类型检查、f-string 和原生编译输出。
- Windows 调试信息 PDB 和 C11 导出路径。
- 首个可运行示例与项目开发文档。

### 限制

- 编译 Sylva 程序仍依赖本机 Rust 工具链；C 后端需用户提供 C 编译器。
- 当前不正式支持 macOS；CI 仅验证 Windows 与 Linux 宿主编译。
- 源码级区域借用检查、`own`、`unsafe`、标准库、Tensor、HTTP、GUI、Wasm 和 LSP 尚未实现。
