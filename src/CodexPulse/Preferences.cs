namespace CodexPulse;

sealed class Preferences
{
    public string Theme { get; set; } = "自动";
    public bool Overlay { get; set; } = true;
    public bool LiveText { get; set; } = true;
    public int ComposerOffset { get; set; }

    static readonly string FileName = Path.Combine(AppContext.BaseDirectory, "preferences.json");
    string? destination;
    Task<bool> pendingWrite = Task.FromResult(true);
    internal bool Saved { get; private set; }

    internal static Preferences Parse(string json)
    {
        var prefs = JsonSerializer.Deserialize<Preferences>(json) ?? new();
        if (prefs.Theme is not ("浅色" or "深色" or "自动")) prefs.Theme = "自动";
        prefs.ComposerOffset = Math.Clamp(prefs.ComposerOffset, 0, 16384);
        using var document = JsonDocument.Parse(json);
        if (document.RootElement.ValueKind == JsonValueKind.Object &&
            document.RootElement.TryGetProperty("Harness", out var legacyMode) && legacyMode.ValueKind == JsonValueKind.False)
            prefs.ComposerOffset = 0;
        return prefs;
    }

    // A saved file identifies an existing installation, even when created by a prior version.
    internal static bool TryInitialize(string? path = null)
    {
        path ??= FileName;
        return !File.Exists(path) && Write(new(), path, overwrite: false);
    }

    public static Preferences Load()
    {
        try
        {
            var prefs = Parse(File.ReadAllText(FileName));
            prefs.destination = FileName;
            prefs.Saved = true;
            return prefs;
        }
        catch (Exception error) when (error is IOException or UnauthorizedAccessException or JsonException)
        {
            return new() { destination = FileName };
        }
    }

    public Task<bool> SaveAsync()
    {
        if (destination == null) return Task.FromResult(true);
        var snapshot = (Preferences)MemberwiseClone();
        pendingWrite = pendingWrite.ContinueWith(_ => Write(snapshot, destination), TaskScheduler.Default);
        return pendingWrite;
    }

    public void Flush() => pendingWrite.GetAwaiter().GetResult();

    static bool Write(Preferences snapshot, string destination, bool overwrite = true)
    {
        string pending = $"{destination}.{Guid.NewGuid():N}.tmp";
        try
        {
            File.WriteAllText(pending, JsonSerializer.Serialize(snapshot));
            File.Move(pending, destination, overwrite);
            return true;
        }
        catch (Exception error) when (error is IOException or UnauthorizedAccessException)
        {
            try { File.Delete(pending); }
            catch (Exception) { }
            return false;
        }
    }
}
