# Sylva

**Read and write like Python, control like Rust, run like C++.**

Sylva 是一门 Windows 优先的静态编译语言。**当前最新正式稳定版是 `v0.2.1`**（Tensor CPU 完整版）：在 `v0.2.0` 的 v0.1 标量语言、借用检查、独立 Windows 工具链、原生 Tensor、形状校验、广播、基础算子、矩阵乘、转置、归约与激活之上，补齐一维向量点积、随机初始化与可复现种子、显式 dtype 转换、基础数学/激活算子及 dtype 上下文传播。`v0.3`（协程调度、模块导入与内置 `sylva.http`）仍处于独立测试分支迭代，尚未纳入稳定版；开发计划见 [`docs/v0.3-plan.md`](docs/v0.3-plan.md)。

## v0.2.1 正式稳定版范围

- `@` 支持一维向量点积 `(K) @ (K) -> f32/f64`，覆盖 `f32` / `f64`、符号维度和已知秩动态维度；空向量返回 `0`，内维不匹配在编译期或运行期给出明确诊断。
- 新增 `randn(d1, d2, ...)` CPU 标准正态初始化与 `set_seed(seed)` 可复现随机序列；未设置种子时每进程由系统熵初始化 xorshift64* PRNG，正态变换使用 Marsaglia polar，不引入额外 crate 或 DLL。
- 新增显式 `to_f32(x)` / `to_f64(x)`，同时支持标量与 Tensor；混用 dtype 时可通过转换参与算术、`@` 和函数调用。
- 新增 Tensor 数学/激活内建 `abs`、`sqrt`、`exp`、`log`、`sigmoid`、`tanh`，与 `relu/silu/softmax` 一起构成完整的 CPU 基础算子集。
- 修复 Tensor dtype 上下文传播：`reshape(full(...))`、带 `f64` 标注的二元表达式、`@` 两侧的转换/字面量推断及 `full` 中的一元 `+/-` 填充值均能正确选择或保留 dtype。
- 新增 `examples/tensor_math.syl`；自动化测试总数增至 40 项（6 项单元/代码生成、16 项编译器/CLI、18 项 Tensor CLI）。

## v0.2.0 更新亮点

- 原生 Tensor 类型：`Tensor[f32, (2, 3)]`、`Tensor[f64, (M, N)]` 与完全动态形状 `Tensor[f32, *]`。
- 嵌套数值列表张量字面量；`zeros`、`ones`、`full`、`reshape` 创建/变形内建。
- 逐元素 `+ - * /`、一元 `-`、复合赋值 `+= -= *= /=`，支持 NumPy 风格广播及 Tensor-标量运算。
- `@` 矩阵乘（二维矩阵及一维向量/二维矩阵组合）、`.T` 二维转置。
- `sum`、`mean`、`relu`、`silu`、`softmax`（最后一维，减最大值稳定实现）。
- 静态/动态形状分析：静态维度在 `check` 阶段报错，动态形状在运行时输出 `Sylva tensor runtime error` 并以状态码 1 退出。
- 默认 Rust 后端 CPU 运行时：row-major 连续 `Vec<f32>` / `Vec<f64>`；Tensor 数据缓冲与形状元数据通过不可变 `Rc` 共享，赋值、传参、返回与 `reshape` 仅增加引用计数，写入运算生成新缓冲以保持值语义。
- 常见“矩阵 + 行偏置 / 向量”连续循环广播使用无坐标推进快路径；大矩阵转置采用分块访问，矩阵乘按 8 行输出块复用右侧矩阵行，`relu` 按 IEEE 语义保留 `NaN`。
- Windows 发布包在 PowerShell 7 下使用 `SmallestSize` 压缩，较测试预发布基线缩小约 5 MB；编译失败时不会在用户目录遗留 `.rcgu.o` 等中间文件，也不会破坏已有 `.exe` / `.pdb`。
- `examples/tensor_demo.syl` 完整 MLP 前向 Demo；`bench/` 提供矩阵乘、值复制、函数传参/返回、广播与分块转置 5 组可复现 CPU 基线。
- 原有 v0.1 标量语言、区域借用检查、raw string、f-string、`.exe` + `.pdb` 与可选 C11 后端全部保留；C11 后端遇到 Tensor 时返回明确的不支持诊断。

