using System.IO.Pipes;
using System.Text;
using System.Text.Json;

namespace YapUI;

public sealed class IpcClient : IDisposable
{
    private const string DefaultPipeName = "io.github.mohiwalla.yap.ui";

    /// yap.exe sets `YAP_PIPE_NAME` for a companion that belongs to an isolated test instance.
    public IpcClient() : this(Environment.GetEnvironmentVariable("YAP_PIPE_NAME"))
    {
    }

    internal IpcClient(string? pipeName) => _pipeName = ResolvePipeName(pipeName);

    internal static string ResolvePipeName(string? configured)
    {
        const string prefix = @"\\.\pipe\";
        var name = configured?.Trim() ?? "";
        if (name.StartsWith(prefix, StringComparison.Ordinal)) name = name[prefix.Length..];
        return name.Length > 0 ? name : DefaultPipeName;
    }

    private readonly string _pipeName;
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
        // Read here: by the time the task runs, Dispose() may have disposed _cts.
        var ct = _cts.Token;
        _ = Task.Run(() => RunLoopAsync(ct));
    }

    private async Task RunLoopAsync(CancellationToken ct)
    {
        while (!ct.IsCancellationRequested)
        {
            try
            {
                using var pipe = new NamedPipeClientStream(
                    ".",
                    _pipeName,
                    PipeDirection.InOut,
                    PipeOptions.Asynchronous);

                await pipe.ConnectAsync(2500, ct);

                var utf8NoBom = new UTF8Encoding(false);
                using var reader = new StreamReader(pipe, utf8NoBom, false, 32768, leaveOpen: true);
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
            var msg = JsonSerializer.Deserialize<ServerMessage>(json);
            switch (msg?.Type)
            {
                case "state":
                    msg.ReuseHistoryFrom(LatestState);
                    LatestState = msg;
                    HasReceivedState = true;
                    StateReceived?.Invoke(msg);
                    break;
                case "navigate":
                    if (msg.Target is { } target)
                    {
                        NavigateReceived?.Invoke(target);
                    }
                    break;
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

    /// Has yap.exe write the recording to `destPath` as a standard WAV that any player opens.
    public Task SendExportAudioAsync(string id, string destPath) =>
        SendObjectAsync(new { type = "export_audio", id, dest_path = destPath });

    public Task SendDownloadModelAsync(string id, bool selectWhenReady) =>
        SendObjectAsync(new { type = "download_model", id, select_when_ready = selectWhenReady });

    public Task SendCancelModelDownloadAsync(string id) =>
        SendObjectAsync(new { type = "cancel_model_download", id });

    public Task SendDeleteModelAsync(string id) =>
        SendObjectAsync(new { type = "delete_model", id });

    public Task SendCancelCleanupDownloadAsync() =>
        SendRawAsync("{\"type\":\"cancel_cleanup_download\"}");

    public Task SendDeleteCleanupModelAsync() =>
        SendRawAsync("{\"type\":\"delete_cleanup_model\"}");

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
        // _writeLock is deliberately not disposed: a send still in flight when the window closes
        // would throw ObjectDisposedException from Release() into an async void click handler.
    }
}
