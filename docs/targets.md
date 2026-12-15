# 编译目标

## v0.1.1 支持矩阵

| 目标 | 编译器宿主 | 生成程序 | 发布包 | 状态 |
| --- | --- | --- | --- | --- |
| Windows x64（`x86_64-pc-windows-msvc`） | 支持 | 原生 `.exe` + `.pdb` | 独立 zip | 主要目标，已在 Windows Server 2025 x64 验证 |
| Linux x64（`x86_64-unknown-linux-gnu`） | 支持 | 原生 ELF 可执行文件 | 源码构建 | 通过 CI 验证 |
| macOS | 不支持 | — | — | 不在 v0.1 支持范围 |
| WebAssembly (`wasm32`) | 不支持 | — | — | 规划中（v0.4 方向） |

CLI 暂不提供独立 `--target` 选项。默认后端按宿主工具链目标编译，`--emit-c` 导出 C11 源码。Windows 发布包内置固定版本的 `rustc`、`rust-lld` 与最小 `core/alloc/compiler_builtins` 库，不需要外部 MSVC 链接器。

## 后续目标

- PowerShell/GitHub Actions 继续覆盖 Windows x64 与 Linux x64 宿主。
- 自举编译器与 LLVM/MLIR 工具链成熟后再提供交叉编译和更多官方预编译包。
- 不把 PRD 中提及的每一个平台都描述为 v0.1 已支持；支持状态以本表为准。
