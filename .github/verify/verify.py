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

print("screen", u.GetSystemMetrics(0), u.GetSystemMetrics(1)); eps = endpoints()
for e in eps: print(" ", e)
eps = [e for e in eps if e[2] == 1]

print("== first launch")
shutil.rmtree(APP / "x", ignore_errors=True)
p = launch(); shot("1-first-launch")
check("config.json is created next to the exe", (APP / "config.json").exists())
cfg = json.loads((APP / "config.json").read_text("utf-8")); check("language follows the OS (en runner)", cfg["language"] == "en", cfg["language"])
check("MCP is listening", wait(lambda: rpc("get_devices")["devices"] == []))
close(p)

def pick(flow, words): return next((e for e in eps if e[0] == flow and all(w in e[1] for w in words)), None)
render, capture = pick("Render", ["CABLE Input"]) or pick("Render", []), pick("Capture", [])
cfg["devices"] = [dict(id=e[3], name=n, kind=k, role=r, color=c) for e, n, k, r, c in ((render, "Loopback", "output", "voice", 0), (capture, "Recording", "input", "background", 1)) if e]
cfg["language"] = "ja"; (APP / "config.json").write_text(json.dumps(cfg), "utf-8")

print("== capture"); p = launch(); time.sleep(6)
s = states(); print(s, reasons()); check("loopback runs while nothing is playing and reads silence", s["Loopback"][0] == "running" and s["Loopback"][1] == -120.0, s["Loopback"])
shot("2-silent"); play(); time.sleep(6); s = states(); shot("3-tone")
check("loopback reads the -23 LUFS tone", s["Loopback"][1] is not None and abs(s["Loopback"][1] + 23) < 0.3, s["Loopback"])
check("recording device reads the same tone", s["Recording"][1] is not None and abs(s["Recording"][1] + 23) < 0.3, s["Recording"])
time.sleep(9); s = states(); check("silence again after playback ends", s["Loopback"][1] == -120.0, s["Loopback"])
t = rpc("get_loudness_timeline", dict(last_seconds=20, points=200, metric="momentary"))
for d in t["devices"]: v = d["values"]; print(d["name"], "missing", v.count(None), "of", len(v)); check(f"no gaps ({d['name']})", all(x is not None for x in v[:-2]))

print("== compact"); before = rect(); print("normal", before, [hex(x & 0xffffffff) for x in style()])
cx, cy = before[0] + before[2] * 0.6, before[1] + before[3] * 0.5
play(True); mouse(cx, cy, 8, 16); time.sleep(1.5); a = rect(); st, ex = style(); shot("4-compact"); print("compact", a, hex(st & 0xffffffff), hex(ex & 0xffffffff))
check("right-click enters compact: frameless, topmost", frame() < 20 and bool(ex & 8), f"frame height {frame()}")
x, y, w, h = a
drag(x + w - 3, y + h - 3, x + w - 500, y + h - 300); b = rect(); check("compact can be resized by its corner", abs(b[2] - (w - 497)) < 25 and abs(b[3] - (h - 297)) < 25, f"{a} -> {b}")
drag(b[0] + 120, b[1] + 40, b[0] + 320, b[1] + 160); c = rect(); check("compact can be moved by dragging inside", abs(c[0] - b[0] - 200) < 25 and abs(c[1] - b[1] - 120) < 25, f"{b} -> {c}"); shot("5-compact-resized")
close(p); p = launch(); d = rect(); check("compact position and size survive a restart", max(abs(i - j) for i, j in zip(c, d)) <= 2, f"{c} -> {d}")
mouse(d[0] + d[2] / 2, d[1] + d[3] / 2, 8, 16); time.sleep(1.5); e = rect(); check("right-click returns to the normal window", max(abs(i - j) for i, j in zip(before, e)) <= 2 and not style()[1] & 8, f"{before} -> {e}"); shot("6-normal")
quiet(); time.sleep(2)

print("== unplug")
def ps(command):
    r = subprocess.run(["powershell", "-NoProfile", "-Command", command], capture_output=True, text=True)
    if r.stderr: print(r.stderr.strip().splitlines()[0][:200])
def pnp(action):
    """サウンド設定の「無効にする」と同じ操作。"""
    ole = ctypes.oledll.ole32; ctypes.windll.ole32.CoInitializeEx(None, 0)
    def guid(text): g = (ctypes.c_byte * 16)(); ole.CLSIDFromString(ctypes.c_wchar_p(text), g); return g
    policy = ctypes.c_void_p(); ole.CoCreateInstance(guid("{870af99c-171d-4f9e-af0d-e63df40c2bc9}"), None, 23, guid("{f8679f50-850a-41cf-9c72-430f290290c8}"), ctypes.byref(policy))
    vtable = ctypes.cast(ctypes.cast(policy, ctypes.POINTER(ctypes.c_void_p))[0], ctypes.POINTER(ctypes.c_void_p))
    for e in endpoints():
        if e[3] in (render[3], capture[3]): ctypes.WINFUNCTYPE(ctypes.HRESULT, ctypes.c_void_p, ctypes.c_wchar_p, ctypes.c_int)(vtable[14])(policy, e[3], int(action == "Enable"))
    ctypes.WINFUNCTYPE(ctypes.c_ulong, ctypes.c_void_p)(vtable[2])(policy); ctypes.windll.ole32.CoUninitialize()
