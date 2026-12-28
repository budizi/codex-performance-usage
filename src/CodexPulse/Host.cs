using System.Diagnostics;
namespace CodexPulse;
static class Host
{
    [StructLayout(LayoutKind.Sequential)] public struct Rect { public int Left, Top, Right, Bottom; }
    [DllImport("user32")] public static extern bool GetWindowRect(nint h, out Rect r);
    [DllImport("user32")] public static extern nint GetForegroundWindow();
    [DllImport("user32")] public static extern uint GetWindowThreadProcessId(nint h, out int pid);
    [DllImport("user32")] public static extern uint GetDpiForWindow(nint h);
    [DllImport("user32")] public static extern bool IsIconic(nint h);
    [DllImport("user32")] public static extern bool IsWindowVisible(nint h);
    [DllImport("user32")] public static extern bool SetWindowPos(nint h, nint after, int x, int y, int w, int height, int flags);
    [DllImport("user32")] public static extern nint GetAncestor(nint h, int flag);
    public static (int pid, nint handle) Find()
    {
        foreach (var name in new[] { "ChatGPT", "Codex" })
        {
            var processes = Process.GetProcessesByName(name);
            try
            {
                foreach (var p in processes) try
                    {
                        if (p.MainWindowHandle == 0 || !IsDesktopWindow(p.MainWindowHandle)) continue;
                        string path = p.MainModule?.FileName ?? "";
                        if (name=="Codex" || path.Split(Path.DirectorySeparatorChar).Any(part =>
                            part.StartsWith("OpenAI.Codex_",StringComparison.OrdinalIgnoreCase) ||
                            part.Equals("Codex",StringComparison.OrdinalIgnoreCase)))
                            return (p.Id, p.MainWindowHandle);
                    }
                    catch (Exception) { }
            }
            finally { foreach (var process in processes) process.Dispose(); }
        }
        return (0, 0);
    }
    [DllImport("user32", CharSet=CharSet.Unicode)]
    static extern int GetClassName(nint window, System.Text.StringBuilder value, int length);
    static bool IsDesktopWindow(nint window)
    {
        var name = new System.Text.StringBuilder(128);
        return GetClassName(window,name,name.Capacity)>0 && name.ToString().StartsWith("Chrome_WidgetWin_",StringComparison.Ordinal);
    }
}
