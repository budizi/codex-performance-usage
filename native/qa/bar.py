"""Read-only check of the running Windows bar. Keep a local chat in front.
No screen content is captured and no mouse or keyboard input is sent.
"""
import ctypes as c
from ctypes import wintypes as w

u = c.WinDLL("user32")
u.SetProcessDpiAwarenessContext(c.c_void_p(-4))
u.FindWindowW.restype = u.GetForegroundWindow.restype = w.HWND
u.GetWindow.restype = u.WindowFromPoint.restype = w.HWND
u.WindowFromPoint.argtypes = [w.POINT]
u.GetWindow.argtypes = [w.HWND, w.UINT]
u.GetWindowLongW.argtypes = [w.HWND, c.c_int]
u.GetWindowRect.argtypes = [w.HWND, c.POINTER(w.RECT)]
u.IsWindowVisible.argtypes = [w.HWND]

# The class name is shared with alpha.2 for mutual exclusion and --exit.
h = u.FindWindowW("CodexPerformanceUsage.Native.Alpha2", "Codex · 性能与用量")
assert h and u.IsWindowVisible(h), "No visible bar"
assert u.GetWindow(h, 4) == u.GetForegroundWindow(), "Bring the host to the foreground"
assert u.GetWindowLongW(h, -20) & 0x80000, "Opaque fallback active"
r = w.RECT()
assert u.GetWindowRect(h, c.byref(r))
width, height = r.right - r.left, r.bottom - r.top
assert width > 0 and height > 0
for y in (r.top + 1, r.top + height // 2, r.bottom - 2):
    hits = sum(u.WindowFromPoint(w.POINT(x, y)) == h for x in range(r.left, r.right))
    assert hits == width, f"Covered or click-through bar at row {y-r.top}: {hits}/{width}"
print(f"OK: layered bar {width} x {height}, all {width*3} sampled points clickable")
