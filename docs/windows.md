# Windows 使用与开发说明

Windows x64 是 Sylva v0.1.1 的一等支持平台。GitHub Release 提供解压即用的 `sylva-0.1.1-windows-x64.zip`。

## 终端用户：使用发布包

1. 下载并校验 `sylva-0.1.1-windows-x64.zip` 及其 `.sha256` 文件。
2. 解压到任意包含普通字符或 Unicode/空格路径的目录。
3. 在该目录打开 PowerShell 或命令提示符：

```powershell
.\sylva.exe --version
.\sylva.exe check .\examples\hello.syl
.\sylva.exe build .\examples\hello.syl -o .\hello.exe
.\sylva.exe run .\examples\language_tour.syl
```

不需要单独安装 Rust、Cargo、Visual Studio 或 Windows SDK。发布包根目录包含编译器 `sylva.exe`，`tools/bin/` 与 `tools/lib/` 包含生成原生程序所需的固定版本 Rust 工具链子集：

- `rustc.exe`、`rustc_driver-*.dll`：将编译器生成的临时 Rust 源码静态编译为原生程序。
- `rust-lld.exe`：PE/COFF 链接器，不依赖 MSVC `link.exe`。
- `libcore`、`liballoc`、`libcompiler_builtins` 的 `.rlib` / `.rmeta`：生成程序所需的 `no_std + alloc` 运行时。
- `licenses/`：Rust/LLVM 与相关库的许可证原文及版本说明。

默认后端生成的程序只链接 Windows 系统自带的 `kernel32.dll`，并输出同名的 `.exe` 与 `.pdb`。编译器会为生成的程序设置 UTF-8 控制台代码页，支持中文源码、Unicode 标识符与中文输出。

校验压缩包：

```powershell
Get-FileHash .\sylva-0.1.1-windows-x64.zip -Algorithm SHA256
Get-Content .\sylva-0.1.1-windows-x64.zip.sha256
```

## 从源码构建编译器

需要 Rust stable 工具链、Cargo 与 Windows x64 MSVC 目标：

```powershell
scripts\build.ps1
# 或
cargo build --release
```

Windows 下 `.cargo/config.toml` 默认使用 `+crt-static` 静态链接 C 运行库。源码构建的 `target\release\sylva.exe` 在编译 Sylva 程序时会查找：

1. `SYLVA_RUSTC` 指定的 `rustc`；
2. 与 `sylva.exe` 同级的 `tools\bin\rustc.exe`（发布包布局）；
3. `RUSTC` 环境变量；
4. `PATH` 中的 `rustc.exe`。

同时查找 `rust-lld.exe`：`SYLVA_RUST_LLD`、`rustc.exe` 同目录、或 `rustc --print sysroot` 下 `lib\rustlib\<host>\bin\rust-lld.exe`。常规 rustup 工具链自带兼容的 `rust-lld.exe`。

## 可选 C11 后端

`--emit-c` 只导出 C 源码，不需要 C 编译器。`--cc <compiler>`（或 `SYLVA_CC` / `CC`）可改用本机 C 编译器：

```powershell
.\sylva.exe build .\examples\hello.syl --emit-c -o .\hello.c
# 在已加载 MSVC 开发环境的终端中：
.\sylva.exe build .\examples\hello.syl --cc cl -o .\hello-c.exe
```

支持 `cl.exe`、`clang-cl.exe` 及类 Unix `clang`/`gcc` 参数形式。C 后端是 v0.1 的辅助能力，默认 Rust 后端才是发布包的主路径；C 后端尚未进行不同编译器版本之间的完整语义一致性认证，并沿用 C 编译器对函数实参/二元操作数的求值顺序。涉及同一变量副作用且依赖顺序的程序请使用默认 Rust 后端。

## 已知平台边界

- v0.1 面向现代 64 位 Windows（开发与发布验证环境为 Windows Server 2025 / Windows 11 兼容内核）；不承诺 Windows 7/8 等已停止支持的旧系统。
- 不提供 ARM64 Windows、32 位 x86、macOS 或 Wasm 产物。
- 暂不支持窗口程序子系统（GUI）；生成程序为控制台程序。
- 反病毒软件可能对刚生成但尚未签名的 `.exe` 进行扫描；本项目未对发布包做代码签名。
