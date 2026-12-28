using System.Windows.Interop;
using System.Windows.Threading;
using static CodexPulse.UI;
namespace CodexPulse;

sealed class Child:IDisposable {
 [DllImport("user32")]internal static extern nint GetWindow(nint h,int command);
 [DllImport("user32")]internal static extern bool ClientToScreen(nint h,ref NativePoint p);
 [DllImport("user32")]internal static extern bool IsWindow(nint h);
 [DllImport("user32")]internal static extern bool GetClientRect(nint h,out Host.Rect r);
 [DllImport("user32")]static extern nint GetWindowDpiAwarenessContext(nint h);
 [DllImport("user32")]static extern int GetAwarenessFromDpiAwarenessContext(nint context);
 [DllImport("user32")]static extern nint GetThreadDpiAwarenessContext();
 [DllImport("gdi32")]static extern nint CreateRoundRectRgn(int left,int top,int right,int bottom,int cx,int cy);
 [DllImport("gdi32")]static extern bool DeleteObject(nint obj);
 [DllImport("user32")]static extern int SetWindowRgn(nint h,nint r,bool redraw);
 [DllImport("user32")]static extern bool ShowWindow(nint h,int mode);
 [DllImport("user32")]internal static extern bool GetCursorPos(out NativePoint p);
 [DllImport("user32")]internal static extern nint WindowFromPoint(NativePoint p);
 [StructLayout(LayoutKind.Sequential)]internal struct NativePoint {public int X,Y;}
 // 仅详情展开期间注册鼠标按钮通知。保留原始点击的投递，不截获也不保存输入。
 [StructLayout(LayoutKind.Sequential)]struct Device {public ushort Page,Usage;public uint Flags;public nint Target;}
 [DllImport("user32")]static extern bool RegisterRawInputDevices(ref Device d,uint count,uint size);
 [DllImport("user32")]static extern uint GetRawInputData(nint h,uint command,nint data,ref uint size,uint header);
 [DllImport("user32")]static extern uint GetMessagePos();
 // 用这条消息产生时的位置，避免界面线程繁忙时把松手后的光标移动计入拖动。
 internal static NativePoint MessagePoint(){
  uint pos=GetMessagePos();
  return new NativePoint{X=(short)pos,Y=(short)(pos>>16)};
 }
 internal Action<NativePoint>? Press;
 internal bool Listen(bool on,bool background=true){
  Device d=new(){Page=1,Usage=2,Flags=on?(background?0x100u:0u):1u,Target=on?Handle:0};
  return RegisterRawInputDevices(ref d,1,(uint)Marshal.SizeOf<Device>());
 }
 nint buffer;
 internal void Raise(){
  if(Visible && IsWindow(Handle))Host.SetWindowPos(Handle,0,0,0,0,0,0x53|0x200);
 }
 readonly HwndSource source;
 public nint Handle=>source.IsDisposed?0:source.Handle;
 public Border Root=new();
 public bool Visible;
 public int Left,Top,Width,Height;
 public static bool Compatible(nint parent)=>GetAwarenessFromDpiAwarenessContext(GetThreadDpiAwarenessContext())==GetAwarenessFromDpiAwarenessContext(GetWindowDpiAwarenessContext(parent));
 readonly nint host;
 readonly bool overlay;
 NativePoint lastPosition;
 // GetParent 对子窗口和有所有者的弹窗都会返回宿主，需分别验证两种关系。
 internal bool Attached=>overlay ? GetWindow(Handle,4)==host && Host.GetAncestor(Handle,2)==Handle
                                 : Host.GetAncestor(Handle,1)==host;
 public Child(nint parent,string name,bool useOverlay){
  host=parent;overlay=useOverlay;
  if(!Compatible(parent))throw new InvalidOperationException("宿主 DPI 模式不匹配，已跳过挂载");
  // 兼容模式使用宿主拥有的工具窗口。不激活、不全局置顶，也不修改宿主。
  const int child=0x40000000,popup=unchecked((int)0x80000000),clip=0x06000000;
  const int noActivate=0x08000000,toolWindow=0x80;
  var param=new HwndSourceParameters(Program.Name+" · "+name,20,20){
   ParentWindow=parent,WindowStyle=clip|(overlay?popup:child),ExtendedWindowStyle=noActivate|(overlay?toolWindow:0),
   // Codex 的合成层会遮住普通子窗口，必须使用分层表面，避免控件不可见却仍能命中鼠标。
   UsesPerPixelTransparency=true,TreatAsInputRoot=true,AcquireHwndFocusInMenuMode=false
  };
  source=new HwndSource(param);source.SizeToContent=SizeToContent.Manual;
  source.AddHook(Hook);
  System.Windows.Documents.TextElement.SetFontFamily(Root,Program.Font);
  Root.UseLayoutRounding=true;Root.SnapsToDevicePixels=true;
  source.RootVisual=Root;
  if(!Attached){
   source.Dispose();
   throw new InvalidOperationException("状态栏或面板的宿主关系验证失败");
  }
  buffer=Marshal.AllocHGlobal(128);
 }
 nint Hook(nint h,int msg,nint w,nint l,ref bool handled){
  if(msg==0xff && Press!=null){
   uint size=128,header=(uint)(8+2*IntPtr.Size);
   uint len=GetRawInputData(l,0x10000003,buffer,ref size,header);
   if(len<=128 && len>=header+6 && Marshal.ReadInt32(buffer)==0 && (Marshal.ReadInt16(buffer,(int)header+4)&0x15)!=0){
    Press(MessagePoint());
   }
  }
  if(msg==0x21){handled=true;return 3;}return 0;
 }
 public void Move(int left,int top,int width,int height,int radius){
  if(width<=0 || height<=0 || source.IsDisposed)return;
  // 布局和拖动始终使用客户区像素。只在提交给浮层窗口时转换到虚拟桌面坐标。
  NativePoint pos=new(){X=left,Y=top};
  if(overlay && !ClientToScreen(host,ref pos)){Hide();return;}
  if(Visible && Left==left && Top==top && Width==width && Height==height &&
     pos.X==lastPosition.X && pos.Y==lastPosition.Y)return;
  bool resize=Width!=width || Height!=height;
  const int noActivate=0x10,show=0x40,noOwnerZOrder=0x200,noZOrder=4;
  if(!Host.SetWindowPos(Handle,0,pos.X,pos.Y,width,height,
     noActivate|show|noOwnerZOrder|(overlay && Visible?noZOrder:0))){Hide();return;}
  lastPosition=pos;
  Left=left;Top=top;Width=width;Height=height;
  if(resize){
   nint region=CreateRoundRectRgn(0,0,width+1,height+1,radius*2,radius*2);
   if(region!=0 && SetWindowRgn(Handle,region,true)==0)DeleteObject(region);
  }
  Visible=true;
 }
 public void Hide(){if(Visible && !source.IsDisposed)ShowWindow(Handle,0);Visible=false;}
 public void Dispose(){
  if(!source.IsDisposed)source.Dispose();
  if(buffer!=0){Marshal.FreeHGlobal(buffer);buffer=0;}
 }
}

