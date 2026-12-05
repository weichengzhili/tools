#!/usr/bin/env python3
"""pdf2kicad - turn a vector schematic PDF into a KiCad project.

Usage
  python pdf2kicad.py schematic.pdf                 -> ./schematic/ project
  python pdf2kicad.py schematic.pdf -o out -n MyBoard
  python pdf2kicad.py schematic.pdf --titles titles.txt --export pdf

Every PDF page becomes one sheet holding the original vector graphics and
text at 1:1 scale, plus a root sheet, a .kicad_pro and a blank drawing frame.
Pure graphics: no wires, no netlist, no footprints.
"""

import os
import sys
import glob
import shutil
import argparse
import subprocess

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))

import kicadgen


def find_kicad_cli(explicit=None):
    if explicit:
        return explicit if os.path.isfile(explicit) else None
    env = os.environ.get('KICAD_CLI') or os.environ.get('KICAD_CLI_PATH')
    if env and os.path.isfile(env):
        return env
    for name in ('kicad-cli', 'kicad-cli.exe'):
        p = shutil.which(name)
        if p:
            return p
    pats = []
    for root in (os.environ.get('KICAD_ROOT'), 'C:/Program Files/KiCad', 'C:/Program Files (x86)/KiCad',
                 'D:/Program Files/KiCad', 'F:/pcb'):
        if root:
            pats += [os.path.join(root, '*', 'bin', 'kicad-cli.exe'),
                     os.path.join(root, 'bin', 'kicad-cli.exe')]
    for pat in pats:
        hits = sorted(glob.glob(pat), reverse=True)
        if hits:
            return hits[0]
    return None


def read_titles(path):
    """One title per line; '#' lines are comments; empty lines mean auto-detect."""
    if not path:
        return []
    with open(path, encoding='utf-8-sig') as fh:
        out = []
        for line in fh:
            line = line.rstrip('\r\n')
            if line.lstrip().startswith('#'):
                continue
            out.append(line.strip())
    return out


def main(argv=None):
    ap = argparse.ArgumentParser(
        prog='pdf2kicad',
        description='Convert a vector schematic PDF into a KiCad project (graphics + text, 1:1).')
    ap.add_argument('pdf', help='source PDF (vector schematic, not a scan)')
    ap.add_argument('-o', '--out', help='output directory (default: ./<pdf name>)')
    ap.add_argument('-n', '--name', help='project name (default: pdf file name)')
    ap.add_argument('--titles', help='text file with one sheet title per line ("#" to skip auto-detect)')
    ap.add_argument('--sheet-dir', default='sheets',
                    help='sub-directory for the sheet files (default: sheets, "" = flat)')
    ap.add_argument('--tj-split', type=float, default=150.0,
                    help='TJ adjustment (1/1000 em) that starts a new text run (default 150)')
    ap.add_argument('--advance', help='override the stroke-font advance table (JSON)')
    ap.add_argument('--export', choices=['none', 'pdf', 'svg'], default='pdf',
                    help='export a check copy with kicad-cli (default pdf, skipped if CLI missing)')
    ap.add_argument('--kicad-cli', help='path to kicad-cli executable')
    ap.add_argument('-q', '--quiet', action='store_true', help='only print the summary')
    args = ap.parse_args(argv)

    if not os.path.isfile(args.pdf):
        sys.exit('error: no such file: %s' % args.pdf)

    out = args.out
    if not out:
        out = os.path.join(os.path.dirname(os.path.abspath(args.pdf)),
                           os.path.splitext(os.path.basename(args.pdf))[0])

    log = (lambda *a, **k: None) if args.quiet else print
    if args.advance:
        kicadgen.load_advance(args.advance)

    log('source : %s' % os.path.abspath(args.pdf))
    log('output : %s' % os.path.abspath(out))
    manifest = kicadgen.convert(args.pdf, out, project=args.name,
                                titles=read_titles(args.titles),
                                tj_split=args.tj_split,
                                sheet_dir=args.sheet_dir, log=log)

    proj = manifest['project']
    total = sum(s['text'] for s in manifest['sheets'])
    print('')
    print('project  : %s' % os.path.join(os.path.abspath(out), proj + '.kicad_pro'))
    print('sheets   : %d  (text runs: %d)' % (manifest['pages'], total))

    if args.export != 'none':
        cli = find_kicad_cli(args.kicad_cli)
        if not cli:
            print('export   : skipped (kicad-cli not found, pass --kicad-cli)')
        else:
            out_abs = os.path.abspath(out)
            root = os.path.join(out_abs, manifest['root_sheet'])
            if args.export == 'pdf':
                dest = os.path.join(out_abs, proj + '.pdf')
                cmd = [cli, 'sch', 'export', 'pdf', '-o', dest, root]
            else:
                dest = os.path.join(out_abs, 'svg')
                cmd = [cli, 'sch', 'export', 'svg', '-o', dest, root]
            p = subprocess.run(cmd, capture_output=True)
            ok = p.returncode == 0
            print('export   : %s' % ('ok -> ' + dest if ok else
                                    'failed rc=%d %s' % (p.returncode,
                                                         p.stderr.decode('utf-8', 'replace').strip())))
    return 0


if __name__ == '__main__':
    sys.exit(main())
