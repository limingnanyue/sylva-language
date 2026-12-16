# 编译目标

## v0.2.0-test.1 支持矩阵

| 目标 | 编译器宿主 | 生成程序 | 发布包 | 状态 |
| --- | --- | --- | --- | --- |
| Windows x64（`x86_64-pc-windows-msvc`） | 支持 | 原生 `.exe` + `.pdb` | 独立 zip | 主要目标，已在 Windows Server 2025 x64 验证标量与 CPU Tensor |
| Linux x64（`x86_64-unknown-linux-gnu`） | 支持 | 原生 ELF 可执行文件 | 源码构建 | 通过 CI 验证标量与 CPU Tensor 测试 |
| macOS | 不支持 | — | — | 不在当前支持范围 |
| WebAssembly (`wasm32`) | 不支持 | — | — | 后续里程碑方向 |

CLI 暂不提供独立 `--target` 选项。默认后端按宿主工具链目标编译，`--emit-c` 导出 C11 源码（Tensor 测试版仅支持默认 Rust CPU 后端）。Windows 发布包内置固定版本的 `rustc`、`rust-lld` 与最小 `core/alloc/compiler_builtins` 库，不需要外部 MSVC 链接器。

## 后续目标

- 在 Windows x64 与 Linux x64 上继续稳定 CPU Tensor 与标量语言。
- 自举编译器与 LLVM/MLIR 工具链成熟后再提供交叉编译和更多官方预编译包，并扩展 GPU/Wasm 等目标。
- 不把 PRD 中提及的每一个平台都描述为当前测试版已支持；支持状态以本表为准。
