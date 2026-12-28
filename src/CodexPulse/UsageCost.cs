namespace CodexPulse;

// https://developers.openai.com/api/docs/pricing，2026-12-18 的 Standard 文本费率。
// 先逐请求判断上下文档位，再合计未舍入的金额。历史记录不提供实际账单或服务档位。
static class UsageCost
{
    readonly record struct Rates(decimal Input, decimal Cached, decimal Output);
    static readonly Dictionary<string, Rates> Prices = new(StringComparer.OrdinalIgnoreCase)
    {
        ["gpt-6.3-astra"] = new(8, .40m, 40),
        ["gpt-6.2-astra"] = new(8, .40m, 40),
        ["gpt-6.2-sol"] = new(2, .10m, 10),
        ["gpt-6.1-sol"] = new(2, .10m, 10),
        ["gpt-6.1-terra"] = new(1, .05m, 5),
        ["gpt-6-astra"] = new(10, 1, 50),
        ["gpt-6-sol"] = new(2, .20m, 10),
        ["gpt-6-luna"] = new(.10m, .01m, .50m),
        ["gpt-5.6-sol"] = new(5, .50m, 30),
        ["gpt-5.6-terra"] = new(2, .20m, 12),
        ["gpt-5.6-luna"] = new(.20m, .02m, 1.20m),
        ["gpt-5.5"] = new(5, .50m, 30),
        ["gpt-5.4"] = new(2.50m, .25m, 15)
    };

    public static decimal? Weight(string model, Usage u)
    {
        if(!u.HasOutput || !u.CacheKnown || !Prices.TryGetValue(model,out var r) || u.Output<0)
            return null;
        // 这些模型超过阈值后整次请求按长上下文计价，阈值包含缓存。
        bool extended=u.Input>272_000;
        decimal input=(u.Input-u.Cached)*r.Input+u.Cached*r.Cached;
        decimal cost=input*(extended?2:1)+u.Output*r.Output*(extended?1.5m:1);
        return cost/1_000_000m;
    }
}