def running(): return all(v[0] == "running" for v in states().values())
def lost(): return all(v[0] == "unavailable" for v in states().values())
for playing in (False, True):
    if playing: play(True); time.sleep(2)
    pnp("Disable"); ok = wait(lost, 10); print([e[1:3] for e in endpoints()], reasons()); check(f"unplugging is noticed (playing={playing})", ok, states()); at(-196, -190); at(-195, -188); time.sleep(2); shot(f"7-unplugged-{playing}")
    pnp("Enable"); check(f"reconnects by itself (playing={playing})", wait(running, 15), states())
    if playing: quiet(); play(True); time.sleep(5); s = states(); check("reads the tone after reconnecting", s["Loopback"][1] is not None and abs(s["Loopback"][1] + 23) < 0.3, s)
    print(reasons())
ps("Stop-Service audiosrv -Force"); check("stopping the Windows audio service is noticed", wait(lost, 10), reasons())
ps("Start-Service audiosrv"); check("recovers after the audio service restarts", wait(running, 20), states()); play(True); time.sleep(5)
s = states(); check("reads the tone after the service restart", s["Loopback"][1] is not None and abs(s["Loopback"][1] + 23) < 0.3, s)
quiet()

print("== settings")
at(-24, 22, 2, 4); time.sleep(2.5); shot("8-settings"); keys(9, 9, *b"VOICE"); time.sleep(1)
labels = [d.get("label") for d in json.loads((APP / "config.json").read_text("utf-8"))["devices"]]; check("a name typed in the settings is saved", "voice" in labels, labels)
shot("8-settings-named"); keys(27); time.sleep(1); play(True); at(300, 200); at(500, 200); time.sleep(1); shot("8-named")
names = [d["name"] for d in rpc("get_devices")["devices"]]; check("MCP uses the given name", "voice" in names, names); quiet()

print("== renderer crash")
def renderers(): return [c for c in psutil.Process(p.pid).children(recursive=True) if "--type=renderer" in " ".join(c.cmdline())]
old = renderers(); [r.kill() for r in old]; print("killed", len(old)); time.sleep(3); shot("8-renderer-killed")
check("measurement continues without the renderer", running())
check("the window comes back by itself", wait(lambda: any(r.pid not in [o.pid for o in old] for r in renderers()), 120)); time.sleep(5); shot("9-renderer-back"); close(p)

print("== soak: a = 20x faster updates, b = normal speed + MCP load")
apps = {}
for i, (name, exe) in enumerate((("a", "soak.exe"), ("b", "onpachan.exe"))):
    d = pathlib.Path(rf"C:\soak\{name}"); d.mkdir(parents=True, exist_ok=True); shutil.copy(APP / exe, d / "onpachan.exe")
    c = json.loads((APP / "config.json").read_text("utf-8")); c.update(mcp_port=PORT + 1 + i, range_seconds=60, compact=False, window=dict(x=40 + 600 * i, y=40, width=1100, height=700)); (d / "config.json").write_text(json.dumps(c), "utf-8")
    apps[name] = subprocess.Popen([str(d / "onpachan.exe")], cwd=d, env=dict(os.environ, WEBVIEW2_USER_DATA_FOLDER=str(d / "webview")), stderr=open(OUT / f"stderr-{name}.txt", "w"))
stop = False; count = collections.Counter()
def hammer():
    conn = None; i = 0
    while not stop:
        name = ("get_devices", "get_loudness_summary", "get_loudness_timeline", "analyze_voice_balance")[i % 4]
        try:
            if i % 200 == 0: conn = http.client.HTTPConnection("127.0.0.1", PORT + 2, timeout=30)
            conn.request("POST", "/mcp", json.dumps(dict(jsonrpc="2.0", id=1, method="tools/call", params=dict(name=name, arguments={} if i % 4 == 0 else dict(last_seconds=600)))), {"content-type": "application/json", "accept": "application/json, text/event-stream"})
            conn.getresponse().read(); count["mcp"] += 1; i += 1; time.sleep(0.01)
        except Exception as x: count[repr(x)[:70]] += 1; i = 0; time.sleep(0.5)
def replug():
    while not stop:
        time.sleep(12); pnp("Disable"); time.sleep(3); pnp("Enable"); count["replug"] += 1
ts = [threading.Thread(target=hammer), threading.Thread(target=replug)]; [t.start() for t in ts]
start = time.time(); minutes = float(sys.argv[1]); play(True); time.sleep(15)
while time.time() - start < minutes * 60:
    print(f"{time.time() - start:5.0f}s", *(f"{n} {usage(p)}" for n, p in apps.items()), dict(count), sep=" | ", flush=True); time.sleep(30)
reloads = {n: (OUT / f"stderr-{n}.txt").read_text("utf-8", "replace").count("reloading") for n in apps}; print(reloads); check("no reloads in normal operation", not any(reloads.values()), reloads)
stop = True; [t.join() for t in ts]; time.sleep(6); shot("10-after-soak")
for i, (n, p) in enumerate(apps.items()):
    PORT_ = PORT + 1 + i; d = rpc("get_devices", port=PORT_)["devices"]; check(f"{n} still running after the soak", p.poll() is None and d[0]["status"]["state"] == "running", d[0]); p.terminate()
print("FAILED:" if failed else "ALL PASSED", failed); sys.exit(bool(failed))