// 一次按压只保留临时位置。按下与移动使用屏幕像素，确认松手后才换算成偏好中的 DIP。
internal sealed class StripGesture(Slot start,int left,int width,Child.NativePoint down,int timestamp) {
 const int HoldMs=200;
 readonly double threshold=8*start.Scale;
 readonly int origin=start.Right-left-width;
 bool cancelled;
 internal int? Preview {get;private set;}
 internal bool Matches(Slot slot,int currentWidth)=>slot.Scale==start.Scale && currentWidth==width &&
  Math.Abs(slot.Left-start.Left)<=1 && Math.Abs(slot.Right-start.Right)<=1 && Math.Abs(slot.Center-start.Center)<=1 &&
  Math.Abs(slot.HostWidth-start.HostWidth)<=1 && Math.Abs(slot.HostHeight-start.HostHeight)<=1;

 bool Still(Child.NativePoint p)=>Math.Abs(p.X-down.X)<threshold && Math.Abs(p.Y-down.Y)<threshold;
 bool Horizontal(Child.NativePoint p)=>Math.Abs(p.Y-down.Y)<=16*start.Scale && Math.Abs(p.X-down.X)>=threshold &&
  Math.Abs(p.X-down.X)>=1.5*Math.Abs(p.Y-down.Y);
 // 以实际显示位置为起点。窄窗口可能已把原偏移限制在左边界。
 int Shift(Child.NativePoint p)=>Math.Clamp(origin+down.X-p.X,0,start.Right-start.Left-width);
 internal void Move(Child.NativePoint p,int time){
  if(cancelled)return;
  if(Preview==null){
   if(Still(p))return;
   // 快速划过或先向上下移出的手势不能在停顿后变成拖动，也不能误开面板。
   if(unchecked(time-timestamp)<HoldMs || !Horizontal(p)){cancelled=true;return;}
  }
  Preview=Shift(p);
 }
 internal bool Click(Child.NativePoint p)=>!cancelled && Preview==null && Still(p);
 internal int? Drop(Child.NativePoint p){
  if(Preview==null || !Horizontal(p))return null;
  int shift=Shift(p);
  return shift==origin?null:(int)Math.Round(shift/start.Scale);
 }
}

