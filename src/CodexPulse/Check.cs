using static CodexPulse.UI;
namespace CodexPulse;

static class Check
{
    static void Require(bool ok, string name) { if (!ok) throw new InvalidOperationException("验证失败 · " + name); }
    static void EffortRegression()
    {
        var ledger=new Ledger(new("child","","","","parent",""));
        var at=new DateTimeOffset(2026,1,1,12,0,0,TimeSpan.Zero);
        const string model="gpt-6.3-astra";
        var usage=new{input_tokens=100,cached_input_tokens=60,output_tokens=20,total_tokens=120};
        void Feed(string type,object payload)=>ledger.Consume(JsonSerializer.Serialize(new{timestamp=at,type,payload}));
        void Start(string id)=>Feed("event_msg",new{type="task_started",turn_id=id});
        void Context(string id,string effort)=>Feed("turn_context",new{turn_id=id,model,effort});
        void Add(string id,string response,string name=model,string thread="child")=>
            Feed("token_usage_record",new{thread_id=thread,turn_id=id,response_id=response,model=name,usage});
        Start("a");Context("a","medium");Add("a","one");
        Start("b");
        Require(ledger.Freeze().ActiveProfile==null,"新轮等待自身档位");
        Context("b","xhigh");
        Require(UI.Model(ledger.Freeze())=="GPT-6.3 Astra (XHigh)","首次调用前显示本轮设置");
        Add("b","two");Add("a","late");Add("b","two");Add("b","parent",model,"parent");
        var s=ledger.Freeze();
        Require(s.Calls.Length==3 && s.Calls[2].Effort=="medium" && s.ActiveProfile?.Effort=="xhigh","晚到记录、去重和子会话隔离");
        Feed("event_msg",new{type="task_complete",turn_id="a",duration_ms=2000});
        Require(ledger.Freeze().Started!=null,"旧轮结束事件不关闭新轮");
        Feed("event_msg",new{type="task_complete",turn_id="b",duration_ms=1000});
        var finished=ledger.Freeze();
        Require(finished.Turns is [{Id:"b",Count:1,Output:20,Speed:20}],"旧轮补录不影响本轮速度");
        Start("c");Add("c","missing");Add("a","other","gpt-6.2-sol");Add("b","blank","");
        var calls=ledger.Freeze().Calls;
        Require(ledger.Freeze().Turns is [{Id:"b",Count:2,Output:40,Speed:40}] &&
            finished.Turns[0].Count==1,"迟到的调用只回写原轮，上一帧不变");
        Require(calls[3].Effort=="" && calls[4].Effort=="" && calls[5].Profile==new ModelProfile(model,"xhigh")
            && calls[5].Model=="","缺档不猜测，模型冲突不借档，缺模型仅补显示");
        ledger=new(new("legacy","","","","",""));
        Start("old");Context("old","persistent");
        Feed("event_msg",new{type="token_count",info=new{total_token_usage=usage,last_token_usage=usage}});
        Require(ledger.Freeze().Latest?.Profile==new ModelProfile(model,"persistent") &&
            UI.Level("persistent")=="持续" && UI.Level("xhigh")!=UI.Level("ultra"),"旧版快照和持续模式");
        var child=new Ledger(new("child","","","","parent",""));
        string Line(string type,object payload)=>JsonSerializer.Serialize(new{timestamp=at,type,payload})+"\n";
        string inherited=Line("session_meta",new{id="child",subagent_history_start_ordinal=5})+
            Line("session_meta",new{id="parent",subagent_history_start_ordinal=99})+
            Line("world_state",new{data=new string('a',70000)})+
            Line("turn_context",new{turn_id="a",model,effort="high"})+
            Line("event_msg",new{type="token_count",info=new{total_token_usage=usage,last_token_usage=usage}});
        string own=Line("event_msg",new{type="task_started",turn_id="b"})+
            Line("turn_context",new{turn_id="b",model,effort="low"})+
            Line("token_usage_record",new{turn_id="b",thread_id="child",model,usage,response_id="new"});
        using var stream=new MemoryStream();
        stream.Write(System.Text.Encoding.UTF8.GetBytes(inherited[..^4]));stream.Position=0;
        child.Read(stream);
        stream.Position=stream.Length;stream.Write(System.Text.Encoding.UTF8.GetBytes(inherited[^4..]+own));
        stream.Position=child.Offset;child.Read(stream);
        Require(child.Freeze().Calls is [{Effort:"low",Response:"new"}],"子代理继承的快照不计为新调用，跨块和追加后序号不漂移");
        // 跨越读取缓冲区的多字节字符、BOM、CRLF 和末尾半行。
        var unicode=new Ledger(new("utf8","","","","",""));
        var line=Line("token_usage_record",new{turn_id="c",model="MODEL",usage,response_id="utf8"}).Replace("MODEL","中文模型");
        string raw="\uFEFF"+line.Insert(1,new string(' ',65535-3-line.IndexOf('中'))).TrimEnd()+"\r\n";
        var bytes=System.Text.Encoding.UTF8.GetBytes(raw+"{");
        using var split=new MemoryStream(bytes);
        unicode.Read(split);
        Require(unicode.Offset==bytes.Length-1 && unicode.Freeze().Calls is [{Model:"中文模型",Response:"utf8"}],
            "UTF-8 模型名跨块读取和半行保留");
        var initial=child.Freeze();
        child.Consume(Line("response_item",new{type="message"}));
        Require(ReferenceEquals(initial,child.Freeze()),"无展示变化时保留快照");
        void Tool(int start,int end)=>child.Consume(Line("event_msg",new{type="item_completed",
            item=new{type="CommandExecution"},started_at_ms=start,completed_at_ms=end}));
        Tool(100,300);
        var busy=child.Freeze();
        Tool(250,420);
        Require(busy.Tools==200 && child.Freeze().Tools==320 && ReferenceEquals(busy.Calls,initial.Calls) &&
            ReferenceEquals(busy.Turns,initial.Turns),"工具进度只更新区间并集，不复制调用和轮次");
        child.Consume(Line("event_msg",new{type="task_started",turn_id="c"}));
        child.Consume(Line("compacted",new{}));
        var compact=child.Freeze();
        child.Consume(Line("token_usage_record",new{turn_id="c",thread_id="child",model,usage,response_id="after"}));
        Require(compact.Tools==0 && compact.Compacts[0] is {Waiting:true,After:null} && child.Freeze().Compacts[0].After==120 &&
            initial.Calls.Length==1,"新轮清零，压缩后补写不污染先前快照");
    }

