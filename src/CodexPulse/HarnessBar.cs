using static CodexPulse.UI;
using System.Windows.Automation;
using Ellipse=System.Windows.Shapes.Ellipse;
namespace CodexPulse;

// Independent hit regions. Never discard a detail entry just because the editor is narrow.
sealed class HarnessBar : StackPanel
{
    internal static readonly string[] Titles = ["会话统计","Token 用量","上下文已用"];
    static string Quiet => Dark ? "#C0C1C5" : "#6C6E72";
    static string Hair => Dark ? "#46464B" : "#EAECF0";
    readonly Border[] cells = new Border[3];
    readonly TextBlock[] labels = new TextBlock[3];
    readonly StackPanel[] rows = new StackPanel[3];
    internal int Selected = -1;
    internal readonly bool DarkTheme=Dark;
    internal int Density {get;private set;}
    public HarnessBar(){
        Height=25; Orientation=Orientation.Horizontal; VerticalAlignment=VerticalAlignment.Center;
        for(int i=0;i<3;i++){
            int id=i;
            labels[i]=T("",12,Quiet);
            labels[i].TextTrimming=TextTrimming.None;
            rows[i]=Row(Symbol(i,-1),Gap(5),labels[i]);
            var cell=cells[i]=Box(rows[i],"#00000000",0,6);
            cell.Height=23;cell.VerticalAlignment=VerticalAlignment.Center;
            cell.MouseEnter+=(_,_)=>Paint(id,true);
            cell.MouseLeave+=(_,_)=>Paint(id,false);
            Children.Add(cell);
        }
    }
    void Paint(int i,bool hover){
        bool on=Selected==i||hover;
        string fill = Dark ? "#22FFFFFF" : Selected == i ? "#EEF0F2" : "#F4F5F6";
        cells[i].Background = on ? B(fill) : Brushes.Transparent;
        labels[i].Foreground = B(on ? Dark ? Ink : "#46494E" : Quiet);
    }
    internal void Select(int index){
        Selected=index;
        for(int i=0;i<3;i++)Paint(i,cells[i].IsMouseOver);
    }
    internal double Middle(int i)=>cells[i].TranslatePoint(new Point(cells[i].ActualWidth/2,0),this).X;
    internal int Hit(double x){
        for(int i=0;i<3;i++){
            double l=cells[i].TranslatePoint(new Point(),this).X;
            if(x>=l && x<l+cells[i].ActualWidth)return i;
        }
        return -1;
    }
    static FrameworkElement Symbol(int id,double percent){
        var g=new Grid{Width=14,Height=14,VerticalAlignment=VerticalAlignment.Center};
        if(id<2){
            var icon=Icon(id==0?"M2 13 A7 7 0 1 1 14 13 M8 9 L12 5 M7.4 9 A0.6 0.6 0 1 0 8.6 9 A0.6 0.6 0 1 0 7.4 9":
                "M2 4 A6 2.4 0 0 0 14 4 A6 2.4 0 0 0 2 4 V12 A6 2.4 0 0 0 14 12 V4 M2 8 A6 2.4 0 0 0 14 8",Quiet);
            icon.Width=13;icon.Height=id==0?11:13;icon.StrokeThickness=1.15;icon.Stretch=Stretch.Fill;
            g.Children.Add(icon);
        }else{
            g.Children.Add(new Ellipse{Width=11,Height=11,Stroke=B(Dark?"#626369":"#D9DCE0"),StrokeThickness=2});
            if(percent>0){
                double a=Math.Min(99.99,percent)*Math.PI/50;
                var figure=new PathFigure{StartPoint=new Point(7,2.5)};
                figure.Segments.Add(new ArcSegment(new Point(7+4.5*Math.Sin(a),7-4.5*Math.Cos(a)),new Size(4.5,4.5),0,a>Math.PI,SweepDirection.Clockwise,true));
                g.Children.Add(new System.Windows.Shapes.Path{Data=new PathGeometry([figure]),Stroke=B(percent>=90?Red:percent>=75?Amber:Quiet),StrokeThickness=2});
            }
        }
        return g;
    }
    static string Whole(double? v)=>v>=0?$"{v:0}%":"—";
    static string Compact(double n)=>n>=1e9?$"{n/1e9:0.#}B":n>=1e6?$"{n/1e6:0.#}M":n>=1000?$"{n/1000:0.#}K":$"{n:0}";
    static string Turns(Snapshot s)=>$"{s.Turns.Length+(s.Busy?1:0)} 轮 {s.Calls.Length} 步";
    static string Speed(Snapshot s,Readout? live){
        if(live?.Rate is double rate && rate>0)return $"≈{rate:0} tok/s";
        if(s.Messages.LastOrDefault() is {Duration:>0} msg)return $"{msg.Speed:0} tok/s";
        return s.Pace>0?$"≈{s.Pace:0.#} tok/s":"— tok/s";
    }
    static string Total(Snapshot? s)=>s==null||s.Calls.Length==0?"—":
        s.Total.MissingTotals>0?Recorded(s.Total.Total,s.Total.MissingTotals):Compact(s.Total.Total);
    internal void Refresh(Snapshot? s,Readout? live,double width,WeekEstimate? estimate=null){
        string session=s==null?"会话":Turns(s),speed=s==null?"— tok/s":Speed(s,live);
        string tok=Total(s),hit=Whole(s is {Calls.Length:>0}?s.Total.Hit:null),pct=Whole(s?.Context);
        string share="周耗"+(estimate?.Display??"—");
        string steps=s==null?"会话":$"{s.Calls.Length} 步";
        string[][] variants=[
            [$"{session} · {speed}",$"{tok} tok · 缓存命中 {hit} · {share}",pct],
            [$"{session} · {speed}",$"{tok} · 缓存 {hit} · {share}",pct],
            [$"{session} · {speed}",$"{tok} tok · {share}",pct],
            [session,$"{tok} tok · {share}",pct],
            [steps,$"{tok} · {share}",pct],
            [steps,share,pct],["",share,pct],["",tok,pct],["","",pct],["","",""]
        ];
        rows[2].Children.RemoveAt(0);
        rows[2].Children.Insert(0,Symbol(2,s?.Context??-1));
        for(int j=0;j<variants.Length;j++){
            double need=0;
            for(int i=0;i<3;i++){
                var val=variants[j][i];
                labels[i].Text=val;labels[i].Foreground=B(Quiet);
                rows[i].Children[1].Visibility=val==""?Visibility.Collapsed:Visibility.Visible;
                double pad=j==0?8:j<3?4:j<6?3:1;
                cells[i].Padding=new(pad,0,pad,0);
                rows[i].InvalidateMeasure();cells[i].InvalidateMeasure();
                cells[i].Measure(new Size(double.PositiveInfinity,25));
                need+=Math.Ceiling(cells[i].DesiredSize.Width)+1;
                AutomationProperties.SetName(cells[i],Titles[i]+" "+variants[0][i]);
            }
            Density=j;
            if(need<=width)break;
        }
        InvalidateMeasure();
        Select(Selected);
    }

