using System.Diagnostics;
using System.IO.Pipes;
using System.Text;
using System.Text.Json;
using System.Text.Json.Nodes;

namespace WinUiaHarness;

/// One isolated yap.exe, driven through its test control pipe. See windows/yap-win/src/test_control.rs.
public sealed class Daemon : IDisposable
{
    private readonly string _name = $"yap-uia-{Environment.ProcessId}-{Interlocked.Increment(ref _count)}";
    private static int _count;
    private readonly string _events;

    public string DataFolder { get; } = Directory.CreateTempSubdirectory("yap-uia-").FullName;
    public string HistoryFolder => Path.Combine(DataFolder, "history");
    public Process Process { get; }

    public Daemon(string exe, string cloudUrl, string audioFolder, JsonObject config, IEnumerable<string> history)
    {
        _events = Path.Combine(DataFolder, "events.jsonl");
        File.WriteAllText(Path.Combine(DataFolder, "config.json"), config.ToJsonString());
        Directory.CreateDirectory(HistoryFolder);
        int day = 1;
        foreach (var text in history)
            File.WriteAllText(Path.Combine(HistoryFolder, $"2026-01-{day++:00}_10-00-00.txt"), text);

        var start = new ProcessStartInfo(exe) { UseShellExecute = false, WorkingDirectory = Path.GetDirectoryName(exe) };
        var environment = start.Environment;
        environment["YAP_DATA_DIR"] = DataFolder;
        environment["YAP_MUTEX_NAME"] = _name;
        environment["YAP_PIPE_NAME"] = _name;
        environment["YAP_TEST_EVENT_LOG"] = _events;
        environment["YAP_TEST_AUDIO_WAV"] = Path.Combine(audioFolder, "context_continuation.wav");
        environment["YAP_SPEECH_ENDPOINT"] = $"{cloudUrl}/s3web/prod/streaming/channel";
        environment["YAP_UPDATE_API_URL"] = $"{cloudUrl}/releases/latest";
        environment["YAP_LOCAL_ASR_BASE_URL"] = $"{cloudUrl}/models";
        Process = Process.Start(start) ?? throw new InvalidOperationException("yap.exe didn't start");
    }

    /// Sends a command and returns the reply. Throws if the app rejects it.
    public JsonNode Send(string command, JsonObject? fields = null)
    {
        fields ??= [];
        fields["cmd"] = command;
        using var pipe = new NamedPipeClientStream(".", $"{_name}.control", PipeDirection.InOut);
        try
        {
            pipe.Connect(10_000);
        }
        catch (TimeoutException) when (Process.HasExited)
        {
            throw new InvalidOperationException($"yap.exe exited with code 0x{Process.ExitCode:x}");
        }
        pipe.Write(Encoding.UTF8.GetBytes(fields.ToJsonString() + "\n"));
        using var reader = new StreamReader(pipe, new UTF8Encoding(false));
        var reply = JsonNode.Parse(reader.ReadLine() ?? throw new EndOfStreamException("no reply"))!;
        if (!reply["ok"]!.GetValue<bool>()) throw new InvalidOperationException($"{command}: {reply["error"]}");
        return reply;
    }

    public string State => Send("status")["state"]!.GetValue<string>();

    public JsonNode Config => Send("get_config")["config"]!;

    public bool ConfigFlag(string name) => Config[name]!.GetValue<bool>();

    public void SetConfig(string name, JsonNode value) =>
        Send("set_config", new JsonObject { ["config"] = new JsonObject { [name] = value } });

    public List<JsonNode> Events(params string[] names)
    {
        if (!File.Exists(_events)) return [];
        // yap.exe still has it open for writing.
        using var stream = new FileStream(_events, FileMode.Open, FileAccess.Read, FileShare.ReadWrite | FileShare.Delete);
        var text = new StreamReader(stream).ReadToEnd();
        return text[..(text.LastIndexOf('\n') + 1)]
            .Split('\n', StringSplitOptions.RemoveEmptyEntries)
            .Select(line => JsonNode.Parse(line)!)
            .Where(e => names.Contains(e["event"]!.GetValue<string>()))
            .ToList();
    }

    /// Texts on disk, newest first.
    public List<string> History() => Directory.GetFiles(HistoryFolder, "2*.txt")
        .OrderByDescending(Path.GetFileNameWithoutExtension, StringComparer.Ordinal)
        .Select(File.ReadAllText)
        .ToList();

    /// The companion that this instance started, if it is running.
    public Process? Companion() => Process.GetProcessesByName("YapUI").FirstOrDefault(p => Native.ParentOf(p.Id) == Process.Id);

    public string LogTail()
    {
        var log = Path.Combine(DataFolder, "yap.log");
        if (!File.Exists(log)) return "";
        using var stream = new FileStream(log, FileMode.Open, FileAccess.Read, FileShare.ReadWrite);
        return string.Join('\n', new StreamReader(stream).ReadToEnd().Split('\n').TakeLast(8));
    }

    public void Dispose()
    {
        try { Send("quit"); } catch { /* Killed below. */ }
        if (!Process.WaitForExit(8_000)) Process.Kill(entireProcessTree: true);
        try { Directory.Delete(DataFolder, recursive: true); } catch (IOException) { } catch (UnauthorizedAccessException) { }
    }
}

public sealed class Cloud(string controlUrl)
{
    private readonly HttpClient _client = new(new HttpClientHandler { UseProxy = false });

    public void Reset() =>
        _client.PostAsync($"{controlUrl}/__control/reset", new StringContent("{}")).GetAwaiter().GetResult().EnsureSuccessStatusCode();
}