    static void LedgerRegression()
    {
        var at=new DateTimeOffset(new DateTime(2026,1,6,10,0,0,DateTimeKind.Local));
        const string model="gpt-6.3-astra";
        var ledger=new Ledger(new("s","","测试","项目","",""));
        static object Tokens(int input=100)=>new{input_tokens=input,cached_input_tokens=60,
            output_tokens=20,reasoning_output_tokens=4,total_tokens=input+20};
        string Line(int sec,string type,object payload)=>JsonSerializer.Serialize(new{timestamp=at.AddSeconds(sec),type,payload});
        void Event(int sec,object payload)=>ledger.Consume(Line(sec,"event_msg",payload));
        void Start(int sec,string id)=>Event(sec,new{type="task_started",turn_id=id,model_context_window=1000});
        void End(int sec,string id)=>Event(sec,new{type="task_complete",turn_id=id,duration_ms=2000});
        void Count(int sec,int total=120,string source="s")=>Event(sec,new{type="token_count",thread_id=source,
            info=new{last_token_usage=Tokens(),total_token_usage=new{total_tokens=total}}});
        void Add(int sec,string id,string response,int input,int total)=>ledger.Consume(Line(sec,"token_usage_record",
            new{thread_id="s",turn_id=id,response_id=response,model,usage=Tokens(input),thread_token_usage=new{total_tokens=total}}));

        // 旧式计数先落盘，下一次刷新才读到同一请求的响应 ID 和计时。
        Start(0,"a");Count(1);Count(1);End(2,"a");
        var before=ledger.Freeze();
        Add(3,"a","real",100,120);Add(3,"a","real",100,120);Count(4);
        var current=ledger.Freeze();
        Require(before.Calls is [{Response:"legacy-120"}] && current.Calls is [{Response:"real"}] &&
            !ReferenceEquals(before.Calls,current.Calls) && current.Turns is [{Count:1,Output:20}] &&
            StablePrefix(before.Calls,current.Calls) && !StablePrefix(current.Calls,before.Calls) &&
            !StablePrefix(before.Calls,[current.Calls[0] with{Turn="other"}]),
            "旧版快照先到时按轮次、累计和分项核对，同一步补齐响应和计时，不重计");
        foreach(var (turn,input,total) in new[]{("b",100,120),("a",101,120),("a",100,240)}){
            ledger=new(before.Info);Start(0,"a");Count(1);Add(2,turn,"different",input,total);
            Require(ledger.Freeze().Calls.Length==2,"轮次、分项或累计不同的请求保留独立步骤");
        }
        ledger=new(before.Info);
        Start(0,"a");Count(1,source:"other");End(2,"a");
        Require(ledger.Freeze().Calls.Length==0,"其他会话的事件不能污染当前会话计数");
        ledger=new(before.Info);
        Start(0,"a");Add(1,"a","first",100,120);End(2,"a");
        Start(3,"b");Add(4,"b","current",200,340);End(5,"b");
        var original=ledger.Freeze();
        Add(6,"a","late",70,430);
        var late=ledger.Freeze();
        Require(late.Latest?.Response=="current" && late.Context==22 && late.Total.Total==430 &&
            late.Calls.Length==3 && late.Turns is [{Count:2,Output:40},{Count:1,Output:20}] &&
            original.Turns[0].Output==20 && original.Calls.Length==2 && UI.Model(late)==UI.Model(original),
            "早先轮次迟到时保留当前上下文、原步号和已发布快照");
        Add(7,"b","new",300,750);Add(3,"b","old",110,250);
        var reordered=ledger.Freeze();
        Require(reordered.Latest?.Response=="new" && reordered.Context==32 && reordered.Total.Total==750 &&
            reordered.Last==at.AddSeconds(7).LocalDateTime && reordered.Calls.Length==5,
            "同轮乱序不回退上下文、累计用量或最近活动");
        ledger=new(before.Info);
        Add(0,"a","first",100,120);Add(0,"b","second",200,340);Add(1,"a","late",70,430);
        Require(ledger.Freeze().Latest?.Response=="second","缺少生命周期事件且时间相同时按轮次首次出现顺序判断");

        var index=new ContextIndex(before.Info);
        string Item(string text)=>Line(0,"response_item",new{type="message",role="assistant",content=text})+"\n";
        string Mark(string id)=>Line(1,"token_usage_record",new{thread_id="s",response_id=id})+"\n";
        string first=Item("hello world")+Mark("second")+Item("hello")+Mark("late");
        string rest=Mark("second")+Item("hello")+Mark("next");
        using var stream=new MemoryStream(System.Text.Encoding.UTF8.GetBytes(first+rest));
        long boundary=System.Text.Encoding.UTF8.GetByteCount(first);
        var reading=index.Read(stream,ledger.Freeze(),boundary);
        Require(reading is {Response:"second"} && reading.Counts[1]==2 && index.Offset==boundary,
            "分类只取当前响应的边界，忽略文件尾部的旧轮记录和下一帧内容");
        Add(2,"b","next",300,750);
        Require(index.Read(stream,ledger.Freeze(),stream.Length) is {Response:"next"} next &&
            next.Counts[1]==4 && reading!.Counts[1]==2,"分类续读与用量同步，不改写旧快照");

        ledger=new(before.Info);
        index=new(before.Info);
        string anonymous=Line(1,"token_usage_record",new{thread_id="s",turn_id="same",model,usage=Tokens()})+"\n";
        string tied=Item("hello")+anonymous+Item("hello world")+anonymous;
        using var tiedStream=new MemoryStream(System.Text.Encoding.UTF8.GetBytes(tied));
        ledger.Read(tiedStream);
        var tiedCalls=ledger.Freeze();
        Require(tiedCalls.Calls is [{HasResponse:false},{HasResponse:false}] &&
            tiedCalls.Calls[0].Response!=tiedCalls.Calls[1].Response && tiedCalls.Total.Total==240 &&
            index.Read(tiedStream,tiedCalls,ledger.Offset)?.Counts[1]==3,
            "同一毫秒内两条无响应 ID 的记录按原始行号区分，分类对齐到第二步");
        ledger=new(before.Info);
        index=new(before.Info);
        string history=Line(0,"session_meta",new{id="s",subagent_history_start_ordinal=3})+"\n"+
            Item("hello")+Line(0,"token_usage_record",new{response_id="copy",usage=Tokens()})+"\n";
        string fresh=Item("hello world")+Mark("copy")+Item("hello")+Mark("copy");
        using var inheritedStream=new MemoryStream(System.Text.Encoding.UTF8.GetBytes(history+fresh));
        ledger.Read(inheritedStream);
        Require(ledger.Freeze().Calls.Length==1 &&
            index.Read(inheritedStream,ledger.Freeze(),ledger.Offset)?.Counts[1]==3,
            "继承的正文保留在上下文，继承记录中的同名响应和后续重放均不能截错分类边界");

        at=DateTimeOffset.Now.AddSeconds(-12);
        ledger=new(before.Info);
        Start(0,"a");Add(1,"a","early",100,120);
        Start(3,"b");Add(4,"b","running",200,340);Add(5,"a","delayed",70,430);
        var busy=ledger.Freeze();
        Require(busy is {ActiveTurn:"b",Latest.Response:"running",Pace:>0},
            "上轮未收到完成事件时，迟到的步骤仍不能标成正在进行");
        Event(2,new{type="token_count",turn_id="a",info=new{model_context_window=500}});
        Event(6,new{type="item_completed",turn_id="a",item=new{type="CommandExecution"},started_at_ms=1,completed_at_ms=500});
        Event(0,new{type="task_started",turn_id="a",model_context_window=400});
        Require(ledger.Freeze().ActiveTurn=="b","旧轮的开始事件不能重开已被替代的轮次");
        Require(ledger.Freeze() is {Window:1000,Tools:0},"上轮事件不覆盖本轮上下文窗口和工具耗时");
        ledger.Consume(Line(7,"token_usage_record",new{thread_id="s",turn_id="b",response_id="unknown",
            model,usage=new{input_tokens=110,cached_input_tokens=90}}));
        var missing=ledger.Freeze();
        Require(missing.Pace<0 && missing.Context<0 && missing.Latest?.Response=="unknown",
            "本轮输出不全时暂停估速，未知总量不生成上下文百分比");
        End(8,"b");
        Require(ledger.Freeze().Turns is [{Count:2,Output:null,Speed:<0}],
            "缺少一步输出时整轮速度保持未知");
        Start(9,"c");End(10,"c");
        var noData=ledger.Freeze();
        Add(11,"c","after-end",90,540);
        Require(noData.Turns[^1] is {Count:0,Output:null,Speed:<0} &&
            ledger.Freeze().Turns[^1] is {Count:1,Output:20,Speed:10},
            "空轮等待补写，第一条迟到的输出可恢复整轮速度");
        ledger.Consume(Line(12,"compacted",new{}));
        Start(13,"d");
        ledger.Consume(Line(14,"token_usage_record",new{thread_id="s",turn_id="d",response_id="zero",
            model,usage=new{input_tokens=0,cached_input_tokens=0,output_tokens=0,total_tokens=0}}));
        Add(15,"d","more",20,580);
        Require(ledger.Freeze().Compacts is [{Before:110,After:0}],"实测零用量是有效的压缩后读数，不能再被覆盖");

        ledger=new(before.Info);
        ledger.Consume(Line(0,"turn_context",new{turn_id="no-start",model,effort="high"}));
        Event(1,new{type="token_count",turn_id="no-start",info=new{model_context_window=600,
            last_token_usage=Tokens(),total_token_usage=Tokens()}});
        Require(ledger.Freeze() is {Window:600,Context:20,Latest.Profile:{Model:model,Effort:"high"}},
            "缺少开轮事件时，明确标注轮次的计数仍能取得窗口、模型和档位");
        ledger=new(before.Info);
        Event(0,new{type="token_count",turn_id="only",info=new{model_context_window=600,
            last_token_usage=Tokens(),total_token_usage=Tokens()}});
        Require(ledger.Freeze() is {Window:600,Context:20},"首条计数可以独立提供窗口");
        ledger=new(before.Info);
        Start(0,"a");Add(6,"a","old",100,120);Start(2,"b");Add(3,"b","new",200,340);
        Event(4,new{type="item_completed",turn_id="b",item=new{type="CommandExecution"},started_at_ms=100,completed_at_ms=500});
        Start(5,"b");
        Require(ledger.Freeze() is {Latest.Response:"new",Tools:400} && ledger.Freeze().Started==at.AddSeconds(2).LocalDateTime,
            "按开轮顺序取最新用量，重复开轮不能重置工具耗时和起点");
    }

