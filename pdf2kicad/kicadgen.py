"""kicadgen - emit a KiCad (>=8) schematic project from extracted PDF primitives.

One PDF page -> one .kicad_sch sheet holding:
  * every filled path  -> (polyline ... (fill (type color) (color r g b a)))
  * every stroked path -> (polyline ... (stroke (width w) (color r g b a)))
  * every text run     -> (text "..." (effects (font (size H W) (color ...))))
plus a root sheet that instantiates them all, a .kicad_pro, and an empty
drawing-sheet file so KiCad's own frame does not fight the frame already
printed in the PDF.

The result is a pure-graphics reconstruction: openable, zoomable, editable,
printable - but with no electrical connectivity (no wires, no netlist).
"""

import os
import re
import json
import math
import uuid
import datetime

import pdfvec

K = 25.4 / 72.0        # PostScript point -> millimetre
ADV_DEF = 0.88         # fallback advance of the KiCad stroke font (per unit W)
WMIN, WMAX = 0.55, 1.15  # clamp on W (em) so glyphs never get squashed/stretched

KICAD_VERSION = '20260306'
GENERATOR_VERSION = '10.0'
NS = uuid.UUID('6f1c0d8e-0000-4000-8000-706466326b63')  # namespace for uuid5

# ISO / ANSI sheet names -> landscape (width, height) in mm
PAPERS = {
    'A0': (1189.0, 841.0), 'A1': (841.0, 594.0), 'A2': (594.0, 420.0),
    'A3': (420.0, 297.0), 'A4': (297.0, 210.0), 'A5': (210.0, 148.0),
    'A': (279.4, 215.9), 'B': (431.8, 279.4), 'C': (558.8, 431.8),
    'D': (863.6, 558.8), 'E': (1117.6, 863.6),
    'USLetter': (279.4, 215.9), 'USLegal': (355.6, 215.9), 'USLedger': (431.8, 279.4),
}


# --------------------------------------------------------------------------
# small helpers
# --------------------------------------------------------------------------
def uid(*parts):
    return str(uuid.uuid5(NS, '/'.join(str(p) for p in parts)))


def fnum(v):
    s = '%.3f' % v
    s = s.rstrip('0').rstrip('.')
    return s if s not in ('-0', '') else '0'


def kstr(s):
    return s.replace('\\', '\\\\').replace('"', '\\"').replace('\n', '\\n')


def kcolor(c):
    return '%d %d %d 1' % tuple(max(0, min(255, round(x * 255))) for x in c)


def is_white(c):
    return all(x > 0.985 for x in c)


def paper_spec(w_mm, h_mm, tol=2.0):
    """-> (name, portrait, w, h) closest KiCad paper for the given box."""
    portrait = h_mm > w_mm
    pw, ph = (min(w_mm, h_mm), max(w_mm, h_mm))
    best, best_err = None, 1e9
    for name, (sw, sh) in PAPERS.items():
        err = abs(pw - sw) + abs(ph - sh)
        if err < best_err:
            best, best_err = (name, sw, sh), err
    if best and best_err <= 2 * tol:
        return best[0], portrait, (best[1], best[2])
    return 'User', portrait, (w_mm, h_mm)


def paper_clause(name, portrait, dims):
    if name == 'User':
        return '(paper "User" %s %s)' % (fnum(dims[0]), fnum(dims[1]))
    return '(paper "%s"%s)' % (name, ' portrait' if portrait else '')


