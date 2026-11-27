"""Draws app.ico (16-256 px): a rounded battery, three-quarters full, in the card's green.
Run: python make_icon.py   (needs Pillow)"""
from PIL import Image, ImageDraw

S = 1024  # drawn large, scaled down for each size
img = Image.new("RGBA", (S, S), (0, 0, 0, 0))
d = ImageDraw.Draw(img)
d.rounded_rectangle((40, 40, S - 40, S - 40), radius=220, fill=(28, 32, 30, 255))      # tile
d.rounded_rectangle((170, 330, 790, 694), radius=70, outline=(255, 255, 255, 255), width=46)  # body
d.rounded_rectangle((808, 432, 862, 592), radius=22, fill=(255, 255, 255, 255))         # terminal
d.rounded_rectangle((232, 392, 600, 632), radius=34, fill=(108, 203, 95, 255))          # charge
img.save("app.ico", sizes=[(16, 16), (20, 20), (24, 24), (32, 32), (40, 40), (48, 48), (64, 64), (128, 128), (256, 256)])
img.resize((256, 256), Image.LANCZOS).save("../docs/icon.png")
print("app.ico written")
