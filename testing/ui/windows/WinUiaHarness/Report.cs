using System.Diagnostics;
using System.Text.Encodings.Web;
using System.Text.Json;

namespace WinUiaHarness;

/// What a check exercised. Written next to every check, so nobody mistakes one kind for another.
public static class Kind
{
    /// The real YapUI.exe or yap.exe window, through the UI Automation client.
    public const string Uia = "live_windows_uia";
    /// The real yap.exe process, through its pipes, files and the clipboard.
    public const string Daemon = "live_win32_daemon";
    /// The same, with a WAV file in place of the microphone.
    public const string InjectedAudio = "injected_wav_fixture";
}

public sealed class CheckFailedException(string message) : Exception(message);

public sealed class Checks
{
    public List<object> Items { get; } = [];
    public bool Failed { get; private set; }

    public bool That(string kind, string name, bool passed, string detail = "")
    {
        Items.Add(new { name, status = passed ? "passed" : "failed", kind, detail });
        Failed |= !passed;
        if (!passed) Console.WriteLine($"           {name}: {detail}");
        return passed;
    }

    public bool Equal<T>(string kind, string name, T actual, T expected) =>
        That(kind, name, EqualityComparer<T>.Default.Equals(actual, expected), $"got <{actual}>, expected <{expected}>");

    /// For something without which the rest of the case can't run.
    public void Require(string kind, string name, bool passed, string detail = "")
    {
        if (!That(kind, name, passed, detail)) throw new CheckFailedException(name);
    }
}

/// Collects results in the format of testing/gate/report.py.
public sealed class Report
{
    // Transcripts stay readable, and the file is never embedded in HTML.
    private static readonly JsonSerializerOptions Options =
        new() { WriteIndented = true, Encoder = JavaScriptEncoder.UnsafeRelaxedJsonEscaping };

    private readonly List<object> _results = [];

    public string UiMode { get; set; } = "none";

    /// Runs one case. `onFailure` describes the state of the window for the log.
    public bool Run(string id, Action<Checks> body, Func<string>? onFailure = null)
    {
        var checks = new Checks();
        var clock = Stopwatch.StartNew();
        try
        {
            body(checks);
            if (checks.Items.Count == 0) checks.That(Kind.Daemon, "checked something", false, "the case made no checks");
        }
        catch (CheckFailedException)
        {
            // Already recorded.
        }
        catch (Exception e)
        {
            checks.That(Kind.Daemon, "completed", false, $"{e.GetType().Name}: {e.Message}{Environment.NewLine}{e.StackTrace}");
        }
        string detail = "";
        if (checks.Failed && onFailure is not null)
        {
            try { detail = onFailure(); }
            catch (Exception e) { detail = $"no diagnostics: {e.Message}"; }
        }
        _results.Add(new
        {
            id,
            status = checks.Failed ? "failed" : "passed",
            seconds = Math.Round(clock.Elapsed.TotalSeconds, 2),
            detail,
            checks = checks.Items,
        });
        Console.WriteLine($"  {(checks.Failed ? "failed" : "passed"),-8} {id} ({clock.Elapsed.TotalSeconds:0.0} s)");
        if (detail != "") Console.WriteLine(detail);
        return !checks.Failed;
    }

    public void Write(string path) => File.WriteAllText(path, JsonSerializer.Serialize(new
    {
        platform = "windows",
        suite = "ui",
        ui_mode = UiMode,
        audio_mode = Kind.InjectedAudio,
        results = _results,
    }, Options));
}

public static class Wait
{
    /// The first value that isn't null or false, or null after the timeout.
    public static T? For<T>(Func<T?> read, double seconds = 10)
    {
        var clock = Stopwatch.StartNew();
        while (true)
        {
            try
            {
                if (read() is { } value and not false) return value;
            }
            catch (System.Windows.Automation.ElementNotAvailableException)
            {
                // The control was replaced while it was being read. Look again.
            }
            if (clock.Elapsed.TotalSeconds > seconds) return default;
            Thread.Sleep(50);
        }
    }

    public static bool Until(Func<bool> condition, double seconds = 10) => For<object>(() => condition() ? true : null, seconds) is not null;
}
