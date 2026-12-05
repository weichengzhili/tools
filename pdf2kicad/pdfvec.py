"""pdfvec - minimal dependency-free PDF vector / text extractor.

Purpose: pull every painted path and every text run out of a *vector* PDF
(schematic plots exported by Altium / OrCAD / KiCad / Eagle ...) as flat
primitives in device points, y-up, so that they can be re-emitted into a
CAD format.

Deliberately no third-party deps: reads xref-less object bodies, inflates
FlateDecode streams, unpacks /ObjStm object streams, walks the page tree,
parses Type0/CIDFontType2 fonts (ToUnicode CMap + embedded TrueType hmtx
advance widths), and replays the content-stream graphics/text state machine.
"""

import re
import zlib
import struct
import math


# --------------------------------------------------------------------------
# low level object container
# --------------------------------------------------------------------------
class PDF:
    def __init__(self, path):
        with open(path, 'rb') as fh:
            self.data = fh.read()
        self.objs = {}
        for m in re.finditer(rb'(\d+)\s+0\s+obj(.*?)endobj', self.data, re.S):
            self.objs[int(m.group(1))] = m.group(2)
        self._font_cache = {}
        self._inherit = {}
        self._unpack_objstm()

    # ---- raw object access ------------------------------------------------
    def raw(self, n):
        """-> (decompressed stream bytes or None, dictionary header bytes)."""
        o = self.objs[n]
        i = o.find(b'stream')
        if i < 0:
            return None, o
        hdr, s = o[:i], i + 6
        if o[s:s + 2] == b'\r\n':
            s += 2
        elif o[s:s + 1] in (b'\n', b'\r'):
            s += 1
        raw = o[s:o.rfind(b'endstream')]
        if b'FlateDecode' in hdr:
            try:
                raw = zlib.decompress(raw)
            except zlib.error:
                raw = zlib.decompressobj().decompress(raw)
        return raw, hdr

    def _unpack_objstm(self):
        """Expand compressed object streams (/Type /ObjStm) into self.objs."""
        for n in list(self.objs):
            o = self.objs[n]
            if b'/ObjStm' not in o:
                continue
            mn = re.search(rb'/N\s+(\d+)', o)
            mf = re.search(rb'/First\s+(\d+)', o)
            if not (mn and mf):
                continue
            try:
                body = self.raw(n)[0]
            except Exception:
                continue
            if not body:
                continue
            count, first = int(mn.group(1)), int(mf.group(1))
            hdr = body[:first].split()
            if len(hdr) < count * 2:
                continue
            for i in range(count):
                try:
                    onum = int(hdr[2 * i])
                    off = int(hdr[2 * i + 1])
                    end = int(hdr[2 * i + 3]) if i + 1 < count else len(body) - first
                except (ValueError, IndexError):
                    break
                if onum in self.objs:
                    continue
                self.objs[onum] = body[first + off:first + end]

    # ---- page tree --------------------------------------------------------
    def pages(self):
        """Page object numbers in document order (falls back to object order)."""
        order = []
        try:
            root = None
            m = re.search(rb'/Root\s+(\d+)\s+0\s+R', self.data)
            if m:
                cat = self.objs[int(m.group(1))]
                pm = re.search(rb'/Pages\s+(\d+)\s+0\s+R', cat)
                if pm:
                    root = int(pm.group(1))
            if root is None:
                for n, o in self.objs.items():
                    if re.search(rb'/Type\s*/Pages(?!\w)', o) and b'/Parent' not in o:
                        root = n
                        break
            if root is not None:
                self._walk(root, {}, order, set())
        except Exception:
            order = []
        if not order:
            for n, o in self.objs.items():
                oc = re.sub(rb'\s+', b'', o)
                if b'/Type/Page' in oc and b'/Type/Pages' not in oc:
                    order.append(n)
            order.sort()
        return order

    def _walk(self, n, inherited, out, seen):
        if n in seen or len(out) > 5000:
            return
        seen.add(n)
        o = self.objs.get(n)
        if o is None:
            return
        d = dict(inherited)
        for key in (rb'/MediaBox', rb'/Resources', rb'/CropBox', rb'/Rotate'):
            m = re.search(key + rb'\s*(\[[^\]]*\]|\d+\s+0\s+R|[\d.-]+)', o)
            if m:
                d[key] = m.group(1)
        if re.search(rb'/Type\s*/Pages(?!\w)', o):
            kids = re.search(rb'/Kids\s*\[(.*?)\]', o, re.S)
            if kids:
                for kid in re.findall(rb'(\d+)\s+0\s+R', kids.group(1)):
                    self._walk(int(kid), d, out, seen)
        elif re.search(rb'/Type\s*/Page(?!\w)', o):
            self._inherit[n] = d
            out.append(n)

    def page_info(self, n):
        """-> (width_pt, height_pt, content_bytes, {'fonts': {...}})"""
        d = self._inherit.get(n, {})
        mb = None
        m = re.search(rb'/MediaBox\s*\[\s*([-\d.]+)\s+([-\d.]+)\s+([-\d.]+)\s+([-\d.]+)', self.objs[n])
        if m:
            mb = [float(x) for x in m.groups()]
        elif rb'/MediaBox' in d:
            mm = re.findall(rb'[-\d.]+', d[rb'/MediaBox'])
            if len(mm) >= 4:
                mb = [float(x) for x in mm[:4]]
        if mb is None:
            mb = [0.0, 0.0, 595.0, 842.0]
        x0, y0, x1, y1 = mb
        w, h = abs(x1 - x0), abs(y1 - y0)

        refs = []
        o = self.objs[n]
        cm = re.search(rb'/Contents\s*(\[([^\]]*)\]|(\d+)\s+0\s+R)', o)
        if cm:
            if cm.group(3):
                refs = [int(cm.group(3))]
            else:
                refs = [int(x) for x in re.findall(rb'(\d+)\s+0\s+R', cm.group(2))]
        elif isinstance(d.get(rb'/Contents'), bytes):
            refs = [int(x) for x in re.findall(rb'(\d+)', d[rb'/Contents'])]

        res = {'fonts': {}}
        rm = re.search(rb'/Resources\s+(\d+)\s+0\s+R', o)
        if rm:
            res = self.res_dict(int(rm.group(1)))
        elif b'/Resources' in o:
            rm2 = re.search(rb'/Resources\s*(<<.*?>>)', o, re.S)
            if rm2:
                res = {'fonts': self._fonts_in(rm2.group(1))}
        elif rb'/Resources' in d:
            v = d[rb'/Resources']
            mr = re.match(rb'(\d+)\s+0\s+R', v)
            if mr:
                res = self.res_dict(int(mr.group(1)))
        content = b'\n'.join((self.raw(r)[0] or b'') for r in refs)
        return w, h, content, res

    # ---- resources --------------------------------------------------------
    def res_dict(self, n):
        o = self.objs[n]
        return {'fonts': self._fonts_in(o), 'xobjects': self._xobjects_in(o)}

    def _fonts_in(self, blob):
        fonts = {}
        fm = re.search(rb'/Font\s*<<(.*?)>>', blob, re.S)
        if fm:
            for k, v in re.findall(rb'/(\w+)\s+(\d+)\s+0\s+R', fm.group(1)):
                fonts[k.decode()] = self.font(int(v))
            return fonts
        fm = re.search(rb'/Font\s+(\d+)\s+0\s+R', blob)
        if fm:
            sub = self.objs[int(fm.group(1))]
            for k, v in re.findall(rb'/(\w+)\s+(\d+)\s+0\s+R', sub):
                fonts[k.decode()] = self.font(int(v))
        return fonts

    def _xobjects_in(self, blob):
        out = []
        xm = re.search(rb'/XObject\s*<<(.*?)>>', blob, re.S)
        if xm:
            for k, v in re.findall(rb'/(\w+)\s+(\d+)\s+0\s+R', xm.group(1)):
                o = self.objs.get(int(v), b'')
                if b'/Image' in o:
                    out.append(k.decode())
        return out

    # ---- fonts ------------------------------------------------------------
    def font(self, n):
        if n in self._font_cache:
            return self._font_cache[n]
        o = self.objs[n]
        name = re.search(rb'/BaseFont\s*/([\w+.-]+)', o)
        f = {'name': name.group(1).decode() if name else '?',
             'table': {}, 'cap': 0.716, 'widths': {}, 'adv': {}, 'upem': 2048,
             'cid': b'/CIDFont' in o or b'/Identity' in o}

        tm = re.search(rb'/ToUnicode\s+(\d+)\s+0\s+R', o)
        if tm:
            f['table'] = self.parse_tounicode(int(tm.group(1)))

        # descendant font of a Type0 holds the TrueType program
        desc = o
        dm = re.search(rb'/DescendantFonts\s*\[\s*(\d+)\s+0\s+R', o)
        if dm:
            desc = self.objs.get(int(dm.group(1)), o)

        ff = re.search(rb'/FontFile2\s+(\d+)\s+0\s+R', desc)
        if not ff:
            ff = re.search(rb'/FontFile2\s+(\d+)\s+0\s+R', o)
        if ff:
            upem = self.units_per_em(int(ff.group(1))) or 2048
            f['upem'] = upem
            f['adv'] = self.advances(int(ff.group(1)))

        cm = re.search(rb'/CapHeight\s+(-?\d+)', desc)
        if cm:
            f['cap'] = float(cm.group(1)) / max(f['upem'], 1)

        wr = re.search(rb'/W\s+(\d+)\s+0\s+R', desc)
        if wr:
            f['widths'] = self.parse_widths(int(wr.group(1)))
        else:
            wm = re.search(rb'/W\s*\[(.*?)\]\s*\]', desc, re.S)
            if wm:
                f['widths'] = self.parse_widths_str(wm.group(1).decode('latin-1'))

        self._font_cache[n] = f
        return f

    def advances(self, n):
        """gid -> advance width in em units (from hmtx)."""
        out = {}
        try:
            f = self.raw(n)[0]
            ntab = struct.unpack('>H', f[4:6])[0]
            tab = {}
            for i in range(ntab):
                tag, cs, off, ln = struct.unpack('>4sIII', f[12 + 16 * i:28 + 16 * i])
                tab[tag] = (off, ln)
            if not all(k in tab for k in (b'head', b'hhea', b'hmtx', b'maxp')):
                return out
            upem = struct.unpack('>H', f[tab[b'head'][0] + 18:tab[b'head'][0] + 20])[0] or 1000
            nh = struct.unpack('>H', f[tab[b'hhea'][0] + 34:tab[b'hhea'][0] + 36])[0]
            ng = struct.unpack('>H', f[tab[b'maxp'][0] + 4:tab[b'maxp'][0] + 6])[0]
            hoff = tab[b'hmtx'][0]
            last = 0
            for g in range(min(ng, 65536)):
                if g < nh:
                    last = struct.unpack('>H', f[hoff + 4 * g:hoff + 4 * g + 2])[0]
                out[g] = last / upem
        except Exception:
            pass
        return out

    def units_per_em(self, n):
        try:
            f = self.raw(n)[0]
            ntab = struct.unpack('>H', f[4:6])[0]
            for i in range(ntab):
                tag, cs, off, ln = struct.unpack('>4sIII', f[12 + 16 * i:28 + 16 * i])
                if tag == b'head':
                    return struct.unpack('>H', f[off + 18:off + 20])[0]
        except Exception:
            pass
        return 0

    def parse_widths(self, n):
        return self.parse_widths_str((self.raw(n)[0] or b'').decode('latin-1'))

    def parse_widths_str(self, s):
        """Parse /W : [ c [w w ...] | cfirst clast w ]*"""
        w = {}
        toks = re.findall(r'\[|\]|-?\d+\.?\d*', s)
        i = 0
        while i < len(toks):
            if toks[i] in ('[', ']'):
                i += 1
                continue
            c = int(float(toks[i]))
            i += 1
            if i < len(toks) and toks[i] == '[':
                i += 1
                k = 0
                while i < len(toks) and toks[i] != ']':
                    w[c + k] = float(toks[i])
                    k += 1
                    i += 1
                i += 1
            elif i + 1 < len(toks):
                clast = int(float(toks[i]))
                ww = float(toks[i + 1])
                i += 2
                for cc in range(c, min(clast, c + 8000) + 1):
                    w[cc] = ww
        return w

    def parse_tounicode(self, n):
        s = (self.raw(n)[0] or b'').decode('latin-1')
        table = {}
        for blk in re.findall(r'beginbfchar(.*?)endbfchar', s, re.S):
            for a, b in re.findall(r'<([0-9A-Fa-f]+)>\s*<([0-9A-Fa-f]+)>', blk):
                table[int(a, 16)] = ''.join(chr(int(b[i:i + 4], 16)) for i in range(0, len(b), 4))
        for blk in re.findall(r'beginbfrange(.*?)endbfrange', s, re.S):
            for a, b, c in re.findall(r'<([0-9A-Fa-f]+)>\s*<([0-9A-Fa-f]+)>\s*<([0-9A-Fa-f]+)>', blk):
                lo, hi, st = int(a, 16), int(b, 16), int(c, 16)
                for i in range(lo, min(hi, lo + 65535) + 1):
                    table[i] = chr(st + (i - lo))
        return table