partial class Embedded(MonitorSignals signals, bool fixture = false, Action? waitForHost = null)
{
 // 应用启动事件早于窗口创建。第一次最多等一分钟，窗口重建只留两秒。
 public static void Follow(MonitorSignals signals,Func<nint>? fixture=null){
  var retry=new DispatcherTimer{Interval=TimeSpan.FromMilliseconds(400)};
  long deadline=Environment.TickCount64+60000;
  void Wait()=>retry.Start();
  void WindowLost(){
   deadline=Environment.TickCount64+2000;
   Wait();
  }
  void Attach(){
   if(signals.Setup.WaitOne(0)){retry.Stop();signals.ShowSetup();return;}
   if(signals.Stop.WaitOne(0) || Environment.TickCount64>=deadline){
    retry.Stop();Application.Current.Shutdown();return;
   }
   var found=fixture==null?Host.Find():(pid:Environment.ProcessId,handle:fixture());
   if(found.handle==0 || !Child.IsWindow(found.handle)){Wait();return;}
   retry.Stop();
   var next=new Embedded(signals, fixture != null, WindowLost);
   try{next.Start(found);}
   catch(Exception e){
    next.Detach();
    System.Diagnostics.Debug.WriteLine(e);
    Wait();
   }
  }
  retry.Tick+=(_,_)=>Attach();
  Attach();
 }

    readonly Engine engine = new();
    readonly Live live = new();
    readonly Composer composer = new();
    readonly WeekMeter meter = new();
    readonly Preferences prefs = fixture ? new() : Preferences.Load();
    readonly CancellationTokenSource cancel = new();
    readonly DispatcherTimer timer = new() { Interval = TimeSpan.FromMilliseconds(65) };

    Child strip = null!, card = null!;
    int pid, tick, available = -1;
    nint host;
    bool overlay, menu, wasForeground, listening, detached;
    StripGesture? press;
    Slot? lastAnchor;
    double lastScale;
    int section = -1;
    double cardWidth, cardHeight;
    volatile string sampling = "";
    Frame? shown;
    Readout? paintedReadout;
    WeekEstimate? paintedWeek;
    long painted;

    double Scale => Math.Max(1, Host.GetDpiForWindow(host) / 96d);
    bool Foreground()
    {
        nint active = Host.GetForegroundWindow();
        return active == host || overlay && active != 0 && (active == strip.Handle || active == card.Handle);
    }

