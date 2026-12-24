#!/usr/bin/env python3
"""Makes assets/whydisk.png and assets/whydisk.gif from the made-up Mac, so no real folder is shown.

    cargo build --release && python3 scripts/picture.py target/release/whydisk

Needs Pillow. It runs `whydisk view --demo` and plays the part of the terminal.
"""
import base64, fcntl, io, os, pty, re, select, struct, sys, tempfile, termios, time, zlib
from PIL import Image, ImageDraw, ImageFont

COLS, ROWS, CW, CH = 132, 40, 16, 32
FONT = next(f for f in ('/System/Library/Fonts/SFNSMono.ttf', '/System/Library/Fonts/Menlo.ttc') if os.path.exists(f))
font = ImageFont.truetype(FONT, 25)
wide = ImageFont.truetype('/System/Library/Fonts/Hiragino Sans GB.ttc', 25)
cells = [[(' ', (239,) * 3, (25,) * 3)] * COLS for _ in range(ROWS)]
picture, place = None, (0, 0)


def frame():
    out = Image.new('RGB', (COLS * CW, ROWS * CH), (25, 25, 25))
    if picture:
        out.paste(picture[0].resize((picture[1] * CW, picture[2] * CH), Image.LANCZOS), (place[1] * CW, place[0] * CH))
    d = ImageDraw.Draw(out)
    for r, row in enumerate(cells):
        for c, (ch, fg, bg) in enumerate(row):
            box = (c * CW, r * CH, (c + 1) * CW - 1, (r + 1) * CH - 1)
            if bg != (25, 25, 25):
                d.rectangle(box, bg)
            if ch == '█':
                d.rectangle((box[0], box[1] + 5, box[2], box[3] - 5), fg)
            elif ch.strip():
                d.text((c * CW, r * CH + CH // 2), ch, fg, wide if ord(ch) > 0x2e80 else font, anchor='lm')
    return out


home = os.path.realpath(tempfile.mkdtemp())
pid, fd = pty.fork()
if pid == 0:
    time.sleep(.3)  # until the size below is set
    os.environ.update(HOME=home, SSH_CONNECTION='x')  # pretend to be far away, so images come in the stream
    os.execv(sys.argv[1], [sys.argv[1], 'view', '--demo'])
fcntl.ioctl(fd, termios.TIOCSWINSZ, struct.pack('HHHH', ROWS, COLS, COLS * CW, ROWS * CH))

TOKEN = re.compile(rb'\x1b_G([^\x1b]*)\x1b\\|\x1b\]8;[^\x1b]*\x1b\\|\x1b\[([?0-9;<]*)([A-Za-z])|([^\x1b]+)', re.S)
buf, body, head, frames, began, shot = b'', b'', b'', [], time.time(), None
row = col = 0
fg, bg = (239,) * 3, (25,) * 3
script = [(6.1, b'\x1b[<35;%d;%dM' % (100, 10)), (7.6, b'\x1b[<0;%d;%dM' % (100, 10)), (9.4, b'\x1b[B'), (10.4, b'\x1b[B'), (11.6, b'\x1b'), (13.0, b'q')]
while True:
    now = time.time() - began
    if script and now > script[0][0]:
        os.write(fd, script.pop(0)[1])
    if not select.select([fd], [], [], .02)[0]:
        continue
    try:
        data = os.read(fd, 1 << 20)
    except OSError:
        break
    if not data:
        break
    buf += data
    while buf:
        m = TOKEN.match(buf)
        if not m or (m[4] and m.end() == len(buf) and buf[-1] >= 0x80):
            break  # more to come
        buf = buf[m.end():]
        if m[1] is not None:
            keys, _, part = m[1].partition(b';')
            if b'a=q' in keys:
                os.write(fd, b'\x1b_Gi=31;OK\x1b\\\x1b[?62;22c')
            elif b'm=' in keys:
                head, body = (keys, part) if b'a=T' in keys else (head, body + part)
                if b'm=0' in keys:
                    k = dict(p.split('=') for p in head.decode().split(',') if '=' in p)
                    w, h = int(k['s']), int(k['v'])
                    picture, place = (Image.frombytes('RGB', (w, h), zlib.decompress(base64.b64decode(body))), int(k['c']), int(k['r'])), (row, col)
                    os.write(fd, b'\x1b_Gi=%s;OK\x1b\\' % k['i'].encode())
        elif m[3] == b'H':
            row, col = (int(v) - 1 for v in m[2].split(b';'))
        elif m[3] == b'm':
            v = [int(x or 0) for x in m[2].split(b';')]
            if v[0] == 38: fg = tuple(v[2:5])
            if v[0] == 48: bg = tuple(v[2:5])
        elif m[3] == b'l' and b'2026' in m[2]:
            now = time.time() - began
            frames.append((now, frame()))
        elif m[4]:
            for ch in m[4].decode('utf8', 'replace'):
                if row < ROWS and col < COLS:
                    cells[row][col] = (ch, fg, bg)
                    if ord(ch) > 0x2e80:
                        cells[row][col + 1] = ('', fg, bg)
                        col += 1
                col += 1
os.waitpid(pid, 0)
os.rmdir(home)

here = os.path.join(os.path.dirname(os.path.abspath(__file__)), '..', 'assets')
still = [f for t, f in frames if t < 6.0][-1]
still.save(os.path.join(here, 'whydisk.png'), optimize=True)
small = [(t, f.resize((COLS * CW // 2, ROWS * CH // 2), Image.LANCZOS)) for t, f in frames]
keep, last = [], -1
for t, f in small:
    if t - last >= 0.066:
        keep.append((t, f))
        last = t
pal = still.resize((COLS * CW // 2, ROWS * CH // 2)).quantize(128)
ims = [f.quantize(palette=pal, dither=0) for _, f in keep]
gaps = [max(60, int(1000 * (b[0] - a[0]))) for a, b in zip(keep, keep[1:])] + [1200]
ims[0].save(os.path.join(here, 'whydisk.gif'), save_all=True, append_images=ims[1:], duration=gaps, loop=0, optimize=True)
print(len(frames), 'frames;', *(f'{n} {os.path.getsize(os.path.join(here, n)) // 1024} KB' for n in ('whydisk.png', 'whydisk.gif')))