    static void StripGestureRegression()
    {
        foreach(double dpi in new[]{1d,1.25,1.5,2}){
            int Px(double x)=>(int)Math.Round(x*dpi);
            var slot=new Slot(Px(80),Px(480),Px(600),Px(800),Px(640),1000,dpi);
            Child.NativePoint PointAt(double dx,double dy=0)=>new(){X=-800+Px(dx),Y=700+Px(dy)};
            StripGesture Press(int offset=0)=>new(slot,slot.Right-Px(140)-Px(offset),Px(140),PointAt(0),1000);
            var tap=Press();
            tap.Move(PointAt(-4,4),1030);
            Require(tap.Click(PointAt(-4,4)) && tap.Preview==null && tap.Drop(PointAt(-4,4))==null,
                $"轻微抖动仍是单击 {dpi}");
            foreach(var (dx,dy,ms) in new[]{(-55,0,60),(-2,15,350),(-20,20,400)}){
                var swipe=Press();
                swipe.Move(PointAt(dx,dy),1000+ms);
                swipe.Move(PointAt(-55),1600);
                Require(swipe.Preview==null && !swipe.Click(PointAt(0)) && swipe.Drop(PointAt(-55))==null,
                    $"快划、纵移或斜划不能变成拖动 {dpi}");
            }
            var drag=Press();
            drag.Move(PointAt(-55,2),1250);
            Require(drag.Preview==Px(55) && drag.Drop(PointAt(-55))==55 && !drag.Click(PointAt(0)) &&
                drag.Drop(PointAt(-1))==null && drag.Drop(PointAt(-55,90))==null && drag.Drop(PointAt(-180,90))==null,
                $"按住横拖，退回或移出则撤销 {dpi}");
            Require(drag.Matches(slot with{At=2000,HostHeight=slot.HostHeight+1},Px(140)) &&
                !drag.Matches(slot with{Scale=dpi+.25},Px(140)) && !drag.Matches(slot with{Right=slot.Right-10},Px(140)) &&
                !drag.Matches(slot,Px(120)),$"忽略采样时间，跨屏和尺寸变化取消拖动 {dpi}");
            var back=Press(55);
            back.Move(PointAt(90),1300);
            Require(back.Preview==0 && back.Drop(PointAt(90))==0,$"向右拖到默认位置 {dpi}");
            var edge=Press(260);
            edge.Move(PointAt(-50),1300);
            Require(edge.Preview==Px(260) && edge.Drop(PointAt(-50))==null && edge.Drop(PointAt(20))==240,
                $"从可见左边界回拖，不覆盖未移动的偏移 {dpi}");
        }
    }

