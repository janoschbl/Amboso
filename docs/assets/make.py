#!/usr/bin/env python3
"""Draws the pictures of the README.

    uv run --with fonttools docs/assets/make.py

Text becomes outlines, so the pictures look the same on every computer. The screenshots in
`shots` are put into the pictures, because GitHub loads nothing that a picture links to.
"""

import base64
import math
import re
import sys
from pathlib import Path

from fontTools.pens.svgPathPen import SVGPathPen
from fontTools.pens.transformPen import TransformPen
from fontTools.ttLib import TTFont

HERE = Path(__file__).parent
ASSETS = HERE.parent.parent / "assets"

C = dict(
    bg="#0f0f10", panel="#161617", raise_="#232325", line="#2c2c2f", soft="#47474c",
    text="#f4f4f5", mute="#a1a1aa", dim="#6f6f78",
    ember="#ce6a3b", hot="#f0935f", glow="#ffd9b0", deep="#3a1d10",
    light="#ececee", paper="#fafafa", ink="#17171a", ink_mute="#5d5d66",
    green="#2dbb5d", red="#f0716f", green_bg="#14291c", red_bg="#301718", violet="#7a66e0", teal="#2f9a90",
    steel_top="#55555c", steel_left="#3a3a40", steel_right="#29292d",
    core_top="#f0935f", core_left="#ce6a3b", core_right="#8f4220",
)


class Face:
    def __init__(self, file):
        self.font = TTFont(ASSETS / "fonts" / file)
        self.glyphs, self.cmap, self.hmtx = self.font.getGlyphSet(), self.font.getBestCmap(), self.font["hmtx"]
        self.upm = self.font["head"].unitsPerEm

    def width(self, s, size):
        return sum(self.hmtx[self.cmap[ord(c)]][0] for c in s) * size / self.upm

    def path(self, s, x, y, size):
        k, pen = size / self.upm, SVGPathPen(self.glyphs, ntos=lambda v: f"{v:.1f}".rstrip("0").rstrip("."))
        for c in s:
            n = self.cmap[ord(c)]
            self.glyphs[n].draw(TransformPen(pen, (k, 0, 0, -k, x, y)))
            x += self.hmtx[n][0] * k
        return pen.getCommands()


FACES = {
    "sans": Face("GoogleSansFlex-Regular.ttf"), "semi": Face("GoogleSansFlex-SemiBold.ttf"),
    "bold": Face("GoogleSansFlex-Bold.ttf"), "mono": Face("JetBrainsMono-Regular.ttf"),
}
ANVIL = re.sub(r"</?svg[^>]*>", "", (ASSETS / "icons/amboso.svg").read_text())


