# 标准库状态

当前仓库尚未提供可导入的 Sylva 标准库源码。编译器原型只提供内建 `print(...)`，由后端映射到宿主输出函数。

以下是计划中的模块边界，API 尚未稳定：

| 模块 | 计划内容 | 状态 |
| --- | --- | --- |
| `sylva.core` | 字符串、迭代器、容器和基础工具 | 规划中 |
| `sylva.io` / `sylva.os` | 文件、流、环境变量和进程 | 规划中 |
| `sylva.ffi` | C 函数导入与导出 | 规划中 |
| `sylva.http` / `sylva.task` / `sylva.db` | HTTP、协程任务和数据库 | 规划中 |
| `sylva.tensor` / `sylva.nn` / `sylva.device` | 张量、自动微分和设备 | 规划中 |
| `sylva.gui` / `sylva.web.dom` | 原生界面和 Wasm DOM 绑定 | 规划中 |
| `sylva.win32` | 可选 Windows API 封装 | 规划中 |

标准库源码、API 文档和兼容性政策会在模块导入与包格式稳定后加入仓库。
