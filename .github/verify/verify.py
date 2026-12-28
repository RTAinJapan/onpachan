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



def park(): u.SetCursorPos(1900, 1060); time.sleep(0.8)
def active(): return [e for e in endpoints() if e[2] == 1]

print("== more cables")
class GUID(ctypes.Structure): _fields_ = [("b", ctypes.c_ubyte * 16)]
class DevInfo(ctypes.Structure): _fields_ = [("size", ctypes.c_uint32), ("cls", GUID), ("inst", ctypes.c_uint32), ("res", ctypes.c_void_p)]
setup = ctypes.WinDLL("setupapi", use_last_error=True); newdev = ctypes.WinDLL("newdev", use_last_error=True); P = ctypes.c_void_p
setup.SetupDiCreateDeviceInfoList.restype = P; setup.SetupDiCreateDeviceInfoList.argtypes = [P, P]
setup.SetupDiCreateDeviceInfoW.argtypes = [P, ctypes.c_wchar_p, P, ctypes.c_wchar_p, P, ctypes.c_uint32, P]
setup.SetupDiSetDeviceRegistryPropertyW.argtypes = [P, P, ctypes.c_uint32, ctypes.c_wchar_p, ctypes.c_uint32]
setup.SetupDiCallClassInstaller.argtypes = [ctypes.c_uint32, P, P]
media = GUID(); ctypes.oledll.ole32.CLSIDFromString("{4d36e96c-e325-11ce-bfc1-08002be10318}", ctypes.byref(media)); HW = "VBAudioVACWDM"
print(active())
for i in range(7):
    h = setup.SetupDiCreateDeviceInfoList(ctypes.byref(media), None); d = DevInfo(); d.size = ctypes.sizeof(d)
    r = [setup.SetupDiCreateDeviceInfoW(h, "MEDIA", ctypes.byref(media), None, None, 1, ctypes.byref(d)),
         setup.SetupDiSetDeviceRegistryPropertyW(h, ctypes.byref(d), 1, HW + "\0", (len(HW) + 2) * 2), setup.SetupDiCallClassInstaller(0x19, h, ctypes.byref(d))]
    if not all(r): print("create", i, r, hex(ctypes.get_last_error() & 0xffffffff))
inf = str(pathlib.Path("cable/vbMmeCable64_win7.inf").resolve()); reboot = ctypes.c_int()
ok = newdev.UpdateDriverForPlugAndPlayDevicesW(None, ctypes.c_wchar_p(HW), ctypes.c_wchar_p(inf), 1, ctypes.byref(reboot)); print("driver", ok, hex(ctypes.get_last_error() & 0xffffffff), "reboot", reboot.value)
wait(lambda: len(active()) >= 16, 40); eps = active()
for e in endpoints(): print(" ", e)

print("== the same endpoint opened again in one process")
import comtypes
from ctypes import POINTER, HRESULT, c_void_p, c_uint32, c_int64, c_wchar_p, byref
from comtypes import CLSCTX_ALL, COMMETHOD, IUnknown, GUID as G
class IAudioClient(IUnknown):
    _iid_ = G("{1CB9AD4C-DBFA-4c32-B178-C2F568A703B2}")
    _methods_ = [COMMETHOD([], HRESULT, "Initialize", (["in"], c_uint32), (["in"], c_uint32), (["in"], c_int64), (["in"], c_int64), (["in"], c_void_p), (["in"], c_void_p)),
        *[COMMETHOD([], HRESULT, n, (["in"], c_void_p)) for n in ("GetBufferSize", "GetStreamLatency", "GetCurrentPadding")],
        COMMETHOD([], HRESULT, "IsFormatSupported", (["in"], c_uint32), (["in"], c_void_p), (["in"], c_void_p)), COMMETHOD([], HRESULT, "GetMixFormat", (["in"], c_void_p)),
        COMMETHOD([], HRESULT, "GetDevicePeriod", (["in"], c_void_p), (["in"], c_void_p)), COMMETHOD([], HRESULT, "Start")]
class IMMDevice(IUnknown):
    _iid_ = G("{D666063F-1587-4E43-81F1-B948E807363F}")
    _methods_ = [COMMETHOD([], HRESULT, "Activate", (["in"], c_void_p), (["in"], c_uint32), (["in"], c_void_p), (["out"], POINTER(POINTER(IAudioClient))))]
class IMMDeviceEnumerator(IUnknown):
    _iid_ = G("{A95664D2-9614-4F35-A746-DE8DB63617E6}")
    _methods_ = [COMMETHOD([], HRESULT, "EnumAudioEndpoints", (["in"], c_uint32), (["in"], c_uint32), (["in"], c_void_p)), COMMETHOD([], HRESULT, "GetDefaultAudioEndpoint", (["in"], c_uint32), (["in"], c_uint32), (["in"], c_void_p)),
        COMMETHOD([], HRESULT, "GetDevice", (["in"], c_wchar_p), (["out"], POINTER(POINTER(IMMDevice))))]
