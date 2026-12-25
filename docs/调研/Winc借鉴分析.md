# Winc 借鉴分析

调研于 2026-12-19。对照 [Winc 中文 README](https://github.com/DEEIX-AI/Winc/blob/7c660e165bdc1d4ed9f983a41e2d61369dea1816/README.zh-CN.md#L56) 所在的 `dev` 快照 `7c660e1`（2026-12-18 UTC）与 [ZJ](../../README.md#L3-L10) `daf194c`（2026-12-04）。以下为静态源码对照，未运行 Winc。优先级和验收场景是给 ZJ 的建议，尚未实测。

**建议下一轮只解决两个操作：看完这一组变更、从终端直达某行或两份文件的差异。** 同时给连续阅读补测量，决定是否值得做整组滚动。ZJ 已有[多种比较来源、固定 Diff、阅读位置、图片与审阅记录](../../README.md#L86-L94)，这两项都能沿用现有能力，无须扩大编辑器范围。

以下 P0 表示优先试做，P1 表示独立改进，P2 表示需先用实际负载证明收益。成本判断以是否需要新增长期状态、并发任务和失效处理为准，不是工期承诺。

## Git 与 Diff 阅读

**先让用户能顺着 Changes 看完一组文件，再补齐从某次提交看整仓现状的入口。** 如果仍频繁在小文件间切换，再考虑连续滚动的多文件视图。

### P0 在当前标签连续看下一份差异

Winc 的[跨文件导航](https://github.com/DEEIX-AI/Winc/blob/7c660e165bdc1d4ed9f983a41e2d61369dea1816/crates/winc-app/src/app/diff/files.rs#L17-L96)在文件末尾先提示下个文件名。提示有效期内，文档、方向、差异块和滚动位置都没变，再按一次才切换。向前回看时停在上一文件最后一处改动。

ZJ 的[上一个／下一个更改](../../crates/app/src/workbench/diff_view.rs#L495-L513)在单文件内循环，已有[固定标签保护](../../crates/app/src/workbench/diff_tabs.rs#L26-L65)和[独立的已读标记](../../crates/app/src/workbench/reading_state.rs#L480-L493)。建议保留块内导航习惯，先加「上一个／下一个变更文件」，按当前仓库、当前分组的 Changes 顺序替换预览，显示 `3/12` 和相邻路径。这样无需引入限时连按，也不用为每个文件开标签。

**验收**　从 A 的最后一块进入 B 的第一块，返回落在 A 的最后一块。已固定的 A 仍在，经过 B 不自动标已读。到组尾停止，其他仓库的同名文件不会被打开。

### P1 从 Git 图对比任意提交与当前磁盘

Winc 的[提交菜单](https://github.com/DEEIX-AI/Winc/blob/7c660e165bdc1d4ed9f983a41e2d61369dea1816/crates/winc-app/src/app/git/log/menus.rs#L434-L435)在[日志详情中先列文件](https://github.com/DEEIX-AI/Winc/blob/7c660e165bdc1d4ed9f983a41e2d61369dea1816/crates/winc-app/src/app/git/log/compare.rs#L53-L102)，点开后用[旧路径读取提交版本，右侧读取磁盘](https://github.com/DEEIX-AI/Winc/blob/7c660e165bdc1d4ed9f983a41e2d61369dea1816/crates/winc-app/src/app/git/log/file_diff.rs#L290-L315)。[列表查询](https://github.com/DEEIX-AI/Winc/blob/7c660e165bdc1d4ed9f983a41e2d61369dea1816/crates/winc-editor/src/git/history.rs#L627-L649)用 `git diff -M -l200 -z --raw --numstat --end-of-options <rev> --`，没有另列未跟踪文件。按[Git 的单提交比较语义](https://git-scm.com/docs/git-diff#Documentation/git-diff.txt-gitdiffoptions--merge-basecommit--path)，这里看的是提交到工作树的净变化，同一文件的暂存和后续修改可能互相抵消。

ZJ 已有[引用直接比较和合并基点比较](../../crates/git_service/src/comparison.rs#L173-L226)，两端都须解析为提交。另有[单文件历史与磁盘比较](../../crates/app/src/workbench/comparison.rs#L825-L866)。建议从 Git 图选中提交后增加「与工作树比较」，复用文件列表和只读 Diff，左侧固定提交哈希，右侧明确标「磁盘，不含未跟踪和未保存内容」。工作树变化后重新核对列表，避免旧请求覆盖新选择。

**验收**　以 HEAD 为基准，文件暂存后又在磁盘改回原文，净变化列表里应消失，Changes 仍有两条。另建未跟踪文件、只修改编辑缓冲区，都不应混入。切换到更早的提交时，之后已提交且仍有净变化的文件也应出现。

### P2 在一个标签里滚动浏览整组改动

Winc 把文件按[路径、状态和增删行数分段](https://github.com/DEEIX-AI/Winc/blob/7c660e165bdc1d4ed9f983a41e2d61369dea1816/crates/winc-app/src/app/git/combined.rs#L1-L7)。在[暂存区模式](https://github.com/DEEIX-AI/Winc/blob/7c660e165bdc1d4ed9f983a41e2d61369dea1816/crates/winc-app/src/app/git/combined.rs#L244-L250)下，部分暂存的文件出现两段。它[优先计算可见段，再处理其余段](https://github.com/DEEIX-AI/Winc/blob/7c660e165bdc1d4ed9f983a41e2d61369dea1816/crates/winc-app/src/app/git/combined.rs#L757-L771)，未提交修改最多[并行两段](https://github.com/DEEIX-AI/Winc/blob/7c660e165bdc1d4ed9f983a41e2d61369dea1816/crates/winc-app/src/app/git/combined.rs#L37-L38)。刷新后按[段编号和段内偏移恢复视口](https://github.com/DEEIX-AI/Winc/blob/7c660e165bdc1d4ed9f983a41e2d61369dea1816/crates/winc-app/src/app/git/combined.rs#L634-L652)。

ZJ 已把[仓库、路径、原路径、暂存侧和未跟踪状态](../../crates/app/src/workbench.rs#L2577-L2600)记入单文件阅读记录。可沿用这些字段区分段，只读展示、点击段头折叠。按 [ZJ 资源预算](../../CLAUDE.md#L19-L32)，建议只保留视口附近的正文，离屏保留段高和折叠状态。并发上限只能约束同时计算的数量，无法保证全部计算完成后的内存占用。

**验收**　同一文件分别显示 `HEAD → 索引` 和 `索引 → 磁盘`，可独立折叠。读到中间时，外部工具在前面新增或删除文件，当前段和屏幕内位置保持稳定。用大量小文件滚动到底，计入 Git 子进程测量峰值和回落后的内存，再决定是否默认启用。

## 从外部工具进入 ZJ

### P0 用命令行直达位置和比较

Winc 的[命令行解析](https://github.com/DEEIX-AI/Winc/blob/7c660e165bdc1d4ed9f983a41e2d61369dea1816/crates/winc-app/src/cli.rs#L1-L48)除了 README 的 `file:line:column`，还支持 `--diff left right`。ZJ [启动时](../../crates/app/src/main.rs#L158-L185)把除 `--windows` 和 `--help` 外的参数当作真实路径；界面内已经有[行列解析](../../crates/app/src/workbench/navigation.rs#L57-L71)、[转到行](../../crates/app/src/workbench/navigation.rs#L862-L891)和[文本、图片比较](../../crates/app/src/workbench/comparison.rs#L248-L289)。

建议增加两个普通本地入口（`zj` 为示意命令），不接管外部工具：

- `zj crates/app/src/main.rs:158:5`：先按原路径查找，避免误拆文件名中的冒号。行列从 1 起，与命令中心一致。目标随打开请求传递，文件读完且仍是当前选择才定位，不让迟到结果抢焦点。
- `zj --diff before.json after.json`：显式给出左右路径，只读比较磁盘版本。已有未保存缓冲区时标明来源，不静默替换缓冲区，也不做 Git 写入。

先沿用现有进程的启动流程。跨进程复用窗口、`--wait` 的关闭通知及标准输入的大小、敏感内容与恢复策略另算，不捆到首版。验收覆盖中文列号、带冒号的真实文件、缺失路径、两份图片，以及用户在加载期间改选其他文件。

## 阅读细节

### P1 让 Markdown 的文件大纲直接跳到预览段落

Winc 的[章节目录](https://github.com/DEEIX-AI/Winc/blob/7c660e165bdc1d4ed9f983a41e2d61369dea1816/crates/winc-app/src/view/preview/markdown/outline.rs#L12-L109)至少两个非空标题才显示，默认收窄为指示条，按滚动位置标出当前节。ZJ 在[分块时已解析 Markdown 语法树并保留源码范围](../../crates/app/src/markdown_blocks.rs#L41-L78)。建议先让现有[文件大纲快捷键](../../crates/app/src/workbench/navigation.rs#L1-L3)复用这次解析：列出标题层级和文字，选中后在预览内滚动，不强制切源码。按块位置区分重名标题，代码围栏里的 `#` 不入目录。只有长文确实需要常驻导航，再加侧边指示条。

### P1 放大图片时保持正在看的细节

Winc 的[图片视口](https://github.com/DEEIX-AI/Winc/blob/7c660e165bdc1d4ed9f983a41e2d61369dea1816/crates/winc-app/src/app/preview/images/viewport.rs)在 `zoom_to` 计算指针在原图的相对位置，`hold` 反算新滚动量。ZJ [每次改倍率都把滚动位置清零](../../crates/app/src/workbench/image_view.rs#L186-L205)。先修独立图片标签：手势以指针为锚，工具栏操作以视口中心为锚，边界处限制偏移，小图居中。用大截图右下角的一行小字连续放大两次，验证不用再拖回去。沿用[图片解码预算](../../README.md#L88)，不引入动画或新格式。

## 性能：先测能否顺畅阅读

### P0 给连续 Diff 和长文滚动补基准

[Winc README](https://github.com/DEEIX-AI/Winc/blob/7c660e165bdc1d4ed9f983a41e2d61369dea1816/README.zh-CN.md#L35-L45)自报首帧 95 ms、打开 3.9 GB 文件 154 ms。没有在同一台机器、同一份样本上复测，也未确认这些数字对应哪一次基准运行。不能拿它们和 ZJ 的历史记录计算倍数。

- **启动和输入。** Winc [从启动进程前计到 `first_present_epoch_ms`](https://github.com/DEEIX-AI/Winc/blob/7c660e165bdc1d4ed9f983a41e2d61369dea1816/xtask/src/bench.rs#L259-L274)，[呈现回调](https://github.com/DEEIX-AI/Winc/blob/7c660e165bdc1d4ed9f983a41e2d61369dea1816/crates/winc-app/src/bench.rs#L208-L277)排除隐藏首帧、区分加载状态，键入测试累加处理和绘制呈现耗时。ZJ 的[启动基准](../../tools/measure_budget.py#L221-L232)等到首个绘制前回调；[按键指标](../../crates/app/src/perf.rs#L1-L11)从原生事件到 Metal CPU 提交返回。两者均不能证明显示器已显示新像素。
- **滚动。** Winc [采集 300 帧并另做连续滚轮输入](https://github.com/DEEIX-AI/Winc/blob/7c660e165bdc1d4ed9f983a41e2d61369dea1816/crates/winc-app/src/bench.rs#L11-L30)，还[统计画面落后和停止所需时间](https://github.com/DEEIX-AI/Winc/blob/7c660e165bdc1d4ed9f983a41e2d61369dea1816/crates/winc-app/src/bench.rs#L351-L385)。这能区分「每帧画得快」和「画面跟得上操作」。
- **内存。** Winc 的[macOS 驱动](https://github.com/DEEIX-AI/Winc/blob/7c660e165bdc1d4ed9f983a41e2d61369dea1816/xtask/src/bench.rs#L335-L384)在启动 2.5 秒后对应用 PID 采三次 footprint 取中位数，不能代表加载峰值。ZJ 应保留[含 Git 子进程的测量要求](../../CLAUDE.md#L19-L32)，另看操作结束后的回落。

建议在同一台 Mac、同一 `dist` 构建、同一窗口尺寸下比较改动前后：连续切换 50 个小 Diff，长 Diff 和长 Markdown 各滚 300 帧，另测静置后第一次滚动。分别报按下切换键到目标内容首次提交、帧间隔 p95、停止输入到最后目标位置的耗时、进程树采样峰值和静置 10 秒后的 footprint。保留原有门禁，新增场景先记基线，不把 Winc 的绝对预算搬过来。

### P1 大文件先改善随机跳转，P2 再评估并行扫描

两边都要扫描原文。Winc [分段建索引再按序合并](https://github.com/DEEIX-AI/Winc/blob/7c660e165bdc1d4ed9f983a41e2d61369dea1816/crates/winc-editor/src/document/large/original.rs#L218-L280)，[在换行处结合行数和字节跨度放检查点](https://github.com/DEEIX-AI/Winc/blob/7c660e165bdc1d4ed9f983a41e2d61369dea1816/crates/winc-editor/src/document/large/original.rs#L531-L550)，[超长行之后可直接定位](https://github.com/DEEIX-AI/Winc/blob/7c660e165bdc1d4ed9f983a41e2d61369dea1816/crates/winc-editor/src/document/large/original.rs#L308-L323)。

ZJ [每 1024 行一个检查点](../../crates/app/src/large_file.rs#L18-L25)，[从上个检查点逐行跳过](../../crates/app/src/large_file.rs#L129-L145)。[只展示前 4096 字节](../../crates/app/src/large_file.rs#L296-L319)限制了显示内存，但仍需找出行尾。例如某行长 100 MiB，下一行没有检查点时，定位下一行可能重新扫过这 100 MiB。这个例子解释算法，不是实测耗时。

建议先在长行结束处补稀疏检查点，随文件大小限制索引内存；视口预读也应有字节上限，否则[按行向前后多读](../../crates/app/src/workbench/large_view.rs#L179-L202)仍会扫过长行。用普通日志、每行 1 MiB 的 SQL 和单条超长 JSON 分别测建索引、首屏、随机跳行、峰值内存。只有[首次建索引](../../crates/app/src/workbench/large_view.rs#L141-L176)确实主导等待时再试有限并行。保留文件版本核对和取消；[文件头尾不变不足以证明中间没重写](../../crates/app/src/large_file.rs#L57-L99)，不按头尾猜测只追加。

## LSP 专项复核（2026-12-19）

LSP 的取舍以资源成本为准，不预先排除可选方案。[本机离线实测与上游启停分析](Winc的LSP资源评估.md)表明：已启动的服务重复跳转快，但两种语言服务器在标准库样本上的内存没有稳定落在 ZJ 剩余预算内。暂不加入本轮开发；若有明确的跳转准确率需求，再单独验证手动精确查询。

## 范围与许可

按 [ZJ 定位](../../README.md#L3-L13)和[资源约束](../../CLAUDE.md#L5-L32)，不为对齐功能表引入 LSP、插件、SSH、完整 Office 预览或大文件编辑，也不凭性能宣传把 GPUI/Metal 换成 [CPUI 的 CPU 渲染](https://github.com/DEEIX-AI/Winc/blob/7c660e165bdc1d4ed9f983a41e2d61369dea1816/README.zh-CN.md#L150)。Winc [0.2.0 起采用 GPL-3.0-or-later](https://github.com/DEEIX-AI/Winc/blob/7c660e165bdc1d4ed9f983a41e2d61369dea1816/README.zh-CN.md#L226)，建议只借交互规则与测量方法，基于 ZJ 现有组件独立实现；若要分发含上游源码的版本，先核对许可义务。