`v0.2.1` 是当前最新正式稳定版，上一稳定版本 `v0.1.1` 与 `v0.2.0` 继续保留供已有项目使用。v0.2 系列的稳定范围是 `f32` / `f64` CPU Tensor 与 v0.1 标量语言，不包含设备后端、自动微分或模块系统；`v0.3` 的协程、模块导入与 `sylva.http` 不在本正式版内。

## 下载与使用（Windows x64）

Windows x64 用户可下载当前最新正式稳定版 [v0.2.1 正式发布页](https://github.com/limingnanyue/sylva-language/releases/tag/v0.2.1)：

- `sylva-0.2.1-windows-x64.zip`：独立可用的编译器、Tensor CPU 运行时与内置编译工具链。
- `sylva-0.2.1-windows-x64.zip.sha256`：压缩包 SHA-256。
- `sylva-0.2.1-source.zip` / `.tar.gz`：正式版源码归档与校验文件。

解压后无需安装 Rust、Cargo、Visual Studio 或 Windows SDK：

```powershell
.\sylva.exe --version
.\sylva.exe check .\examples\tensor_demo.syl
.\sylva.exe run .\examples\tensor_demo.syl
.\sylva.exe run .\examples\language_tour.syl
```

上一稳定版本仍可查看 [v0.2.0 Release](https://github.com/limingnanyue/sylva-language/releases/tag/v0.2.0) 与 [v0.1.1 Release](https://github.com/limingnanyue/sylva-language/releases/tag/v0.1.1)。

## Tensor 快速上手

```sylva
let x: Tensor[f32, (2, 3)] = [[1, 2, 3], [4, 5, 6]]
let w: Tensor[f32, (3, 2)] = [[1, 0], [0, 1], [1, 1]]
let bias: Tensor[f32, (2)] = [1, 2]

let hidden = relu(x @ w + bias)
print(hidden)
print(hidden.T)
print(sum(hidden), mean(hidden))

let probabilities = softmax([[0.0, 0.0], [0.0, 1.0]])
print(probabilities)
```

打印采用稳定的可读格式：

```text
tensor<f32, (2, 2)>
[[5, 7],
 [11, 13]]
```

一维向量点积直接返回与 Tensor dtype 一致的标量；`randn(3, 2)` 生成标准正态分布的 CPU Tensor；`set_seed` 可固定随机序列，`to_f32`/`to_f64` 可显式转换 dtype：

```sylva
let score: f32 = [1, 2, 3] @ [4, 5, 6]     # 32
set_seed(2026)
let weights: Tensor[f32, (3, 2)] = randn(3, 2)
let normalized = tanh(to_f64([-1.0, 0.0, 1.0]))
print(weights, normalized)
```

`randn` 默认在每次进程启动时从系统熵源初始化随机状态；调用 `set_seed` 后，随后的 `randn` 序列可复现。`abs/sqrt/exp/log/sigmoid/tanh` 与 `relu/silu/softmax` 共同提供 CPU 基础数学与激活算子。

完整 Tensor 语法、dtype 规则、广播/矩阵乘规则和动态形状错误行为见[语言手册](docs/language.md)，v0.2 范围与实现记录见 [docs/v0.2-plan.md](docs/v0.2-plan.md)。

## v0.1 基础能力（保留）

- 缩进语法、`#`/`/* ... */` 注释、UTF-8/BOM 与 Unicode 标识符。
- `i32`、`i64`、`u32`、`u64`、`f32`、`f64`、`bool`、`string`、`void`。
- 函数、递归、`if/elif/else`、`while`、带步长的 `range`、`break`、`continue`。
- `&T` / `&mut T`、解引用读写、函数引用参数、重借用与 NLL 风格借用检查。
- 转义字符串、raw string、f-string、十进制/十六进制/八进制/二进制整数。
- Windows 默认生成原生 `.exe` 与 `.pdb`；可选 C11 后端与 `--emit-c`（Tensor 仅支持默认 Rust 后端）。

## 从源码构建

需要 Rust stable 与 Cargo：

```powershell
./scripts/build.ps1
# 或
cargo build --release
```

本地质量门禁：

```powershell
cargo fmt --check
cargo clippy --all-targets -- -D warnings
cargo test
cargo build --release
```

Windows 发布包：

```powershell
pwsh -NoProfile -File .\scripts\package-windows.ps1
```

脚本会打包编译器与最小 Rust 工具链子集，并在清空 Rust/Cargo/MSVC 环境变量的纯系统 `PATH` 下解压验证标量示例和 Tensor Demo。

## 平台支持

- **Windows x64**：主要支持与发布目标，生成 `.exe` 与 `.pdb`。
- **Linux x64**：源码构建与 CI 验证；不提供独立 Linux 二进制发布包。
- **macOS / Wasm**：v0.2 不支持。

详见 [docs/targets.md](docs/targets.md) 与 [docs/windows.md](docs/windows.md)。

## v0.2 已实现范围与边界

- Tensor 仅支持 `f32` 与 `f64`；整数/布尔 Tensor、稀疏张量、复杂切片与视图别名尚未实现。
- Tensor/随机运算仅支持默认 Rust CPU 后端；可选 C11 后端会返回明确诊断。
- `.T` 仅支持二维 Tensor；`@` 支持 1D×1D 点积、2D×2D、1D×2D、2D×1D，不支持高维批量矩阵乘。一维点积要求两侧静态秩为 1（维度本身可为符号或运行期动态）；完全未知秩 `Tensor[f32, *]` 的 `@` 仍按动态 Tensor 结果处理，运行期若实际为两个向量会明确拒绝标量点积。
- 尚未实现 GPU/NPU、`backward` 自动微分、算子融合、MLIR/LLVM 内建后端、设备参数、Wasm、GUI、数据库、FFI、包管理与 LSP。`v0.3` 规划的协程、模块导入与 HTTP 能力不在 `v0.2.1` 稳定版内；`v0.2.1` 不提供 `import`、`spawn`/`await` 或 `sylva.http`。
- 编译器仍由 Rust 引导实现；中长期目标为 Sylva 自举与 LLVM/MLIR 后端。

完整限制见[更新日志](CHANGELOG.md)与[语言手册](docs/language.md)。

## 项目结构

- `src/`：词法/解析、Tensor AST 与形状代数、类型/借用检查、Rust/C 代码生成、CPU Tensor 运行时。
- `examples/`：`hello.syl`、`language_tour.syl`、`tensor_demo.syl`、`tensor_math.syl`。
- `bench/`：CPU Tensor 性能基线。
- `tests/`：v0.1 标量 CLI 回归与 v0.2 Tensor CLI 测试（共 40 项）。
- `docs/`：语言手册、v0.2/v0.3 计划、平台、标准库状态、自举与发布清单。
- `scripts/`：构建与 Windows 发布包脚本。

## 贡献、安全与许可证

请先阅读[贡献指南](CONTRIBUTING.md)、[行为准则](CODE_OF_CONDUCT.md)与[安全策略](SECURITY.md)。变更记录见[更新日志](CHANGELOG.md)，方向见[路线图](ROADMAP.md)。

Sylva 源码以 Apache License 2.0 发布，完整文本见 [`LICENSE`](LICENSE)。Windows 发布包含未修改的 Rust 工具链子集，其许可证与声明见 [`THIRD_PARTY_NOTICES.md`](THIRD_PARTY_NOTICES.md) 与包内 `licenses/`。

- 仓库主页：<https://github.com/limingnanyue/sylva-language>
- Releases：<https://github.com/limingnanyue/sylva-language/releases>
- Issues：<https://github.com/limingnanyue/sylva-language/issues>
