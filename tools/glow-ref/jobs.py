import json, sys
jobs = [
    {"url": "shop.html", "out": "bg/shop.png", "wait": 300},
    {"url": "shop.html#dark", "out": "bg/dark.png", "wait": 300},
]
bgs = {"white": "white", "black": "black", "shop": "bg/shop.png", "dark": "bg/dark.png"}
for k in ["1", "2"]:
    for v in ["0", "1"]:
        for l1 in ["1", "0"]:
            for name, bg in bgs.items():
                jobs.append({"url": f"ref.html#v={v}&k={k}&l1={l1}&a2=40&a3=200&bg={bg}",
                             "out": f"ref/ref-k{k}-v{v}-l1{l1}-{name}.png"})
# Spinning, after the spin has run (2.5 s).
for v in ["0", "1"]:
    for name in ["shop", "dark"]:
        jobs.append({"url": f"ref.html#v={v}&bg={bgs[name]}", "out": f"ref/ref-spin-v{v}-{name}.png", "wait": 2500})
json.dump(jobs, open(sys.argv[1], "w"), indent=1)
