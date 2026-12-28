"""実機の Windows で、録音・表示・資源の増加をまとめて確かめる (一時的な検証用)。"""
import collections, ctypes, http.client, json, math, os, pathlib, shutil, struct, subprocess, sys, threading, time, wave, winreg, winsound
from ctypes import wintypes
import psutil
from PIL import ImageGrab

OUT = pathlib.Path("out").resolve(); OUT.mkdir(exist_ok=True)
APP = pathlib.Path(r"C:\app"); PORT = 47108
u = ctypes.windll.user32
ctypes.windll.shcore.SetProcessDpiAwareness(2)
failed = []

def check(name, ok, detail=""):
    print(f"{'PASS' if ok else 'FAIL'}  {name}  {detail}", flush=True)
    if not ok: failed.append(name)

def endpoints():
    found = []
    for flow, prefix in (("Render", "{0.0.0.00000000}."), ("Capture", "{0.0.1.00000000}.")):
        root = rf"SOFTWARE\Microsoft\Windows\CurrentVersion\MMDevices\Audio\{flow}"
        try: key = winreg.OpenKey(winreg.HKEY_LOCAL_MACHINE, root)
        except OSError: continue
        for i in range(winreg.QueryInfoKey(key)[0]):
            guid = winreg.EnumKey(key, i)
            state = winreg.QueryValueEx(winreg.OpenKey(key, guid), "DeviceState")[0]
            name = winreg.QueryValueEx(winreg.OpenKey(key, guid + r"\Properties"), "{a45c254e-df1c-4efd-8020-67d146a850e0},2")[0]
            found.append((flow, name, state, prefix + guid))
    return found

def rpc(name, args={}, port=PORT):
    c = http.client.HTTPConnection("127.0.0.1", port, timeout=30)
    c.request("POST", "/mcp", json.dumps(dict(jsonrpc="2.0", id=1, method="tools/call", params=dict(name=name, arguments=args))),
              {"content-type": "application/json", "accept": "application/json, text/event-stream"})
    r = json.loads(c.getresponse().read()); c.close()
    return r["result"].get("structuredContent") or r

def reasons(): return {d["name"]: d["status"].get("reason") for d in rpc("get_devices")["devices"]}
def states(): return {d["name"]: (d["status"]["state"], d["short_term_lufs"]) for d in rpc("get_devices")["devices"]}

def wait(what, timeout=20):
    end = time.time() + timeout
    while time.time() < end:
        try:
            if what(): return True
        except Exception: pass
        time.sleep(0.25)
    return False

def launch(exe="onpachan.exe"):
    t = time.time(); p = subprocess.Popen([str(APP / exe)], cwd=APP)
    shown = wait(lambda: hwnd() and u.IsWindowVisible(hwnd()), 90); print(f"window shown={shown} after {time.time() - t:.1f}s", flush=True); time.sleep(4); return p

def hwnd(): return u.FindWindowW(None, "onpachan")
def close(p):
    u.PostMessageW(hwnd(), 0x10, 0, 0); p.wait(20); time.sleep(1)
def rect():
    r = wintypes.RECT(); u.GetWindowRect(hwnd(), ctypes.byref(r)); return r.left, r.top, r.right - r.left, r.bottom - r.top
def shot(name): ImageGrab.grab(include_layered_windows=True).save(OUT / f"{name}.png")
def mouse(x, y, *events):
    u.SetCursorPos(int(x), int(y)); time.sleep(0.15)
    for e in events: u.mouse_event(e, 0, 0, 0, 0); time.sleep(0.08)
def drag(x0, y0, x1, y1):
    mouse(x0, y0, 2); time.sleep(0.2)
    for i in range(1, 21): u.SetCursorPos(int(x0 + (x1 - x0) * i / 20), int(y0 + (y1 - y0) * i / 20)); time.sleep(0.03)
    time.sleep(0.2); u.mouse_event(4, 0, 0, 0, 0); time.sleep(0.6)
def frame():
    r = wintypes.RECT(); u.GetClientRect(hwnd(), ctypes.byref(r)); return rect()[3] - r.bottom
