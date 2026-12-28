global using System.Windows;
global using System.Windows.Controls;
global using System.Windows.Media;
global using System.Windows.Input;
using Microsoft.Win32;
namespace CodexPulse;
static class UI
{
    public static bool Dark;
    public static string Bg=>Dark?"#181A1E":"#F2F2F3";
    public static string Surface=>Dark?"#23262C":"#FFFFFF";
    public static string Ink=>Dark?"#F5F6FA":"#101115";
    public static string Muted=>Dark?"#BDC3CF":"#494A54";
    public static string Line=>Dark?"#393E47":"#E9E9EC";
    public static string Hover=>Dark?"#323741":"#F4F4F5";
    public static string Accent=>Dark?"#8DBFFF":"#186CD5";
    public static string SelectedFill=>Dark?"#253E5B":"#E7F1FF";
    public static string Teal=>Dark?"#5CDBA4":"#09814D";
    public static string Amber=>Dark?"#F8BE6F":"#A95B05";
    public static string Red=>Dark?"#FF898A":"#C53542";
    static readonly FontFamily Chinese=new("Microsoft YaHei UI, Microsoft YaHei");
    // 表格与指标统一使用系统字族的原生字重，按当前显示器的 DPI 排字。
    internal static readonly FontFamily ReadingFace=new("Segoe UI, Microsoft YaHei UI");
    public static bool IsDark(string mode)
    {
        if(mode!="自动")return mode=="深色";
        try{
            return Registry.GetValue(@"HKEY_CURRENT_USER\Software\Microsoft\Windows\CurrentVersion\Themes\Personalize", "AppsUseLightTheme", 1) is 0;
        }
        catch(Exception e) when(e is UnauthorizedAccessException or IOException or System.Security.SecurityException){return false;}
    }
    static readonly Dictionary<string, SolidColorBrush> brushes = [];
    public static SolidColorBrush B(string c)
    {
        if (!brushes.TryGetValue(c, out var b)) { b = new((Color)ColorConverter.ConvertFromString(c)); b.Freeze(); brushes[c] = b; }
        return b;
    }
    public static TextBlock T(string value, double size = 13, string? color = null, bool bold = false, string? tip = null)
    {
        var t = new TextBlock { Text = value, FontSize = size, Foreground = B(color ?? Ink), TextTrimming = TextTrimming.CharacterEllipsis, VerticalAlignment = VerticalAlignment.Center, ToolTip = tip };
        bool latin=value.All(ch=>ch<128 || ch is '≈' or '×' or '—');
        t.FontFamily=latin?ReadingFace:Chinese;
        t.FontWeight=bold ? (latin && size<14?FontWeights.SemiBold:FontWeights.Bold) : FontWeights.Normal;
        TextOptions.SetTextFormattingMode(t,TextFormattingMode.Ideal);
        TextOptions.SetTextRenderingMode(t,TextRenderingMode.Grayscale);
        System.Windows.Documents.Typography.SetNumeralAlignment(t, FontNumeralAlignment.Tabular); return t;
    }
    public static Border Box(UIElement child, string? color = null, double pad = 12, double radius = 12, bool edge = false)
    {
        return new() { Background = B(color ?? Surface), CornerRadius = new(radius), Padding = new(pad), Child = child, BorderBrush = B(Line), BorderThickness = new(edge ? 1 : 0) };
    }
    public static StackPanel Stack(params UIElement[] elements)
    {
        var p = new StackPanel(); foreach (var e in elements) p.Children.Add(e); return p;
    }
    public static StackPanel Row(params UIElement[] elements)
    {
        var p = Stack(elements); p.Orientation = Orientation.Horizontal; return p;
    }
    public static Border Gap(double h = 10) => new() { Height = h, Width = h };
    public static Grid Cells(params (double w, UIElement child)[] cells)
    {
        var g = new Grid();
        foreach (var (w, e) in cells)
        {
            g.ColumnDefinitions.Add(new() { Width = w > 0 ? new(w) : w < 0 ? new(-w, GridUnitType.Star) : GridLength.Auto });
            Grid.SetColumn(e, g.Children.Count); g.Children.Add(e);
        }
        return g;
    }
    public static Grid Pair(UIElement left, UIElement right) => Cells((-1, left), (0, right));
    public static System.Windows.Shapes.Path Icon(string path,string? color=null)=>new(){
        Data=Geometry.Parse(path),Width=16,Height=16,Stroke=B(color??Ink),StrokeThickness=1.45,
        StrokeStartLineCap=PenLineCap.Round,StrokeEndLineCap=PenLineCap.Round,StrokeLineJoin=PenLineJoin.Round,
        HorizontalAlignment=HorizontalAlignment.Center,VerticalAlignment=VerticalAlignment.Center
    };
    public static string K(double n) => n >= 1e9 ? $"{n / 1e9:0.##}B" : n >= 1e6 ? $"{n / 1e6:0.##}M" : n >= 1000 ? $"{n / 1000:0.#}k" : $"{n:0}";
    public static string Recorded(long total,int missing){
        if(missing==0)return K(total);
        if(total<=0)return "—";
        // 下界只能向下截断，不能把已知的 1,999 写成至少 2k。
        long unit=total>=1_000_000_000?10_000_000:total>=1_000_000?10_000:total>=1_000?100:1;
        return "≥"+K(total/unit*unit);
    }
    public static TextBlock H(string text) => T(text,13.25,Ink,true);
    public static string ModelName(string name) => string.IsNullOrEmpty(name)?"未知模型":
        name.Replace("gpt-", "GPT-").Replace("-astra", " Astra").Replace("-sol", " Sol")
            .Replace("-terra"," Terra").Replace("-luna"," Luna");
    public static string Level(string effort)=>effort switch{
        ""=>"未记录","xhigh"=>"XHigh","persistent"=>"持续",
        _=>char.ToUpperInvariant(effort[0])+effort[1..]
    };
    public static string ProfileName(ModelProfile p,bool compact=false)
    {
        string model=ModelName(p.Model);
        if(compact && model.StartsWith("GPT-"))model=model[4..];
        return $"{model} ({Level(p.Effort)})";
    }
    public static string Model(Snapshot? s,bool compact=false)
    {
        var profile=s?.Started!=null?s.ActiveProfile:s?.Latest?.Profile;
        return profile is {} p?ProfileName(p,compact):"Codex";
    }
}
