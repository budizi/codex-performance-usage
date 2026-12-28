using System.Diagnostics;
using System.Text.RegularExpressions;
using System.Text;
namespace CodexPulse;

static partial class Catalog
{
    internal static string DataHome(string? configured)
    {
        if (string.IsNullOrWhiteSpace(configured))
            return Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.UserProfile), ".codex");
        if (!Path.IsPathFullyQualified(configured) || Path.GetPathRoot(configured) is not {Length:3} ||
            configured[1]!=':' || configured.Contains('\0'))
            throw new CatalogIssue("请将 CODEX_HOME 指向本地绝对路径");
        return Path.GetFullPath(configured);
    }

    internal static string IndexPath(string home)
    {
        if (Directory.Exists(home))
        {
            var path = Directory.EnumerateFiles(home, "state_*.sqlite")
                .Select(file => (file, version: int.TryParse(Path.GetFileNameWithoutExtension(file).AsSpan(6),
                    System.Globalization.NumberStyles.None, null, out int n) ? n : -1))
                .Where(x => x.version > 0).OrderByDescending(x => x.version).FirstOrDefault();
            if (path.file != null) return path.file;
        }
        throw new CatalogIssue("尚未找到会话索引，请在 Codex 中打开本地聊天");
    }

    internal static string? SessionFile(string home, string file)
    {
        if (file.StartsWith(@"\\?\",StringComparison.Ordinal)) file = file[4..];
        if (!Path.IsPathFullyQualified(file) || !file.EndsWith(".jsonl",StringComparison.OrdinalIgnoreCase)
            || file.IndexOf(':',2) >= 0 || file.Contains('\0')) return null;
        try { file = Path.GetFullPath(file); }
        catch (Exception e) when (e is ArgumentException or IOException or NotSupportedException) { return null; }
        foreach (string folder in new[]{"sessions","archived_sessions"})
            if (file.StartsWith(Path.Combine(home,folder)+"\\",StringComparison.OrdinalIgnoreCase)) return file;
        return null;
    }
    [DllImport("winsqlite3", CallingConvention = CallingConvention.Cdecl)] static extern int sqlite3_open_v2(byte[] file, out IntPtr db, int flags, IntPtr vfs);
    [DllImport("winsqlite3", CallingConvention = CallingConvention.Cdecl)] static extern int sqlite3_prepare_v2(IntPtr db, byte[] query, int size, out IntPtr stmt, IntPtr tail);
    [DllImport("winsqlite3", CallingConvention = CallingConvention.Cdecl)] static extern int sqlite3_step(IntPtr stmt);
    [DllImport("winsqlite3", CallingConvention = CallingConvention.Cdecl)] static extern IntPtr sqlite3_column_text(IntPtr stmt, int col);
    [DllImport("winsqlite3", CallingConvention = CallingConvention.Cdecl)] static extern int sqlite3_finalize(IntPtr stmt);
    [DllImport("winsqlite3", CallingConvention = CallingConvention.Cdecl)] static extern int sqlite3_close(IntPtr db);
    // 老版本不一定记录重命名、工作目录及子代理关系。仅拼接代码内列名。
    static string Query(IntPtr db)
    {
        HashSet<string> Columns(string table)
        {
            var columns = new HashSet<string>(StringComparer.OrdinalIgnoreCase);
            var sql = Encoding.UTF8.GetBytes($"PRAGMA table_info({table})\0");
            if (sqlite3_prepare_v2(db,sql,-1,out var stmt,0)!=0)
                throw new CatalogIssue("无法读取会话索引，稍后会自动重试");
            try
            {
                int rc;
                while ((rc=sqlite3_step(stmt))==100)
                    columns.Add(Marshal.PtrToStringUTF8(sqlite3_column_text(stmt,1))??"");
                if (rc!=101) throw new CatalogIssue("索引读取中断，稍后会自动重试");
            }
            finally { sqlite3_finalize(stmt); }
            return columns;
        }
        var fields = Columns("threads");
        if (!fields.Contains("id") || !fields.Contains("rollout_path"))
            throw new CatalogIssue("当前 Codex 会话索引格式暂不支持");
        var edges = Columns("thread_spawn_edges");
        bool join = edges.Contains("parent_thread_id") && edges.Contains("child_thread_id");
        string title = fields.Contains("title") ? "nullif(t.title,'')" : "NULL";
        string name = fields.Contains("name") ? "nullif(t.name,'')" : "NULL";
        string project = fields.Contains("cwd") ? "t.cwd" : "NULL";
        string parent = join ? "e.parent_thread_id" : "NULL";
        string status = join && edges.Contains("status") ? "e.status" : "NULL";
        return $"SELECT t.id,t.rollout_path,substr(coalesce({name},{title},'未命名会话'),1,60),{project},{parent},{status} FROM threads t"+
            (join ? " LEFT JOIN thread_spawn_edges e ON t.id=e.child_thread_id" : "")+
            (fields.Contains("updated_at") ? " ORDER BY t.updated_at DESC" : "");
    }

    public static List<Meta> Read(string? directory=null)
    {
        string home = directory ?? DataHome(Environment.GetEnvironmentVariable("CODEX_HOME"));
        var list = new List<Meta>();
        var seen = new HashSet<string>(StringComparer.Ordinal);
        var path = IndexPath(home);
        // The index may contain both the junction and resolved paths after relocation.
        string? target = new DirectoryInfo(home).ResolveLinkTarget(true)?.FullName;
        if (target!=null && (Path.GetPathRoot(target)?.Length!=3 || target[1]!=':')) target=null;
        var rc = sqlite3_open_v2(Encoding.UTF8.GetBytes(path + "\0"), out var db, 1, 0);
        try
        {
            if (rc != 0) throw new CatalogIssue("会话索引无法打开，请检查本地目录的读取权限");
            if (sqlite3_prepare_v2(db, Encoding.UTF8.GetBytes(Query(db) + "\0"), -1, out var s, 0) != 0)
                throw new CatalogIssue("会话索引暂不可用，稍后会自动重试");
            try
            {
                string Get(int i) => Marshal.PtrToStringUTF8(sqlite3_column_text(s, i)) ?? "";
                while ((rc = sqlite3_step(s)) == 100)
                {
                    string? file = SessionFile(home,Get(1)) ?? (target==null ? null : SessionFile(target,Get(1)));
                    string id = Get(0);
                    if (file == null || id.Length == 0 || !seen.Add(id)) continue;
                    list.Add(new(id, file, Get(2).Replace('\n',' ').Replace('\r',' '), Path.GetFileName(Get(3)), Get(4), Get(5)));
                }
                if (rc != 101) throw new CatalogIssue("索引读取中断，稍后会自动重试");
            }
            finally { sqlite3_finalize(s); }
            return list;
        }
        finally { if (db != 0) sqlite3_close(db); }
    }
}
sealed class CatalogIssue(string message) : IOException(message);

class Route
{
    // 从计划任务启动时，Windows 不会把普通日志目录映射到应用包缓存。
    internal static string[] LogFiles(string local,int process)
    {
        var packaged=Path.Combine(local,"Packages","OpenAI.Codex_2p2nqsd0c76g0","LocalCache","Local");
        var files=new List<FileInfo>();
        foreach(var baseDir in new[]{packaged,local})
        {
            var dir=new DirectoryInfo(Path.Combine(baseDir,"Codex","Logs"));
            try
            {
                if(dir.Exists)files.AddRange(dir.EnumerateFiles($"codex-desktop-*-{process}-t0-*.log",SearchOption.AllDirectories));
            }
            catch(IOException){ }
            catch(UnauthorizedAccessException){ }
        }
        return files.OrderByDescending(f=>f.LastWriteTimeUtc)
            .DistinctBy(f=>f.Name,StringComparer.OrdinalIgnoreCase)
            .Take(6).Reverse().Select(f=>f.FullName).ToArray();
    }
    readonly Dictionary<string, long> offsets = [];
    readonly Dictionary<string, (string stamp, string id)> windows = [];
    string focus = "", focusStamp = "";
    int pid;
    DateTime scan;
    string[] paths = [];
    static readonly Regex Owner = new(@"ownerRoutePath=(\S+) windowId=(\d+)");
    static readonly Regex Focus = new(@"rendererWindowAppearance=primary rendererWindowFocused=true rendererWindowId=(\d+)");
    public void Take(string line)
    {
        if (line.Length < 24) return;
        string stamp = line[..24];
        if (line.Contains("IAB_LIFECYCLE received browser sidebar owner sync "))
        {
            var m = Owner.Match(line);
            if (m.Success)
            {
                string win = m.Groups[2].Value, path = m.Groups[1].Value;
                if (!windows.TryGetValue(win, out var old) || string.CompareOrdinal(stamp, old.stamp) >= 0)
                    windows[win] = (stamp, path.StartsWith("/local/") && Guid.TryParseExact(path[7..].Split('/', '?', '#')[0], "D", out var id) ? id.ToString() : "");
            }
        }
        if (line.Contains("rendererWindowFocused=true") && string.CompareOrdinal(stamp, focusStamp) >= 0)
        {
            var m = Focus.Match(line); if (m.Success) { focus = m.Groups[1].Value; focusStamp = stamp; }
        }
    }
    public string Current => windows.TryGetValue(focus, out var v) ? v.id : focus == "" && windows.Count == 1 ? windows.Values.First().id : "";
    public string Read(int process)
    {
        if (pid != process) { pid = process; focus = focusStamp = ""; windows.Clear(); offsets.Clear(); scan = default; }
        if (process == 0) return "";
        if (DateTime.Now >= scan)
        {
            scan = DateTime.Now.AddSeconds(6);
            paths=LogFiles(Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData),pid);
        }
        foreach (string file in paths)
        {
            if(!File.Exists(file)){scan=default;continue;}
            using var stream = new FileStream(file, FileMode.Open, FileAccess.Read, FileShare.ReadWrite | FileShare.Delete);
            var off = offsets.GetValueOrDefault(file); if (stream.Length == off) continue;
            if (off < stream.Length) stream.Position = off;
            offsets[file] = Lines.Read(stream, Take, false);
        }
        return Current;
    }
}
record Frame(string Active, Snapshot? Current, int Indexed, string Issue);