# --------------------------------------------------------------------------
# content stream tokenizer
# --------------------------------------------------------------------------
TOKEN = re.compile(rb'''
    (?P<num>[+-]?(?:\d+\.?\d*|\.\d+))
  | (?P<name>/[^\s/<>\[\]()%]*)
  | (?P<hex><[0-9A-Fa-f\s]*>)
  | (?P<str>\((?:[^()\\]|\\.|\([^()]*\))*\))
  | (?P<op>[A-Za-z'"*]+)
  | (?P<delim>[\[\]{}])
  | (?P<ws>\s+|%[^\n]*)
''', re.X | re.S)


def unescape(b):
    out = bytearray()
    i = 0
    while i < len(b):
        c = b[i]
        if c == 0x5c and i + 1 < len(b):
            i += 1
            e = b[i]
            m = {0x6e: 10, 0x72: 13, 0x74: 9, 0x62: 8, 0x66: 12,
                 0x28: 0x28, 0x29: 0x29, 0x5c: 0x5c}
            if e in m:
                out.append(m[e])
                i += 1
            elif 0x30 <= e <= 0x37:
                o = 0
                for _ in range(3):
                    if i < len(b) and 0x30 <= b[i] <= 0x37:
                        o = o * 8 + (b[i] - 0x30)
                        i += 1
                    else:
                        break
                out.append(o & 0xFF)
            elif e in (10, 13):
                i += 1
            else:
                out.append(e)
                i += 1
        else:
            out.append(c)
            i += 1
    return bytes(out)


