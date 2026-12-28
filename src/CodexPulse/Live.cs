using System.IO.Compression;
using System.Text;
using System.Text.RegularExpressions;
using System.Windows.Automation;
using A=System.Windows.Automation.AutomationElement;
using C=System.Windows.Automation.ControlType;

namespace CodexPulse;

// 对当前可见正文分词。词表来自 OpenAI o200k_base，不能等同于服务端的实际计费量。
static class Bpe {
 static readonly Lazy<Dictionary<string,int>> ranks=new(Load);
 static Dictionary<string,int> Load(){
  var m=new Dictionary<string,int>(200000,StringComparer.Ordinal);
  using var input=typeof(Bpe).Assembly.GetManifestResourceStream("CodexPulse.o200k_base.tiktoken.br")!;
  using var unpacked=new BrotliStream(input,CompressionMode.Decompress);
  using var r=new StreamReader(unpacked);
  while(r.ReadLine() is string line){
   int split=line.IndexOf(' ');
   m[Encoding.Latin1.GetString(Convert.FromBase64String(line[..split]))]=int.Parse(line[(split+1)..]);
  }
  return m;
 }
 static readonly Regex pieces=new(@"[^\r\n\p{L}\p{N}]?[\p{Lu}\p{Lt}\p{Lm}\p{Lo}\p{M}]*[\p{Ll}\p{Lm}\p{Lo}\p{M}]+(?i:'s|'t|'re|'ve|'m|'ll|'d)?|[^\r\n\p{L}\p{N}]?[\p{Lu}\p{Lt}\p{Lm}\p{Lo}\p{M}]+[\p{Ll}\p{Lm}\p{Lo}\p{M}]*(?i:'s|'t|'re|'ve|'m|'ll|'d)?|\p{N}{1,3}| ?[^\s\p{L}\p{N}]+[\r\n/]*|\s*[\r\n]+|\s+(?!\S)|\s+",RegexOptions.Compiled,TimeSpan.FromMilliseconds(100));
 static int CountPiece(string bytes){
  var map=ranks.Value;
  if(map.ContainsKey(bytes))return 1;
  int length=bytes.Length;
  if(length>640)return CountPiece(bytes[..320])+CountPiece(bytes[320..]);
  var next=new int[length+1];var prev=new int[length+1];
  var queue=new PriorityQueue<(int i,int j,int end),(int rank,int index)>();
  void Add(int i){
   if(i<0 || i>=length || next[i]>=length)return;
   int j=next[i],end=next[j];
   if(end-i<=128 && map.TryGetValue(bytes[i..end],out int rank))queue.Enqueue((i,j,end),(rank,i));
  }
  for(int i=0;i<=length;i++){next[i]=i+1;prev[i]=i-1;}
  for(int i=0;i<length;i++)Add(i);
  int count=length;
  while(queue.TryDequeue(out var edge,out _)){
   var (i,j,end)=edge;
   if(next[i]!=j || next[j]!=end)continue;
   next[i]=end;next[j]=-1;prev[end]=i;count--;Add(prev[i]);Add(i);
  }
  return count;
 }
 public static int Count(string text){
  int n=0;foreach(Match m in pieces.Matches(text))n+=CountPiece(Encoding.Latin1.GetString(Encoding.UTF8.GetBytes(m.Value)));return n;
 }
}
record Readout(string Thread,double Rate,long Tick) {
 public bool Fresh=>Rate>=0 && Environment.TickCount64-Tick<1550;
}
class SampleWindow {
 readonly Queue<(long time,int n)> points=[];
 string id="",prefix="";
 long last;
 int samples;
 public void Reset(){prefix=id="";}
 public Readout? Feed(string thread,string marker,string text,long ms){
  if(thread=="" || marker=="" || text.Length==0 || text.Length>16000)return null;
  if(id!=thread+marker || !text.StartsWith(prefix,StringComparison.Ordinal) || ms-last>2700){
   points.Clear();id=thread+marker;last=ms;samples=0;
   prefix=text;points.Enqueue((ms,Bpe.Count(text)));return null;
  }
  if(text==prefix)return null;
  int total=Bpe.Count(text);
  last=ms;prefix=text;points.Enqueue((ms,total));samples++;
  while(points.Count>2 && ms-points.Peek().time>2400)points.Dequeue();
  var p=points.Peek();double seconds=(ms-p.time)/1000d;
  if(seconds<.4 || samples<2 || total-p.n<6)return null;
  double rate=(total-p.n)/seconds;
  return new(thread,rate,ms);
 }
}
class Live {
 public volatile Readout? Current;
 readonly SampleWindow window=new();
 A? doc;
 static readonly System.Windows.Automation.Condition FindDocument=new PropertyCondition(A.ControlTypeProperty,C.Document);
 static readonly TreeWalker walker=TreeWalker.RawViewWalker;
 A? turnRoot;
 long scanned;