class Engine
{
    readonly Route route = new();
    Ledger? ledger;
    ContextIndex? index;
    DateTime nextScan;
    List<Meta> catalog = [];
    string previous = "";
    public volatile Frame View = new("", null, 0, "正在读取本机会话");

    public void Step(int pid)
    {
        string id = route.Read(pid);
        bool switched = id != previous;
        if (switched || nextScan <= DateTime.UtcNow)
        {
            catalog = Catalog.Read();
            nextScan = DateTime.UtcNow.AddSeconds(10);
        }
        previous = id;
        var meta = catalog.Find(item => item.Id == id);
        if (meta == null)
        {
            ledger = null;
            index = null;
            Publish(new(id, null, catalog.Count, ""));
            return;
        }

        var file = new FileInfo(meta.File);
        if (!file.Exists)
        {
            ledger = null;
            index = null;
            Publish(new(id, null, catalog.Count, "当前会话的本地记录不可用"));
            return;
        }

        var current = View.Current;
        if (ledger == null || ledger.Info.Id != id || ledger.Info.File != meta.File || ledger.Offset > file.Length)
        {
            ledger = new(meta);
            index = null;
            current = null;
        }

        bool metadataChanged = ledger.Info != meta;
        ledger.Info = meta;
        bool advanced = file.Length != ledger.Offset && ledger.Poll();
        if (advanced || metadataChanged || current == null)
        {
            var next = ledger.Freeze();
            if (current?.Breakdown != null && current.Latest == next.Latest)
                next = next with { Breakdown = current.Breakdown };
            current = next;
        }

        index ??= new ContextIndex(meta);
        if (index.Offset != ledger.Offset || current.Breakdown == null && index.Result != null)
        {
            try
            {
                var parts = index.Read(current, ledger.Offset);
                if (current.Breakdown != parts) current = current with { Breakdown = parts };
            }
            catch (Exception ex) when (ex is IOException or UnauthorizedAccessException)
            {
                index = null;
            }
        }
        Publish(new(id, current, catalog.Count, ""));
    }

    void Publish(Frame frame)
    {
        if (View != frame) View = frame;
    }

    public async Task Watch(int pid, CancellationToken token)
    {
        while (!token.IsCancellationRequested)
        {
            try { Step(pid); }
            catch (Exception ex)
            {
                string message = ex switch
                {
                    CatalogIssue => ex.Message,
                    UnauthorizedAccessException => "没有读取会话的权限，请检查本地目录",
                    IOException => "本地记录正在被占用，稍后会自动重试",
                    _ => "暂时无法读取会话，稍后会自动重试"
                };
                Publish(new("", null, catalog.Count, message));
            }
            await Task.Delay(1050, token);
        }
    }
}
