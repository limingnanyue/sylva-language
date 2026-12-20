# 标准库状态（v0.3 `0.3.0-test.1` 测试预发布）

**`v0.2.1` 是当前最新正式稳定版**（Tensor CPU 完整版），其稳定范围不含模块导入或协程。本分支处于 `v0.3` 的 `0.3.0-test.1` 测试预发布：v0.3 首次提供可 `import` 的编译器内置模块 `sylva.http` 与协程任务内建，仍然没有可从磁盘导入的 `.syl` 标准库源码，没有通用包解析器。下表列出本分支编译器与生成运行时内建的全部能力：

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
| 轻量协程（v0.3） | `spawn(expr)`、`await(task)`、`raise(message)`、`sleep_ms(ms)`、`yield_now()` | 单线程协作式调度；`spawn` 返回 `Task[T]`，`await` 取回结果或传播失败；详见[语言手册第 8 节](language.md#8-协程任务v03) |
| HTTP 服务（v0.3） | `import sylva.http` / `import sylva.http as http` / `from sylva.http import Request, Response, Server, server` | 编译器内置模块：静态路由、`server.listen`、请求/响应访问器、HTTP/1.1 解析与错误状态；详见[语言手册第 9 节](language.md#9-sylvahttp-服务库v03) |
| 核心运行时 | 自动生成 | Windows 默认后端嵌入 `no_std + alloc` 标量、Tensor、fiber 协程与 Winsock HTTP 运行时；Linux 使用同源 `std` 运行时（`ucontext` + 宿主网络）；C 后端仅支持标量并提供 `sv_format` 等辅助代码 |

发布包中不包含可导入的“伪标准库”文件；内置模块与运行时随每个生成程序静态编入。

## v0.3 内置模块 `sylva.http` 导出

| 导出 | 类别 | 说明 |
| --- | --- | --- |
| `Request` | 类型 | 服务器传入的请求；只能读取属性/调用访问器，不能由用户构造 |
| `Response` | 类型/构造器 | `Response(status=200, body="...")`、`Response(status=200, body_hex="...")` 或位置参数 `Response(200, "...")` |
| `Server` | 类型 | 服务器类型；用户代码使用零大小单例 `server`，不能 `Server()` 实例化 |
| `server` | 值（单例） | `route`、`listen`、`shutdown`、`reset`、`debug_exchange`、`routes`、`max_body`、`timeout_ms`、`keepalive`、`shutdown` |
| `Request` 访问器 | — | `method`、`path`、`query`、`version`、`target`、`peer`、`body`、`body_hex`、`body_len`、`header(name)`、`get_header(name)` |
| `Response` 访问器 | — | `status`、`body`、`body_hex`、`body_len`、`header(name)`、`set_header(name, value)`、`with_header(name, value)` |

签名、类型规则、HTTP 状态码与上限见[语言手册第 9 节](language.md#9-sylvahttp-服务库v03)。`sylva.task` 没有单独的模块：协程内建直接由编译器提供。

## 规划中的模块边界（API 未稳定）

| 模块 | 计划内容 | 状态 |
| --- | --- | --- |
| `sylva.http` | HTTP/1.1 服务库：请求/响应、静态路由、大小限制与超时 | **v0.3 `0.3.0-test.1` 已提供**（编译器内置模块，见上） |
| `sylva.core` | 字符串、迭代器、容器和基础工具 | 规划中 |
| `sylva.io` / `sylva.os` | 文件、流、环境变量和进程 | 规划中 |
| `sylva.ffi` | C 函数导入与导出 | 规划中 |
| `sylva.db` | 数据库客户端与连接池 | 规划中 |
| `sylva.tensor` | 张量扩展算子、随机初始化与设备管理 | CPU Tensor、一维点积、`randn`/`set_seed`、dtype 转换与基础数学激活以编译器内建提供；可导入模块与设备管理 API 规划中 |
| `sylva.nn` / `sylva.device` | 神经网络层、损失、设备枚举与流同步 | 规划中 |
| `sylva.gui` / `sylva.web.dom` | 原生界面和 Wasm DOM 绑定 | 规划中 |
| `sylva.win32` | 可选 Windows API 封装 | 规划中 |

标准库源码、API 文档与兼容性政策会在模块系统扩展到磁盘模块与包格式后加入仓库。v0.3 的范围与验收见 [`v0.3-plan.md`](v0.3-plan.md)。