 static readonly System.Windows.Automation.Condition Elements=new OrCondition(new PropertyCondition(A.ControlTypeProperty,C.Text),new PropertyCondition(A.ControlTypeProperty,C.Button),new PropertyCondition(A.ControlTypeProperty,C.Edit),new PropertyCondition(A.ControlTypeProperty,C.StatusBar));
 public (string id,string text) Read(nint h){
  doc??=A.FromHandle(h)?.FindFirst(TreeScope.Descendants,FindDocument);
  if(doc==null)return ("","");
  long stamp=Environment.TickCount64;
  if(turnRoot!=null && stamp-scanned<2800){
   try{
    var last=walker.GetLastChild(turnRoot);
    if(last!=null && (last.Current.ClassName.Contains("group/activity-header") || last.Current.ClassName=="outline-none"))return ("","");
    if(last!=null && last.Current.ClassName.StartsWith("Paragraph-")){
     var marker=walker.GetPreviousSibling(last);
     if(marker!=null && marker.Current.ClassName.StartsWith("sr-only") && (marker.Current.Name.Trim() is "ChatGPT 说：" or "ChatGPT said:" or "Codex 说：" or "Codex said:")){
      var txt=last.FindAll(TreeScope.Descendants,new PropertyCondition(A.ControlTypeProperty,C.Text));
      var b=new StringBuilder();foreach(A el in txt)b.Append(el.Current.Name);
      return (string.Join(".",marker.GetRuntimeId()),b.ToString());
     }
    }
   }catch{turnRoot=null;}
  }
  var cache=new CacheRequest();
  cache.Add(A.ClassNameProperty);cache.Add(A.ControlTypeProperty);
  AutomationElementCollection list;
  using(cache.Activate())list=doc.FindAll(TreeScope.Descendants,Elements);
  int start=-1;
  for(int i=list.Count-1;i>=0;i--){
   var item=list[i];var info=item.Cached;
   if(info.ControlType!=C.Text || !info.ClassName.StartsWith("sr-only"))continue;
   string name=item.Current.Name.Trim();
   if(name is "你说：" or "You said:" or "You said")break;
   if(name is "ChatGPT 说：" or "ChatGPT said:" or "ChatGPT said" or "Codex 说：" or "Codex said:"){start=i;break;}
  }
  if(start<0)return ("","");
  turnRoot=walker.GetParent(list[start]);scanned=stamp;
  var builder=new StringBuilder();
  for(int i=start+1;i<list.Count;i++){
   var info=list[i].Cached;
   if(info.ControlType!=C.Text || info.ClassName.StartsWith("sr-only") || builder.Length>16000)break;
   builder.Append(list[i].Current.Name);
  }
  return (string.Join(".",list[start].GetRuntimeId()),builder.ToString());
 }
 public async Task Watch(Func<(nint host,string thread)> active,CancellationToken token){
  nint prior=0;string previous="";
  while(!token.IsCancellationRequested){
   var (h,t)=active();
   if(prior!=h || previous!=t){doc=turnRoot=null;previous=t;prior=h;window.Reset();Current=null;}
   if(t=="" || h==0){doc=turnRoot=null;window.Reset();await Task.Delay(350,token);continue;}
   int delay=500;
   try{
    var (marker,text)=Read(h);
    // 无正文时不要每 155 毫秒反复扫描整个文档。有正文后恢复原采样频率。
    if(marker!="" && text.Length>0)delay=155;
    var now=window.Feed(t,marker,text,Environment.TickCount64);
    if(now!=null)Current=now;
   }catch(Exception){doc=turnRoot=null;}
   await Task.Delay(delay,token);
  }
 }
}
