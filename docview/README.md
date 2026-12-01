# docview

只读文档查看与搜索工具。支持 PDF、DOCX，另附 TXT/Markdown 纯文本兜底；**不提供任何编辑或写回能力**。

提供两个入口：

- `docview-gui`：窗口界面，点击按钮或直接拖入文件，只读预览与搜索。
- `docview`：命令行查看与搜索，适合脚本。

## 图形界面（左目录 + 右阅读）

```bash
cargo run --release --manifest-path tools/docview/Cargo.toml --bin docview-gui
```

界面布局：

- **顶部功能栏**：点击 **文档** 菜单可“打开文件…”或“重新识别目录”；旁边是搜索、视图选项，以及“目录字号”“正文字号”两个字号调节框。
- **左侧**：当前文档的树状目录。识别 Markdown `#` 标题、`1.1` 编号标题、`第一章/节` 中文标题；按层级展开/折叠。点击目录项，右侧滚动到对应位置。
- **右侧**：阅读视图。白色纸张卡片渲染文档文本，标题加粗，段落留白；可勾选“行号”切换为带行号的原文视图。
- **底部**：状态栏显示目录项数、总行数、命中行数、错误信息。

也可以直接把文件拖到窗口打开。

界面采用浅色圆角样式，自动加载 Windows 微软雅黑字体，中文显示更清晰。PDF 解析器内部错误（如 `ExtGState`）会被捕获并显示到状态栏，不会导致程序崩溃。

## 加入 PATH 并支持右键打开

先生成 release 版本：

```powershell
cargo build --release --manifest-path tools/docview/Cargo.toml --bin docview-gui
```

再以普通用户权限运行安装脚本：

```powershell
powershell -ExecutionPolicy Bypass -File .\tools\docview\install-context-menu.ps1
```

它会：

- 把 `tools/docview/target/release` 加入当前用户 PATH。
- 为 `.pdf` / `.docx` / `.txt` / `.md` 添加右键菜单“用 docview 查看”。

卸载：

```powershell
powershell -ExecutionPolicy Bypass -File .\tools\docview\install-context-menu.ps1 -Uninstall
```

右键菜单未出现时，重启资源管理器或重新登录即可。

## 命令行用法

```bash
cargo run --manifest-path tools/docview/Cargo.toml -- <文件>
cargo run --manifest-path tools/docview/Cargo.toml -- <文件> --find 关键词
cargo run --manifest-path tools/docview/Cargo.toml -- <文件> -f 关键词 --context 2 --case-sensitive
```

常用参数：

- `file`：待查看文档路径，扩展名决定解析方式。
- `-f, --find <关键词>`：按行搜索；默认不区分大小写。
- `--case-sensitive`：区分大小写。
- `-c, --context <N>`：命中行前后各显示 `N` 行。
- `--limit <N>`：预览模式最多显示 `N` 行。

## 支持范围

- `.pdf`：用 `pdf-extract` 抽取文本层；扫描版 PDF 无文本层时需先 OCR。
- `.docx`：用 `docx-rs` 读取正文、表格、文本框中的段落文本；忽略批注/修订删除内容。
- `.txt` / `.md`：按 UTF-8 纯文本读取。
- `.doc`：旧版二进制格式不支持，会提示先另存为 `.docx`。

## 验证

```bash
cargo test --manifest-path tools/docview/Cargo.toml
```

测试会在内存中生成最小 PDF 与 DOCX，验证抽取与搜索逻辑，不依赖外部文档。
