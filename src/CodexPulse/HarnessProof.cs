using System.Windows.Media.Imaging;
using static CodexPulse.UI;
namespace CodexPulse;

static class HarnessProof
{
    internal static Frame Sample(string id = "sample")
    {
        var now = DateTime.Now;
        var usage = new Usage(37000, 32000, 4600, 1200, 41600);
        var call = new Call(now, "gpt-6.3-astra", "round", "reply", usage) { Effort = "high" };
        var snapshot = new Snapshot(new(id, "", "", "", "", ""), [call],
            [new("round", now, 18000, 1800, 4000, 4600, 1)], [], usage, 96000,
            null, 0, now, 0, [new(1000, 5200, 296)])
        {
            Breakdown = new("reply", [3800, 3200, 4800, 1600, 4500, 12500, 3700, 0])
        };
        return new(id, snapshot, 1, "");
    }

    internal static int Run(string folder){
        Directory.CreateDirectory(folder);
        var sample=Sample().Current!;
        var week=new WeekEstimate(0.87,"本机自动校准",53,12,1800000000);
        var waiting=new HarnessBar();
        waiting.Refresh(null,null,395);
        foreach(var state in new[]{WeekEstimate.Pending,week with{Percent=99.99},week with{Percent=.002}}){
            waiting.Refresh(sample,null,395,state);
            waiting.Measure(new Size(double.PositiveInfinity,25));
            if(waiting.DesiredSize.Width>395)throw new InvalidOperationException("Refresh overflow");
            _=HarnessBar.Detail(1,sample,null,state);
        }
        foreach(bool dark in new[]{true,false}){
            Dark=dark;
            foreach(double scale in new[]{1,1.25,1.5}){
                var panel=Stack();
                var welcome=new Welcome(new(),()=>{},_=>{},dark);
                welcome.SetState(2);
                var centered=new Viewbox{Child=welcome,Stretch=Stretch.None};
                panel.Children.Add(centered);
                panel.Children.Add(Gap(14));
                foreach(int width in new[]{580,395,320,222,150,72}){
                    var bar=new HarnessBar{HorizontalAlignment=HorizontalAlignment.Center};
                    bar.Refresh(sample,null,width,week);
                    var holder=Box(bar,dark?"#363636":"#F4F4F5",0,10);
                    holder.Width=width+8;holder.Height=34;
                    panel.Children.Add(holder);panel.Children.Add(Gap(5));
                    holder.Measure(new Size(width+8,34));holder.Arrange(new Rect(0,0,width+8,34));
                    if(bar.DesiredSize.Width>width+1)throw new InvalidOperationException("Overflow "+width+" "+bar.DesiredSize.Width+" "+bar.Density);
                    for(int i=0;i<3;i++)if(bar.Hit(bar.Middle(i))!=i)throw new InvalidOperationException("Hit test");
                }
                var cards=Row();
                for(int i=0;i<3;i++){
                    var detail=HarnessBar.Detail(i,sample,null,week);
                    detail.VerticalAlignment=VerticalAlignment.Top;cards.Children.Add(detail);
                    if(i!=2)cards.Children.Add(Gap(12));
                }
                panel.Children.Add(Gap(9));panel.Children.Add(cards);
                var paper=Box(panel,Bg,20,0);
                System.Windows.Documents.TextElement.SetFontFamily(paper,Program.Font);
                VisualTreeHelper.SetRootDpi(paper,new DpiScale(scale,scale));
                paper.Measure(new Size(double.PositiveInfinity,double.PositiveInfinity));
                paper.Arrange(new Rect(paper.DesiredSize));paper.UpdateLayout();
                var bmp=new RenderTargetBitmap((int)Math.Ceiling(paper.ActualWidth*scale),(int)Math.Ceiling(paper.ActualHeight*scale),96*scale,96*scale,PixelFormats.Pbgra32);
                bmp.Render(paper);
                var png=new PngBitmapEncoder();png.Frames.Add(BitmapFrame.Create(bmp));
                using var file=File.Create(Path.Combine(folder,(dark?"dark":"light")+$"-{scale*100:0}.png"));png.Save(file);
            }
        }
        return 0;
    }
    internal static int Probe(string dest){
        var host=Host.Find();
        var engine=new Engine();
        engine.Step(host.pid);
        var f=engine.View;var s=f.Current;
        var meter=new WeekMeter();
        meter.Refresh(default);
        var calibrated=s==null?null:meter.Current.For(s.Info.Id,DateTimeOffset.UtcNow.ToUnixTimeSeconds());
        File.WriteAllText(dest,JsonSerializer.Serialize(new{
            calibrated,weekCheck=meter.Validation(),
            found=host.handle!=0,f.Indexed,f.Issue,matched=s!=null,
            steps=s?.Calls.Length,turns=s?.Turns.Length,hasSpeed=s?.Messages.Length,
            total=s?.Total.Total,used=s?.Latest?.U.Total,s?.Window,s?.Context,
            classified=s?.Breakdown!=null,s?.Skipped
        }));
        return s==null?2:0;
    }
}

