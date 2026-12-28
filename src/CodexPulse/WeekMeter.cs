namespace CodexPulse;

// Local, derived data only. No account credentials or portable user profile.
// Values are shares of the entire weekly allowance, expressed in percentage points.
sealed record WeekEstimate(double? Percent,string State,int Steps,int Marks,long Reset)
{
    internal string Display=>Percent switch {
        null=>"—", >0 and <.01=>"<0.01%", double n=>$"≈{n:0.##}%"
    };
    internal static readonly WeekEstimate Pending=new(null,"正在读取本机样本",0,0,0);
}

sealed class WeekMeter
{
    internal const long Week=7*86400;
    internal record Sample(string Thread,string Plan,long Reset,long Time,double Used,double Weight,int Steps,bool Unknown=false);
    internal record Fit(double Unit,int Marks,double Spread);
    internal sealed record Report(Dictionary<string,WeekEstimate> Chats,string Status,long Reset){
        public WeekEstimate For(string id,long now){
            if(Reset>0 && Reset<=now)return new(null,"等待新周期记录",0,0,Reset);
            return Chats.TryGetValue(id,out var value)?value:new(null,Status,0,0,Reset);
        }
    }

    // Pair usage with a weekly snapshot from the same stream, never with the most
    // recently written file. Copies of parent history are not new activity.
    internal sealed class Reader(string id,string path)
    {
        public readonly string FileName=path;
        public readonly List<Sample> Rows=[];
        public long Offset;
        long ordinal,firstOwn,previousTotal;
        readonly HashSet<string> seen=[];
        bool modern;
        string model="";
        double pending;
        int steps;
        bool unknown;
        void Clear(){pending=0;steps=0;unknown=false;}
        void Price(Usage u,string name,string tier){
            if(name=="codex-auto-review" || name.StartsWith("deepseek-",StringComparison.OrdinalIgnoreCase))return;
            if(UsageCost.Weight(name,u) is not decimal price){unknown=true;return;}
            // Relative weights only. When tier is absent, learn the effective rate
            // from the observed usage mix, without guessing a speed setting.
            double speed=tier switch{"fast" or "priority"=>2,"ultrafast"=>name=="gpt-6.2-astra"||name=="gpt-6.2-sol"?6:8,_=>1};
            pending+=(double)price*speed;
            steps++;
        }
        internal void Parse(ReadOnlyMemory<byte> bytes,long now){
            if(ordinal<firstOwn)return;
            var h=bytes.Span[..Math.Min(bytes.Length,180)];
            if(h.IndexOf("\"token_usage_record\""u8)<0 && h.IndexOf("\"token_count\""u8)<0 &&
               h.IndexOf("\"session_meta\""u8)<0 && h.IndexOf("\"turn_context\""u8)<0)return;
            try{
                using var doc=JsonDocument.Parse(bytes);
                var root=doc.RootElement;var p=root.V("payload");var type=root.S("type");
                if(type=="session_meta"){
                    if(ordinal==0 && p.S("id")==id)firstOwn=p.N("subagent_history_start_ordinal");
                    return;
                }
                if(!root.V("timestamp").TryGetDateTimeOffset(out var date))return;
                var time=date.ToUnixTimeSeconds();
                if(time<now-Week*2-120 || time>now+60)return;
                if(p.S("thread_id") is {Length:>0} owner && owner!=id)return;
                if(type=="turn_context"){model=p.S("model");return;}
                if(type=="token_usage_record"){
                    modern=true;
                    var response=p.S("response_id");
                    if(response!="" && !seen.Add(response))return;
                    Price(Usage.Read(p.V("usage")),p.S("model") is {Length:>0} name?name:model,p.S("service_tier"));
                    return;
                }
                if(type!="event_msg" || p.S("type")!="token_count")return;
                var info=p.V("info");
                if(!modern && info.V("total_token_usage").N("total_tokens") is long total && total>previousTotal){
                    previousTotal=total;
                    Price(Usage.Read(info.V("last_token_usage")),model,"");
                }
                var limits=p.V("rate_limits");
                if(limits.S("limit_id") is "" or "codex"){
                    foreach(var key in new[]{"primary","secondary"}){
                        var q=limits.V(key);
                        if(q.N("window_minutes")!=10080 || q.V("used_percent").ValueKind!=JsonValueKind.Number)continue;
                        long reset=q.N("resets_at");
                        double used=q.V("used_percent").GetDouble();
                        if(reset<=time || reset-time>Week+120 || !(used>=0 && used<=100))continue;
                        Rows.Add(new(id,limits.S("plan_type"),reset,time,used,pending,steps,unknown));
                        break;
                    }
                }
                Clear();
            }catch(Exception e) when(e is JsonException or FormatException or InvalidOperationException){unknown=true;}
        }
        internal void Read(Stream input,long now){
            input.Position=Offset;
            Offset=Lines.ReadUtf8(input,x=>Parse(x,now),true,()=>ordinal++,()=>ordinal<firstOwn);
        }
    }