def tokens(buf):
    pos, n = 0, len(buf)
    while pos < n:
        m = TOKEN.match(buf, pos)
        if not m:
            pos += 1
            continue
        pos = m.end()
        k = m.lastgroup
        if k == 'ws':
            continue
        v = m.group()
        if k == 'num':
            yield ('num', float(v))
        elif k == 'name':
            yield ('name', v[1:].decode('latin-1'))
        elif k == 'hex':
            h = re.sub(rb'\s', b'', v[1:-1])
            if len(h) % 2:
                h += b'0'
            yield ('str', bytes.fromhex(h.decode()))
        elif k == 'str':
            yield ('str', unescape(v[1:-1]))
        elif k in ('delim',):
            yield ('delim', v)
        elif k == 'op':
            yield ('op', v.decode('latin-1'))


# --------------------------------------------------------------------------
# matrix helpers
# --------------------------------------------------------------------------
IDENT = (1.0, 0.0, 0.0, 1.0, 0.0, 0.0)


def mmul(m, n):
    a, b, c, d, e, f = m
    A, B, C, D, E, F = n
    return (a * A + b * C, a * B + b * D, c * A + d * C, c * B + d * D,
            e * A + f * C + E, e * B + f * D + F)


def apply(m, x, y):
    a, b, c, d, e, f = m
    return a * x + c * y + e, b * x + d * y + f


