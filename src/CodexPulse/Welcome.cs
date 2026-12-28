using System.Windows.Automation;
using System.Windows.Interop;
using System.Windows.Threading;
using static CodexPulse.UI;

namespace CodexPulse;

sealed class Welcome : StackPanel
{
    static readonly string[] Themes = ["自动", "浅色", "深色"];
    readonly TextBlock state = T("", 13, Ink, true);
    readonly TextBlock hint = T("", 12, Muted);
    readonly TextBlock warning = T("", 12, Amber);
    readonly Button connect;
    readonly Preferences prefs;
    internal bool FollowEnabled { get; private set; }

    internal Welcome(Preferences preferences, Action start, Action<string> setTheme, bool follow)
    {
        prefs = preferences;
        FollowEnabled = follow;
        Width = 474;
        Background = B(Surface);
        var body = Stack();
        body.Margin = new(24);
        Children.Add(body);
        string version = typeof(Program).Assembly.GetName().Version?.ToString(2) ?? "";
        body.Children.Add(Pair(T(Program.Name, 23, Ink, true), T(version, 12, Muted)));
        body.Children.Add(Gap(9));
        body.Children.Add(T("在 Codex 输入框查看速度、用量和上下文。", 13, Muted));
        body.Children.Add(Gap(20));
        body.Children.Add(state);
        body.Children.Add(Gap(4));
        body.Children.Add(hint);
        body.Children.Add(Gap(18));

        var theme = new ComboBox { Width = 95, ItemsSource = Themes, SelectedItem = prefs.Theme };
        AutomationProperties.SetName(theme, "界面主题");
        theme.SelectionChanged += (_, _) =>
        {
            prefs.Theme = (string)theme.SelectedItem;
            setTheme(prefs.Theme);
        };
        body.Children.Add(Option("界面主题", null, theme));
        var live = Toggle("实时估算输出速度", prefs.LiveText, value =>
        {
            prefs.LiveText = value;
            Save();
        });
        body.Children.Add(Option("实时估算输出速度", "通过可见回复在本机估算。", live));
        var overlay = Toggle("兼容显示", prefs.Overlay, value =>
        {
            prefs.Overlay = value;
            Save();
        });
        body.Children.Add(Option("兼容显示", "状态栏不可见时可开启浮层模式。", overlay));

        var followToggle = new CheckBox { IsChecked = FollowEnabled, VerticalAlignment = VerticalAlignment.Center };
        AutomationProperties.SetName(followToggle, LaunchTask.Caption);
        followToggle.Click += (_, _) =>
        {
            FollowEnabled = LaunchTask.Change(followToggle.IsChecked == true);
            followToggle.IsChecked = FollowEnabled;
        };
        body.Children.Add(Option(LaunchTask.Caption, "商店版 Codex 启动时显示底栏，关闭后退出。", followToggle));

        warning.Visibility = Visibility.Collapsed;
        body.Children.Add(warning);
        body.Children.Add(Gap(14));
        var reset = ButtonFor("重置底栏位置", () => { prefs.ComposerOffset = 0; Save(); }, primary: false);
        connect = ButtonFor("连接 Codex", start, primary: true);
        connect.IsDefault = true;
        body.Children.Add(Cells((-1, reset), (10, Gap(1)), (-1, connect)));
        SetState(0);
    }

    static Grid Option(string title, string? description, FrameworkElement control)
    {
        var label = Stack(H(title));
        if (description != null)
        {
            label.Children.Add(Gap(3));
            label.Children.Add(T(description, 11.5, Muted));
        }
        label.VerticalAlignment = VerticalAlignment.Center;
        control.VerticalAlignment = VerticalAlignment.Center;
        var row = Pair(label, control);
        row.Height = 43;
        return row;
    }

    static CheckBox Toggle(string name, bool initial, Action<bool> change)
    {
        var box = new CheckBox { IsChecked = initial };
        AutomationProperties.SetName(box, name);
        box.Click += (_, _) => change(box.IsChecked == true);
        return box;
    }

    async void Save()
    {
        ShowWriteResult(await prefs.SaveAsync());
    }

    void ShowWriteResult(bool saved)
    {
        warning.Text = "偏好无法保存，请确认程序目录可写。";
        warning.Visibility = saved ? Visibility.Collapsed : Visibility.Visible;
    }

    static Button ButtonFor(string label, Action click, bool primary)
    {
        var button = new Button
        {
            Content = label, Height = 38, Cursor = Cursors.Hand,
            Foreground = B(primary ? Dark ? "#10233D" : "#FFFFFF" : Ink),
            Background = B(primary ? Accent : Hover), FontFamily = Program.Font, FontSize = 14,
            FontWeight = primary ? FontWeights.SemiBold : FontWeights.Normal,
            Template = (ControlTemplate)Application.LoadComponent(
                new Uri("/CodexPerformanceUsage;component/ActionButton.xaml", UriKind.Relative))
        };
        button.Click += (_, _) => click();
        return button;
    }

