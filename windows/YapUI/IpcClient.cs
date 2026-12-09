using System.IO.Pipes;
using System.Text;
using System.Text.Json;

namespace YapUI;

public sealed class IpcClient : IDisposable
{
    private const string PipeName = "io.github.mohiwalla.yap.ui";

    private readonly CancellationTokenSource _cts = new();
    private readonly SemaphoreSlim _writeLock = new(1, 1);
    private NamedPipeClientStream? _pipe;
    private StreamWriter? _writer;
    private bool _disposed;

    public event Action<StateSnapshot>? StateReceived;
    public event Action<string>? NavigateReceived;
    public event Action? CloseReceived;
    public event Action? DaemonDisconnected;

    public StateSnapshot LatestState { get; private set; } = new();
    public bool HasReceivedState { get; private set; }

    public void Start()
    {
        _ = Task.Run(() => RunLoopAsync(_cts.Token));
    }

    private async Task RunLoopAsync(CancellationToken ct)
    {
        while (!ct.IsCancellationRequested)
        {
            try
            {
                using var pipe = new NamedPipeClientStream(
                    ".",
                    PipeName,
                    PipeDirection.InOut,
                    PipeOptions.Asynchronous);

                await pipe.ConnectAsync(2500, ct);

                var utf8NoBom = new UTF8Encoding(false);
                using var reader = new StreamReader(pipe, utf8NoBom, false, 4096, leaveOpen: true);
                using var writer = new StreamWriter(pipe, utf8NoBom, 4096, leaveOpen: true)
                {
                    AutoFlush = true,
                    NewLine = "\n"
                };

                await _writeLock.WaitAsync(ct);
                try
                {
                    _pipe = pipe;
                    _writer = writer;
                }
                finally
                {
                    _writeLock.Release();
                }

                await SendRawAsync("{\"type\":\"get_state\"}");

                while (!ct.IsCancellationRequested && pipe.IsConnected)
                {
                    var line = await reader.ReadLineAsync(ct);
                    if (line is null) break;
                    if (string.IsNullOrWhiteSpace(line)) continue;
                    DispatchMessage(line);
                }

                // Pipe connected previously and hit EOF — daemon exited or restarted.
                if (!ct.IsCancellationRequested)
                {
                    DaemonDisconnected?.Invoke();
                }
            }
            catch (OperationCanceledException)
            {
                break;
            }
            catch
            {
                // Daemon may not be running yet (e.g. standalone preview launch); retry gently.
            }
            finally
            {
                await _writeLock.WaitAsync(CancellationToken.None);
                try
                {
                    _writer = null;
                    _pipe = null;
                }
                finally
                {
                    _writeLock.Release();
                }
            }

            try { await Task.Delay(700, ct); } catch { break; }
        }
    }

    private void DispatchMessage(string json)
    {
        try
        {
            using var doc = JsonDocument.Parse(json);
            if (!doc.RootElement.TryGetProperty("type", out var typeProp)) return;
            var type = typeProp.GetString();

            switch (type)
            {
                case "state":
                {
                    var snap = JsonSerializer.Deserialize<StateSnapshot>(json);
                    if (snap is not null)
                    {
                        LatestState = snap;
                        HasReceivedState = true;
                        StateReceived?.Invoke(snap);
                    }
                    break;
                }
                case "navigate":
                {
                    if (doc.RootElement.TryGetProperty("target", out var t) && t.GetString() is string target)
                    {
                        NavigateReceived?.Invoke(target);
                    }
                    break;
                }
                case "close":
                    CloseReceived?.Invoke();
                    break;
            }
        }
        catch
        {
            // Ignore malformed messages.
        }
    }

    public Task SendConfigAsync(AppConfig cfg) =>
        SendObjectAsync(new { type = "set_config", config = cfg });

    public Task SendShortcutCaptureAsync(bool capturing) =>
        SendObjectAsync(new { type = "shortcut_capture", capturing });

    public Task SendRefreshDevicesAsync() =>
        SendRawAsync("{\"type\":\"refresh_devices\"}");

    public Task SendPlayAudioAsync(string path) =>
        SendObjectAsync(new { type = "play_audio", path });

    public Task SendStopAudioAsync() =>
        SendRawAsync("{\"type\":\"stop_audio\"}");

    public Task SendCopyTextAsync(string text) =>
        SendObjectAsync(new { type = "copy_text", text });

    public Task SendDeleteHistoryAsync(string id) =>
        SendObjectAsync(new { type = "delete_history", id });

    public Task SendCheckUpdatesAsync() =>
        SendRawAsync("{\"type\":\"check_updates\"}");

    public Task SendInstallUpdateAsync() =>
        SendRawAsync("{\"type\":\"install_update\"}");

    public Task SendLaunchAtLoginAsync(bool enabled) =>
        SendObjectAsync(new { type = "set_launch_at_login", enabled });

    public Task SendCompleteOnboardingAsync(bool openSettings) =>
        SendObjectAsync(new { type = "complete_onboarding", open_settings = openSettings });

    private Task SendObjectAsync(object payload)
    {
        var json = JsonSerializer.Serialize(payload);
        return SendRawAsync(json);
    }

    private async Task SendRawAsync(string json)
    {
        if (_disposed) return;
        await _writeLock.WaitAsync();
        try
        {
            if (_writer is not null && _pipe is { IsConnected: true })
            {
                await _writer.WriteLineAsync(json);
            }
        }
        catch
        {
            // Ignore transient disconnect.
        }
        finally
        {
            _writeLock.Release();
        }
    }

    public void Dispose()
    {
        if (_disposed) return;
        _disposed = true;
        _cts.Cancel();
        _cts.Dispose();
        _writeLock.Dispose();
    }
}