def auto_title(texts, min_pt=11.0):
    """Guess a page title: overwhelmingly large text near the page top."""
    if not texts:
        return ''
    sizes = sorted(t['size'] for t in texts)
    med = sizes[len(sizes) // 2]
    mx = sizes[-1]
    if mx < max(2.2 * med, min_pt):
        return ''
    cands = [t for t in texts if t['size'] >= 0.92 * mx]
    cands.sort(key=lambda t: (round(t['y'] / 4.0), t['x']))
    title = ' '.join(t['text'].strip() for t in cands).strip()
    title = re.sub(r'\s+', ' ', title)
    return title[:64]


# --------------------------------------------------------------------------
# one page -> one .kicad_sch
# --------------------------------------------------------------------------
def write_sheet(pdf, page_obj, out_path, page_title, page_no, total,
                source_name='', tj_split=150.0, stats=None):
    w_pt, h_pt, content, res = pdf.page_info(page_obj)
    d = pdfvec.extract(h_pt, content, res['fonts'], tj_split=tj_split)
    w_mm, h_mm = w_pt * K, h_pt * K
    pname, portrait, dims = paper_spec(w_mm, h_mm)

    L = []
    A = L.append
    A('(kicad_sch')
    A('\t(version %s)' % KICAD_VERSION)
    A('\t(generator "eeschema")')
    A('\t(generator_version "%s")' % GENERATOR_VERSION)
    A('\t(uuid "%s")' % uid('sheet', source_name, page_no))
    A('\t' + paper_clause(pname, portrait, dims))
    A('\t(title_block')
    A('\t\t(title "%s")' % kstr(page_title))
    A('\t\t(comment 1 "Sheet %d/%d - graphics reconstructed from %s")'
      % (page_no, total, kstr(os.path.basename(source_name))))
    A('\t)')
    A('\t(lib_symbols)')

    cnt = {'poly': 0, 'polyline': 0, 'text': 0}
    idx = 0

    for it in d['polys']:
        if is_white(it['color']) or len(it['pts']) < 3:
            continue
        pts = ' '.join('(xy %s %s)' % (fnum(x * K), fnum((h_pt - y) * K)) for x, y in it['pts'])
        idx += 1
        A('\t(polyline')
        A('\t\t(pts')
        A('\t\t\t%s' % pts)
        A('\t\t)')
        A('\t\t(stroke (width 0) (type default))')
        A('\t\t(fill (type color) (color %s))' % kcolor(it['color']))
        A('\t\t(uuid "%s")' % uid('poly', source_name, page_no, idx))
        A('\t)')
        cnt['poly'] += 1

    for it in d['lines']:
        if len(it['pts']) < 2:
            continue
        pts = ' '.join('(xy %s %s)' % (fnum(x * K), fnum((h_pt - y) * K)) for x, y in it['pts'])
        idx += 1
        A('\t(polyline')
        A('\t\t(pts')
        A('\t\t\t%s' % pts)
        A('\t\t)')
        A('\t\t(stroke')
        A('\t\t\t(width %s)' % fnum(max(it['w'] * K, 0.05)))
        A('\t\t\t(type default)')
        A('\t\t\t(color %s)' % kcolor(it['color']))
        A('\t\t)')
        A('\t\t(fill (type none))')
        A('\t\t(uuid "%s")' % uid('line', source_name, page_no, idx))
        A('\t)')
        cnt['polyline'] += 1

    for it in d['texts']:
        txt = it['text']
        if not txt.strip():
            continue
        em = it['size'] * K                      # em box in mm
        hgt = em * it['cap']                     # cap height = KiCad size H
        target = it.get('adv_em', 0.6 * len(txt)) * em * 0.97
        units = sum(ADVANCE.get(c, ADV_DEF) for c in txt) or 1.0
        wid = max(WMIN * em, min(WMAX * em, target / units))
        ang = it['ang'] % 360
        snap = min((0, 90, 180, 270), key=lambda a: min(abs(ang - a), 360 - abs(ang - a)))
        x = it['x'] * K
        y = (h_pt - it['y']) * K + 0.25 * hgt   # baseline -> KiCad text anchor
        idx += 1
        A('\t(text "%s"' % kstr(txt))
        A('\t\t(exclude_from_sim no)')
        A('\t\t(at %s %s %d)' % (fnum(x), fnum(y), snap))
        A('\t\t(effects')
        A('\t\t\t(font (size %s %s) (color %s))' % (fnum(hgt), fnum(wid), kcolor(it['color'])))
        A('\t\t\t(justify left bottom)')
        A('\t\t)')
        A('\t\t(uuid "%s")' % uid('text', source_name, page_no, idx))
        A('\t)')
        cnt['text'] += 1

    A('\t(sheet_instances (path "/" (page "1")))')
    A(')')
    with open(out_path, 'w', encoding='utf-8') as fh:
        fh.write('\n'.join(L) + '\n')

    if stats is not None:
        stats.update(cnt)
        stats['paper'] = pname + (' portrait' if portrait else '')
        stats['size_mm'] = [round(w_mm, 1), round(h_mm, 1)]
    return cnt


# --------------------------------------------------------------------------
# root sheet + project
# --------------------------------------------------------------------------
def grid_layout(n, pw, ph):
    """-> (cols, rows, cell_w, cell_h, x0, y0, gap)"""
    mx, my, gap = 20.0, 16.0, 12.0
    avail_w = pw - 2 * mx
    avail_h = ph - 2 * my - 22.0            # leave room for the header text
    best = None
    for cols in range(1, n + 1):
        rows = int(math.ceil(n / float(cols)))
        cw = (avail_w - (cols - 1) * gap) / cols
        ch = (avail_h - (rows - 1) * gap) / rows
        if cw <= 8 or ch <= 6:
            continue
        score = min(cw, ch * 1.7)           # prefer roomy cells
        if best is None or score > best[0] + 0.5:
            best = (score, cols, rows, cw, ch)
    if best is None:
        cols = max(1, int(round(math.sqrt(n))))
        rows = int(math.ceil(n / float(cols)))
        cw = (avail_w - (cols - 1) * gap) / cols
        ch = (avail_h - (rows - 1) * gap) / rows
    else:
        _, cols, rows, cw, ch = best
    x0 = (pw - (cols * cw + (cols - 1) * gap)) / 2.0
    y0 = my + 22.0
    return cols, rows, cw, ch, x0, y0, gap


def write_root(path, project, root_uuid, sheets, titles, source_name):
    """sheets: list of relative sheet file paths."""
    n = len(sheets)
    pname, portrait, dims = paper_spec(594.0, 420.0) if n > 6 else paper_spec(297.0, 210.0)
    pw, ph = dims
    cols, rows, cw, ch, x0, y0, gap = grid_layout(n, pw, ph)

    L = []
    A = L.append
    A('(kicad_sch')
    A('\t(version %s)' % KICAD_VERSION)
    A('\t(generator "eeschema")')
    A('\t(generator_version "%s")' % GENERATOR_VERSION)
    A('\t(uuid "%s")' % root_uuid)
    A('\t' + paper_clause(pname, portrait, dims))
    A('\t(title_block')
    A('\t\t(title "%s")' % kstr(project))
    A('\t\t(comment 1 "%d sheets reconstructed from %s")'
      % (n, kstr(os.path.basename(source_name))))
    A('\t)')
    A('\t(lib_symbols)')

    for i, rel in enumerate(sheets):
        r, c = divmod(i, cols)
        x = x0 + c * (cw + gap)
        y = y0 + r * (ch + gap)
        name = titles[i] if i < len(titles) else 'Sheet %d' % (i + 1)
        A('\t(sheet')
        A('\t\t(at %s %s)' % (fnum(x), fnum(y)))
        A('\t\t(size %s %s)' % (fnum(cw), fnum(ch)))
        A('\t\t(exclude_from_sim no)')
        A('\t\t(in_bom yes)')
        A('\t\t(on_board yes)')
        A('\t\t(dnp no)')
        A('\t\t(stroke (width 0.1524) (type solid))')
        A('\t\t(fill (color 0 0 0 0.0000))')
        A('\t\t(uuid "%s")' % uid('sheetblk', project, i))
        A('\t\t(property "Sheetname" "%s"' % kstr(name))
        A('\t\t\t(at %s %s 0)' % (fnum(x), fnum(y - 1.0)))
        A('\t\t\t(show_name no)')
        A('\t\t\t(do_not_autoplace no)')
        A('\t\t\t(effects (font (size 2.0 2.0)) (justify left bottom))')
        A('\t\t)')
        A('\t\t(property "Sheetfile" "%s"' % kstr(rel))
        A('\t\t\t(at %s %s 0)' % (fnum(x), fnum(y + ch + 1.0)))
        A('\t\t\t(show_name no)')
        A('\t\t\t(do_not_autoplace no)')
        A('\t\t\t(effects (font (size 1.6 1.6)) (justify left top))')
        A('\t\t)')
        A('\t\t(instances')
        A('\t\t\t(project "%s"' % kstr(project))
        A('\t\t\t\t(path "/%s"' % root_uuid)
        A('\t\t\t\t\t(page "%d")' % (i + 2))
        A('\t\t\t\t)')
        A('\t\t\t)')
        A('\t\t)')
        A('\t)')

    header = '%s\\n%d sheets, graphics reconstructed from %s' % (
        kstr(project), n, kstr(os.path.basename(source_name)))
    A('\t(text "%s"' % header)
    A('\t\t(exclude_from_sim no)')
    A('\t\t(at 20 18 0)')
    A('\t\t(effects (font (size 4 4) (color 0 0 220 1)) (justify left bottom))')
    A('\t\t(uuid "%s")' % uid('header', project))
    A('\t)')
    A('\t(sheet_instances (path "/" (page "1")))')
    A(')')
    with open(path, 'w', encoding='utf-8') as fh:
        fh.write('\n'.join(L) + '\n')


def write_project_file(path, project, root_uuid):
    pro = {
        "board": {},
        "boards": [],
        "cvpcb": {"equivalence_files": []},
        "libraries": {"pinned_footprint_libs": [], "pinned_symbol_libs": []},
        "meta": {"filename": project + ".kicad_pro", "version": 3},
        "schematic": {
            "page_layout_descr_file": "drawing_sheet.kicad_wks",
            "annotate_start_num": 0,
            "drawing": {"dashed_lines_dash_length_ratio": 12.0},
            "legacy_lib_dir": "", "legacy_lib_list": [],
            "meta": {"version": 1},
            "net_format_name": "", "spice_current_sheet_as_root": False,
            "spice_external_command": 'spice "%I"',
            "spice_model_current_sheet_as_root": True,
            "spice_save_all_currents": False, "spice_save_all_dissipations": False,
            "spice_save_all_voltages": False, "subpart_first_id": 65,
            "subpart_id_separator": 0,
        },
        "sheets": [[root_uuid, ""]],
        "text_variables": {},
    }
    with open(path, 'w', encoding='utf-8') as fh:
        json.dump(pro, fh, indent=2)


BLANK_WKS = ('(page_layout\n'
             '  (setup (textsize 1.5 1.5) (linewidth 0.15) (textlinewidth 0.15)\n'
             '  (left_margin 0) (right_margin 0) (top_margin 0) (bottom_margin 0))\n'
             ')\n')


# --------------------------------------------------------------------------
# whole project
# --------------------------------------------------------------------------
ADVANCE = {}


def load_advance(path=None):
    global ADVANCE
    if path is None:
        path = os.path.join(os.path.dirname(os.path.abspath(__file__)), 'data', 'advance.json')
    with open(path, encoding='utf-8') as fh:
        ADVANCE = json.load(fh)
    return ADVANCE


def convert(pdf_path, out_dir, project=None, titles=None, tj_split=150.0,
            sheet_dir='sheets', source_title=None, log=print):
    """Build a complete KiCad project from a vector-PDF schematic.

    titles : optional list of per-page titles (falls back to auto detection)
    -> manifest dict
    """
    if not ADVANCE:
        load_advance()
    pdf = pdfvec.PDF(pdf_path)
    pages = pdf.pages()
    if not pages:
        raise RuntimeError('no pages found - is this a scanned/raster PDF?')
    project = project or os.path.splitext(os.path.basename(pdf_path))[0]
    project = re.sub(r'[^\w.\- ]+', '_', project).strip() or 'schematic'

    out_dir = os.path.abspath(out_dir)
    sdir = os.path.join(out_dir, sheet_dir) if sheet_dir else out_dir
    os.makedirs(sdir, exist_ok=True)

    root_uuid = uid('root', project)
    rels, sheet_stats = [], []

    for i, pobj in enumerate(pages, 1):
        w_pt, h_pt, content, res = pdf.page_info(pobj)
        probe = pdfvec.extract(h_pt, content, res['fonts'], tj_split=tj_split)
        title = ''
        if titles and i - 1 < len(titles) and titles[i - 1].strip():
            title = titles[i - 1].strip()
        if not title:
            title = auto_title(probe['texts']) or 'Sheet %d' % i
        fname = 'sheet_%02d.kicad_sch' % i
        rel = sheet_dir.replace('\\', '/') + '/' + fname if sheet_dir else fname
        st = {}
        write_sheet(pdf, pobj, os.path.join(sdir, fname), title, i, len(pages),
                    source_name=pdf_path, tj_split=tj_split, stats=st)
        st['title'] = title
        st['file'] = rel
        sheet_stats.append(st)
        rels.append(rel)
        log('  [%2d/%2d] %-28s %s  poly=%d line=%d text=%d'
            % (i, len(pages), title, fname, st['poly'], st['polyline'], st['text']))

    write_root(os.path.join(out_dir, project + '.kicad_sch'),
               project, root_uuid, rels, [s['title'] for s in sheet_stats],
               pdf_path)
    write_project_file(os.path.join(out_dir, project + '.kicad_pro'), project, root_uuid)
    with open(os.path.join(out_dir, 'drawing_sheet.kicad_wks'), 'w', encoding='utf-8') as fh:
        fh.write(BLANK_WKS)

    manifest = {
        'tool': 'pdf2kicad',
        'version': 1,
        'created': datetime.datetime.now().isoformat(timespec='seconds'),
        'source': os.path.abspath(pdf_path),
        'source_size': os.path.getsize(pdf_path),
        'project': project,
        'root_sheet': project + '.kicad_sch',
        'pages': len(pages),
        'sheets': sheet_stats,
    }
    with open(os.path.join(out_dir, '.pdf2kicad.json'), 'w', encoding='utf-8') as fh:
        json.dump(manifest, fh, indent=1, ensure_ascii=False)
    return manifest