    public void Start((int pid, nint handle) target, bool? useOverlay = null)
    {
        (pid, host) = target;
        if (host == 0 || !Child.IsWindow(host)) throw new InvalidOperationException("请先打开 Codex");
        if (fixture) engine.View = HarnessProof.Sample();
        Dark = IsDark(prefs.Theme);
        overlay = useOverlay ?? prefs.Overlay;
        strip = new Child(host, "状态", overlay);
        card = new Child(host, "详情", overlay);
        strip.Root.Cursor = Cursors.Hand;

        var popup = new ContextMenu();
        void Add(string title, Action action)
        {
            var item = new MenuItem { Header = title };
            item.Click += (_, _) => action();
            popup.Items.Add(item);
        }
        if (!fixture) LaunchTask.AddMenu(popup);
        Add("设置", ShowSettings);
        Add("退出 " + Program.Name, Quit);
        popup.Opened += (_, _) => { menu = true; CancelPress(); Close(); };
        popup.Closed += (_, _) => menu = false;
        strip.Root.ContextMenu = popup;

  strip.Root.MouseLeftButtonDown+=(_,e)=>{
   if(menu || !strip.Visible || lastAnchor is not {} anchor)return;
   var cursor=Child.MessagePoint();
   if(!strip.Root.CaptureMouse())return;
   press=new(anchor,strip.Left,strip.Width,cursor,e.Timestamp);
   e.Handled=true;
  };
  strip.Root.MouseMove+=(_,e)=>{
   if(press is not {} gesture)return;
   if(!strip.Root.IsMouseCaptured){CancelPress();return;}
   // 同一条抬键消息可能先送达最后一次移动，留给 MouseLeftButtonUp 判断单击。
   if(e.LeftButton!=MouseButtonState.Pressed)return;
   bool starting=gesture.Preview==null;
   gesture.Move(Child.MessagePoint(),e.Timestamp);
   if(gesture.Preview==null)return;
   if(starting)Close();
   Position();
  };
  strip.Root.MouseLeftButtonUp+=(_,e)=>{
   if(press is not {} gesture)return;
   e.Handled=true;
   var p=Child.MessagePoint();
   // 松手前再确认几何和捕获，在最后一次移动之后切屏或失焦也要撤销。
   Position();
   if(press!=gesture || !strip.Root.IsMouseCaptured || !strip.Visible || !Foreground()){CancelPress();return;}
   Host.Rect rect=default;
   bool click=gesture.Click(p) && Host.GetWindowRect(strip.Handle,out rect) &&
    p.X>=rect.Left && p.X<rect.Right && p.Y>=rect.Top && p.Y<rect.Bottom;
   CancelPress();
   if(click){
    ActivateStrip((p.X-rect.Left)/Scale);
    return;
   }
   if(gesture.Drop(p) is int offset){
    prefs.ComposerOffset=offset+1;
    SavePreferences();
   }
   Position();
  };
  strip.Root.LostMouseCapture+=(_,_)=>press=null;

        if (!fixture)
        {
            _ = Task.Run(() => composer.Watch(host, cancel.Token));
            _ = Task.Run(() => meter.Watch(cancel.Token));
            _ = Task.Run(() => engine.Watch(pid, cancel.Token));
            _ = Task.Run(() => live.Watch(() => (host, sampling), cancel.Token));
            if (!prefs.Saved || prefs.Overlay != overlay)
            {
                prefs.Overlay = overlay;
                SavePreferences();
            }
        }
        timer.Tick += (_, _) => Tick();
        timer.Start();
        Layout(true);
    }

    void SavePreferences() => _ = prefs.SaveAsync();

    void ShowSettings()
    {
        Detach();
        signals.ShowSetup((pid,host),waitForHost);
    }

    void CancelPress()
    {
        if (press == null) return;
        press = null;
        if (strip.Root.IsMouseCaptured) strip.Root.ReleaseMouseCapture();
    }

    void Outside(Child.NativePoint point)
    {
        if (section < 0 || menu || press != null) return;
        nint hit = Child.WindowFromPoint(point);
        if (hit != strip.Handle && hit != card.Handle) Close();
    }

    void ActivateStrip(double x)
    {
        if (strip.Root.Child is not HarnessBar rail) return;
        int hit = rail.Hit(x);
        if (hit < 0) return;
        if (hit == section) { Close(); return; }
        section = hit;
        card.Press = Outside;
        if (!listening) listening = card.Listen(true, !fixture);
        Layout(true);
    }

    void Close()
    {
        section = -1;
        if (listening) { card.Listen(false); listening = false; }
        card.Press = null;
        card.Hide();
        card.Root.Child = null;
        if (strip.Root.Child is HarnessBar {Selected:>=0} rail) rail.Select(-1);
    }

    void Conceal()
    {
        sampling = "";
        CancelPress();
        if (section >= 0 || card.Visible) Close();
        strip.Hide();
    }

    internal void Detach()
    {
        if (detached) return;
        detached = true;
        timer.Stop();
        cancel.Cancel();
        CancelPress();
        if (card != null && strip != null) Close();
        card?.Dispose();
        strip?.Dispose();
        prefs.Flush();
    }

    void Quit() { Detach(); Application.Current.Shutdown(); }