    internal void SetState(int status)
    {
        (state.Text, hint.Text) = status switch
        {
            1 => ("Codex 已最小化", "请还原窗口，并打开一个本地聊天。"),
            2 => ("已找到 Codex 桌面端", "连接后在本地聊天输入框查看底栏。"),
            3 => ("暂时无法连接", "请确认 Codex 和本程序都以普通用户身份运行。"),
            4 => ("正在定位输入框", "请保持本地聊天窗口打开。"),
            5 => ("未找到可用的输入框", "请打开本地聊天或加宽 Codex 窗口。"),
            _ => ("正在等待 Codex 桌面端", "打开本地聊天后即可连接。")
        };
        state.Foreground = B(status == 2 ? Teal : Ink);
        connect.IsEnabled = status is 2 or 3 or 5;
        connect.Content = status is 3 or 5 ? "重新连接" : "连接 Codex";
    }

    public static void Show(Application app, MonitorSignals signals, (int pid, nint handle)? resume, Action? waitForHost)
    {
        var prefs = Preferences.Load();
        Dark = IsDark(prefs.Theme);
        var window = new Window
        {
            Title = Program.Name, WindowStartupLocation = WindowStartupLocation.CenterScreen,
            SizeToContent = SizeToContent.WidthAndHeight, ResizeMode = ResizeMode.CanMinimize,
            UseLayoutRounding = true, FontFamily = Program.Font, Background = B(Surface)
        };
        var timer = new DispatcherTimer { Interval = TimeSpan.FromMilliseconds(450) };
        int status = -1;
        bool connected = false, locating = false, stopping = false;
        nint lastHost = 0;
        Welcome panel = null!;
        async void SetTheme(string mode)
        {
            var write = prefs.SaveAsync();
            Dark = IsDark(mode);
            window.Background = B(Surface);
            CreatePanel(panel.FollowEnabled);
            panel.ShowWriteResult(await write);
        }
        void CreatePanel(bool follow)
        {
            panel = new(prefs, () => Refresh(true), SetTheme, follow);
            panel.SetState(Math.Max(0,status));
            window.Content = panel;
        }
        void Reveal()
        {
            if (window.WindowState == WindowState.Minimized) window.WindowState = WindowState.Normal;
            if (!window.Activate())
                Host.SetWindowPos(new WindowInteropHelper(window).Handle, 0, 0, 0, 0, 0, 0x13);
        }
        async void Refresh(bool launch)
        {
            if (!window.IsVisible) return;
            if (signals.Stop.WaitOne(0)) { stopping = true; window.Close(); return; }
            if (signals.Setup.WaitOne(0) || signals.Open.WaitOne(0)) Reveal();
            bool dark = IsDark(prefs.Theme);
            if (dark != Dark)
            {
                Dark = dark;
                window.Background = B(Surface);
                CreatePanel(panel.FollowEnabled);
            }
            if (locating) return;
            var host = Host.Find();
            int current = host.handle == 0 ? 0 : Host.IsIconic(host.handle) ? 1 : 2;
            if (current == 2 && !launch && status is 3 or 5 && lastHost == host.handle) return;
            lastHost = host.handle;
            if (status == 0 && current == 2 && panel.FollowEnabled) launch = true;
            if (launch && current == 2)
            {
                locating = true;
                panel.SetState(status = 4);
                bool ready = await Composer.Ready(host.handle);
                locating = false;
                if (!window.IsVisible) return;
                if (Host.Find() != host || Host.IsIconic(host.handle)) { Refresh(false); return; }
                prefs.Flush();
                if (ready && signals.Attach(host, prefs.Overlay, waitForHost))
                {
                    connected = true;
                    window.Close();
                    return;
                }
                current = ready ? 3 : 5;
            }
            if (status != current) panel.SetState(status = current);
        }

        CreatePanel(LaunchTask.Enabled());
        window.KeyDown += (_, e) => { if (e.Key == Key.Escape) window.Close(); };
        window.Closed += (_, _) =>
        {
            timer.Stop();
            prefs.Flush();
            if (connected) return;
            if (!stopping && resume is { } previous)
            {
                var found = Host.Find();
                if (found == previous && signals.Attach(found, prefs.Overlay, waitForHost)) return;
                if (waitForHost != null) { waitForHost(); return; }
            }
            app.Shutdown();
        };
        timer.Tick += (_, _) => Refresh(false);
        window.Show();
        Reveal();
        Refresh(false);
        if (window.IsVisible) timer.Start();
    }
}