class Pic:
    def __init__(self, w, h, label, css="", frame=True):
        self.w, self.h, self.label, self.css, self.out, self.defs = w, h, label, css, [], []
        if frame:
            self.rect(0.5, 0.5, w - 1, h - 1, "bg", "line", 12)

    def add(self, s):
        self.out.append(s)

    def rect(self, x, y, w, h, fill="none", stroke=None, r=0, extra=""):
        s = f' stroke="{C.get(stroke, stroke)}"' if stroke else ""
        self.add(f'<rect x="{x:g}" y="{y:g}" width="{w:g}" height="{h:g}" rx="{r:g}" fill="{C.get(fill, fill)}"{s}{extra}/>')

    def path(self, d, color="line", w=1.0, fill="none", extra=""):
        self.add(f'<path d="{d}" stroke="{C.get(color, color)}" stroke-width="{w:g}" fill="{C.get(fill, fill)}"'
                 f' stroke-linejoin="round" stroke-linecap="round"{extra}/>')

    def dot(self, x, y, r, fill, extra=""):
        self.add(f'<circle cx="{x:g}" cy="{y:g}" r="{r:g}" fill="{C.get(fill, fill)}"{extra}/>')

    def text(self, s, x, y, size=14, color="text", face="sans", anchor="start"):
        w = FACES[face].width(s, size)
        x -= {"start": 0, "middle": w / 2, "end": w}[anchor]
        self.add(f'<path d="{FACES[face].path(s, x, y, size)}" fill="{C.get(color, color)}"/>')
        return x + w

    def icon(self, name, x, y, size=16, color="text"):
        svg = (ASSETS / f"icons/{name}.svg").read_text()
        box = float(re.search(r'viewBox="0 0 ([\d.]+)', svg)[1])
        inner = re.sub(r"</?svg[^>]*>", "", svg)
        self.add(f'<g transform="translate({x:g} {y:g}) scale({size / box:.4f})" fill="{C.get(color, color)}">{inner}</g>')

    def anvil(self, x, y, size, color="ember"):
        self.icon("amboso", x, y, size, color)

    def face(self, letter, x, y, r, color):
        self.dot(x, y, r, color)
        self.text(letter, x, y + r * .42, r * 1.15, "#ffffff", "bold", "middle")

    def button(self, s, x, y, w, h=30, on=False, size=13):
        self.rect(x, y, w, h, "ember" if on else "raise_", None if on else "soft", 7)
        self.text(s, x + w / 2, y + h / 2 + size * .35, size, "#1a0c05" if on else "text", "semi", "middle")

    def box(self, x, y, a, b, h, top, left, right, edge=None):
        """A flat isometric box. (x, y) is its front corner on the floor, a goes right, b goes left."""
        ax, ay, bx, by = a * .866, a * .5, b * .866, b * .5
        p = lambda *q: " ".join(f"{u:.1f},{v:.1f}" for u, v in q)
        e = f' stroke="{C.get(edge, edge)}" stroke-width=".8" stroke-linejoin="round"' if edge else ""
        self.add(f'<g{e}><polygon points="{p((x, y - h), (x + ax, y - ay - h), (x + ax - bx, y - ay - by - h), (x - bx, y - by - h))}" fill="{C.get(top, top)}"/>'
                 f'<polygon points="{p((x, y), (x - bx, y - by), (x - bx, y - by - h), (x, y - h))}" fill="{C.get(left, left)}"/>'
                 f'<polygon points="{p((x, y), (x + ax, y - ay), (x + ax, y - ay - h), (x, y - h))}" fill="{C.get(right, right)}"/></g>')

    def image(self, name, x, y, w, h, extra=""):
        data = base64.b64encode((HERE / "shots" / f"{name}.webp").read_bytes()).decode()
        self.add(f'<image x="{x:g}" y="{y:g}" width="{w:g}" height="{h:g}" preserveAspectRatio="xMidYMin slice"'
                 f' href="data:image/webp;base64,{data}"{extra}/>')

    def clip(self, name, shape):
        self.defs.append(f'<clipPath id="{name}">{shape}</clipPath>')

    def phone(self, x, y, w, draw, name, light=False):
        """A phone around whatever `draw(x, y, w, h)` puts on its screen."""
        rim = w * .03
        h = w * 2424 / 1080
        r = w * .115
        self.rect(x - rim - 1.5, y - rim - 1.5, w + 2 * rim + 3, h + 2 * rim + 3, "#5b5d63", None, r + rim + 1.5)
        for top, tall in ((.2, .06), (.3, .11)):
            self.rect(x + w + rim + 1, y + h * top, 2.6, h * tall, "#5b5d63", None, 1.3)
        self.rect(x - rim, y - rim, w + 2 * rim, h + 2 * rim, "#08080a", None, r + rim)
        self.clip(name, f'<rect x="{x:g}" y="{y:g}" width="{w:g}" height="{h:g}" rx="{r:g}"/>')
        self.add(f'<g clip-path="url(#{name})">')
        draw(x, y, w, h)
        self.add("</g>")
        self.dot(x + w / 2, y + w * .052, w * .019, "#000000")
        return h

    def save(self, name):
        defs = f'<defs>{"".join(self.defs)}</defs>' if self.defs else ""
        css = f"<style>{self.css}@media (prefers-reduced-motion:reduce){{*{{animation:none!important}}}}</style>" if self.css else ""
        svg = (f'<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 {self.w} {self.h}" width="{self.w}" height="{self.h}"'
               f' role="img" aria-label="{self.label}">{css}{defs}{"".join(self.out)}</svg>')
        (HERE / f"{name}.svg").write_text(svg)
        print(f"{name}.svg {len(svg) // 1024} KB")


