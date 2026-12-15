# Sylva

**Read and write like Python, control like Rust, run like C++.**

Sylva 是一门 Windows 优先的静态编译语言，目标是用简洁的缩进语法编写系统与应用程序。当前仓库处于早期原型阶段，编译器由 Rust 实现，支持标量程序的解析、静态检查和原生编译。

## 当前状态

已实现 `.syl` 词法分析、缩进块解析、基础表达式与类型检查，以及函数、条件、循环、`print` 和 f-string。Windows 下 `build` 输出 `.exe` 和 PDB。当前实现支持 `i64`、`f64`、`bool`、`string` 四种类型。

这是引导编译器阶段：默认后端调用 Rust 编译器生成原生程序；后续将逐步替换为 Sylva 自举编译器和 LLVM/MLIR 后端。`own`、`unsafe`、区域借用检查、标准库、LSP、Tensor、HTTP、GUI 和 Wasm 尚未实现。详见[语言现状](docs/language.md)与[路线图](ROADMAP.md)。

## 构建

需要 Rust stable 工具链：

```powershell
./scripts/build.ps1
```

或直接运行：

```powershell
cargo build --release
```

Windows 的发布编译器位于 `target/release/sylva.exe`。开发脚本见 [`scripts/`](scripts/)。

## 快速上手

```sylva
def add(a: i64, b: i64) -> i64:
    return a + b

let total = 0
for i in range(5):
    total += i

if total >= 10:
    print(f"sum={total}; add={add(total, 2)}")
else:
    print("unexpected")
```

检查、编译并运行：

```powershell
target\release\sylva.exe check examples\hello.syl
target\release\sylva.exe build examples\hello.syl -o hello.exe
target\release\sylva.exe run examples\hello.syl
```

`build` 默认需要 `rustc`。如需使用 C 后端，可通过 `--cc <compiler>`、`SYLVA_CC` 或 `CC` 指定 C 编译器；`build <source.syl> --emit-c` 只生成 C 源码。

## 平台

Windows 是当前主要开发与验证平台，CI 同时验证 Windows 与 Linux 宿主编译。Sylva 当前不支持 macOS，Wasm 也没有专用的目标配置或兼容性承诺。

## 项目结构

- `src/`：编译器 CLI、词法分析、解析、类型检查和代码生成。
- `examples/`：当前可运行的 Sylva 示例。
- `docs/`：语言现状、标准库规划、Windows 开发说明。
- `scripts/`：本地构建脚本。
- `tests/`：端到端 CLI 测试。

## 贡献与安全

请先阅读[贡献指南](CONTRIBUTING.md)、[行为准则](CODE_OF_CONDUCT.md)和[安全策略](SECURITY.md)。变更记录见[更新日志](CHANGELOG.md)。

## 许可证与链接

本项目以 Apache License 2.0 发布，完整文本见 [`LICENSE`](LICENSE)。目前没有第三方 Rust crate 依赖；C 后端使用开发者本机安装的编译器，其许可由使用者自行遵循。

- 仓库主页：<https://github.com/limingnanyue/sylva-language>
- Issues：<https://github.com/limingnanyue/sylva-language/issues>
- Releases：<https://github.com/limingnanyue/sylva-language/releases>
- 更新记录：[CHANGELOG.md](CHANGELOG.md)
- 路线图：[ROADMAP.md](ROADMAP.md)
- 语言现状：[docs/language.md](docs/language.md)
- 标准库状态：[docs/stdlib.md](docs/stdlib.md)
- Windows 说明：[docs/windows.md](docs/windows.md)