def at(x, y, *events):
    """ウィンドウの内側の座標。負の値は右端・下端から数える。"""
    q = wintypes.POINT(0, 0); u.ClientToScreen(hwnd(), ctypes.byref(q)); c = wintypes.RECT(); u.GetClientRect(hwnd(), ctypes.byref(c))
    mouse(q.x + (x if x >= 0 else c.right + x), q.y + (y if y >= 0 else c.bottom + y), *events)
def keys(*codes):
    for k in codes: u.keybd_event(k, 0, 0, 0); time.sleep(0.05); u.keybd_event(k, 0, 2, 0); time.sleep(0.15)
def style(): return u.GetWindowLongW(hwnd(), -16), u.GetWindowLongW(hwnd(), -20)

def tone(path, dbfs, seconds):
    a = 10 ** (dbfs / 20)
    with wave.open(str(path), "wb") as w:
        w.setparams((2, 2, 48000, 0, "NONE", ""))
        w.writeframes(b"".join(struct.pack("<hh", *[round(32767 * a * math.sin(2 * math.pi * 997 * i / 48000))] * 2) for i in range(48000 * seconds)))
tone(OUT / "tone.wav", -23, 10)
def play(loop=False): winsound.PlaySound(str(OUT / "tone.wav"), winsound.SND_FILENAME | winsound.SND_ASYNC | (winsound.SND_LOOP if loop else 0))
def quiet(): winsound.PlaySound(None, 0)

