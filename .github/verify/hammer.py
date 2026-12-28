"""デバイスの列挙と接続を繰り返す間の、メモリーとハンドルの数を記録する。"""
import subprocess, sys, threading, time
import psutil
p = subprocess.Popen([r"C:\app\hammer.exe", "hammer", "--nocapture"], stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True, encoding="utf-8")
threading.Thread(target=lambda: [print(l, end="", flush=True) for l in p.stdout], daemon=True).start()
start = time.time()
while p.poll() is None:
    q = psutil.Process(p.pid)
    print(f"{time.time() - start:4.0f}s private {q.memory_info().private // 1024} KB, handles {q.num_handles()}, threads {q.num_threads()}", flush=True)
    time.sleep(8)
sys.exit(p.returncode)