keep = []
def probe(id, loop):
    step = "GetDevice"
    try:
        en = comtypes.CoCreateInstance(G("{BCDE0395-E52F-467C-8E3D-C4579291692E}"), IMMDeviceEnumerator, CLSCTX_ALL); d = en.GetDevice(id); step = "Activate"
        c = d.Activate(byref(IAudioClient._iid_), CLSCTX_ALL, None); step = "GetMixFormat"; f = c_void_p(); c.GetMixFormat(byref(f)); step = "Initialize"
        c.Initialize(0, 0x20000 if loop else 0, 20_000_000, 0, f, None); step = "Start"; c.Start(); keep.append(c); return "ok"
    except comtypes.COMError as x: return f"{step} {x.hresult & 0xffffffff:#x}"
    except OSError as x: return f"{step} {x.winerror & 0xffffffff:#x}"
for flow in ("Capture", "Render"):
    e = next(e for e in eps if e[0] == flow); cased = [e[3], e[3].upper(), "".join(ch.upper() if i % 2 else ch for i, ch in enumerate(e[3]))]
    print(flow, "same id x3:", [probe(e[3], flow == "Render") for _ in range(3)], "| other case x3:", [probe(x, flow == "Render") for x in cased])
keep.clear()

print("== distinct devices:", len(eps)); import sounddevice as sd, numpy as np
api = next(i for i, a in enumerate(sd.query_hostapis()) if "WASAPI" in a["name"]); outs = [i for i, d in enumerate(sd.query_devices()) if d["hostapi"] == api and d["max_output_channels"] > 0]
want = [-14 - 3 * i for i in range(len(outs))]; streams = []
for dev, level in zip(outs, want):
    rate = sd.query_devices(dev)["default_samplerate"]; ch = min(2, sd.query_devices(dev)["max_output_channels"]); pos = [0]
    def cb(out, n, t, st, pos=pos, a=10 ** (level / 20), rate=rate): out[:] = (a * np.sin(2 * np.pi * 997 * (pos[0] + np.arange(n)) / rate))[:, None]; pos[0] += n
    st = sd.OutputStream(device=dev, samplerate=rate, channels=ch, callback=cb, dtype="float32"); st.start(); streams.append(st)
eps16 = sorted(eps, key=lambda e: e[0])[:16]
APP.joinpath("config.json").write_text(json.dumps(dict(language="ja", theme="device", range_seconds=30, metric="short_term", layout="overlay", compact=False, window=None, compact_window=None, mcp_port=PORT,
    devices=[dict(id=e[3], name=f"{e[1]} {i + 1} (VB-Audio Virtual Cable)", label={0: "実況", 1: "解説", 8: "ゲーム"}.get(i, ""), kind="output" if e[0] == "Render" else "input", role="other", color=i) for i, e in enumerate(eps16)])), "utf-8")
p = launch(); s = states(); print(collections.Counter(v[0] for v in s.values()), set(reasons().values())); n = len(eps16)
check(f"all {n} distinct devices run at once", all(v[0] == "running" for v in s.values()))
main = psutil.Process(p.pid); tree = [main, *main.children(recursive=True)]; [q.cpu_percent() for q in tree]; time.sleep(25)
print("cpu % of one core: main", main.cpu_percent(), "webview", round(sum(q.cpu_percent() for q in tree[1:]), 1), "| (MB, handles, threads)", usage(p))
s = states(); got = sorted(v[1] for v in s.values() if v[1] is not None); print("levels", {k: v[1] for k, v in s.items()}); exp = sorted(want * 2)[-n:]
check("every device reads its own level", len(got) == n and all(abs(a - b) < 0.3 for a, b in zip(got, exp)), exp)
t = rpc("get_loudness_timeline", dict(last_seconds=20, points=200, metric="momentary")); gaps = {d["name"]: sum(x is None for x in d["values"][:-2]) for d in t["devices"]}; check("no gaps in any of them", not any(gaps.values()), gaps)
park(); shot("20-overlay16"); at(-100, 400); at(-98, 402); time.sleep(1); shot("21-highlight16"); at(500, 300); at(503, 302); time.sleep(1); shot("22-tooltip16")
subprocess.run(["powershell", "-NoProfile", "-Command", "Stop-Service audiosrv -Force"]); ok = wait(lambda: all(v[0] == "unavailable" for v in states().values()), 10); check("all notice the audio service stopping", ok)
subprocess.run(["powershell", "-NoProfile", "-Command", "Start-Service audiosrv"]); check("all come back", wait(lambda: all(v[0] == "running" for v in states().values()), 25), collections.Counter(v[0] for v in states().values()))
p.terminate(); print("FAILED:" if failed else "ALL PASSED", failed); sys.stdout.flush(); os._exit(bool(failed))