def hero():
    W, H = 880, 600
    p = Pic(W, H, "Amboso, a native Forgejo client for the desktop and for Android, half in its dark and half in its light theme", "", False)
    p.clip("frame", f'<rect width="{W}" height="{H}" rx="14"/>')
    # The page stays plain. Only what the window and the phone show is cut in two.
    tilt = -.21
    at = lambda x0, y: x0 + (y - H / 2) * tilt
    cut = 452
    right = f'{at(cut, 0):.1f},0 {W},0 {W},{H} {at(cut, H):.1f},{H}'
    p.clip("right", f'<polygon points="{right}"/>')
    p.defs.append('<filter id="soft" x="-400%" width="900%"><feGaussianBlur stdDeviation="9"/></filter>'
                  '<filter id="tight" x="-400%" width="900%"><feGaussianBlur stdDeviation="2.2"/></filter>'
                  '<filter id="shade" x="-30%" y="-30%" width="160%" height="170%"><feGaussianBlur stdDeviation="16"/></filter>')
    p.add('<g clip-path="url(#frame)">')
    p.rect(0, 0, W, H, "bg")

    p.anvil(44, 36, 54)
    p.text("Amboso", 110, 84, 50, "text", "bold")
    p.text("Your Forgejo,", 850, 62, 25, "text", "bold", "end")
    p.text("on the desk and in the pocket.", 850, 90, 17, "mute", "semi", "end")

    x, y, w = 44, 136, 672
    h = w * 1500 / 2400
    p.rect(x + 6, y + 20, w - 12, h, "#000000", None, 14, ' opacity=".5" filter="url(#shade)"')
    p.rect(x - 1.5, y - 1.5, w + 3, h + 3, "#4a4a50", None, 11.5)
    p.clip("window", f'<rect x="{x}" y="{y}" width="{w}" height="{h:g}" rx="10"/>')
    p.add('<g clip-path="url(#window)">')
    p.image("desktop-dark", x, y, w, h)
    p.add('<g clip-path="url(#right)">')
    p.image("desktop-light", x, y, w, h)
    p.add("</g>")

    def seam(d):
        p.path(d, "ember", 8, extra=' filter="url(#soft)"')
        p.path(d, "hot", 3, extra=' filter="url(#tight)"')
        p.path(d, "glow", 1.3)

    seam(f"M{at(cut, y):.1f} {y}L{at(cut, y + h):.1f} {y + h:g}")
    p.add("</g>")

    # The phone has the same cut, the other way round.
    px, py, pw = 655, 128, 188
    ph = pw * 2424 / 1080
    p.rect(px - 4, py + 22, pw + 8, ph, "#000000", None, 30, ' opacity=".55" filter="url(#shade)"')
    mid = px + pw / 2

    def screen(sx, sy, sw, sh):
        p.image("phone-light", sx, sy, sw, sh)
        edge = lambda yy: mid + (yy - sy - sh / 2) * tilt
        p.clip("half", f'<polygon points="{edge(sy):.1f},{sy} {sx + sw},{sy} {sx + sw},{sy + sh:.1f} {edge(sy + sh):.1f},{sy + sh:.1f}"/>')
        p.add('<g clip-path="url(#half)">')
        p.image("phone-dark", sx, sy, sw, sh)
        p.add("</g>")
        seam(f"M{edge(sy):.1f} {sy}L{edge(sy + sh):.1f} {sy + sh:.1f}")

    p.phone(px, py, pw, screen, "phone")

    p.add("</g>")
    p.rect(.5, .5, W - 1, H - 1, "none", "line", 14)
    p.save("hero")