    void Reconnect()
    {
        Detach();
        if (waitForHost != null) { waitForHost(); return; }

        var retry = new DispatcherTimer { Interval = TimeSpan.FromMilliseconds(350) };
        int attempts = 0;
        retry.Tick += (_, _) =>
        {
            if (signals.Setup.WaitOne(0)) { retry.Stop(); signals.ShowSetup(); return; }
            if (signals.Stop.WaitOne(0) || ++attempts > 20)
            {
                retry.Stop();
                Application.Current.Shutdown();
                return;
            }
            var next = Host.Find();
            if (next.pid != pid || next.handle == 0 || !Child.IsWindow(next.handle)) return;
            if (signals.Attach(next, null)) retry.Stop();
        };
        retry.Start();
    }

 // 短暂的 UIA 空读不应打断翻页。以最后一次实测为准，重试不能续期。
 internal static Slot? StableAnchor(Slot? current,Slot? previous,int width,int height,double scale,long now){
  if(current!=null)return current.Fits(width,height,scale,now)?current:null;
  return previous!=null && now-previous.At<=1500 && previous.Fits(width,height,scale,now)?previous:null;
 }

    void Position()
    {
        if (!Child.GetClientRect(host, out var rect) || rect.Right < 190 || rect.Bottom < 60 ||
            !fixture && (Host.IsIconic(host) || !Foreground()))
        {
            Conceal();
            return;
        }
        double scale = Scale;
        if (scale != lastScale)
        {
            available = -1;
            lastAnchor = null;
            lastScale = scale;
            if (!fixture) composer.Refresh();
        }
        int Px(double dip) => (int)Math.Round(dip * scale);
        long now = Environment.TickCount64;
        Slot? current = fixture
            ? new(Px(85), rect.Right-Px(190), rect.Bottom-Px(37), rect.Right, rect.Bottom, now, scale)
            : composer.Current;
        var anchor = StableAnchor(current, strip.Visible ? lastAnchor : null, rect.Right, rect.Bottom, scale, now);
        if (anchor == null || anchor.Right - anchor.Left < Px(56))
        {
            Conceal();
            return;
        }
        lastAnchor = anchor;
        int space = anchor.Right - anchor.Left;
        if (available != space || strip.Root.Child == null)
        {
            available = space;
            RefreshBar(shown?.Current);
        }
        if (strip.Root.Child is not HarnessBar rail) return;
        rail.Measure(new Size(double.PositiveInfinity, double.PositiveInfinity));
        int width = Math.Min(space, Px(rail.DesiredSize.Width+1)), height = Px(25);
        if (press != null && !press.Matches(anchor,width)) CancelPress();
        int resting = prefs.ComposerOffset == 0 ? (space-width)/2 : Px(prefs.ComposerOffset-1);
        int shift = Math.Clamp(press?.Preview ?? resting, 0, space-width);
        int x = anchor.Right-width-shift, y = anchor.Center-(height+1)/2;
        strip.Move(x,y,width,height,0);
        if (section < 0) return;

        double fit = Math.Min(scale, Math.Min((rect.Right-Px(14))/cardWidth, (y-Px(14))/cardHeight));
        int w = (int)Math.Floor(cardWidth * fit), h = (int)Math.Floor(cardHeight * fit);
        if (w < Px(190) || h < Px(75)) { Close(); return; }
        int cx = Math.Clamp(x+Px(rail.Middle(section))-w/2, Px(7), Math.Max(Px(7),rect.Right-w-Px(7)));
        card.Move(cx, y-h-Px(5), w, h, 0);
    }

    WeekEstimate? CurrentWeek(Snapshot? snapshot) => snapshot == null || fixture ? null
        : meter.Current.For(snapshot.Info.Id, DateTimeOffset.UtcNow.ToUnixTimeSeconds());

    void RefreshBar(Snapshot? snapshot)
    {
        var rail = strip.Root.Child is HarnessBar old && old.DarkTheme == Dark ? old : new HarnessBar();
        rail.Refresh(snapshot, paintedReadout, available < 0 ? 600 : available / Scale - 3, paintedWeek);
        rail.Select(section);
        if (rail != strip.Root.Child) strip.Root.Child = rail;
    }

