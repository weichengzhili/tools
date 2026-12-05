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
- **左侧**：PDF 视图优先显示 PDF 原始书签/标题树（点击跳转到对应页面）；如果 PDF 本身没有标题，则显示纯页码列表（`第 1 页`、`第 2 页`…）。文本视图仍显示树状目录，识别 Markdown `#` 标题、`1.1` 编号标题、`第一章/节` 中文标题，点击可滚动到对应位置。
- **右侧**：阅读视图。白色纸张卡片渲染文档文本，标题加粗，段落留白；可勾选“行号”切换为带行号的原文视图。
- **底部**：状态栏显示目录项数、总行数、命中行数、PDF 页码/DPI/缩放/位图尺寸、错误信息。

也可以直接把文件拖到窗口打开。

界面采用浅色圆角样式，自动加载 Windows 微软雅黑字体，中文显示更清晰。PDF 解析器内部错误（如 `ExtGState`）会被捕获并显示到状态栏，不会导致程序崩溃。

## PDF 高清页面阅读

打开 `.pdf` 后默认进入 **PDF 页面** 视图，使用纯 Rust 光栅化器按 DPI 渲染页面，不依赖 PDFium/MuPDF 原生库。

- 顶部“视图”可切换 **文本** / **PDF 页面**。
- PDF 页面的页码、缩放、渲染 DPI 和导出功能统一放在顶部 **配置** 菜单中。
- **渲染 DPI** 可调范围为 `72–600`，并提供 `96 / 150 / 200 / 300 / 450 / 600 DPI` 高清预设；默认 `200 DPI`。
- **缩放** 只改变显示尺寸；放大后如不够清晰，提高渲染 DPI 即可重新采样。
- PDF 阅读区是连续多页滚动，右侧滚动条覆盖全部页面；滚动时左侧页码/标题会自动联动到当前页。
- 点击左侧页码或标题会跳转到对应页面，不会一次卡住渲染全部页面。
- 只渲染可见页及相邻页，渲染在后台线程执行，UI 线程只负责显示；纹理按“页码 + DPI”缓存，并限制最多缓存 8 页。
- 切换 DPI 会递增渲染版本号，旧任务结果会被丢弃，避免跳转后旧页面覆盖新页面。
- PDF 视图下，顶部“页面缩放”控件直接控制 PDF 显示缩放；文本视图下仍是“正文字号”。
- 为控制内存，单页纹理最长边限制为 `4096px`、最多约 `1600 万像素`。
- 纹理缓存同时受页数上限（4 页）和字节预算（约 96 MB）约束，超过会按离当前页最远的顺序释放。
- 后台线程会把 RGBA 立即转换为纹理数据并释放原始缓冲，避免峰值内存翻倍。
- 程序使用本地单实例机制：重复双击 exe 或文件不会启动第二个进程，只会把文件路径交给已打开窗口。

文本模式仍使用 `pdf-extract` 抽取文本层，适合搜索和目录跳转；扫描版 PDF 无文本层时，仍可查看页面图像，但搜索需要 OCR。

## 导出高清 PDF

在 **PDF 页面** 视图工具栏点击 **导出高清 PDF**：

- 可选择导出 **当前页** 或 **全部页**。
- 使用当前“渲染 DPI”重新栅格化页面，并 embed 为高质量 JPEG（质量 95）生成新的 PDF。
- 导出在后台线程执行，工具栏会显示进度；完成后显示输出路径。
- 导出 PDF 保留原页面物理尺寸，图像按所选 DPI 高分辨率嵌入。
- 导出结果是图像化 PDF：兼容性好、显示效果稳定，但不再保留文本层、书签和矢量对象；如需搜索，请保留原 PDF。

## 桌面应用与双击打开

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
- 在桌面创建 `docview` 快捷方式。
- 为 `.pdf` / `.docx` / `.txt` / `.md` 设置双击默认打开方式为 docview。
- 为 `.pdf` / `.docx` / `.txt` / `.md` 添加右键菜单“用 docview 查看”。
- Windows 下使用 GUI 子系统，双击 exe 不会弹出黑色控制台窗口。

卸载：

```powershell
powershell -ExecutionPolicy Bypass -File .\tools\docview\install-context-menu.ps1 -Uninstall
```

右键菜单或双击关联未生效时，重启资源管理器或重新登录即可。如果 Windows 仍保留原来的默认程序，请在文件上选择“打开方式 → 选择其他应用 → docview → 设为默认值”。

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

- `.pdf`：用 `pdf-render` 纯 Rust 光栅化页面并支持高 DPI 缩放；用 `pdf-extract` 抽取文本层用于搜索和目录，扫描版 PDF 无文本层时需先 OCR。
- `.docx`：用 `docx-rs` 读取正文、表格、文本框中的段落文本；忽略批注/修订删除内容。
- `.txt` / `.md`：按 UTF-8 纯文本读取。
- `.doc`：旧版二进制格式不支持，会提示先另存为 `.docx`。

## 验证

```bash
cargo test --manifest-path tools/docview/Cargo.toml
```

测试会在内存中生成最小 PDF 与 DOCX，验证抽取与搜索逻辑，不依赖外部文档。