partial class Embedded
{
    // Detached test host. No system input, live sessions or user preferences.
    internal static int FollowProof(){
        var app=new Application{ShutdownMode=ShutdownMode.OnExplicitShutdown};
        using var a=new EventWaitHandle(false,EventResetMode.AutoReset);
        using var b=new EventWaitHandle(false,EventResetMode.AutoReset);
        using var c=new EventWaitHandle(false,EventResetMode.AutoReset);
        var parent=new Window{Left=-12500,Top=-12500,Width=704,Height=610,
            WindowStyle=WindowStyle.None,ShowActivated=false,ShowInTaskbar=false};
        int calls=0;
        var elapsed=System.Diagnostics.Stopwatch.StartNew();
        nint Locate(){
            calls++;
            if(calls!=2)return 0;
            parent.Show();
            return new System.Windows.Interop.WindowInteropHelper(parent).Handle;
        }
        bool attached=false;
        long closed=0;
        var check=new System.Windows.Threading.DispatcherTimer{Interval=TimeSpan.FromMilliseconds(90)};
        check.Tick+=(_,_)=>{
            if(elapsed.ElapsedMilliseconds>9000){app.Shutdown(6);return;}
            if(!parent.IsVisible || closed!=0)return;
            // A mounted no-activate overlay is an owned popup of this test window.
            var h=new System.Windows.Interop.WindowInteropHelper(parent).Handle;
            var popup=Child.GetWindow(h,6);
            if(popup==0 || popup==h || Child.GetWindow(popup,4)!=h)return;
            attached=true;
            closed=elapsed.ElapsedMilliseconds;
            parent.Close();
        };
        check.Start();
        Follow(new(a,b,c),Locate);
        int result=app.Run();
        check.Stop();
        return result==0 && attached && calls>2 && elapsed.ElapsedMilliseconds-closed>=1900 ? 0 : 7;
    }

    internal static void MountProof(){
        var parent=new Window{Left=-12500,Top=-12500,Width=704,Height=610,
            WindowStyle=WindowStyle.None,ShowActivated=false,ShowInTaskbar=false};
        parent.Show();
        using var a=new EventWaitHandle(false,EventResetMode.AutoReset);
        using var b=new EventWaitHandle(false,EventResetMode.AutoReset);
        using var c=new EventWaitHandle(false,EventResetMode.AutoReset);
        var handle=new System.Windows.Interop.WindowInteropHelper(parent).Handle;
        var e=new Embedded(new(a,b,c),fixture:true);
        static void Require(bool ok,string reason){if(!ok)throw new InvalidOperationException(reason);}
        try{
            e.Start((Environment.ProcessId,handle), useOverlay:true);
            e.timer.Stop();
            e.Position();
            var rail=(HarnessBar)e.strip.Root.Child;
            e.strip.Root.UpdateLayout();
            Require(e.strip.Visible && e.strip.Attached,"attachment");
            for(int i=0;i<3;i++){
                e.ActivateStrip(rail.Middle(i));e.card.Root.UpdateLayout();
                Require(e.section==i && e.card.Visible,"toggle "+i);
                Require(e.card.Top+e.card.Height<e.strip.Top && e.card.Left>=0,"anchor");
            }
            e.ActivateStrip(rail.Middle(2));
            Require(!e.card.Visible && e.section==-1,"toggle off");
            e.ActivateStrip(rail.Middle(1));
            e.Outside(new Child.NativePoint{X=-15000,Y=-15000});
            Require(!e.card.Visible,"outside");
            e.ActivateStrip(rail.Middle(0));
            e.engine.View=HarnessProof.Sample("second");
            e.Layout(true);
            Require(!e.card.Visible && e.shown?.Current?.Info.Id=="second","session switch");
            e.Conceal();
            Require(!e.strip.Visible && !e.card.Visible,"conceal");
            e.Position();
            Require(e.strip.Visible,"restore");
        }finally{e.Detach();parent.Close();}
    }
}