    void Layout(bool force)
    {
        if (press != null || menu) return;
        var frame = engine.View;
        var snapshot = frame.Current;
        var now = Environment.TickCount64;
        var reading = live.Current;
        if (!prefs.LiveText || reading == null || !reading.Fresh || reading.Thread != frame.Active ||
            (snapshot?.Messages.LastOrDefault()?.End ?? 0) >= DateTimeOffset.UtcNow.ToUnixTimeMilliseconds() - (now-reading.Tick) - 150)
            reading = null;
        var week = CurrentWeek(snapshot);
        bool themeChanged = strip.Root.Child is HarnessBar rail && rail.DarkTheme != Dark;
        if (!force && !themeChanged && shown == frame && paintedReadout == reading && paintedWeek == week &&
            now-painted < (snapshot?.Busy == true ? 2500 : 15000)) return;
        if (section >= 0 && shown?.Active != frame.Active) Close();

        shown = frame;
        paintedReadout = reading;
        paintedWeek = week;
        painted = now;
        strip.Root.Background = B(Dark ? "#01000000" : "#01FFFFFF");
        RefreshBar(snapshot);

        if (section >= 0)
        {
            var detail = HarnessBar.Detail(section,snapshot,reading,week);
            detail.Measure(new Size(double.PositiveInfinity,double.PositiveInfinity));
            cardWidth = detail.DesiredSize.Width;
            cardHeight = Math.Ceiling(detail.DesiredSize.Height);
            card.Root.Child = new Viewbox { Child = detail, StretchDirection = StretchDirection.DownOnly };
        }
        Position();
    }

    void Tick()
    {
        tick++;
        if (signals.Stop.WaitOne(0)) { Quit(); return; }
        if (signals.Setup.WaitOne(0)) { ShowSettings(); return; }
        if (!Child.IsWindow(host) || !Child.IsWindow(strip.Handle) || !Child.IsWindow(card.Handle))
        {
            if (!fixture || waitForHost != null) Reconnect();
            else Quit();
            return;
        }
        signals.Open.WaitOne(0);
        if (menu) return;
        bool foreground = Foreground();
        if (!fixture && (!foreground || Host.IsIconic(host)))
        {
            if (wasForeground || strip.Visible) Conceal();
            wasForeground = false;
            return;
        }
        if (!fixture && !wasForeground)
        {
            composer.Refresh();
            strip.Raise();
            card.Raise();
        }
        if (!fixture && (!wasForeground || tick % 16 == 0)) Dark = IsDark(prefs.Theme);
        wasForeground = true;
        if (!fixture && press != null && Mouse.LeftButton != MouseButtonState.Pressed) CancelPress();
        if (!fixture && tick % 8 == 0 && strip.Visible && Host.GetWindowRect(strip.Handle, out var box))
        {
            var hit = Child.WindowFromPoint(new() { X=(box.Left+box.Right)/2, Y=(box.Top+box.Bottom)/2 });
            if (hit != strip.Handle && hit != card.Handle && Host.GetAncestor(hit,2) == host)
            {
                strip.Raise();
                card.Raise();
            }
        }
        sampling = prefs.LiveText && engine.View.Current?.Busy == true ? engine.View.Active : "";
        if (!fixture && section >= 0 && !listening && Mouse.LeftButton == MouseButtonState.Pressed &&
            Child.GetCursorPos(out var pointer)) Outside(pointer);
        Layout(false);
        Position();
        if (!fixture && probeFile != null) CheckMount();
    }

    // Optional one-shot mount check for the packaged build. Never store titles, IDs or text.
    string? probeFile=Environment.GetEnvironmentVariable("Y001_PULSE_CHECK");
    void CheckMount(){
        if(string.IsNullOrWhiteSpace(probeFile) || !strip.Visible || engine.View.Current==null ||
            strip.Root.Child is not HarnessBar rail || rail.ActualWidth<10 || lastAnchor==null || meter.Current.Status=="正在读取本机样本" || paintedWeek!=CurrentWeek(engine.View.Current))return;
        var path=probeFile;probeFile=null;
        try{
            var report=new{
                weeklyReady=CurrentWeek(engine.View.Current)?.Percent!=null,
                attached=strip.Attached,visible=Host.IsWindowVisible(strip.Handle),focused=Foreground(),
                current=engine.View.Current!=null,rail.Density,strip.Width,strip.Height,Scale,
                fits=strip.Left>=lastAnchor.Left && strip.Left+strip.Width<=lastAnchor.Right,
                targets=Enumerable.Range(0,3).All(i=>rail.Hit(rail.Middle(i))==i)
            };
            using var file=File.Open(path,FileMode.CreateNew,FileAccess.Write);
            JsonSerializer.Serialize(file,report);
        }catch(Exception ex) when(ex is IOException or UnauthorizedAccessException or ArgumentException){}
    }
}