def phones():
    W, H = 880, 470
    p = Pic(W, H, "Four pages of the Android app: a draft, its changes, a conversation in the light theme, the list of pull requests")
    p.defs.append('<linearGradient id="fade" x1="0" y1="0" x2="0" y2="1"><stop offset="0" stop-color="#0f0f10" stop-opacity="0"/><stop offset="1" stop-color="#0f0f10"/></linearGradient>')
    p.clip("frame", f'<rect x="1" y="1" width="{W - 2}" height="{H - 2}" rx="11"/>')
    p.add('<g clip-path="url(#frame)">')
    names = (("phone-draft", "Finish a draft", 62), ("phone-files", "Read the diff", 62), ("phone-talk", "Answer", 62), ("phone-pulls", "See what waits", 62))
    for i, (name, title, y) in enumerate(names):
        x = 34 + i * 208
        p.text(title, x + 94, 36, 16, "text", "semi", "middle")
        p.phone(x, y, 188, lambda sx, sy, sw, sh, n=name: p.image(n, sx, sy, sw, sh), f"c{i}")
    p.rect(0, H - 70, W, 70, "url(#fade)")
    p.add("</g>")
    p.save("phones")


def core():
    W, H = 880, 430
    css = ".r{animation:r 5s ease-in-out infinite}@keyframes r{0%,100%{transform:translateY(0)}50%{transform:translateY(-7px)}}"
    p = Pic(W, H, "From the ground up: your Forgejo, one Rust core, and on top of it the desktop app and the Android app", css)
    p.text("One core, two apps", 28, 42, 22, "text", "bold")
    x, steel = 250, ("steel_top", "steel_left", "steel_right")
    p.box(x, 400, 190, 190, 20, *steel, edge="#1c1c1f")
    for u in range(5):
        p.dot(x - 150 + u * 11, 400 - 190 * .5 + 4 + u * 6.35, 1.9, "green" if u < 3 else "dim")
    p.box(x, 318, 160, 160, 34, "core_top", "core_left", "core_right", edge="#5d2a14")
    # The anvil lies flat on the core.
    p.add(f'<g transform="matrix(.866 .5 -.866 .5 {x - 2} 139) scale(3.9)" fill="#7a3718" transform-origin="0 0">'
          f'<g transform="translate(6 7)">{ANVIL}</g></g>')
    p.add('<g class="r">')
    p.box(x - 62, 168, 118, 76, 7, "#26262a", "#1c1c20", "#131316", edge="#47474c")
    mx = lambda u, v, z=7: (x - 62 + (u - v) * .866, 168 - (u + v) * .5 - z)
    line = lambda u1, v1, u2, v2, col, sw=3.0: p.path("M%.1f %.1fL%.1f %.1f" % (*mx(u1, v1), *mx(u2, v2)), col, sw)
    for v, col in ((62, "ember"), (50, "soft"), (38, "soft"), (26, "soft"), (14, "soft")):
        line(9, v, 30, v, col)
    for v, u2, col in ((62, 96, "text"), (49, 84, "soft"), (38, 102, "green"), (27, 74, "soft"), (14, 90, "soft")):
        line(42, v, u2, v, col)
    p.add('</g><g class="r" style="animation-delay:-2.5s">')
    p.box(x + 92, 196, 40, 82, 7, "#26262a", "#1c1c20", "#131316", edge="#47474c")
    mx = lambda u, v, z=7: (x + 92 + (u - v) * .866, 196 - (u + v) * .5 - z)
    for v, u2, col in ((70, 30, "ember"), (58, 26, "soft"), (47, 32, "soft"), (36, 22, "green"), (25, 30, "soft"), (13, 26, "soft")):
        line(8, v, u2, v, col)
    p.add("</g>")
    for y, hot, title, sub in (
        (112, 0, "Desktop, drawn with GPUI", "The graphics card draws every frame, like in the Zed editor"),
        (172, 0, "Android, drawn with Jetpack Compose", "Native pages, no web view and no JavaScript"),
        (256, 1, "One Rust core", "Forgejo's API, sign-in, diffs, syntax colours and Markdown"),
        (350, 0, "Your Forgejo", "Amboso talks to it directly. Nothing of ours is in between"),
    ):
        p.path(f"M432 {y}H474", "soft")
        p.dot(474, y, 3, "hot" if hot else "dim")
        p.text(title, 490, y - 2, 16.5, "hot" if hot else "text", "semi")
        p.text(sub, 490, y + 18, 13.2, "mute")
    p.save("core")