    static double Median(List<double> values){
        values.Sort();int k=values.Count/2;
        return (values[k]+values[(values.Count-1)/2])/2;
    }

    // Compare the first observation of one level with another. This removes the
    // unknown initial percentage and avoids a changing denominator between jumps.
    internal static Fit Calibrate(IEnumerable<Sample> input){
        List<(double Level,double Sum,int Segment)> marks=[];
        int segment=0;double sum=0,high=-1;
        foreach(var p in input){
            if(p.Unknown)segment++;
            if(p.Used>high){
                if(high>=0 && p.Used-high>1.01)segment++; // unexplained jump
                if(high>=0 && p.Used<100)marks.Add((p.Used,sum,segment));
                high=p.Used;
            }
            sum+=p.Weight;
        }
        List<double> rates=[];
        for(int i=0;i<marks.Count;i++){
            var a=marks[i];
            for(int j=i+1;j<marks.Count;j++){
                var b=marks[j];double points=b.Level-a.Level;
                if(b.Segment!=a.Segment || points>10)break;
                if(points<1 || b.Sum<=a.Sum)continue;
                rates.Add((b.Sum-a.Sum)/points);
            }
        }
        if(rates.Count==0)return new(0,marks.Count,0);
        double unit=Median(rates);
        double spread=Median(rates.Select(x=>Math.Abs(x-unit)).ToList())/unit;
        return new(unit,marks.Count,spread);
    }

    // Some desktop builds omit plan_type intermittently. Accept those snapshots
    // only when this reset deadline identifies a unique plan in the local data.
    static Sample[] Cycle(Sample[] rows,Sample last){
        var same=rows.Where(r=>Math.Abs(r.Reset-last.Reset)<=4).ToArray();
        if(same.Where(r=>r.Plan!="").Select(r=>r.Plan).Distinct().Take(2).Count()<=1)return same;
        return same.Where(r=>r.Plan==last.Plan && r.Plan!="").ToArray();
    }

    internal static Report Compute(IEnumerable<Sample> samples,long now,bool partial=false){
        var rows=samples.OrderBy(r=>r.Time).ToArray();
        var last=rows.LastOrDefault();
        if(last==null || last.Reset<=now)return new([],"等待本周额度快照",0);
        // The same weekly deadline can vary by a second between responses.
        var cycle=Cycle(rows,last);
        if(cycle.Length==0)return new([],"等待识别套餐",last.Reset);
        var fit=Calibrate(cycle);
        bool prior=false;
        if(fit.Marks<4){
            // Borrow a baseline only for consecutive weekly deadlines on the same plan.
            var plan=cycle.FirstOrDefault(r=>r.Plan!="")?.Plan;
            var old=rows.Where(r=>r.Plan==plan && Math.Abs(r.Reset+Week-last.Reset)<=4);
            var baseline=Calibrate(old);
            if(baseline is {Marks:>=6,Unit:>0,Spread:<0.25}){
                fit=baseline;prior=true;
            }
        }
        var chats=new Dictionary<string,WeekEstimate>();
        foreach(var group in cycle.GroupBy(x=>x.Thread)){
            double weight=group.Sum(r=>r.Weight);
            int count=group.Sum(r=>r.Steps);
            var value=fit.Unit>0?weight/fit.Unit:double.NaN;
            var reason=group.Any(r=>r.Unknown)?"模型或用量字段不完整":
                count==0?"等待本聊用量记录":
                fit.Unit<=0?"等待更多额度变化":
                fit.Spread>.45 || value>100?"样本波动过大":null;
            var state=reason??(prior?"沿用相邻周期":partial?"本机记录不完整":
                fit.Marks<5?"初步校准":fit.Spread>.18?"波动较大":"本机自动校准");
            chats[group.Key]=new(reason==null?value:null,state,count,fit.Marks,last.Reset);
        }
        return new(chats,"本聊暂无本周样本",last.Reset);
    }