def usage(p):
    main = psutil.Process(p.pid); kids = [c for c in main.children(recursive=True)]
    def one(q):
        try: return (q.memory_info().private // 2**20, q.num_handles(), q.num_threads())
        except psutil.Error: return (0, 0, 0)
    out = {"onpachan": one(main)}
    for k in kids:
        try: kind = next((a.split("=")[1] for a in k.cmdline() if a.startswith("--type=")), "browser")
        except psutil.Error: continue
        v = one(k); o = out.get(kind, (0, 0, 0)); out[kind] = tuple(a + b for a, b in zip(o, v))
    return out


def pixel(x, y):
    """ウィンドウの内側の座標の明るさ (0-255)。y が負ならタイトルバー。"""
    q = wintypes.POINT(0, 0); u.ClientToScreen(hwnd(), ctypes.byref(q))
    r, g, b = ImageGrab.grab(bbox=(q.x + x, q.y + y, q.x + x + 1, q.y + y + 1)).getpixel((0, 0)); return (r + g + b) // 3
def look(): return pixel(400, -12), pixel(600, 6)   # タイトルバーと、画面上端の帯
def is_dark(): return all(v < 80 for v in look())
def is_light(): return all(v > 180 for v in look())
def os_dark(dark):
    with winreg.CreateKey(winreg.HKEY_CURRENT_USER, r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize") as k:
        for n in ("AppsUseLightTheme", "SystemUsesLightTheme"): winreg.SetValueEx(k, n, 0, winreg.REG_DWORD, int(not dark))
    u.SendMessageTimeoutW(0xFFFF, 0x1A, 0, ctypes.c_wchar_p("ImmersiveColorSet"), 2, 2000, None)
def saved(): return json.loads((APP / "config.json").read_text("utf-8"))
def park(): u.SetCursorPos(1900, 1060); time.sleep(0.8)
def theme(name):
    c = wintypes.RECT(); u.GetClientRect(hwnd(), ctypes.byref(c))
    at((c.right - 680) // 2 + dict(light=130, dark=182, device=245)[name], -87, 2, 4); time.sleep(1.2)

os_dark(False); eps = [e for e in endpoints() if e[2] == 1]; print(eps)
print("== first launch, OS light"); p = launch(); park(); print(look())
check("the default theme is device", saved().get("theme") == "device", saved().get("theme")); check("light while the OS is light", is_light(), look())
os_dark(True); check("follows the OS to dark while running", wait(is_dark, 8), look()); shot("1-os-dark")
os_dark(False); check("follows the OS back to light", wait(is_light, 8), look()); close(p)

def variants(id, n):
    """同じデバイスを指す、大文字小文字だけが違う ID。"""
    at_ = [i for i, ch in enumerate(id) if ch.isalpha()]
    for bits in range(n): yield "".join((ch.upper() if bits >> at_.index(i) & 1 else ch.lower()) if i in at_ else ch for i, ch in enumerate(id))
r = next(e for e in eps if e[0] == "Render"); c = next(e for e in eps if e[0] == "Capture")
cfg = saved(); cfg.pop("theme"); cfg.update(language="ja", layout="overlay", range_seconds=30)
names = [f"DVS {k} {i}-{i + 1} (Dante Virtual Soundcard)" for k in ("Receive", "Transmit") for i in range(1, 17, 2)]
ids = [(i, "input") for i in variants(c[3], 8)] + [(i, "output") for i in variants(r[3], 8)]
cfg["devices"] = [dict(id=i, name=n, label={0: "実況", 1: "解説", 8: "ゲーム"}.get(j, ""), kind=k, role="other", color=j) for j, ((i, k), n) in enumerate(zip(ids, names))]
print(len(set(i for i, _ in ids)), "distinct ids"); (APP / "config.json").write_text(json.dumps(cfg), "utf-8")

print("== 16 streams"); p = launch(); s = states(); print(collections.Counter(v[0] for v in s.values()), set(reasons().values()))
check("16 streams run at once", len(s) == 16 and all(v[0] == "running" for v in s.values()))
main = psutil.Process(p.pid); tree = [main, *main.children(recursive=True)]; [q.cpu_percent() for q in tree]
play(True); time.sleep(12); print("cpu % of one core: main", main.cpu_percent(), "all", round(sum(q.cpu_percent() for q in tree[1:]), 1))
s = states(); check("all 16 read the -23 LUFS tone", all(v[1] is not None and abs(v[1] + 23) < 0.3 for v in s.values()), sorted({v[1] for v in s.values()}, key=str))
t = rpc("get_loudness_timeline", dict(last_seconds=10, points=100, metric="momentary")); gaps = sum(x is None for d in t["devices"] for x in d["values"][:-2]); check("no gaps in any of them", gaps == 0 and len(t["devices"]) == 16, gaps)
park(); shot("2-overlay"); at(-100, 400); at(-98, 402); time.sleep(1); shot("3-highlight"); at(500, 300); at(503, 302); time.sleep(1); shot("4-tooltip")
at(223, 22, 2, 4); time.sleep(1.5); at(191, 22, 2, 4); time.sleep(1.5); at(700, -40); at(703, -42); time.sleep(1); shot("5-split")

print("== theme"); at(-24, 22, 2, 4); time.sleep(2); park(); shot("6-settings-light")
theme("dark"); check("dark is saved", saved().get("theme") == "dark", saved().get("theme")); park(); shot("7-settings-dark"); keys(27); time.sleep(1)
check("title bar and contents are dark while the OS is light", is_dark(), look()); shot("8-dark")
cx, cy = rect()[0] + 400, rect()[1] + 300; mouse(cx, cy, 8, 16); time.sleep(1.5); shot("9-compact-dark"); mouse(rect()[0] + 200, rect()[1] + 200, 8, 16); time.sleep(1.5); park(); check("still dark after compact and back", is_dark(), look())
close(p); t0 = time.time(); p = subprocess.Popen([str(APP / "onpachan.exe")], cwd=APP); wait(lambda: hwnd() and u.IsWindowVisible(hwnd()), 60); seen = []
t1 = time.time()
while time.time() - t1 < 4: seen.append((round(time.time() - t1, 2), *look(), pixel(400, 400))); time.sleep(0.04)
print("startup (s, title, toolbar, body):", [v for i, v in enumerate(seen) if i == 0 or v[1:] != seen[i - 1][1:]][:12]); check("dark after a restart", is_dark(), look())
at(-24, 22, 2, 4); time.sleep(2); theme("light"); os_dark(True); time.sleep(2); keys(27); park(); check("light stays light while the OS is dark", saved()["theme"] == "light" and is_light(), look()); shot("10-light-on-dark-os")
at(-24, 22, 2, 4); time.sleep(2); theme("device"); keys(27); park(); check("device goes back to following the OS", saved()["theme"] == "device" and is_dark(), look()); os_dark(False); check("and keeps following it", wait(is_light, 8), look())
quiet(); close(p); print("FAILED:" if failed else "ALL PASSED", failed); sys.exit(bool(failed))