    static string Elapsed(long ms)=>ms<0?"—":ms<60000?$"{ms/1000d:0.#} 秒":$"{ms/60000} 分 {ms/1000%60} 秒";
    static string Count(long? n)=>n.HasValue?$"{n:N0} tok":"—";
    internal static Border Detail(int id,Snapshot? s,Readout? live,WeekEstimate? estimate=null){
        var body=Stack();
        var heading=T("",12,Ink,true);
        var title=T(Titles[id],12,Ink,true);
        var line=Pair(Row(Symbol(id,s?.Context??-1),Gap(6),title),heading);
        line.Height=21;body.Children.Add(line);
        void RuleLine()=>body.Children.Add(new Border{Height=1,Background=B(Hair),Margin=new(0,7,0,6)});
        void Field(string name,string value,string? dot=null){
            var nameText=T(name,12,Quiet);
            var label=dot==null?(UIElement)nameText:Row(new Border{Width=8,Height=8,CornerRadius=new(2),Background=B(dot)},Gap(6),nameText);
            var text=T(value,12,Dark?Ink:Quiet,tip:value);
            text.MaxWidth=150;
            var item=Pair(label,text);item.Height=24;body.Children.Add(item);
        }
        if(s==null){
            RuleLine();Field("等待当前会话记录","—");
        }else if(id==0){
            heading.Text=Turns(s);RuleLine();
            Field("模型",Model(s));
            var complete=s.Turns.Where(t=>t.Duration>=0).ToArray();
            long wall=complete.Sum(t=>t.Duration),tools=complete.Sum(t=>t.Tools);
            var first=complete.Where(t=>t.Ttft>=0).Select(t=>(double)t.Ttft).ToArray();
            if(s.Busy && s.Started is DateTime start){
                wall+=(long)Math.Max(0,(DateTime.Now-start).TotalMilliseconds);
                tools+=s.Tools;
            }
            bool timed=complete.Length>0||s.Busy;
            Field("模型及等待用时",timed?"≈ "+Elapsed(Math.Max(0,wall-tools)):"—");
            Field("工具调用用时",timed?Elapsed(tools):"—");
            Field("平均首 Token 延迟",first.Length==0?"—":Elapsed((long)first.Average()));
            Field(live!=null?"实时输出速度":s.Messages.Length>0?"最近回复速度":"轮均速度（含等待）",Speed(s,live));
        }else if(id==1){
            var u=s.Total;bool has=s.Calls.Length>0;
            heading.Text=has?u.MissingTotals>0?Recorded(u.Total,u.MissingTotals)+" tok":Count(u.Total):"—";
            RuleLine();
            Field("缓存命中",has?Whole(u.Hit):"—");
            Field("未缓存输入",Count(has&&u.CacheKnown?u.Input-u.Cached:null));
            Field("缓存读取",Count(has&&u.CacheKnown?u.Cached:null));
            Field("输出",Count(has?u.KnownOutput:null));
            RuleLine();
            var w=estimate??WeekEstimate.Pending;
            Field("本聊周耗（估算）",w.Display);
            Field(w.State,$"{w.Marks} 个校准点");
            if(w.Reset>0)Field($"本周记录 {w.Steps} 步",$"{DateTimeOffset.FromUnixTimeSeconds(w.Reset).LocalDateTime:MM/dd HH:mm} 重置");
            body.Children.Add(Gap(4));
            body.Children.Add(T("按本机用量推算，跨设备或共享使用会有误差",11,Quiet));
        }else{
            long? used=s.Latest?.U.KnownTotal;
            heading.Text=s.Window>0&&used.HasValue?$"{Compact(used.Value)} / {Compact(s.Window)}":"—";
            title.Text+="  "+Whole(s.Context);
            if(used is long n && s.Window>0){
                var track=new Grid{Height=4,Margin=new(0,10,0,9),Background=B(Hair)};
                body.Children.Add(track);
                var parts=s.Breakdown?.Parts(n,s.Window)??ContextSegments(s.Latest!.U,s.Window);
                // Group related entries so the compact popover remains readable.
                if(s.Breakdown!=null){
                    parts=parts.GroupBy(p=>p.name switch{
                        "系统提示词（可见）" or "环境与规则"=>("系统提示与规则","#A3A6AE"),
                        "工具定义"=>("工具定义","#A68AEC"),
                        "模型回复" or "用户消息" or "压缩摘要"=>("对话与摘要","#569CEA"),
                        "工具结果" or "工具调用"=>("工具调用与结果","#25AF9F"),
                        _=>(p.name,p.tint)
                    }).Select(g=>(name:g.Key.Item1,count:g.Sum(p=>p.count),tint:g.Key.Item2));
                }
                foreach(var (name,count,tint) in parts.Where(x=>x.count>0)){
                    var band=new Border{Background=B(tint),CornerRadius=new(1)};
                    Grid.SetColumn(band,track.ColumnDefinitions.Count);
                    track.ColumnDefinitions.Add(new ColumnDefinition{Width=new GridLength(count,GridUnitType.Star)});
                    track.Children.Add(band);
                    if(name!="剩余可用")Field(name,(s.Breakdown==null?"":"≈ ")+Compact(count),tint);
                }
                RuleLine();
                Field("剩余可用",Compact(Math.Max(0,s.Window-n)));
                if(s.Compacts.Length>0)Field("上下文压缩",$"{s.Compacts.Length} 次");
            }else{RuleLine();Field("等待上下文记录","—");}
        }
        var card=Box(body,Dark?"#29292E":"#F9FAFB",0,12);
        card.BorderBrush=B(Dark?"#3B3B41":"#EAECF0");card.BorderThickness=new(1);
        card.Width=id==2?270:300;card.Padding=new(15,12,15,13);
        return card;
    }
    internal static (string name,long count,string tint)[] ContextSegments(Usage u,long capacity){
        long used=Math.Max(0,u.Total);
        long input=Math.Clamp(u.Input,0,used),cached=Math.Clamp(u.Cached,0,input);
        long output=Math.Clamp(u.Output,0,used-input),thought=Math.Clamp(u.Thought,0,output);
        var items=new List<(string,long,string)>();
        if(u.CacheKnown){
            items.Add(("已缓存输入",cached,"#20AA99"));
            items.Add(("未缓存输入",input-cached,"#417FDC"));
        }else if(u.HasInput)items.Add(("输入合计",input,"#417FDC"));
        if(u.Reasoning.HasValue){
            items.Add(("非推理输出",output-thought,"#F08B42"));
            items.Add(("推理输出",thought,"#A561DC"));
        }else if(u.HasOutput)items.Add(("输出合计",output,"#F08B42"));
        items.Add(("未分类",used-input-output,"#E65682"));
        items.Add(("剩余可用",Math.Max(0,capacity-used),Dark?"#515459":"#D2D4D8"));
        return [..items];
    }
}