    // Retrospective check for the opt-in --probe command. Aggregate output only.
    internal object? Validation(){
        var rows=cursors.Values.SelectMany(c=>c.Rows).OrderBy(x=>x.Time).ToArray();
        if(rows.LastOrDefault() is not {} last)return null;
        var cycle=Cycle(rows,last);
        var high=-1d;
        List<int> marks=[];
        for(int i=0;i<cycle.Length;i++){
            if(cycle[i].Used<=high)continue;
            high=cycle[i].Used;
            marks.Add(i);
        }
        if(marks.Count<7)return null;
        int split=marks[^4];
        var prior=Calibrate(cycle.Take(split+1));
        if(prior.Unit<=0)return null;
        return new{
            observed=cycle[marks[^1]].Used-cycle[split].Used,
            predicted=cycle[split..marks[^1]].Sum(x=>x.Weight)/prior.Unit,
            steps=cycle.Sum(x=>x.Steps),
            threads=Current.Chats.Count,
            attributed=Current.Chats.Values.Sum(x=>x.Percent)
        };
    }

    readonly Dictionary<string,Reader> cursors=[];
    internal volatile Report Current=new([],"正在读取本机样本",0);
    DateTime nextScan;
    List<Meta> files=[];
    internal void Refresh(CancellationToken stop){
        var now=DateTimeOffset.UtcNow.ToUnixTimeSeconds();
        bool partial=false,changed=false;
        if(DateTime.UtcNow>=nextScan){
            files=Catalog.Read();
            changed=true;
            var ids=files.Select(x=>x.Id).ToHashSet();
            foreach(string old in cursors.Keys.Where(id=>!ids.Contains(id)).ToList())cursors.Remove(old);
            nextScan=DateTime.UtcNow.AddSeconds(20);
        }
        foreach(var meta in files){
            stop.ThrowIfCancellationRequested();
            try{
                var info=new FileInfo(meta.File);
                if(!info.Exists){changed|=cursors.Remove(meta.Id);continue;}
                if(!cursors.TryGetValue(meta.Id,out var c)||c.Offset>info.Length||c.FileName!=meta.File)
                    { cursors[meta.Id]=c=new Reader(meta.Id,meta.File);changed=true; }
                if(c.Offset==info.Length)continue;
                using var input=new FileStream(meta.File,FileMode.Open,FileAccess.Read,FileShare.ReadWrite|FileShare.Delete,65536);
                int count=c.Rows.Count;
                c.Read(input,now);
                changed|=c.Rows.Count!=count;
            }catch(Exception ex) when(ex is IOException or UnauthorizedAccessException){
                cursors.Remove(meta.Id);partial=true;
            }
        }
        if(!changed && !partial)return;
        Current=Compute(cursors.Values.SelectMany(c=>c.Rows).Where(x=>x.Time>=now-2*Week-120),now,partial);
    }
    internal async Task Watch(CancellationToken stop){
        while(!stop.IsCancellationRequested){
            try{Refresh(stop);}
            catch(Exception ex) when(ex is not OperationCanceledException){nextScan=default;Current=new([],"暂时无法校准",0);}
            await Task.Delay(5000,stop);
        }
    }
}
