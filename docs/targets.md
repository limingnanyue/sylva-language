# 编译目标

## v0.3 支持矩阵（`0.3.0-test.1` 测试预发布）

| 目标 | 编译器宿主 | 生成程序 | 发布包 | 状态 |
| --- | --- | --- | --- | --- |
| Windows x64（`x86_64-pc-windows-msvc`） | 支持 | 原生 `.exe` + `.pdb` | 独立 zip | 主要目标；已在 Windows x64 验证标量、CPU Tensor、v0.3 协程与 `sylva.http` 回环服务 |
| Linux x64（`x86_64-unknown-linux-gnu`） | 支持 | 原生 ELF 可执行文件 | 源码构建 | 通过 CI 验证标量与 CPU Tensor；v0.3 协程（`ucontext`）与 HTTP（`std::net`）生成代码通过交叉目标类型检查，并在 `ubuntu-latest` 实机运行全部 68 项测试（含真实回环 HTTP）通过 |
| macOS | 不支持 | — | — | 不在当前支持范围 |
| WebAssembly (`wasm32`) | 不支持 | — | — | 后续里程碑方向 |

`v0.3` 继续以 Windows x64 为主、Linux x64 由 CI 验证。Linux 运行时为生成程序链接宿主 `std`，协程使用 `ucontext`，HTTP 监听使用阻塞 `accept` 辅助线程加协作调度器；Windows 生成程序保持 `no_std + alloc`，协程使用 `kernel32` fiber，HTTP 通过 `raw-dylib` 调用 `ws2_32.dll` 的非阻塞套接字与 `WSAPoll`。两个平台都不需要第三方 crate 或额外运行库。

CLI 暂不提供独立 `--target` 选项。默认后端按宿主工具链目标编译，`--emit-c` 导出 C11 源码。v0.3 的协程内建与 `sylva.http` 仅支持默认 Rust 后端：C11 导出对包含这些功能的程序返回“仅支持默认 Rust 后端”的编译期诊断（Tensor/`set_seed` 同理）。Windows 发布包内置固定版本的 `rustc`、`rust-lld` 与最小 `core/alloc/compiler_builtins` 库，不需要外部 MSVC 链接器。

## 后续目标

- 在 Windows x64 与 Linux x64 上继续稳定标量、CPU Tensor、协程与内置 HTTP 服务。
- 自举编译器与 LLVM/MLIR 工具链成熟后再提供交叉编译和更多官方预编译包，并扩展 GPU/Wasm 等目标。
- 不把 PRD 中提及的每一个平台都描述为当前版本已支持；支持状态以本表为准。