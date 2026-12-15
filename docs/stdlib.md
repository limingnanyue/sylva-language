# 标准库状态（v0.1.1）

v0.1.1 尚未提供可 `import` 的 `.syl` 标准库源码，也没有模块导入系统。当前由编译器与生成运行时内建：

| 能力 | 语法 | 说明 |
| --- | --- | --- |
| 控制台输出 | `print(...)` | 支持空格分隔多参数、布尔/数值/字符串显示、换行 |
| 区间循环 | `for i in range(...)` | `range(end)`、`range(start, end)`、`range(start, end, step)`，循环变量为 `i64` |
| 字符串格式化 | `f"..."` | 支持 `{}` 插值与 `{{` / `}}` 转义 |
| 核心内存/格式化运行时 | 自动生成 | Windows 默认后端嵌入 `no_std + alloc` 运行时；C 后端生成 `sv_format` 等辅助代码 |

发布包中不包含可导入的“伪标准库”文件；内置运行时随每个生成程序静态编入。

## 规划中的模块边界（API 未稳定）

| 模块 | 计划内容 | 状态 |
| --- | --- | --- |
| `sylva.core` | 字符串、迭代器、容器和基础工具 | 规划中 |
| `sylva.io` / `sylva.os` | 文件、流、环境变量和进程 | 规划中 |
| `sylva.ffi` | C 函数导入与导出 | 规划中 |
| `sylva.http` / `sylva.task` / `sylva.db` | HTTP、协程任务和数据库 | 规划中 |
| `sylva.tensor` / `sylva.nn` / `sylva.device` | 张量、自动微分和设备 | 规划中 |
| `sylva.gui` / `sylva.web.dom` | 原生界面和 Wasm DOM 绑定 | 规划中 |
| `sylva.win32` | 可选 Windows API 封装 | 规划中 |

标准库源码、API 文档与兼容性政策会在模块导入与包格式稳定后加入仓库。
