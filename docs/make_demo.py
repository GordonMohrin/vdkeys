"""Renders docs/demo.gif and docs/demo.mp4: an animated illustration of vdkeys.

A rendered mock desktop with neutral sample windows, so the demo shows nothing
personal and needs no real desktop switching. Requires Pillow and ffmpeg.

    python docs/make_demo.py
"""

import math
import os
import shutil
import subprocess
import tempfile

from PIL import Image, ImageDraw, ImageFilter, ImageFont

W, H = 1280, 720
FPS = 30
TASKBAR = 48
BADGE = (0x00, 0x5F, 0xB8)
FONTS = os.path.join(os.environ.get("WINDIR", r"C:\Windows"), "Fonts")


def font(name, size):
    return ImageFont.truetype(os.path.join(FONTS, name), size)


F_TITLE = font("segoeui.ttf", 14)
F_BODY = font("segoeui.ttf", 17)
F_MENU = font("segoeui.ttf", 15)
F_CLOCK = font("segoeui.ttf", 13)
F_KEY = font("seguisb.ttf", 22)
F_CAP = font("segoeui.ttf", 19)
F_BADGE = font("segoeuib.ttf", 17)
F_FLY = font("seguisb.ttf", 22)


# --------------------------------------------------------------------------- scene

def wallpaper():
    """Soft generic gradient with a few blurred blobs."""
    img = Image.new("RGB", (W, H - TASKBAR))
    px = img.load()
    for y in range(H - TASKBAR):
        for x in range(0, W):
            t = x / W * 0.6 + y / H * 0.4
            px[x, y] = (int(28 + 40 * t), int(64 + 70 * t), int(140 + 80 * t))
    blobs = Image.new("RGBA", img.size, (0, 0, 0, 0))
    d = ImageDraw.Draw(blobs)
    d.ellipse((700, -200, 1500, 500), fill=(120, 190, 255, 110))
    d.ellipse((-300, 300, 500, 1000), fill=(70, 120, 230, 120))
    d.ellipse((350, 150, 850, 650), fill=(150, 210, 255, 60))
    blobs = blobs.filter(ImageFilter.GaussianBlur(90))
    img.paste(blobs, (0, 0), blobs)
    return img


WALL = wallpaper()


def window(title, size, body):
    """A light window with rounded corners and a shadow, returned as RGBA."""
    w, h = size
    pad = 24
    img = Image.new("RGBA", (w + 2 * pad, h + 2 * pad), (0, 0, 0, 0))
    shadow = Image.new("RGBA", img.size, (0, 0, 0, 0))
    ImageDraw.Draw(shadow).rounded_rectangle((pad, pad + 6, pad + w, pad + h + 6), 10, fill=(0, 0, 0, 90))
    img = Image.alpha_composite(img, shadow.filter(ImageFilter.GaussianBlur(12)))
    d = ImageDraw.Draw(img)
    d.rounded_rectangle((pad, pad, pad + w, pad + h), 9, fill=(249, 249, 249), outline=(200, 200, 205))
    # Title bar: icon, title, caption buttons.
    d.rounded_rectangle((pad + 12, pad + 11, pad + 26, pad + 25), 3, fill=body["accent"])
    d.text((pad + 36, pad + 9), title, font=F_TITLE, fill=(30, 30, 30))
    bx = pad + w - 46 * 3
    gray = (60, 60, 60)
    d.line((bx + 18, pad + 18, bx + 28, pad + 18), fill=gray)
    d.rectangle((bx + 46 + 18, pad + 13, bx + 46 + 28, pad + 23), outline=gray)
    cx = bx + 92 + 23
    d.line((cx - 5, pad + 13, cx + 5, pad + 23), fill=gray)
    d.line((cx - 5, pad + 23, cx + 5, pad + 13), fill=gray)
    body["draw"](d, pad, pad + 36, w, h - 36)
    return img


def notes_body(d, x, y, w, h):
    d.rectangle((x + 1, y, x + w - 1, y + 30), fill=(243, 243, 243))
    for i, m in enumerate(["File", "Edit", "View"]):
        d.text((x + 14 + i * 56, y + 6), m, font=F_TITLE, fill=(60, 60, 60))
    lines = ["Shopping list", "", "- apples", "- coffee", "- batteries (AA)", "", "Call the bike shop on Monday"]
    for i, line in enumerate(lines):
        d.text((x + 18, y + 44 + i * 27), line, font=F_BODY, fill=(25, 25, 25))


