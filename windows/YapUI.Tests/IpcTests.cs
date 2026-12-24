using System.IO.Pipes;
using System.Text;
using System.Text.Json;

namespace YapUI.Tests;

/// Runs the real IpcClient against a real named pipe that stands in for yap.exe.
public static class IpcTests
{
    public static readonly string PipeName = $"yap-ui-tests-{Environment.ProcessId}";

    private sealed class Daemon : IAsyncDisposable
    {
        private readonly NamedPipeServerStream _pipe =
            new(PipeName, PipeDirection.InOut, 1, PipeTransmissionMode.Byte, PipeOptions.Asynchronous);
        private StreamReader? _reader;

        public async Task AcceptAsync()
        {
            await _pipe.WaitForConnectionAsync();
            _reader = new StreamReader(_pipe, new UTF8Encoding(false));
        }

        public async Task<string> ReadAsync() => await _reader!.ReadLineAsync() ?? throw new EndOfStreamException();

        public async Task SendAsync(string line) => await _pipe.WriteAsync(Encoding.UTF8.GetBytes(line + "\n"));

        public ValueTask DisposeAsync() => _pipe.DisposeAsync();
    }

    private static async Task WithConnection(Func<Daemon, IpcClient, Task> test)
    {
        await using var daemon = new Daemon();
        using var client = new IpcClient();
        client.Start();
        await daemon.AcceptAsync();
        Check.Equal("""{"type":"get_state"}""", await daemon.ReadAsync(), "first message");
        await test(daemon, client);
    }

    public static void Register(Suite suite)
    {
        suite.Add("ipc: the pipe name can be overridden", () =>
        {
            const string normal = "io.github.mohiwalla.yap.ui";
            Check.Equal(normal, IpcClient.ResolvePipeName(null));
            Check.Equal(normal, IpcClient.ResolvePipeName("  "));
            Check.Equal("yap-test", IpcClient.ResolvePipeName("yap-test"));
            Check.Equal("yap-test", IpcClient.ResolvePipeName(@"\\.\pipe\yap-test"));
        });

        suite.Add("ipc: receives the state that yap.exe sends", () => WithConnection(async (daemon, client) =>
        {
            var received = new TaskCompletionSource<StateSnapshot>(TaskCreationOptions.RunContinuationsAsynchronously);
            client.StateReceived += state => received.TrySetResult(state);
            using var golden = JsonDocument.Parse(Check.File("Golden", "state.json"));
            await daemon.SendAsync(JsonSerializer.Serialize(golden.RootElement));
            Check.Equal("naïve 日本語 😀", (await received.Task).History.Single().Text);
            Check.That(client.HasReceivedState && client.LatestState.Version == "1.2.3", "latest state");
        }));

        suite.Add("ipc: a malformed line doesn't stop later ones", () => WithConnection(async (daemon, client) =>
        {
            var target = new TaskCompletionSource<string>(TaskCreationOptions.RunContinuationsAsynchronously);
            client.NavigateReceived += name => target.TrySetResult(name);
            await daemon.SendAsync("{broken");
            await daemon.SendAsync("");
            await daemon.SendAsync("""{"type":"unknown"}""");
            await daemon.SendAsync("""{"type":"navigate","target":"models"}""");
            Check.Equal("models", await target.Task);
        }));

        suite.Add("ipc: close", () => WithConnection(async (daemon, client) =>
        {
            var closed = new TaskCompletionSource(TaskCreationOptions.RunContinuationsAsynchronously);
            client.CloseReceived += () => closed.TrySetResult();
            await daemon.SendAsync("""{"type":"close"}""");
            await closed.Task;
        }));

        suite.Add("ipc: reports a disconnect and connects again", async () =>
        {
            using var client = new IpcClient();
            var lost = new TaskCompletionSource(TaskCreationOptions.RunContinuationsAsynchronously);
            client.DaemonDisconnected += () => lost.TrySetResult();
            await using (var daemon = new Daemon())
            {
                client.Start();
                await daemon.AcceptAsync();
                await daemon.ReadAsync();
            }
            await lost.Task;
            await using var restarted = new Daemon();
            await restarted.AcceptAsync();
            Check.Equal("""{"type":"get_state"}""", await restarted.ReadAsync());
        });

        suite.Add("ipc: sending without a connection does nothing", async () =>
        {
            using var client = new IpcClient();
            await client.SendCheckUpdatesAsync();
        });

        // The Rust tests parse the same file, so each message is one that yap.exe understands.
        suite.Add("ipc: sends exactly the messages yap.exe understands", () => WithConnection(async (daemon, client) =>
        {
            Func<Task>[] sends =
            [
                () => client.SendConfigAsync(new AppConfig { HandsFree = null, FallbackModel = "parakeet-v2" }),
                () => client.SendShortcutCaptureAsync(true),
                () => client.SendRefreshDevicesAsync(),
                () => client.SendPlayAudioAsync(@"C:\clip.wav"),
                () => client.SendStopAudioAsync(),
                () => client.SendCopyTextAsync("naïve \"日本語\"\n😀"),
                () => client.SendDeleteHistoryAsync("2026-10-06_14-03-22"),
                () => client.SendExportAudioAsync("2026-10-06_14-03-22", @"C:\out.wav"),
                () => client.SendDownloadModelAsync("parakeet-v3", true),
                () => client.SendCancelModelDownloadAsync("parakeet-v3"),
                () => client.SendDeleteModelAsync("parakeet-v3"),
                () => client.SendCancelCleanupDownloadAsync(),
                () => client.SendDeleteCleanupModelAsync(),
                () => client.SendCheckUpdatesAsync(),
                () => client.SendInstallUpdateAsync(),
                () => client.SendLaunchAtLoginAsync(true),
                () => client.SendCompleteOnboardingAsync(false),
            ];
            var sent = new List<JsonElement> { JsonSerializer.Deserialize<JsonElement>("""{"type":"get_state"}""") };
            foreach (var send in sends)
            {
                await send();
                sent.Add(JsonSerializer.Deserialize<JsonElement>(await daemon.ReadAsync()));
            }
            var actual = JsonSerializer.Serialize(sent, new JsonSerializerOptions { WriteIndented = true });
            if (Environment.GetEnvironmentVariable("YAP_UPDATE_GOLDEN") is { Length: > 0 } folder)
                File.WriteAllText(Path.Combine(folder, "client_messages.json"), actual + "\n");
            using var golden = JsonDocument.Parse(Check.File("Golden", "client_messages.json"));
            Check.Equal(JsonSerializer.Serialize(golden.RootElement), JsonSerializer.Serialize(sent), "messages");
        }));
    }
}
