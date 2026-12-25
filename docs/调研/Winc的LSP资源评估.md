# Winc 的 LSP 资源评估

调研于 2026-12-19。问题是启用 LSP 后，Winc 的内存和响应速度能否支持 ZJ 本轮引入语言服务器。上游证据限定在 [Winc `dev` 快照 `7c660e1`](https://github.com/DEEIX-AI/Winc/tree/7c660e165bdc1d4ed9f983a41e2d61369dea1816)（2026-12-18 UTC）。以下为公开源码静态核对，未运行 Winc。

**结论：本轮不接入常驻 LSP，也不让 F12 自动拉起服务器。** 已就绪时跳转很快；问题在于服务器第一次解析依赖的成本，以及关联标签打开后是否一直保留索引。Winc 主要让没有使用 LSP 的用户不必支付这笔开销，并没有消除启用后的成本。下方实测是 ZJ 现有构建和两个独立服务器的本地测量，不是 Winc 整机实测。

## 本机复核：把编辑器和语言服务器分开测

2026-12-19，M5 Pro、macOS 27.2.1、arm64，ZJ 仓库 `daf194c`。用本地已有 `target/dist/workspace-editor`（SHA-256 `fc4115932b7693dbc82f7495c9b6dc7a491232743328f3ca9063922113424b5f`，未重编）开一个 Go 项目和 `main.go`，隔离设置和会话。[`measure_idle`](../../tools/measure_budget.py#L235-L268) 加载后静置 10 秒再采 10 秒，输出 `59.819136 MB`、单核 CPU p95 `0.012588883998292704%`。这是未做符号跳转的单窗口参考，不是所有项目的固定底数。

[现行门禁](../../CLAUDE.md#L19-L32)为单窗口空闲目标 70 MB、上限 100 MB。以这一次基线估算，离目标还有 **10.2 MB**，离上限 **40.2 MB**。按[开发说明](../../轻量代码编辑器开发说明.md#L291)计入应用启动的 LSP 进程。下面仅列**额外的语言服务器进程树**，不包含 ZJ、Winc 或测试客户端；不能把两个独立测量的中位数直接当成整机实测。

| 服务器与输入 | 启动至首次正确定义 ms | 重复请求 p95 ms | 采样峰值 MB | 保持打开空闲 MB | 关文件后 MB |
| --- | ---: | ---: | ---: | ---: | ---: |
| gopls，最小 | 593 | 0.12 | 53.8 | 39.2 | 39.7 |
| gopls，标准库，两轮 | 610 / 573 | 0.31 / 0.14 | 433.6 / 456.0 | 433.6 / 455.9 | 433.1 / 455.9 |
| gopls，标准库，调低资源 | 1204 | 14.96 | 259.9 | 256.9 | 224.7 |
| clangd，最小 | 45 | 0.10 | 105.6 | 67.1 | 25.1 |
| clangd，标准库，两轮 | 320 / 237 | 0.10 / 0.09 | 144.7 / 145.0 | 38.3 / 104.6 | 38.0 / 49.9 |
| clangd，标准库，调低资源 | 318 | 0.10 | 144.5 | 49.4 | 38.6 |

8 次长连接试验的空闲单核 CPU p95 均为 `0.000%`（三位小数），不代表初始索引没有 CPU 开销。clangd 两次空闲占用相差较大，**不能以最低值判定稳定达标**。这些是小型受控试验，不能据此估算所有语言。未安装可直接使用的 `rust-analyzer`、Pyright 和 TypeScript LSP，未联网安装、未测实际业务仓库或多工作区并发。

### 测量方法与参数

- 自写临时 stdio 客户端，`python3 -IB probe.py go-min go-std cpp-min cpp-std` 和 `python3 -IB probe.py go-tuned-std cpp-tuned-std go-std cpp-std`。每例启动新进程、临时根和独立 HOME、缓存，`sandbox-exec` 禁网，Go 禁用代理、校验库联网及工具链自动下载，不清机器的文件页缓存。客户端不计入服务器用量。系统 Python 隔离模式初次报 `ModuleNotFoundError: No module named 'sample_resources'`，显式指定本仓库 `tools/` 后重跑，两批均 exit 0。
- 每例均为两个源码文件，主文件调用另一文件的 `Twice(42)`。Go 1.24.4、gopls v0.23.0：标准库组再引用 `net/http.MethodGet` 和 `encoding/json.Valid`。Apple clangd 21.0.0，C++17：标准库组再声明 `std::unordered_map<std::string, std::vector<int>>`，仅用 `compile_flags.txt`。没有外部包或用户代码。
- `initialize → initialized → didOpen → textDocument/definition`，首次耗时自创建进程前算起，随后同一位置再查 20 次，每次断言目标 URI 和行号，未计编辑器渲染。第 10–20 秒取空闲中位值，`didClose` 后第 5–8 秒再取中位值，然后 `shutdown → exit`。[`didClose`](https://github.com/microsoft/language-server-protocol/blob/gh-pages/_specifications/lsp/3.17/textDocument/didClose.md) 只表示内容所有权变化，并不承诺释放索引。此处没有等待 Winc 的 5 分钟回收期。
- 复用 ZJ 的[进程树、`proc_pid_rusage` 和物理内存口径](../../tools/measure_budget.py#L64-L104)，每约 200 ms 汇总同时存活进程的 `phys_footprint`，1 MB = 10⁶ 字节；CPU 按同一进程相邻样本的时间差与 Mach 时基换算。短命子进程和瞬时峰值可能漏采。p95 为排序后第 `ceil(0.95 n)` 个值。
- Go 调低组设置 `GOMEMLIMIT=48MiB`、`GOMAXPROCS=2`，配置回复 `diagnosticsTrigger=Save`、`staticcheck=false`、`expandWorkspaceToModule=false`。这组设置一并改变，不能把某个差值归因于单项。按 [Go 官方 GC 指南](https://go.dev/doc/gc-guide#Memory_limit)，内存限制是软目标，并非进程树物理内存上限。此版本 `gopls api-json` 报告 `memoryMode: obsolete, no effect`，不能靠它省内存。clangd 调低组用 `-j=1 --background-index=false --clang-tidy=false --pch-storage=disk`；[禁用后台索引](https://clangd.llvm.org/config#index)不等于免去当前文件及其头文件解析。

### 只查一次，能否用完即退？

另测标准库夹具，首次返回正确位置后立刻读服务器当前 `phys_footprint`，随即 `shutdown → exit`。每组独立启动 3 次，表列中位数。这里是**返回时服务器自身**的瞬时值，不是峰值、空闲值或进程树总量。

| 服务器 | 首次结果 ms | 返回时 MB | 随后等到进程退出 ms |
| --- | ---: | ---: | ---: |
| gopls 默认 | 408 | 211.2 | 1334 |
| gopls 调低 | 858 | 113.3 | 2702 |
| clangd 默认 | 232 | 82.9 | 307 |
| clangd 调低 | 232 | 82.4 | 305 |

初次尝试采进程生命周期高水位时，两个 clangd 样本未通过 `peak >= live` 断言，gopls 退出阶段也有告警，首批不采用。改用上述单点值、区分查询与关停日志后重测 12 次，定义位置全部正确、进程均正常退出；默认 gopls 有 2 次在关停时报告 `while diagnosing orphaned files: session is shut down`。即用即退确实能消除退出后的常驻成本，但下次要重新启动，且回收期间连续请求可能叠加进程。**不能用空闲达标掩盖每次操作的短时成本**，也不能反过来用活动期数据判定空闲门禁失败。

## 本轮取舍

保留 [ADR 0002](../决策/0002-代码导航.md#L11-L30) 的 Tree-sitter 路径。[现有导航](../../crates/app/src/workbench/navigation.rs#L393-L425)已经用 `lsp_types` 表达位置，这不表示在运行语言服务器。普通阅读、悬停、跳转和历史 Diff 均不额外拉进程。**不把多语言 LSP 接入列为本轮开发任务**，也不据此否定未测的语言。

如果后续确有同名方法、泛型或重载跳转选错的高频样例，再做单语言、手动「精确查定义」验证。限定可信根目录和明确授权的程序，禁用项目自动执行、安装、联网和写操作；全应用一次只允许运行一个实例，退出前不启动替代实例。超时或选择变化就取消，不能让迟到结果抢焦点。与 Winc 不同，回收不应等所有关联标签关闭。验收应同时比较真实歧义样例的定位准确率、首次结果等待、重复查询、活动峰值、切换后的回收和保留标签时的整树空闲预算，不能只用这批简单 `Twice` 查询证明值得上线。

## 上游基准覆盖了什么

**仅凭上游数据，无法认定启用语言服务器后仍然轻量。** [中文 README](https://github.com/DEEIX-AI/Winc/blob/7c660e165bdc1d4ed9f983a41e2d61369dea1816/README.zh-CN.md#L35-L43) 报告打开 100 MB 文件占用 35 MB、冷启动到首帧 95 ms、按键到画面更新 1.0 ms。表中没有说明语言服务器、工作区规模或索引状态，首帧时间也无法说明首次跳转要等多久。

[上游 `cargo xtask bench`](https://github.com/DEEIX-AI/Winc/blob/7c660e165bdc1d4ed9f983a41e2d61369dea1816/xtask/src/bench.rs#L184-L206) 用样本文件和目录测内存。[启动器](https://github.com/DEEIX-AI/Winc/blob/7c660e165bdc1d4ed9f983a41e2d61369dea1816/xtask/src/bench.rs#L246-L257) 指向独立的配置目录。[macOS 采样代码](https://github.com/DEEIX-AI/Winc/blob/7c660e165bdc1d4ed9f983a41e2d61369dea1816/xtask/src/bench.rs#L335-L383) 只取 Winc 的 PID，启动 2.5 秒后每隔 250 ms 采一次，共三次，报告中位 footprint 和同次 RSS。没有汇总语言服务器及其子进程，也没有等待索引就绪。在上述 README 和基准程序中未找到包含真实语言服务器的进程树内存或语义请求延迟实测。

## 服务器何时启动和退出

- **进程分工**　Winc 内的 [Hub](https://github.com/DEEIX-AI/Winc/blob/7c660e165bdc1d4ed9f983a41e2d61369dea1816/crates/winc-app/src/app/lsp/hub.rs#L1-L5) 共享进程句柄、诊断和日志，按窗口分发响应。`winc-lsp` [启动外部命令并接管标准输入输出](https://github.com/DEEIX-AI/Winc/blob/7c660e165bdc1d4ed9f983a41e2d61369dea1816/crates/winc-lsp/src/client/writer.rs#L54-L86)。[内置命令表](https://github.com/DEEIX-AI/Winc/blob/7c660e165bdc1d4ed9f983a41e2d61369dea1816/crates/winc-lsp/src/server.rs#L39-L131) 包括 `rust-analyzer`、`gopls` 等，语义分析由这些程序承担。TypeScript 服务还会加载 `tsserver.js`。
- **启动条件**　[LSP 模块和全局自动启动默认都关](https://github.com/DEEIX-AI/Winc/blob/7c660e165bdc1d4ed9f983a41e2d61369dea1816/crates/winc-config/src/config.rs#L560-L584)。[打开模块会探测已打开文档，关闭模块会停服](https://github.com/DEEIX-AI/Winc/blob/7c660e165bdc1d4ed9f983a41e2d61369dea1816/crates/winc-app/src/app/lsp/prompt.rs#L191-L207)。[文件读取完成时可触发探测](https://github.com/DEEIX-AI/Winc/blob/7c660e165bdc1d4ed9f983a41e2d61369dea1816/crates/winc-app/src/app/lsp.rs#L526-L531)，也可从[菜单手动启动](https://github.com/DEEIX-AI/Winc/blob/7c660e165bdc1d4ed9f983a41e2d61369dea1816/crates/winc-app/src/app/lsp/commands.rs#L327-L390)。[探测完成后](https://github.com/DEEIX-AI/Winc/blob/7c660e165bdc1d4ed9f983a41e2d61369dea1816/crates/winc-app/src/app/lsp/probe.rs#L333-L363) 才决定直接启动、提示或保持静默。已批准的项目可以在打开文件时启动服务，无需等到第一次跳转。
- **信任边界**　[全局自动启动不覆盖项目选定或项目目录内的程序](https://github.com/DEEIX-AI/Winc/blob/7c660e165bdc1d4ed9f983a41e2d61369dea1816/crates/winc-app/src/app/lsp/prompt.rs#L125-L142)。[许可记录](https://github.com/DEEIX-AI/Winc/blob/7c660e165bdc1d4ed9f983a41e2d61369dea1816/crates/winc-app/src/app/lsp/prompt.rs#L14-L41) 包含根目录、程序路径、参数和项目选项摘要。排除项目不自动启动，带项目选项的命令在[启动前还要复核许可](https://github.com/DEEIX-AI/Winc/blob/7c660e165bdc1d4ed9f983a41e2d61369dea1816/crates/winc-app/src/app/lsp.rs#L368-L381)。
- **共享范围**　同一 Winc 进程的多个窗口按 [ServerKey](https://github.com/DEEIX-AI/Winc/blob/7c660e165bdc1d4ed9f983a41e2d61369dea1816/crates/winc-app/src/app/lsp.rs#L78-L100) [复用实例](https://github.com/DEEIX-AI/Winc/blob/7c660e165bdc1d4ed9f983a41e2d61369dea1816/crates/winc-app/src/app/lsp/hub.rs#L299-L318)。键包含根目录、可执行路径、参数、初始化选项、环境和项目选项。同一语言跨根目录可启动多个实例，单一语言也允许配置多条服务器命令。
- **退出条件**　[最后一个使用窗口离开](https://github.com/DEEIX-AI/Winc/blob/7c660e165bdc1d4ed9f983a41e2d61369dea1816/crates/winc-app/src/app/lsp/hub.rs#L524-L582) 时即开始关闭。窗口仍在时，[事件循环](https://github.com/DEEIX-AI/Winc/blob/7c660e165bdc1d4ed9f983a41e2d61369dea1816/crates/winc-app/src/winc.rs#L1345) 检查[空闲条件](https://github.com/DEEIX-AI/Winc/blob/7c660e165bdc1d4ed9f983a41e2d61369dea1816/crates/winc-app/src/app/lsp/hub.rs#L464-L522)。服务器须已就绪，所有窗口都没有关联文档、未完成请求、编辑或桥接依赖，连续满足 [5 分钟](https://github.com/DEEIX-AI/Winc/blob/7c660e165bdc1d4ed9f983a41e2d61369dea1816/crates/winc-app/src/app/lsp/hub.rs#L28) 才关闭。**保留关联标签、停手阅读五分钟，仍会保留服务器。**

## 客户端有哪些资源保护

| 机制 | 能控制的开销 |
| --- | --- |
| [文档资格](https://github.com/DEEIX-AI/Winc/blob/7c660e165bdc1d4ed9f983a41e2d61369dea1816/crates/winc-editor/src/document/lsp.rs#L123-L132) | 只接收有绝对路径、可编辑、加载完成并以 Rope 存储的文本。[`Content::Large` 不提供 Rope](https://github.com/DEEIX-AI/Winc/blob/7c660e165bdc1d4ed9f983a41e2d61369dea1816/crates/winc-editor/src/document/content.rs#L24-L28)，大文件模式不会把全文交给 LSP。 |
| [变更同步](https://github.com/DEEIX-AI/Winc/blob/7c660e165bdc1d4ed9f983a41e2d61369dea1816/crates/winc-lsp/src/client/writer.rs#L548-L583) | 支持增量同步。全量同步按 URI 合并，采用 [120 ms 防抖](https://github.com/DEEIX-AI/Winc/blob/7c660e165bdc1d4ed9f983a41e2d61369dea1816/crates/winc-lsp/src/client/writer.rs#L20)。 |
| [主动取消](https://github.com/DEEIX-AI/Winc/blob/7c660e165bdc1d4ed9f983a41e2d61369dea1816/crates/winc-lsp/src/client.rs#L295-L347)和[请求超时](https://github.com/DEEIX-AI/Winc/blob/7c660e165bdc1d4ed9f983a41e2d61369dea1816/crates/winc-lsp/src/client.rs#L561-L572) | 从待处理表移除请求，已发出的请求再发 [`$/cancelRequest`](https://github.com/DEEIX-AI/Winc/blob/7c660e165bdc1d4ed9f983a41e2d61369dea1816/crates/winc-lsp/src/client/writer.rs#L451-L457)。客户端可丢弃迟到的响应，无法据此保证服务器立即停止计算。 |
| [帧缓冲上限](https://github.com/DEEIX-AI/Winc/blob/7c660e165bdc1d4ed9f983a41e2d61369dea1816/crates/winc-lsp/src/transport.rs#L10-L22) | 接收头上限 8 KiB，正文上限 64 MiB，帧间正文缓冲保留目标 64 KiB。[超限正文读出后丢弃](https://github.com/DEEIX-AI/Winc/blob/7c660e165bdc1d4ed9f983a41e2d61369dea1816/crates/winc-lsp/src/transport.rs#L93-L109)，避免按声明长度预分配。这些限制不约束服务器索引或整个进程树内存。 |

**对 ZJ 的启示**　可借鉴跨窗口复用、启动前验证项目许可、大文件排除和取消过期请求。评估长期阅读成本时，应分开测「关联标签仍开着」和「关掉最后一个关联标签并等回收」两种状态，统计应用、服务器及其派生进程的总 footprint，另测首次和重复跳转延迟。仅有客户端保护机制，仍不足以判断整套方案能否满足 [ZJ 的资源预算](../../CLAUDE.md#L19-L30)。
