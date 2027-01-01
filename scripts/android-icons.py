#!/usr/bin/env python3
"""Writes the icons of assets/icons as Kotlin and the app icon as Android drawables."""
import pathlib, re
root = pathlib.Path(__file__).resolve().parent.parent
app = root / "android/app/src/main"
target = app / "java/io/github/janoschbl/amboso/Icons.kt"
rows = []
for file in sorted((root / "assets/icons").glob("*.svg")):
    text = file.read_text()
    paths = re.findall(r'\sd="([^"]+)"', text)
    box = re.search(r'viewBox="([^"]+)"', text)
    if paths and "<circle" not in text:
        rows.append(f'    "{file.stem}" to Shape({box.group(1).split()[-1] if box else 16}f, "{" ".join(paths)}"),')
text = target.read_text()
start = text.index("private val shapes = mapOf(\n")
target.write_text(text[:start] + "private val shapes = mapOf(\n" + "\n".join(rows) + "\n)\n")

anvil = " ".join(re.findall(r'\sd="([^"]+)"', (root / "assets/icons/amboso.svg").read_text()))
def drawable(name, size, scale, x, y, color):
    (app / f"res/drawable/{name}.xml").write_text(f'''<?xml version="1.0" encoding="utf-8"?>
<vector xmlns:android="http://schemas.android.com/apk/res/android"
    android:width="{size}dp"
    android:height="{size}dp"
    android:viewportWidth="{size}"
    android:viewportHeight="{size}">
    <group
        android:scaleX="{scale}"
        android:scaleY="{scale}"
        android:translateX="{x}"
        android:translateY="{y}">
        <path
            android:fillColor="{color}"
            android:pathData="{anvil}" />
    </group>
</vector>
''')
# The anvil spans 0.8 to 22 across and 6 to 20 down.
drawable("ic_front", 108, 2.3, 54 - 11.4 * 2.3, 54 - 13 * 2.3, "#CE6A3B")
drawable("ic_note", 24, 1, 0.6, -1, "#FFFFFF")