def flatten(sp, steps=12):
    """Subpath -> polyline point list; cubic beziers subdivided."""
    out, cur = [], None
    for p in sp:
        if p[0] == 'l':
            cur = (p[1], p[2])
            out.append(cur)
        else:
            if cur is None:
                cur = (p[1], p[2])
                out.append(cur)
            x0, y0 = cur
            x1, y1, x2, y2, x3, y3 = p[1:]
            for i in range(1, steps + 1):
                t = i / steps
                u = 1 - t
                out.append((u ** 3 * x0 + 3 * u * u * t * x1 + 3 * u * t * t * x2 + t ** 3 * x3,
                            u ** 3 * y0 + 3 * u * u * t * y1 + 3 * u * t * t * y2 + t ** 3 * y3))
            cur = (x3, y3)
    return out


# --------------------------------------------------------------------------
# content stream interpreter
# --------------------------------------------------------------------------
def extract(page_h, content, fonts, tj_split=150.0, stats=None):
    """Replay a page content stream.

    Returns {'lines': [...], 'polys': [...], 'texts': [...]} in device points,
    y-up (PDF user space, origin bottom-left).

    tj_split: a TJ array holds several strings separated by horizontal
    adjustments.  EDA exporters put a whole label in one element and then a
    big negative adjustment before the next label.  Any |adjust| (1/1000 em)
    above this value starts a new text run.  Kerning stays well below it.
    """
    ctm, stack = IDENT, []
    cw, sc, fc = 1.0, (0, 0, 0), (0, 0, 0)
    subpaths, cur = [], None
    lines, polys, texts = [], [], []
    tlm = tm = IDENT
    fsize, fkey, leading = 10.0, None, 0.0
    o = []

    def push():
        nonlocal cur
        if cur:
            subpaths.append(cur)
        cur = None

    def paint(stroke, fill):
        nonlocal subpaths, cur
        push()
        det = abs(ctm[0] * ctm[3] - ctm[1] * ctm[2])
        scale = det ** 0.5 if det else 1.0
        for sp in subpaths:
            pts = flatten(sp)
            if len(pts) < 2:
                continue
            dev = [apply(ctm, x, y) for x, y in pts]
            if len(dev) == 2:
                dev = dev + [dev[-1]]
            if fill:
                polys.append({'pts': dev, 'color': fc})
            if stroke:
                lines.append({'pts': dev, 'w': max(cw * scale, 0.02), 'color': sc})
        subpaths, cur = [], None

    for kind, val in tokens(content):
        if kind == 'delim':
            o.append(val.decode())
            continue
        if kind != 'op':
            o.append(val)
            continue
        op = val
        try:
            if op == 'q':
                stack.append((ctm, cw, sc, fc))
            elif op == 'Q':
                if stack:
                    ctm, cw, sc, fc = stack.pop()
            elif op == 'cm':
                ctm = mmul(tuple(o[-6:]), ctm)
            elif op == 'w':
                cw = o[-1]
            elif op == 'RG':
                sc = tuple(o[-3:])
            elif op == 'rg':
                fc = tuple(o[-3:])
            elif op == 'G':
                v = o[-1]
                sc = (v, v, v)
            elif op == 'g':
                v = o[-1]
                fc = (v, v, v)
            elif op == 'K':
                c_, m_, y, k = o[-4:]
                sc = ((1 - c_) * (1 - k), (1 - m_) * (1 - k), (1 - y) * (1 - k))
            elif op == 'k':
                c_, m_, y, k = o[-4:]
                fc = ((1 - c_) * (1 - k), (1 - m_) * (1 - k), (1 - y) * (1 - k))
            elif op == 'm':
                push()
                cur = [('l', o[-2], o[-1])]
            elif op == 'l':
                if cur is not None:
                    cur.append(('l', o[-2], o[-1]))
            elif op == 'c':
                if cur is not None:
                    cur.append(('c', *o[-6:]))
            elif op in ('v', 'y'):
                if cur is not None and len(o) >= 4:
                    cur.append(('c', *o[-4:]))
            elif op == 're':
                x, y, w, h = o[-4:]
                push()
                subpaths.append([('l', x, y), ('l', x + w, y), ('l', x + w, y + h),
                                 ('l', x, y + h), ('l', x, y)])
            elif op == 'h':
                if cur:
                    cur.append(('l', cur[0][1], cur[0][2]))
            elif op in ('S', 's', 'f', 'F', 'f*', 'B', 'B*', 'b', 'b*'):
                paint(stroke=op in ('S', 's', 'B', 'B*', 'b', 'b*'),
                      fill=op in ('f', 'F', 'f*', 'B', 'B*', 'b', 'b*'))
            elif op == 'n':
                subpaths, cur = [], None
            elif op == 'BT':
                tm = tlm = IDENT
            elif op == 'Tf':
                fsize = o[-1]
                fkey = o[-2]
            elif op == 'TL':
                leading = o[-1]
            elif op == 'Tm':
                tm = tlm = tuple(o[-6:])
            elif op == 'Td':
                tlm = mmul((1, 0, 0, 1, o[-2], o[-1]), tlm)
                tm = tlm
            elif op == 'TD':
                leading = -o[-1]
                tlm = mmul((1, 0, 0, 1, o[-2], o[-1]), tlm)
                tm = tlm
            elif op == 'T*':
                tlm = mmul((1, 0, 0, 1, 0, -leading), tlm)
                tm = tlm
            elif op in ('Tj', 'TJ', "'", '"'):
                if op in ("'", '"'):
                    tlm = mmul((1, 0, 0, 1, 0, -leading), tlm)
                    tm = tlm
                    if op == '"':
                        o = o[2:]
                fo = fonts.get(fkey) or {}
                adv = fo.get('adv') or {}
                table = fo.get('table') or {}

                def seg_width(bs):
                    cs = [(bs[i] << 8) | (bs[i + 1] if i + 1 < len(bs) else 0)
                          for i in range(0, len(bs) - 1, 2)]
                    return sum(adv.get(c, 0.6) for c in cs) * fsize, cs

                segs, tx, buf = [], 0.0, b''
                for el in o:
                    if isinstance(el, bytes):
                        buf += el
                    elif isinstance(el, float):
                        if abs(el) > tj_split and buf:
                            w, cs = seg_width(buf)
                            segs.append((tx, buf, w, cs))
                            tx += w
                            buf = b''
                        tx -= el / 1000.0 * fsize
                if buf:
                    w, cs = seg_width(buf)
                    segs.append((tx, buf, w, cs))

                for dx, bs, w, cs in segs:
                    txt = ''.join(table.get(c, '') for c in cs) if table else bs.decode('latin-1', 'replace')
                    if not txt.strip():
                        continue
                    m = mmul(mmul((1, 0, 0, 1, dx, 0), tm), ctm)
                    x, y = m[4], m[5]
                    sy = (m[2] ** 2 + m[3] ** 2) ** 0.5
                    ang = math.degrees(math.atan2(m[1], m[0]))
                    texts.append({'text': txt, 'x': x, 'y': y,
                                  'size': fsize * sy, 'ang': ang,
                                  'cap': fo.get('cap', 0.716),
                                  'adv_em': (w / fsize) if fsize else 0.6 * len(txt),
                                  'n': len(txt), 'color': fc})
        except Exception:
            pass
        o = []

    if stats is not None:
        stats.update({'lines': len(lines), 'polys': len(polys), 'texts': len(texts)})
    return {'lines': lines, 'polys': polys, 'texts': texts}