def notify():
    W, H = 880, 372
    css = (".a{animation:a 4s ease-in-out infinite}@keyframes a{0%{transform:translateX(0);opacity:0}6%{opacity:1}42%{transform:translateX(-430px);opacity:1}46%,50%{opacity:0;transform:translateX(-430px)}100%{opacity:0;transform:translateX(-430px)}}"
           ".b{animation:b 4s ease-in-out infinite}@keyframes b{0%,46%{transform:translateX(0);opacity:0}52%{opacity:1}88%{transform:translateX(430px);opacity:1}94%,100%{opacity:0;transform:translateX(430px)}}"
           ".n{animation:n 4s ease-out infinite}@keyframes n{0%,4%{transform:translateY(0)}86%{transform:translateY(0)}90%{transform:translateY(-4px)}94%{transform:translateY(0)}}")
    p = Pic(W, H, "The phone asks your Forgejo itself, every minute. No push service is involved", css)
    p.text("Notifications without a push service", 28, 42, 22, "text", "bold")
    p.text("The phone asks your server itself, also while the app is closed.", 28, 66, 14, "mute")

    p.rect(40, 118, 150, 112, "panel", "line", 12)
    for i in range(3):
        p.rect(56, 134 + i * 20, 118, 13, "raise_", None, 4)
        p.dot(66, 140.5 + i * 20, 2.3, "green")
    p.text("Your Forgejo", 115, 215, 14, "text", "semi", "middle")
    y1, y2 = 150, 192
    p.path(f"M206 {y1}H654", "soft", 1.3, extra=' stroke-dasharray="2 6"')
    p.path(f"M206 {y2}H654", "ember", 1.3, extra=' stroke-dasharray="2 6"')
    p.path(f"M213 {y1 - 5}L206 {y1}L213 {y1 + 5}", "soft", 1.4)
    p.path(f"M647 {y2 - 5}L654 {y2}L647 {y2 + 5}", "ember", 1.4)
    p.text("anything new?", 430, y1 - 11, 12.5, "mute", "mono", "middle")
    p.text("ada mentioned you", 430, y2 + 23, 12.5, "hot", "mono", "middle")
    p.dot(646, y1, 5, "text", ' class="a"')
    p.dot(214, y2, 5, "hot", ' class="b"')

    p.rect(676, 92, 164, 164, "#08080a", "#5b5d63", 20)
    p.rect(682, 98, 152, 152, "panel", None, 15)
    p.dot(758, 108, 2.6, "#000000")
    p.add('<g class="n">')
    p.rect(691, 124, 134, 62, "raise_", "soft", 11)
    p.face("A", 709, 143, 9.5, "teal")
    p.text("ada", 724, 141, 11.5, "text", "semi")
    p.text("now", 815, 141, 9.5, "dim", "sans", "end")
    p.text("@janosch ready?", 724, 156, 10.5, "mute")
    p.text("Mark as read", 724, 175, 10.5, "hot", "semi")
    p.add("</g>")
    p.text("every 1, 5 or 15 min", 758, 219, 11, "dim", "sans", "middle")
    p.text("or never", 758, 233, 11, "dim", "sans", "middle")

    p.path("M28 278H852", "line")
    for x, value, what in ((28, "15 to 34 s", "App in the background"), (312, "20 s", "App ended, phone in deep sleep"), (596, "39 s", "Phone restarted, app not opened")):
        p.text(value, x, 314, 21, "hot", "bold")
        p.text(what, x, 335, 13, "mute")
    p.text("From the comment to the notification, checking every minute. Single runs in the Android emulator.", 28, 358, 10.5, "dim")
    p.save("notify")


