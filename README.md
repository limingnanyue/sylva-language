# Sylva

**Read and write like Python, control like Rust, run like C++.**

Sylva 是一门 Windows 优先的静态编译语言。v0.1.1 提供可独立使用的 Windows x64 工具链：解压后即可检查、编译并运行 Sylva 程序，生成原生 `.exe` 与 PDB 调试符号，无需另外安装 Rust、Cargo 或 Visual Studio。

## v0.1.1 已实现

- 缩进敏感语法、`#` 行注释、可嵌套 `/* ... */` 块注释与 UTF-8/BOM 源码。
- `i32`、`i64`、`u32`、`u64`、`f32`、`f64`、`bool`、`string`、`void` 类型，以及 `&T` / `&mut T` 引用。
- 局部变量类型推断、上下文数值字面量、范围检查与安全的数值提升。
- 十进制、十六进制、八进制、二进制整数，下划线分隔，浮点数，转义字符串、raw string 和 f-string。
- `def`、`return`、`if/elif/else`、`while`、`for ... in range(...)`（含正负步长）、`break`、`continue`。
- 变量与解引用赋值、算术/比较/逻辑运算、复合赋值、函数调用与递归。
- 基于活跃性分析的区域借用检查：共享借用、独占可变借用、临时借用、重借用与 NLL 风格的借用结束。
- Windows 默认 Rust 后端生成原生 `.exe` 与 PDB；可选 C11 后端与 `--emit-c` 源码导出。
- 面向正常程序、错误路径与便携工具链的自动化测试和发布脚本。

## 下载与使用

Windows x64 用户请前往 [v0.1.1 Release](https://github.com/limingnanyue/sylva-language/releases/tag/v0.1.1) 下载：

- `sylva-0.1.1-windows-x64.zip`：独立可用的编译器与内置编译工具链。
- `sylva-0.1.1-windows-x64.zip.sha256`：压缩包 SHA-256 校验值。
- `sylva-0.1.1-source.zip` / `.tar.gz`：对应版本的源码归档。

解压后无需安装步骤，在解压目录打开终端即可：

```powershell
.\sylva.exe --version
.\sylva.exe check .\examples\hello.syl
.\sylva.exe build .\examples\hello.syl -o .\hello.exe
.\sylva.exe run .\examples\language_tour.syl
```

`run` 会生成可执行文件并运行它。Windows 下默认同时输出同名的 `.pdb` 调试符号。

## 快速上手

```sylva
def inc(p: &mut i64) -> void:
    *p += 1

def sum_to(limit: i64) -> i64:
    let total = 0
    for i in range(1, limit):
        if i == 3:
            continue
        total += i
    return total

let count = 2
inc(&mut count)

let pointer = &mut count
*pointer += 10
inc(pointer)

print(f"count={count}; sum={sum_to(count)}")
```

上面的程序输出 `count=14; sum=88`。更多示例见 [`examples/`](examples/README.md)，完整语法与类型规则见[语言手册](docs/language.md)。

## 从源码构建

需要 Rust stable 工具链与 Cargo。Windows 是主要验证平台，Windows 构建默认静态链接 C 运行库，避免单独依赖 VC++ 可再发行组件。

```powershell
./scripts/build.ps1
# 或
cargo build --release
```

源码构建的编译器位于 `target/release/sylva.exe`。生成 Sylva 程序时，Windows 默认后端需要本机 `rustc` 以及同版本工具链自带的 `rust-lld.exe`；Linux 使用本机 `rustc`。正式 Windows 发布包已内置编译所需的最小工具链子集，因此终端用户不需要自行安装。

可选命令与后端：

```powershell
target\release\sylva.exe check examples\hello.syl
target\release\sylva.exe build examples\hello.syl -o hello.exe
target\release\sylva.exe run examples\hello.syl
target\release\sylva.exe build examples\hello.syl --emit-c -o hello.c
target\release\sylva.exe run examples\hello.syl --cc cl -o hello-c.exe
```

## 平台支持

- **Windows x64**：主要支持与发布目标，生成 `.exe` 和 PDB。
- **Linux x64**：用于宿主编译器开发与 CI 验证；不提供独立 Linux 发布包。
- **macOS / Wasm**：v0.1 不支持，也不在 v0.1 兼容性承诺内。

详见[编译目标](docs/targets.md)与 [Windows 说明](docs/windows.md)。

## v0.1 边界

v0.1 是基础语言原型里程碑，不是完整 PRD 的终点。当前尚未实现模块/导入系统、集合与索引、`struct`/`enum`/`match`、泛型、`own`、`unsafe`、FFI、异步、标准库模块、Tensor、GUI、HTTP、Wasm、LSP 与测试框架。当前 Rust 编译器是引导实现，中长期计划迁移到自举实现与 LLVM/MLIR 后端。

语言范围见[语言现状](docs/language.md)，后续计划见[路线图](ROADMAP.md)。

## 项目结构

- `src/`：Rust 引导编译器、词法/语法分析、类型检查、借用检查与代码生成。
- `examples/`：可直接运行的语言示例。
- `docs/`：语言、标准库、平台、自举与发布说明。
- `scripts/`：构建与 Windows 发布包脚本。
- `tests/`：端到端 CLI 与编译器回归测试。
- `.github/`：CI 与 Issue/PR 模板。

## 贡献、安全与许可证

请先阅读[贡献指南](CONTRIBUTING.md)、[行为准则](CODE_OF_CONDUCT.md)和[安全策略](SECURITY.md)。变更记录见[更新日志](CHANGELOG.md)。

Sylva 源码以 Apache License 2.0 发布，完整文本见 [`LICENSE`](LICENSE)。Windows 发布包内含未修改的 Rust 工具链子集，其许可证与声明见 [`THIRD_PARTY_NOTICES.md`](THIRD_PARTY_NOTICES.md) 以及发布包内 `licenses/` 目录。

- 仓库主页：<https://github.com/limingnanyue/sylva-language>
- Issues：<https://github.com/limingnanyue/sylva-language/issues>
- Releases：<https://github.com/limingnanyue/sylva-language/releases>
- 更新记录：[CHANGELOG.md](CHANGELOG.md)
- 路线图：[ROADMAP.md](ROADMAP.md)
- 语言手册：[docs/language.md](docs/language.md)
- 标准库状态：[docs/stdlib.md](docs/stdlib.md)
- Windows 说明：[docs/windows.md](docs/windows.md)
