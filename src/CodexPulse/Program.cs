namespace CodexPulse;

sealed record MonitorSignals(EventWaitHandle Open, EventWaitHandle Stop, EventWaitHandle Setup)
{
    public void ShowSetup((int pid, nint handle)? resume = null, Action? waitForHost = null) =>
        Welcome.Show(Application.Current, this, resume, waitForHost);

    public bool Attach((int pid, nint handle) host, bool? overlay, Action? waitForHost = null)
    {
        var monitor = new Embedded(this, waitForHost: waitForHost);
        try
        {
            monitor.Start(host, overlay);
            return true;
        }
        catch (Exception error)
        {
            monitor.Detach();
            System.Diagnostics.Debug.WriteLine(error);
            return false;
        }
    }
}

static class Program
{
    internal const string Name = "Codex-Performance & usage";
    internal const string Executable = "CodexPerformanceUsage.exe";
    // The old and new executables share this identity so an upgrade cannot mount two bars.
    const string Instance = @"Local\CodexPulse";
    const string Suffix = ".Y001v1";
    public static readonly FontFamily Font = new("Segoe UI, Microsoft YaHei UI");

    [STAThread]
    static int Main(string[] args)
    {
        try
        {
            if (args is ["--follow-status"]) return LaunchTask.Configure(null) ? 0 : 3;
            if (args is ["--enable-follow"] or ["--disable-follow"])
            {
                Preferences.TryInitialize();
                bool enable = args[0] == "--enable-follow";
                return LaunchTask.Configure(enable) == enable ? 0 : 1;
            }
            if (args is ["--follow-proof"]) return Embedded.FollowProof();
            if (args is ["--mount-proof"])
            {
                _ = new Application { ShutdownMode = ShutdownMode.OnExplicitShutdown };
                Embedded.MountProof();
                return 0;
            }
            if (args is ["--proof", var folder])
            {
                _ = new Application();
                return HarnessProof.Run(folder);
            }
            if (args is ["--self-test"])
            {
                _ = new Application();
                Check.Regression();
                WeekChecks.Run();
                return 0;
            }
            if (args is ["--probe", var output]) return HarnessProof.Probe(output);

            if (args is ["--exit"])
            {
                if (EventWaitHandle.TryOpenExisting(Instance + ".Stop" + Suffix, out var running))
                    using (running) running.Set();
                return 0;
            }
            if (args is not ([] or ["--follow"] or ["--welcome"])) return 2;

            using var mutex = new Mutex(false, Instance + ".Desktop" + Suffix);
            bool owner;
            try { owner = mutex.WaitOne(0); }
            catch (AbandonedMutexException) { owner = true; }

            if (!owner)
            {
                string? eventName = args is ["--welcome"] ? ".Setup" : args is [] ? ".Open" : null;
                if (eventName != null && EventWaitHandle.TryOpenExisting(Instance + eventName + Suffix, out var signal))
                    using (signal) signal.Set();
                return 0;
            }

            try
            {
                using var open = new EventWaitHandle(false, EventResetMode.AutoReset, Instance + ".Open" + Suffix);
                using var stop = new EventWaitHandle(false, EventResetMode.AutoReset, Instance + ".Stop" + Suffix);
                using var setup = new EventWaitHandle(false, EventResetMode.AutoReset, Instance + ".Setup" + Suffix);
                var signals = new MonitorSignals(open, stop, setup);
                var app = new Application { ShutdownMode = ShutdownMode.OnExplicitShutdown };
                if (args is ["--follow"])
                    Embedded.Follow(signals);
                else
                {
                    LaunchTask.EnableOnFirstRun();
                    var host = Host.Find();
                    if (args is ["--welcome"] || host.handle == 0 || Host.IsIconic(host.handle) || !signals.Attach(host, null))
                        signals.ShowSetup();
                }
                return app.Run();
            }
            finally { mutex.ReleaseMutex(); }
        }
        catch (Exception error)
        {
            try { File.WriteAllText(Path.Combine(AppContext.BaseDirectory, "performance-usage-error.log"), error.ToString()); }
            catch (Exception) { }
            return 1;
        }
    }
}
