"""Alpha and colour profiles of a glow from its renders over black and over white.
python measure.py <label> <black.png> <white.png> [...more triples]"""
import sys
import numpy as np
from PIL import Image
import colorsys


def load(p):
    return np.asarray(Image.open(p).convert("RGB"), dtype=np.float64)


def profile(b, w):
    a = 1.0 - (w - b).mean(axis=2) / 255.0
    return np.clip(a, 0, 1)


def lines(arr, n=200):
    h, wd = arr.shape[:2]
    return {
        "top": arr[:n, wd // 2],
        "bottom": arr[::-1][:n, wd // 2],
        "left": arr[h // 2, :n],
        "right": arr[h // 2, ::-1][:n],
    }


def sat(rgb):
    r, g, b = (rgb / 255.0).tolist()
    return colorsys.rgb_to_hsv(r, g, b)[1]


args = sys.argv[1:]
for i in range(0, len(args), 3):
    label, bp, wp = args[i:i + 3]
    b, w = load(bp), load(wp)
    a = profile(b, w)
    al = lines(a)
    wl = lines(w)
    print(f"== {label}")
    for edge in ["top", "bottom", "left", "right"]:
        p = al[edge]
        k = int(p.argmax())
        past = np.where(p[k:] < 0.10)[0]
        d10 = k + int(past[0]) if len(past) else -1
        past2 = np.where(p[k:] < 0.02)[0]
        d02 = k + int(past2[0]) if len(past2) else -1
        # The colour over white at the peak and the mean saturation over white across the band (alpha >= 0.1).
        s_pk = sat(wl[edge][k])
        band = [sat(wl[edge][d]) for d in range(len(p)) if p[d] >= 0.10]
        s_mean = float(np.mean(band)) if band else 0.0
        mono = all(p[j + 1] <= p[j] + 1.5 / 255 for j in range(k, len(p) - 1))
        print(f"  {edge:6} edge {p[0]:.2f} peak {p[k]:.2f}@{k:3d} d10 {d10:4d} d02 {d02:4d} "
              f"satWpk {s_pk:.2f} satWmean {s_mean:.2f} monotonic-past-peak {mono} "
              f"prof {' '.join(f'{x:.2f}' for x in p[[0, 2, 5, 10, 15, 20, 30, 40, 60, 80, 100, 130, 160, 199]])}")
