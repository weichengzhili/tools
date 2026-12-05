# pdf2kicad

把**矢量**原理图 PDF 还原成可直接打开、编辑、打印的 KiCad 工程（图形 + 文字，1:1）。

不是 OCR，也不是截图套壳：直接解析 PDF 内容流里的每一条绘图指令和每一段文字，
按原始坐标重建为 KiCad 的 `polyline` / `text` 元素。

## 环境

| 依赖 | 说明 |
|---|---|
| Python 3.8+ | 只用标准库（`re` / `zlib` / `struct` / `json`），无需 pip 安装 |
| `kicad-cli` | 可选。传 `--export` 时用来导一份校验 PDF/SVG。自动查找 PATH、`%KICAD_CLI%`、`C:\Program Files\KiCad\*\bin\` |

## 用法

```bash
# 最简：输出到 PDF 同级的 <pdf名>/ 目录，并自动导出一份 PDF 校验件
python pdf2kicad.py board.pdf

# 指定输出目录与工程名
python pdf2kicad.py board.pdf -o F:/workspace/pcb/MyBoard -n MyBoard

# 用标题清单（每行一页，## 开头为注释），并指定 kicad-cli
python pdf2kicad.py board.pdf -o out -n MyBoard --titles titles.txt \
       --kicad-cli "F:/pcb/bin/kicad-cli.exe"

# 只生成工程，不导出
python pdf2kicad.py board.pdf --export none
```

Windows 下也可直接用 `pdf2kicad.cmd board.pdf -o out`。

### 参数

| 参数 | 默认 | 说明 |
|---|---|---|
| `pdf` | — | 源 PDF（必须是矢量图，扫描件不行） |
| `-o/--out` | `./<pdf名>` | 输出目录 |
| `-n/--name` | PDF 文件名 | 工程名（决定 `.kicad_pro` 名字） |
| `--titles` | 自动识别 | 每页标题清单，每行一条；空行表示该页自动识别 |
| `--sheet-dir` | `sheets` | 子图放哪个子目录，`""` 表示平铺在根目录 |
| `--tj-split` | `150` | TJ 数组里的位移（1/1000 em）超过它就开始新文本段 |
| `--advance` | 内置表 | 覆盖 KiCad 笔画字体字宽表 |
| `--export` | `pdf` | `none` / `pdf` / `svg` |
| `--kicad-cli` | 自动查找 | kicad-cli 可执行文件路径 |

## 产物

```
out/
├─ MyBoard.kicad_pro            # 双击即可用 KiCad 打开
├─ MyBoard.kicad_sch            # 根图：A2/A4 索引页，若干层次子图块
├─ sheets/
│  ├─ sheet_01.kicad_sch        # 每个 PDF 页一张，纸张按原页面自动匹配
│  └─ ...
├─ drawing_sheet.kicad_wks      # 空图框（PDF 里已画好图框，避免双层边框）
├─ MyBoard.pdf                  # --export pdf 时的校验件
└─ .pdf2kicad.json              # 转换清单：源文件、每页元素数、纸张尺寸
```

## 实现要点

1. **对象解析**：自己扫 `obj/endobj`，支持 `/ObjStm` 压缩对象流、FlateDecode，
   按 `/Root → /Pages → /Kids` 走页面树（并继承 MediaBox / Resources）。
2. **图形状态**：复现 `q/Q/cm/w/RG/rg/K/k/m/l/c/re/h/S/f/B/n` 的栈与变换矩阵，
   贝塞尔按 12 段折线化，描边宽度乘 CTM 缩放因子。
3. **字体**：Type0/CIDFontType2，用 `/ToUnicode` 解 CID；字宽直接读嵌入 TrueType 的
   `hmtx`（比例字体，`1` 与 `W` 宽度差一倍多），`/CapHeight` 定字号换算。
4. **文本分段**：EDA 工具常把「一个网络标签 + 它的页号」塞进同一个 `TJ` 数组，
   中间用 `-2494`（≈2.5 em）的位移拉开。按位移分段后两个标签才不会粘成一串。
5. **字宽对齐**：KiCad 笔画字体的每字推进量是非线性的（数字比字母宽），
   因此内置 `data/advance.json` 逐字推进量表，用「目标宽度 ÷ 字宽和」反解 `(size H W)`
   里的 `W`，保证每串文字总宽与原图一致（实测偏差 < 3%）。

## 局限（务必知道）

- **没有电气连接性**。所有线条都是图形，不是 wire；没有网络表、没有 BOM、跑不了 DRC，
  也不能一键转 PCB。要变成可制造的设计只能人工重画（或另做网表反向提取，风险高）。
- **位图不处理**。页面里若是 `/Image` 位图（扫描件、截图）会被跳过；工具只对矢量内容有效。
- 只处理横向排版；`/Rotate` 页面按未旋转坐标处理。
- 文字角度会吸附到 0/90/180/270（KiCad 只支持这四个角度）。
- 中文字形依赖 KiCad 笔画字体，复杂字形观感与原 PDF 字体不同，但位置与宽度一致。

## 目录

```
pdf2kicad/
├─ pdf2kicad.py      # 命令行入口
├─ pdfvec.py         # PDF 解析：对象流、页面树、字体、内容流解释器
├─ kicadgen.py       # 生成 .kicad_sch / .kicad_pro / .kicad_wks
├─ data/advance.json # KiCad 笔画字体逐字推进量（78 个常用字符）
├─ examples/         # 示例标题清单
└─ pdf2kicad.cmd     # Windows 启动器
```

## 复测字宽表

`data/advance.json` 是在 KiCad 10 笔画字体上实测得到的。换 KiCad 大版本后可重新测：
用 `(size 2 2)` 排一组「单字 / 三字」文本，导 SVG 量包围盒宽度，
`(w3 - w1) / 2` 即一个字的推进量，再除以 2 归一到 `W=1`。
