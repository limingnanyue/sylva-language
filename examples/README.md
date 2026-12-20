# 示例

- [`hello.syl`](hello.syl)：最小函数、`for range`、条件与 f-string 示例。
- [`language_tour.syl`](language_tour.syl)：v0.1 语言导览，展示引用与借用、可变解引用赋值、函数、分支、正负步长、f-string 与 raw string。
- [`tensor_demo.syl`](tensor_demo.syl)：v0.2 Tensor CPU Demo，使用符号形状函数、`@` 矩阵乘、广播、`silu` 与 `softmax` 完成一个小型 MLP 前向计算。
- [`tensor_math.syl`](tensor_math.syl)：展示显式 `f32`/`f64` 转换、`sqrt/abs/sigmoid/tanh/exp/log` 与可复现 `set_seed` + `randn`。
- [`http_hello.syl`](http_hello.syl)：v0.3 最小 Web 服务：`GET /` 返回 `Hello Sylva`，`GET /health` 返回 `ok` 并附带 `X-Sylva-Health: ok` 响应头。
- [`http_routes.syl`](http_routes.syl)：v0.3 路由示例：GET/POST、查询串 `req.query`、请求头 `req.header(...)`、请求体 `req.body`、URI 百分号解码、`server.max_body`/`server.timeout_ms` 配置与 `shutdown` 路由。
- [`tasks_demo.syl`](tasks_demo.syl)：v0.3 协程示例：`spawn`/`await`、`yield_now`、`sleep_ms`、Tensor 任务与分离任务的结果。

在仓库根目录或 Windows 发布包解压目录中运行：

```powershell
.\sylva.exe check .\examples\language_tour.syl
.\sylva.exe run .\examples\language_tour.syl
.\sylva.exe check .\examples\tensor_demo.syl
.\sylva.exe run .\examples\tensor_demo.syl
.\sylva.exe run .\examples\tasks_demo.syl
.\sylva.exe build .\examples\http_hello.syl -o .\http_hello.exe
```

`http_hello.syl` 与 `http_routes.syl` 的 `run`/`build` 会启动服务器并阻塞，直到进程被终止或调用 `server.shutdown()`；`http_hello.syl` 默认监听 `127.0.0.1:8080`，`http_routes.syl` 为 `127.0.0.1:8080`。启动后可在另一终端访问 `http://127.0.0.1:8080/` 与 `/health`，示例用完后终止服务器进程即可。`bench/tensor_matmul.syl` 提供 128×128 `f32` 矩阵乘 CPU 基线。TLS/HTTPS、WebSocket、模板引擎、GUI、Wasm 与自动微分示例将在对应语言里程碑和标准库实现后加入。