def sketch_body(d, x, y, w, h):
    d.rectangle((x + 1, y, x + w - 1, y + 40), fill=(243, 243, 243))
    for i, c in enumerate([(30, 30, 30), (220, 60, 60), (240, 170, 40), (60, 170, 90), (50, 110, 220), (150, 80, 200)]):
        d.ellipse((x + 16 + i * 30, y + 10, x + 36 + i * 30, y + 30), fill=c)
    cy = y + 50
    d.rectangle((x + 12, cy, x + w - 12, y + h - 12), fill=(255, 255, 255), outline=(225, 225, 225))
    d.ellipse((x + 50, cy + 40, x + 190, cy + 180), fill=(240, 170, 40))
    d.rectangle((x + 230, cy + 90, x + 400, cy + 210), fill=(50, 110, 220))
    d.polygon([(x + 420, cy + 210), (x + 490, cy + 60), (x + 560, cy + 210)], fill=(60, 170, 90))
    d.line([(x + 60, cy + 240), (x + 200, cy + 215), (x + 330, cy + 250), (x + 500, cy + 225)], fill=(220, 60, 60), width=5)


def calc_body(d, x, y, w, h):
    d.text((x + w - 24, y + 30), "1,024", font=font("segoeuisl.ttf", 44), fill=(20, 20, 20), anchor="ra")
    keys = ["C", "÷", "×", "−", "7", "8", "9", "+", "4", "5", "6", "=", "1", "2", "3", "0"]
    kw, kh = (w - 30) // 4, 44
    for i, k in enumerate(keys):
        cx, cy = x + 12 + (i % 4) * (kw + 2), y + 100 + (i // 4) * (kh + 2)
        fill = BADGE if k == "=" else (253, 253, 253)
        d.rounded_rectangle((cx, cy, cx + kw - 2, cy + kh - 2), 4, fill=fill, outline=(225, 225, 225))
        d.text((cx + kw // 2, cy + kh // 2), k, font=F_BODY, fill=(255, 255, 255) if k == "=" else (30, 30, 30), anchor="mm")


NOTES = window("notes.txt", (520, 300), {"accent": (70, 130, 220), "draw": notes_body})
SKETCH = window("sketch.png", (600, 360), {"accent": (230, 120, 60), "draw": sketch_body})
CALC = window("Calculator", (300, 330), {"accent": (90, 90, 100), "draw": calc_body})

# Window id -> (image, position, taskbar color)
WINDOWS = {
    "notes": (NOTES, (150, 90), (70, 130, 220)),
    "sketch": (SKETCH, (560, 150), (230, 120, 60)),
    "calc": (CALC, (180, 140), (90, 90, 100)),
}


def badge(n, size=24):
    img = Image.new("RGBA", (size * 4, size * 4), (0, 0, 0, 0))
    d = ImageDraw.Draw(img)
    d.rounded_rectangle((0, 0, size * 4 - 1, size * 4 - 1), 18, fill=BADGE)
    d.text((size * 2, size * 2 + 2), str(n), font=font("segoeuib.ttf", size * 3), fill="white", anchor="mm")
    return img.resize((size, size), Image.LANCZOS)


def taskbar(img, apps, number):
    d = ImageDraw.Draw(img)
    y = H - TASKBAR
    d.rectangle((0, y, W, H), fill=(238, 241, 246))
    d.line((0, y, W, y), fill=(215, 218, 224))
    icons = [("start", None)] + [("pinned", c) for c in [(240, 190, 60), (60, 150, 230)]] + [(a, WINDOWS[a][2]) for a in apps]
    total = len(icons) * 44
    x = (W - total) // 2
    for kind, color in icons:
        cx, cy = x + 22, y + 24
        if kind == "start":
            d.ellipse((cx - 11, cy - 11, cx + 11, cy + 11), outline=BADGE, width=4)
        else:
            d.rounded_rectangle((cx - 11, cy - 11, cx + 11, cy + 11), 5, fill=color)
            if kind != "pinned":
                d.rounded_rectangle((cx - 8, y + 41, cx + 8, y + 44), 2, fill=(110, 110, 120))
        x += 44
    # Tray: chevron, vdkeys badge, clock.
    d.text((W - 150, y + 13), "˄", font=F_CLOCK, fill=(60, 60, 60))
    img.paste(badge(number), (W - 124, y + 12), badge(number))
    d.text((W - 16, y + 8), "14:02", font=F_CLOCK, fill=(30, 30, 30), anchor="ra")
    d.text((W - 16, y + 26), "30/11/2026", font=F_CLOCK, fill=(30, 30, 30), anchor="ra")


TRAY_ICON = (W - 112, H - TASKBAR + 24)


def desktop_layer(wins):
    img = Image.new("RGBA", (W, H), (238, 241, 246, 255))
    img.paste(WALL, (0, 0))
    for wid in wins:
        im, pos, _ = WINDOWS[wid]
        img.alpha_composite(im, pos)
    return img


def key_overlay(img, keys, caption, alpha):
    if alpha <= 0:
        return
    layer = Image.new("RGBA", img.size, (0, 0, 0, 0))
    d = ImageDraw.Draw(layer)
    widths = [max(48, int(d.textlength(k, font=F_KEY)) + 28) for k in keys]
    plus = 26
    kw = sum(widths) + plus * (len(keys) - 1)
    cw = int(d.textlength(caption, font=F_CAP))
    bw = max(kw, cw) + 56
    bx, by = (W - bw) // 2, H - TASKBAR - 150
    d.rounded_rectangle((bx, by, bx + bw, by + 112), 16, fill=(20, 22, 28, 215))
    x = (W - kw) // 2
    for i, k in enumerate(keys):
        d.rounded_rectangle((x, by + 16, x + widths[i], by + 60), 8, fill=(250, 250, 252), outline=(160, 160, 170))
        d.text((x + widths[i] // 2, by + 37), k, font=F_KEY, fill=(25, 25, 30), anchor="mm")
        x += widths[i]
        if i < len(keys) - 1:
            d.text((x + plus // 2, by + 37), "+", font=F_KEY, fill=(230, 230, 235), anchor="mm")
            x += plus
    d.text((W // 2, by + 88), caption, font=F_CAP, fill=(235, 238, 245), anchor="mm")
    if alpha < 1:
        layer.putalpha(layer.getchannel("A").point(lambda a: int(a * alpha)))
    img.alpha_composite(layer)


def flyout(img, n, alpha):
    """Windows' own 'Desktop N' hint after switching."""
    if alpha <= 0:
        return
    layer = Image.new("RGBA", img.size, (0, 0, 0, 0))
    d = ImageDraw.Draw(layer)
    d.rounded_rectangle((W // 2 - 90, 40, W // 2 + 90, 92), 12, fill=(245, 246, 250, 235), outline=(200, 205, 215))
    d.text((W // 2, 66), f"Desktop {n}", font=F_FLY, fill=(25, 25, 30), anchor="mm")
    layer.putalpha(layer.getchannel("A").point(lambda a: int(a * alpha)))
    img.alpha_composite(layer)


def tray_menu(img, current, count, hover):
    x0, y1 = TRAY_ICON[0] - 170, H - TASKBAR - 8
    items = [f"Desktop {i + 1}" for i in range(count)] + [None, "Settings…"]
    hgt = sum(9 if it is None else 32 for it in items) + 12
    y0 = y1 - hgt
    shadow = Image.new("RGBA", img.size, (0, 0, 0, 0))
    ImageDraw.Draw(shadow).rounded_rectangle((x0, y0 + 4, x0 + 200, y1 + 4), 8, fill=(0, 0, 0, 80))
    img.alpha_composite(shadow.filter(ImageFilter.GaussianBlur(8)))
    d = ImageDraw.Draw(img)
    d.rounded_rectangle((x0, y0, x0 + 200, y1), 8, fill=(249, 249, 249), outline=(205, 205, 210))
    y = y0 + 6
    rects = {}
    for i, it in enumerate(items):
        if it is None:
            d.line((x0 + 10, y + 4, x0 + 190, y + 4), fill=(215, 215, 220))
            y += 9
            continue
        if hover == i:
            d.rounded_rectangle((x0 + 5, y, x0 + 195, y + 30), 5, fill=(228, 232, 240))
        if i == current - 1:
            d.text((x0 + 20, y + 15), "✓", font=font("seguisym.ttf", 15), fill=(30, 30, 30), anchor="mm")
        d.text((x0 + 38, y + 15), it, font=F_MENU, fill=(25, 25, 25), anchor="lm")
        rects[i] = (x0 + 100, y + 15)
        y += 32
    return rects


def cursor(img, pos, pressed=False):
    x, y = pos
    pts = [(0, 0), (0, 22), (6, 17), (10, 26), (14, 24), (10, 16), (17, 16)]
    poly = [(x + px, y + py) for px, py in pts]
    d = ImageDraw.Draw(img)
    d.polygon(poly, fill=(255, 255, 255), outline=(0, 0, 0))
    if pressed:
        d.ellipse((x - 14, y - 14, x + 14, y + 14), outline=(255, 255, 255), width=2)


# --------------------------------------------------------------------------- script

def ease(t):
    t = min(max(t, 0.0), 1.0)
    return 0.5 - 0.5 * math.cos(math.pi * t)


# Desktop contents over time are tracked explicitly per step.
D = {1: ["notes"], 2: ["sketch"], 3: []}
STEPS = []  # (duration, render(t) -> Image)


def still(dur, desk, keys=None, cap=None, pinned=None, n=None):
    wins = list(D[desk])

    def r(t, wins=wins):
        img = desktop_layer(wins)
        if pinned:
            img.alpha_composite(WINDOWS[pinned][0], WINDOWS[pinned][1])
        taskbar(img, wins + ([pinned] if pinned else []), n or desk)
        if keys:
            key_overlay(img, keys, cap, 1.0)
        return img

    STEPS.append((dur, r))


def switch(src, dst, keys, cap, carry=None, pinned=None, dur=1.9, slide=0.35, start=0.35):
    """Key overlay appears, then the desktop slides from src to dst.

    carry: window moved along (Win+Shift+N); pinned: window shown on all desktops.
    """
    a_wins = [w for w in D[src] if w != carry]
    b_wins = [w for w in D[dst] if w != carry]
    a, b = desktop_layer(a_wins), desktop_layer(b_wins)
    direction = 1 if dst > src else -1

    def r(t):
        p = ease((t - start) / slide)
        img = Image.new("RGBA", (W, H))
        off = int(p * W) * direction
        img.paste(a, (-off, 0))
        img.paste(b, (W * direction - off, 0))
        for fixed in (carry, pinned):
            if fixed:
                img.alpha_composite(WINDOWS[fixed][0], WINDOWS[fixed][1])
        cur = dst if p >= 0.5 else src
        wins = (b_wins if p >= 0.5 else a_wins) + [w for w in (carry, pinned) if w]
        taskbar(img, wins, cur)
        key_overlay(img, keys, cap, min(1.0, t / 0.12))
        fl = t - start - slide
        flyout(img, dst, 1.0 if 0 < fl < 0.7 else max(0.0, 1 - (fl - 0.7) / 0.25) if fl > 0 else 0)
        return img

    STEPS.append((dur, r))
    if carry:
        D[src].remove(carry)
        D[dst].append(carry)


def send_away(desk, wid, target, keys, cap, dur=1.9):
    """Win+Alt+N: the window disappears from this desktop."""
    rest = [w for w in D[desk] if w != wid]
    base = desktop_layer(rest)

    def r(t):
        img = base.copy()
        p = ease((t - 0.4) / 0.3)
        if p < 1:
            im, pos, _ = WINDOWS[wid]
            s = 1 - 0.08 * p
            small = im.resize((int(im.width * s), int(im.height * s)), Image.LANCZOS)
            small.putalpha(small.getchannel("A").point(lambda a: int(a * (1 - p))))
            img.alpha_composite(small, (pos[0] + (im.width - small.width) // 2, pos[1] + (im.height - small.height) // 2))
        taskbar(img, rest if p >= 0.5 else D[desk], desk)
        key_overlay(img, keys, cap, min(1.0, t / 0.12))
        return img

    STEPS.append((dur, r))
    D[desk].remove(wid)
    D[target].append(wid)


def pin(desk, wid, keys, cap, dur=1.6):
    others = [w for w in D[desk] if w != wid]

    def r(t):
        img = desktop_layer(others)
        im, pos, _ = WINDOWS[wid]
        img.alpha_composite(im, pos)
        if t > 0.35:
            d = ImageDraw.Draw(img)
            x, y = pos[0] + 24 + 300, pos[1] + 24 + 7
            d.rounded_rectangle((x, y, x + 74, y + 22), 11, fill=BADGE)
            d.text((x + 37, y + 11), "pinned", font=F_TITLE, fill="white", anchor="mm")
        taskbar(img, D[desk], desk)
        key_overlay(img, keys, cap, min(1.0, t / 0.12))
        return img

    STEPS.append((dur, r))
    for k in D:
        if wid in D[k]:
            D[k].remove(wid)


def tray_pick(desk, target, count, pinned=None, dur=3.4):
    """Click the tray icon, pick a desktop from the menu."""
    a, b = desktop_layer(D[desk]), desktop_layer(D[target])
    start_pos = (W // 2 + 180, H // 2 + 40)

    def r(t):
        if t < 2.2:
            img = a.copy()
            if pinned:
                img.alpha_composite(WINDOWS[pinned][0], WINDOWS[pinned][1])
            taskbar(img, D[desk] + ([pinned] if pinned else []), desk)
            key_overlay(img, ["Click"], "the tray icon: pick a desktop from the list", 1.0)
            if t < 0.8:
                p = ease(t / 0.8)
                pos = (int(start_pos[0] + (TRAY_ICON[0] - start_pos[0]) * p), int(start_pos[1] + (TRAY_ICON[1] - start_pos[1]) * p))
                cursor(img, pos)
            else:
                rects = tray_menu(img, desk, count, None)
                p = ease((t - 1.0) / 0.7)
                tx, ty = rects[target - 1]
                pos = (int(TRAY_ICON[0] + (tx - TRAY_ICON[0]) * p), int(TRAY_ICON[1] + (ty - TRAY_ICON[1]) * p))
                if t > 1.0:
                    tray_menu(img, desk, count, target - 1 if p > 0.9 else None)
                cursor(img, pos, pressed=t > 1.9)
            return img
        p = ease((t - 2.2) / 0.35)
        direction = 1 if target > desk else -1
        img = Image.new("RGBA", (W, H))
        off = int(p * W) * direction
        img.paste(a, (-off, 0))
        img.paste(b, (W * direction - off, 0))
        if pinned:
            img.alpha_composite(WINDOWS[pinned][0], WINDOWS[pinned][1])
        cur = target if p >= 0.5 else desk
        taskbar(img, D[cur] + ([pinned] if pinned else []), cur)
        flyout(img, target, 1.0 if t > 2.6 else 0)
        return img

    STEPS.append((dur, r))


still(1.2, 1)
switch(1, 2, ["Win", "2"], "switch to desktop 2")
switch(2, 3, ["Win", "3"], "missing desktops are created")
D[3].append("calc")  # the user opens something on the new desktop
still(0.8, 3)
switch(3, 1, ["Win", "1"], "back to desktop 1")
switch(1, 2, ["Win", "Shift", "2"], "move the active window and follow it", carry="notes", dur=2.2)
send_away(2, "notes", 3, ["Win", "Alt", "3"], "move it to desktop 3, stay here", dur=2.0)
switch(2, 3, ["Win", "3"], "there it is")
pin(3, "notes", ["Win", "Shift", "P"], "pin the window to all desktops")
switch(3, 1, ["Win", "1"], "pinned windows come along", pinned="notes", dur=2.0)
tray_pick(1, 2, 3, pinned="notes")
still(1.2, 2, pinned="notes")


# --------------------------------------------------------------------------- output

def main():
    here = os.path.dirname(os.path.abspath(__file__))
    tmp = tempfile.mkdtemp(prefix="vdkeys-demo-")
    i = 0
    for dur, r in STEPS:
        for f in range(int(round(dur * FPS))):
            r(f / FPS).convert("RGB").save(os.path.join(tmp, f"{i:05d}.png"))
            i += 1
    print(f"{i} frames ({i / FPS:.1f} s)")
    frames = os.path.join(tmp, "%05d.png")
    mp4 = os.path.join(here, "demo.mp4")
    gif = os.path.join(here, "demo.gif")
    subprocess.run(["ffmpeg", "-y", "-v", "error", "-framerate", str(FPS), "-i", frames, "-c:v", "libx264",
                    "-pix_fmt", "yuv420p", "-crf", "20", "-movflags", "+faststart", mp4], check=True)
    vf = ("fps=20,scale=960:-1:flags=lanczos,split[a][b];[a]palettegen=max_colors=256:stats_mode=diff[p];"
          "[b][p]paletteuse=dither=bayer:bayer_scale=5:diff_mode=rectangle")
    subprocess.run(["ffmpeg", "-y", "-v", "error", "-framerate", str(FPS), "-i", frames, "-vf", vf, gif], check=True)
    if os.environ.get("KEEP_FRAMES"):
        print("frames:", tmp)
    else:
        shutil.rmtree(tmp)
    for p in (gif, mp4):
        print(p, os.path.getsize(p) // 1024, "KB")


if __name__ == "__main__":
    main()
