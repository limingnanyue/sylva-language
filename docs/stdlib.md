# 标准库状态（v0.2.1 正式稳定版）

`v0.2.1` 是当前最新正式稳定版（Tensor CPU 完整版）。v0.2 系列不提供可 `import` 的 `.syl` 标准库源码，也没有模块导入系统；`v0.3` 的 `sylva.http` 与协程仍为开发中能力，不属于本稳定版。当前由编译器与生成运行时内建：

| 能力 | 语法 | 说明 |
| --- | --- | --- |
| 控制台输出 | `print(...)` | 支持空格分隔多参数、标量/字符串/Tensor 显示与换行 |
| 区间循环 | `for i in range(...)` | `range(end)`、`range(start, end)`、`range(start, end, step)`，循环变量为 `i64` |
| 字符串格式化 | `f"..."` | 支持 `{}` 插值与 `{{` / `}}` 转义，可插入 Tensor 的 Display |
| Tensor 构造 | `zeros`、`ones`、`full`、`randn` | 按维度参数创建 `f32`/`f64` CPU Tensor，默认 `f32`；`randn` 生成标准正态样本 |
| 随机种子 | `set_seed(seed)` | 锁定当前进程随机序列，同一种子的随后 `randn` 调用可复现 |
| dtype 转换 | `to_f32(x)`、`to_f64(x)` | 支持数值标量与 Tensor；Tensor 保持形状和动态维度 |
| Tensor 变形 | `reshape` | 保持源 dtype 与元素总数，静态/动态形状校验 |
| Tensor 矩阵/点积 | `@` | 2D 矩阵乘、1D×2D、2D×1D；一维 `(K) @ (K)` 返回与 dtype 一致的标量 |
| Tensor 数学/激活 | `abs`、`sqrt`、`exp`、`log`、`sigmoid`、`tanh`、`relu`、`silu`、`softmax` | 保持形状与 dtype；`softmax` 沿最后一维稳定计算 |
| Tensor 归约 | `sum`、`mean` | 返回与 Tensor dtype 一致的标量；空 Tensor `mean` 运行期报错 |
| 核心运行时 | 自动生成 | Windows 默认后端嵌入 `no_std + alloc` 标量与 Tensor 运行时；Linux 使用同源 `std` 运行时；C 后端提供 `sv_format` 等标量辅助代码 |

发布包中不包含可导入的“伪标准库”文件；内置运行时随每个生成程序静态编入。

## 规划中的模块边界（API 未稳定）

| 模块 | 计划内容 | 状态 |
| --- | --- | --- |
| `sylva.core` | 字符串、迭代器、容器和基础工具 | 规划中 |
| `sylva.io` / `sylva.os` | 文件、流、环境变量和进程 | 规划中 |
| `sylva.ffi` | C 函数导入与导出 | 规划中 |
| `sylva.http` / `sylva.task` / `sylva.db` | HTTP、协程任务和数据库 | 规划中（`sylva.http` 与协程任务尚未纳入 v0.2.1 稳定版） |
| `sylva.tensor` | 张量扩展算子、随机初始化与设备管理 | v0.2.1 以编译器内建提供 CPU Tensor、一维点积、`randn`/`set_seed`、dtype 转换与基础数学算子；模块导入和设备管理 API 规划中 |
| `sylva.nn` / `sylva.device` | 神经网络层、损失、设备枚举与流同步 | 规划中 |
| `sylva.gui` / `sylva.web.dom` | 原生界面和 Wasm DOM 绑定 | 规划中 |
| `sylva.win32` | 可选 Windows API 封装 | 规划中 |

标准库源码、API 文档与兼容性政策会在模块导入与包格式稳定后加入仓库。v0.3 计划以编译器内置模块实现 `sylva.http`、任务调度与路由，详见 [`v0.3-plan.md`](v0.3-plan.md)；该计划尚未发布稳定版。