    static void FirstRunPreferences()
    {
        var directory = Directory.CreateTempSubdirectory("codex-performance-usage-");
        var path = Path.Combine(directory.FullName, "preferences.json");
        try
        {
            Require(Preferences.TryInitialize(path) && File.Exists(path), "首开写入偏好后才注册随启任务");
            Require(!Preferences.TryInitialize(path), "已有偏好时不重复执行随启初始化");
            const string legacy = """{"Theme":"深色","Overlay":false,"ComposerOffset":80}""";
            File.WriteAllText(path, legacy);
            Require(!Preferences.TryInitialize(path) && File.ReadAllText(path) == legacy, "旧版偏好原样保留");
            Require(!Preferences.TryInitialize(Path.Combine(directory.FullName, "missing", "preferences.json")),
                "无法写入偏好时仍保留手动运行");
        }
        finally
        {
            File.Delete(path);
            directory.Delete();
        }
    }

    internal static void Regression()
    {
        FirstRunPreferences();
        var home=Catalog.DataHome(@"D:\sample 桌面\.codex");
        Require(Catalog.SessionFile(home,@"\\?\D:\sample 桌面\.codex\sessions\one.jsonl")!=null &&
            Catalog.SessionFile(home,home+@"\archived_sessions\old.jsonl")!=null &&
            Catalog.SessionFile(home,home+@"\sessions\..\not-a-session.jsonl")==null &&
            Catalog.SessionFile(home,home+@"\sessions2\other.jsonl")==null &&
            Catalog.SessionFile(home,home+@"\sessions\log.txt:alias.jsonl")==null &&
            Catalog.SessionFile(home,@"\\example\share\sample.jsonl")==null,"仅读取本机会话目录内的 JSONL");
        bool rejected=false;
        try { Catalog.DataHome(@"..\other"); } catch(CatalogIssue) { rejected=true; }
        Require(rejected,"非绝对的自定义目录不回退到用户默认会话");
        var restored = Preferences.Parse("""{"Theme":"深色","Harness":true,"Slots":["速度"],"Overlay":false,"LiveText":false,"ComposerOffset":80}""");
        Require(restored.Theme=="深色" && !restored.Overlay && !restored.LiveText && restored.ComposerOffset==80,"保留旧版三段栏偏好");
        var classic = Preferences.Parse("""{"Theme":"other","Harness":false,"ComposerOffset":80}""");
        Require(classic.Theme=="自动" && classic.ComposerOffset==0,"舍弃经典栏偏移");
        Require(Preferences.Parse("""{"ComposerOffset":-5}""").ComposerOffset==0,"校正无效偏移");
        Require(Preferences.Parse(JsonSerializer.Serialize(restored)).ComposerOffset==80,"偏好重存后保留偏移");
        EffortRegression();
        LedgerRegression();
        var bands=HarnessBar.ContextSegments(new Usage(80,65,15,6,95),120);
        Require(bands.Select(b=>b.count).SequenceEqual(new long[]{65,15,9,6,0,25}),"上下文分段无重复");
        StripGestureRegression();
        var bounds=new Rect(725,942,921,123);
        Rect[] row=[new(735,1020,36,35),new(770,1020,88,35),new(1380,1027,21,21),new(1405,1020,141,35),new(1555,1020,36,35),new(1600,1020,36,35)];
        var slot=Composer.Locate(bounds,row,1.25,1920,1084);
        Require(slot is {Left:870, Right:1372, Center:1038},"避开原生圆环与权限按钮");
        long measured=slot!.At;
        Require(slot.Fits(1920,1083,1.25,measured+200) && !slot.Fits(1920,1082,1.25,measured+200) &&
            !slot.Fits(1920,1083,1.5,measured+200),"只容忍同 DPI 下一个物理像素的客户区波动");
        Require(Embedded.StableAnchor(null,slot,1920,1084,1.25,measured+900)==slot &&
            Embedded.StableAnchor(null,slot,1920,1084,1.25,measured+1350)==slot &&
            Embedded.StableAnchor(null,slot,1920,1084,1.25,measured+1501)==null &&
            Embedded.StableAnchor(null,slot,1920,1084,1.5,measured+100)==null &&
            Embedded.StableAnchor(null,slot,1900,1084,1.25,measured+100)==null &&
            Embedded.StableAnchor(slot with{Left=900},slot,1920,1084,1.25,measured+200)?.Left==900,
            "短暂空读保留位置，超时、变更尺寸或 DPI 不复用，新坐标立即生效");
        Require(slot.Fits(1920,1084,1.25,measured) && !slot.Fits(1920,1084,1.5,measured) &&
            !slot.Fits(1920,1084,1.25,measured+2401),"同尺寸跨屏或定位过期时不复用旧坐标");
        var highDpi=Composer.Locate(new Rect(0,0,900,90),[new(12,35,90,42),new(824,35,54,42)],1.5,960,600);
        Require(highDpi is {Left:116,Right:815,Center:56} && highDpi.Fits(960,600,1.5,measured+100),
            "150% 缩放下按客户区物理像素避让工具栏");
        var taller=Composer.Locate(new Rect(725,780,921,285),row,1.25,1920,1084);
        Require(taller?.Center==slot?.Center,"多行输入");
        Require(Composer.Locate(bounds,[],1.25,1920,1084)==null,"输入框不可用");
        var narrow=Composer.Locate(new Rect(0,0,205,55),[new(10,10,90,35),new(122,10,58,35)],1,220,100);
        Require(narrow==null,"窄窗口隐藏");
        using var m = new MemoryStream();
        byte[] a = System.Text.Encoding.UTF8.GetBytes(new string('x', 65535) + "测试\r\n半");
        m.Write(a); m.Position = 0; List<string> items = [];
        long start = Lines.Read(m, items.Add, false);
        Require(items.Count == 1 && items[0].EndsWith("测试\r"), "跨块 UTF-8");
        m.Write(System.Text.Encoding.UTF8.GetBytes("行\n")); m.Position = start;
        Lines.Read(m, items.Add, false);
        Require(items.Count == 2 && items[1] == "半行", "不完整行续读");
        var ledger = new Ledger(new("test", "", "", "", "", ""));
        void Feed(string type, object payload) => ledger.Consume(JsonSerializer.Serialize(new { timestamp = DateTimeOffset.Now, type, payload }));
        var usage = new { input_tokens = 80, cached_input_tokens = 60, output_tokens = 20, reasoning_output_tokens = 4, total_tokens = 100 };
        var count = new { type = "token_count", info = new { model_context_window = 1000, last_token_usage = usage, total_token_usage = usage } };
        var call = new { thread_id = "test", turn_id = "turn", response_id = "response", usage, thread_token_usage = usage };
        Feed("event_msg", new { type = "task_started", turn_id = "turn" });
        Feed("token_usage_record", call); Feed("token_usage_record", call); Feed("event_msg", count);
        Feed("event_msg", new { type = "task_complete", turn_id = "turn", duration_ms = 2000, time_to_first_token_ms = 0 });
        var s = ledger.Freeze();
        Require(s.Calls.Length == 1 && s.Context == 10 && s.Total.Hit == 75 && s.Turns[0].Speed == 10 && s.Turns[0].Ttft == 0, "去重、用量与延迟");
        ledger = new(new("test", "", "", "", "", "")); Feed("event_msg", count); Feed("event_msg", count);
        Require(ledger.Freeze().Calls.Length == 1, "旧版快照");
        Feed("event_msg",new {type="item_completed",item=new{type="AgentMessage"},content_token_count=74,started_at_ms=1000,completed_at_ms=3707});
        Feed("event_msg",new {type="item_completed",item=new{type="AgentMessage"},content_token_count=300,started_at_ms=2000,completed_at_ms=2000});
        Feed("event_msg",new {type="item_completed",item=new{type="AgentMessage"},content_token_count=3,started_at_ms=1000,completed_at_ms=3707});
        var msg=ledger.Freeze().Messages;
        Require(msg.Length==1 && Math.Round(msg[0].Speed,2)==27.34,"正文速度防抖");
        Require(Bpe.Count("hello world")==2 && Bpe.Count("お誕生日おめでとう")==8,"离线分词");
        var ctx=new ContextIndex(s.Info);
        ctx.Consume("""{"type":"response_item","payload":{"type":"message","role":"assistant","content":[{"type":"output_text","text":"old"}]}}""");
        ctx.Consume("""{"type":"compacted","payload":{"replacement_history":[{"type":"message","role":"user","content":[{"type":"input_text","text":"hello world"}]},{"type":"message","role":"developer","content":[{"type":"input_text","text":"hello"}]}]}}""");
        ctx.Consume("""{"type":"response_item","payload":{"type":"custom_tool_call_output","output":[{"type":"input_text","text":"hello world"},{"type":"input_image","image_url":"ignored"}]}}""");
        ctx.Consume("""{"type":"token_usage_record","payload":{"response_id":"sample"}}""");
        ctx.Consume("""{"type":"response_item","payload":{"type":"function_call_output","output":"not yet used"}}""");
        Require(ctx.Result!.Counts.Take(4).SequenceEqual(new long[]{2,0,1,2}),"压缩后重建，排除图片和未入账结果");
        Require(ctx.Result.Parts(4,20).Sum(p=>p.count)==20 && ctx.Result.Parts(10,20).Last().count==10,"分类与窗口总量对齐");
        var flow=new SampleWindow();
        Require(flow.Feed("a","1","hello",1000)==null && flow.Feed("a","1","hello world",1200)==null,"增量预热");
        var speed=flow.Feed("a","1","hello world one two three four five six seven",1600);
        Require(speed!=null && Math.Abs(speed.Rate-8/.6)<.01 && flow.Feed("b","1","hello world",1700)==null,"滑窗与切会话");
    }
    static bool StablePrefix(Call[] before,Call[] after)
    {
        if(after.Length<before.Length)return false;
        for(int i=0;i<before.Length;i++){
            var a=before[i];var b=after[i];
            if(a==b)continue;
            if(i!=before.Length-1 || a.HasResponse || !a.Response.StartsWith("legacy-",StringComparison.Ordinal) ||
                a.Turn=="" || a.Turn!=b.Turn || a.U!=b.U)return false;
        }
        return true;
    }
}
