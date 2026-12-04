# ZJ

ZJ 是自用、小巧、低资源的 Rust 原生项目查看与 Diff 工具，以多工作区、多 Git 仓库为组织中心，用来浏览项目、阅读代码和 Markdown、搜索跳转，以及集中查看所有仓库的变更与 Diff。界面参照 VS Code 布局，暗色 Solarized Dark、亮色 Nord Light，跟随系统。

## 产品定位（2026-11-04）

- **只做查看与 Diff**：Agent 工作交给外部工具，ZJ 跟随文件和 Git 状态的变化自动刷新，不负责 Agent 的启动、对话、编排、审批、会话或额度管理。
- **不做完整 IDE**：编辑、Git 写操作和终端按需提供；LSP、插件不做。
- **取舍顺序**：颜值 > 轻量（内存、空闲 CPU、二进制体积）> 功能完整度。

内置 Agent 已从源码移除；旧的会话历史和设置文件里的 `agent` 键保留，不自动删除。

## 下载安装

> **注意：发布包没有 Apple 公证。** 项目没有 Apple Developer ID 证书，Releases 里的 `ZJ.app` 只做了 ad-hoc 签名。从浏览器下载后，macOS 会提示「ZJ 已损坏，无法打开」或「无法验证开发者」。这是 Gatekeeper 拦截了带隔离标记的未公证应用，不是文件损坏。

1. 从 [Releases](https://github.com/JoysKang/ZJ/releases) 下载 `ZJ-<版本>-macos-arm64.dmg`（不是页面底部 GitHub 自动附带的 Source code 压缩包），可以用同名 `.sha256` 文件核对：`shasum -a 256 -c ZJ-<版本>-macos-arm64.dmg.sha256`。
2. 双击打开 DMG，把 `ZJ` 拖到旁边的「Applications」。
3. 首次打开前在终端移除隔离标记：

   ```sh
   xattr -dr com.apple.quarantine /Applications/ZJ.app
   ```

只提供 Apple Silicon 版本，要求 macOS 14 或更高。

## 功能

- **工作区与窗口**：每个窗口一个工作区，最多 5 个窗口。`⌘⇧N` 新建窗口，`⌘K ⌘O` 打开文件夹，`⌘O` 打开单个文件。重启时恢复窗口、标签和阅读位置。
- **文件树与搜索**：文件树显示 Git 状态，隐藏规则可在设置里配置（`hidden_files`）。`⌘P` 模糊查找文件，遵循 `.gitignore`。全文搜索支持 glob 过滤，替换前可预览 Diff，替换后可撤销。
- **编辑**：原子保存，保留权限、换行符和 BOM；文件被外部修改时提示；可选自动保存；异常退出后从快照恢复。缩进按 `.editorconfig` 确定。支持 VS Code 式行编辑（`⌘/`、`⌥↑↓`、`⌘D` 等）。
- **语法高亮**：Rust、Python、JS / TS / TSX、Go、C / C++、C#、Java、Kotlin、Swift、Ruby、PHP、Zig、Lua、SQL、Bash、HTML、CSS、JSON / JSONC、TOML、YAML、Makefile、CMake、Proto、Markdown、Diff。
- **代码跳转**：基于 tree-sitter，不跑语言服务器。支持转到定义、查找引用、文件符号（`⌘⇧O`）和前进后退，覆盖 Rust、Python、JS / TS、Go、C / C++、Java、Ruby、Bash；可以跳进 venv、node_modules、Cargo、Go modules 和 gem 里的第三方源码。
- **源代码管理**：所有仓库在同一列表里，可按文件、块或行暂存、取消暂存和放弃；支持提交、抓取、拉取、推送、发布分支、stash、行尾 blame 和冲突解决。还能管理分支、远端、worktree 和 submodule。推送、克隆等联网写操作会先确认目标。
- **Diff 与比较**：并排或内联显示，带字符级差异、语法高亮和概览标尺，可以过滤空白、折叠未改动区域、固定多份比较。可以比较任意两个文件、文件与剪贴板、两个引用，图片也能比较。Git 图支持筛选，能看文件历史；补丁可以打开、预检、应用和导出；支持标记已审阅。
- **阅读**：Markdown 分块预览，点击块即可编辑，`⇧⌘V` 切换源码；支持常见图片格式；超过 8 MiB 或有超长行的文件用只读查看器按需加载；GBK、UTF-16 文件只读打开。
- **终端**：新建、拆分和关闭；进入终端时自动切到英文输入法。
- **自动刷新**：每个窗口一条原生 FSEvents 监听，外部修改后静默刷新文件树、Changes 和 Diff，空闲时不轮询磁盘。只在窗口活动时检查远端，间隔至少 60 秒。

**限制**：每个窗口最多打开 20 个文本文件、合计 20 MiB 原文。中文输入法、亮暗主题的实际观感和真实远端认证仍需在真机上验收。逐项行为与证据见[功能补齐进度](docs/功能补齐进度.md)。

## 构建与开发

环境：macOS Apple Silicon、Rust 1.99.0（见 `rust-toolchain.toml`）、系统 Git，只需要 Xcode Command Line Tools。

```sh
cargo build --release --locked
./target/release/workspace-editor [--windows 1..5] [工作区根目录 | 文件 ...]
```

提交前的检查：

```sh
cargo fmt --all --check
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo test --workspace --locked
python3 tools/check_git_deadlines.py
```

`python3 tools/fixtures.py /tmp/zj-fixture-f` 生成三个临时工作区，用于手动试用；目标路径必须尚不存在。

**打包与发布**：`tools/package.sh` 用 `dist` profile 生成 `target/ZJ.app`，`ZJ_VERSION` 设置包内版本号（默认 `0.1.0`）。推送 `v*` 标签（如 `git tag v0.2.0 && git push origin v0.2.0`）会触发 `.github/workflows/release.yml`，在 GitHub 上打包成 DMG 并发布到 Releases。已经推送过的标签可以在 Actions 页面手动运行 Release，填入标签名补发。

**图标**：矢量源是 `crates/app/assets/app-icon/zj.svg`。改动后运行 `node tools/generate_app_icon.cjs`（需要 sharp）重建 iconset 和 `zj.icns`。

**资源预算**：二进制、冷启动、空闲内存和 CPU、按键延迟的目标与上限见 [CLAUDE.md](CLAUDE.md#资源预算m5-pro--profile-dist)，用 `python3 tools/measure_budget.py` 测量。

## 文档

- [CLAUDE.md](CLAUDE.md)：开发约定、模块边界、依赖准入和视觉规则。
- [文档目录](docs/文档目录.md)：决策记录、调研和验收结论的入口。
- [开发记录](docs/开发记录.md)：每次改动的执行记录，包括打包与替换结果。
- [体检结论](docs/验收/体检结论.md)、[原生验收](docs/验收/原生验收.md)：当前验收状态。
- [开发说明](轻量代码编辑器开发说明.md)：原编辑器方案的需求与验收依据，仅作历史参考。