def buttons():
    for name, label in (("download-linux", "Download for Linux"), ("download-android", "Download for Android")):
        p = Pic(250, 50, label, "", False)
        p.rect(0, 0, 250, 50, "ember", None, 12)
        wide = 28 + FACES["bold"].width(label, 17)
        x = (250 - wide) / 2
        p.path(f"M{x + 9:.1f} 15.5v12.5m-5.5 -5.5l5.5 5.5l5.5 -5.5M{x + 1.5:.1f} 34.5h15", "#1a0c05", 2.4)
        p.text(label, x + 28, 31, 17, "#1a0c05", "bold")
        p.save(name)


def tile(name, title, sub, draw, label=None):
    p = Pic(432, 286, label or f"{title}. {sub}")
    draw(p)
    p.text(title, 26, 236, 21, "text", "bold")
    p.text(sub, 26, 260, 13.5, "mute")
    p.save(name)


def tiles():
    def turn(p):
        rows = (("git-pull-request", "green", "Back off between build retries", "mentions you", "M", "violet"),
                ("git-pull-request", "green", "Verify backups after writing", "your review", "L", "#b9781f"),
                ("git-merge", "dim", "Compress backups with zstd", None, "A", "teal"))
        for i, (icon, tint, title, why, who, color) in enumerate(rows):
            x, y, w = 26 + i * 12, 26 + i * 58, 380 - i * 24
            p.rect(x, y, w, 48, ("deep", "raise_", "panel")[i], ("ember", "line", "line")[i], 10)
            p.icon(icon, x + 14, y + 16, 16, tint)
            p.text(title, x + 42, y + (21 if why else 29), 14, "text" if i < 2 else "dim", "semi" if i < 2 else "sans")
            if why:
                p.text(why, x + 42, y + 38, 11.5, "hot")
            p.face(who, x + w - 24, y + 24, 10.5, color)

    def same(p):
        def row(y, sign, code, fill, col):
            p.rect(27, y, 378, 22, fill)
            p.text(sign, 40, y + 15.5, 12, col, "mono")
            p.text(code, 62, y + 15.5, 12, "text", "mono")
        p.rect(26, 26, 380, 170, "panel", "line", 10)
        p.text("src/status.rs", 40, 47, 11.5, "mute", "mono")
        row(58, "-", "let theme = colors();", "red_bg", "red")
        row(80, "+", "let theme = theme(cx);", "green_bg", "green")
        for i, file in enumerate(("src/inbox.rs", "src/issue.rs")):
            y = 116 + i * 38
            p.rect(38, y, 356, 29, "none", "soft", 7, ' stroke-dasharray="3 4"')
            p.text(file, 50, y + 19, 11.5, "dim", "mono")
            p.text("same change, hidden", 382, y + 19, 12, "hot", "semi", "end")

    def offline(p):
        p.rect(26, 26, 380, 170, "panel", "line", 10)
        p.rect(27, 27, 378, 32, "raise_", None, 9)
        p.dot(44, 43, 4, "#e9b44c")
        p.text("No connection. This is the last known state.", 57, 47.5, 12.5, "text")
        for i, (who, color, w1, w2) in enumerate((("J", "ember", 208, 126), ("A", "teal", 262, 176))):
            y = 74 + i * 60
            p.face(who, 52, y + 14, 12, color)
            p.rect(76, y, w1 + 40, 46, "raise_", None, 9)
            p.rect(90, y + 13, w1, 6, "mute", None, 3)
            p.rect(90, y + 27, w2, 6, "soft", None, 3)

    def agent(p):
        p.rect(26, 26, 380, 62, "raise_", "line", 10)
        p.face("A", 50, 49, 11, "teal")
        p.text("ada", 70, 47, 13, "text", "semi")
        p.text("Should the first attempt wait at all?", 70, 67, 13, "mute")
        p.button("Do in T3", 312, 40, 80, 32, True)
        p.path("M352 88V116Q352 128 340 128H62Q50 128 50 140V146", "ember", 1.5)
        for i, (icon, s, col) in enumerate((("git-commit", "pushes to the branch", "mute"), ("comment", "answers ada in your name", "mute"), ("lock", "never merges", "hot"))):
            x = (36, 36, 262)[i]
            y = (150, 176, 150)[i]
            p.icon(icon, x, y, 15, col)
            p.text(s, x + 24, y + 12.5, 13.5, "text" if i < 2 else "hot")

    def tabs(p):
        names = (("git-pull-request", "#2 Back off", 1), ("issue-opened", "#7 Uptime", 0), ("git-pull-request-draft", "#3 WIP", 0))
        p.rect(26, 26, 380, 170, "panel", "line", 10)
        for i, (icon, s, on) in enumerate(names):
            x = 36 + i * 121
            if on:
                p.rect(x, 35, 118, 32, "raise_", None, 8)
            p.icon(icon, x + 10, 43, 15, "green" if i < 2 else "dim")
            p.text(s, x + 32, 55.5, 12.5, "text" if on else "mute", "semi" if on else "sans")
        p.path("M27 75H405", "line")
        p.rect(84, 88, 250, 22, "raise_", None, 8)
        p.rect(84, 116, 190, 18, "raise_", None, 8)
        p.face("M", 54, 162, 13, "violet")
        p.rect(84, 142, 300, 40, "deep", "ember", 9)
        p.text("The load is gone.", 98, 167, 13.5, "text")
        p.text("newest", 370, 167, 12, "hot", "semi", "end")

    def keys(p):
        def key(x, y, s, w=46, on=False):
            p.rect(x, y + 3, w, 42, "#08080a", None, 9)
            p.rect(x, y, w, 41, "ember" if on else "raise_", "hot" if on else "soft", 9)
            p.text(s, x + w / 2, y + 26, 14.5, "#1a0c05" if on else "text", "semi", "middle")
            return x + w + 8
        for i, (combo, what) in enumerate(((("Ctrl", "K"), "find anything"), (("Ctrl", "Tab"), "next tab"), (("Ctrl", "Enter"), "send the comment"))):
            y = 26 + i * 58
            x = key(26, y, combo[0], 56)
            key(x, y, combo[1], 46 if len(combo[1]) == 1 else 66, i == 0)
            p.text(what, 190, y + 26, 15, "mute")

    tile("tile-turn", "Your turn comes first", "Whoever waits for you is on top, with the reason.", turn)
    tile("tile-same", "Repeats hide themselves", "The same edit in ten files is read once.", same)
    tile("tile-tabs", "Open where it got interesting", "Tabs survive a restart and start at the newest entry.", tabs)
    tile("tile-offline", "There without a network", "What you opened before is there at once.", offline)
    tile("tile-agent", "Hand it to an agent", "One click, with the message as the task.", agent)
    tile("tile-keys", "Hands on the keyboard", "Search, switch and answer without the mouse.", keys)


ALL = dict(hero=hero, buttons=buttons, phones=phones, core=core, notify=notify, tiles=tiles)
for name in sys.argv[1:] or ALL:
    ALL[name]()
