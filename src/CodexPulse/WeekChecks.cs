using System.Text;
namespace CodexPulse;

static class WeekChecks
{
    static void Check(bool ok,string name){
        if(!ok)throw new InvalidOperationException("Weekly estimate: "+name);
    }

    internal static void Run(){
        const long reset=2_000_000_000,now=reset-100;
        var series=Enumerable.Range(0,11)
            .Select(i=>new WeekMeter.Sample(i%2==0?"a":"b","pro",reset+i%2,now-10+i,i,10,1)).ToArray();
        var report=WeekMeter.Compute(series.Reverse(),now);
        Check(report.For("a",now).Percent==6 && report.For("b",now).Percent==5,"parallel ownership");
        Check(report.For("new",now).Percent==null && report.For("a",reset).Percent==null,"no attribution after reset");
        Check(WeekMeter.Compute(series.Take(2),now).For("a",now).Percent==null,"cold start");
        Check(WeekMeter.Compute(series.Select(r=>r with{Used=11}),now).For("a",now).Percent==null,"no movement");
        Check(WeekMeter.Compute(series.Select(r=>r with{Weight=30}),now).For("a",now).Percent==6,"independent profile");
        var cold=series[..1].Select(x=>x with{Time=now+1,Weight=5});
        var prior=series.Select(x=>x with{Time=x.Time-WeekMeter.Week,Reset=x.Reset-WeekMeter.Week});
        Check(WeekMeter.Compute(prior.Concat(cold),now+1).For("a",now+1).Percent==.5,"adjacent cycle");
        Check(WeekMeter.Compute(prior.Select(x=>x with{Plan="other"}).Concat(cold),now+1).For("a",now+1).Percent==null,"plan change");
        var omitted=series.Select((x,i)=>i%2==0?x with{Plan=""}:x);
        Check(WeekMeter.Compute(omitted,now).For("a",now).Percent==6,"missing plan on same deadline");
        var mixed=series.Append(series[0] with{Plan="other",Time=now+1});
        Check(WeekMeter.Compute(mixed,now+1).For("a",now+1).Percent==null,"conflicting plans");
        var shifted=series.Select((x,i)=>i<6?x:x with{Used=i+24});
        Check(WeekMeter.Calibrate(shifted).Unit==10,"external jump");
        Check(WeekMeter.Compute(series.Append(series[0] with{Unknown=true}),now).For("a",now).Percent==null,"missing price");
        Check(WeekMeter.Compute(series.Take(5).Concat(series[5..].Select(x=>x with{Weight=20})),now)
            .For("a",now).Percent!=6,"adaptive weighting");
        var reader=new WeekMeter.Reader("a","");
        var timestamp=DateTimeOffset.FromUnixTimeSeconds(now);
        var usage=new {input_tokens=1000,cached_input_tokens=900,output_tokens=20};
        string Event(string type,object payload)=>JsonSerializer.Serialize(new {timestamp,type,payload})+"\n";
        string Call(string thread,string response)=>Event("token_usage_record",new{thread_id=thread,response_id=response,model="gpt-6.3-astra",usage});
        var snapshot=Event("event_msg",new{type="token_count",rate_limits=new{limit_id="codex",plan_type="pro",
            primary=new{window_minutes=300,used_percent=44,resets_at=reset},
            secondary=new{window_minutes=10080,used_percent=6,resets_at=reset}}});
        using var data=new MemoryStream();
        void Append(string part){
            data.Position=data.Length;data.Write(Encoding.UTF8.GetBytes(part));reader.Read(data,now);
        }
        Append(Event("session_meta",new{id="a",subagent_history_start_ordinal=2})+Call("a","inherited")+
            Call("parent","child")+Call("a","ok")+Call("a","ok")+snapshot[..^1]);
        Check(reader.Rows.Count==0,"partial line");
        Append("\n");reader.Read(data,now);
        Check(reader.Rows is [{Steps:1,Used:6}] && Math.Abs(reader.Rows[0].Weight-.00196)<1e-9,"dedup, legacy snapshot, input/cache/output");
        Append(Call("a","next")+snapshot);
        Check(reader.Rows.Count==2 && reader.Rows.Sum(x=>x.Steps)==2,"incremental tail");
        var second=new WeekMeter.Reader("a","");
        second.Read(data,now);
        Check(second.Rows.SequenceEqual(reader.Rows),"replay matches incremental");
    }
}
