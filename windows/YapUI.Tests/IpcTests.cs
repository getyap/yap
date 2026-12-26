using System.IO.Pipes;
using System.Text;
using System.Text.Json;

namespace YapUI.Tests;

/// Runs the real IpcClient against a real named pipe that stands in for yap.exe.
public static class IpcTests
{
    /// Shorter than the limit of Suite, which can't tell what a test was waiting for.
    private static readonly TimeSpan StepTimeout = TimeSpan.FromSeconds(8);
    private static int _pipes;

    /// Every test has its own, so a client that is still shutting down can't reach the next test's pipe.
    private static string NewPipeName() => $"yap-ui-tests-{Environment.ProcessId}-{Interlocked.Increment(ref _pipes)}";

    private static async Task Step(string what, Task task)
    {
        try
        {
            await task.WaitAsync(StepTimeout);
        }
        catch (TimeoutException)
        {
            throw new TimeoutException($"stalled for {StepTimeout.TotalSeconds:0} s at: {what}");
        }
    }

    private static async Task<T> Step<T>(string what, Task<T> task)
    {
        await Step(what, (Task)task);
        return await task;
    }

    private sealed class Daemon(string pipeName) : IAsyncDisposable
    {
        // The buffer sizes are those of yap.exe (tokio's default). .NET's default is 0, and on Windows
        // a write to such a pipe only finishes once the other end reads: `await send(); await read();`
        // then never gets to the read. Unix sockets always buffer, so Linux doesn't show it.
        private readonly NamedPipeServerStream _pipe =
            new(pipeName, PipeDirection.InOut, 1, PipeTransmissionMode.Byte, PipeOptions.Asynchronous, 65536, 65536);
        private StreamReader? _reader;

        public async Task AcceptAsync()
        {
            await Step("accept", _pipe.WaitForConnectionAsync());
            _reader = new StreamReader(_pipe, new UTF8Encoding(false));
        }

        public async Task<string?> ReadAsync(string what) =>
            await Step($"yap.exe reading {what}", _reader!.ReadLineAsync());

        public async Task ExpectGetStateAsync() =>
            Check.Equal("""{"type":"get_state"}""", await ReadAsync("get_state"), "first message");

        public Task SendAsync(string line) =>
            Step($"yap.exe sending {line[..Math.Min(line.Length, 60)]}", _pipe.WriteAsync(Encoding.UTF8.GetBytes(line + "\n")).AsTask());

        public ValueTask DisposeAsync() => _pipe.DisposeAsync();
    }

    private static async Task WithConnection(Func<Daemon, IpcClient, Task> test)
    {
        var pipeName = NewPipeName();
        await using var daemon = new Daemon(pipeName);
        using var client = new IpcClient(pipeName);
        client.Start();
        await daemon.AcceptAsync();
        await daemon.ExpectGetStateAsync();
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
            Check.Equal("naïve 日本語 😀", (await Step("StateReceived", received.Task)).History.Single().Text);
            Check.That(client.HasReceivedState && client.LatestState.Version == "1.2.3", "latest state");
        }));

        suite.Add("ipc: reuses omitted history and clears an explicit empty list", () => WithConnection(async (daemon, client) =>
        {
            var states = System.Threading.Channels.Channel.CreateUnbounded<StateSnapshot>();
            client.StateReceived += state => states.Writer.TryWrite(state);

            await daemon.SendAsync("""{"type":"state","history":[{"id":"1","text":"dictated text"}]}""");
            var first = await Step("first state", states.Reader.ReadAsync().AsTask());

            await daemon.SendAsync("""{"type":"state","playing_id":"1"}""");
            var playback = await Step("playback state", states.Reader.ReadAsync().AsTask());
            Check.That(ReferenceEquals(first.History, playback.History), "unchanged history list");
            Check.Equal("dictated text", playback.History.Single().Text);
            Check.Equal("1", playback.PlayingId);

            await daemon.SendAsync("""{"type":"state","history":[]}""");
            var cleared = await Step("history cleared", states.Reader.ReadAsync().AsTask());
            Check.Equal(0, cleared.History.Count);
        }));

        suite.Add("ipc: a malformed line doesn't stop later ones", () => WithConnection(async (daemon, client) =>
        {
            var target = new TaskCompletionSource<string>(TaskCreationOptions.RunContinuationsAsynchronously);
            client.NavigateReceived += name => target.TrySetResult(name);
            await daemon.SendAsync("{broken");
            await daemon.SendAsync("");
            await daemon.SendAsync("""{"type":"unknown"}""");
            await daemon.SendAsync("""{"type":"navigate","target":"models"}""");
            Check.Equal("models", await Step("NavigateReceived", target.Task));
        }));

        suite.Add("ipc: close", () => WithConnection(async (daemon, client) =>
        {
            var closed = new TaskCompletionSource(TaskCreationOptions.RunContinuationsAsynchronously);
            client.CloseReceived += () => closed.TrySetResult();
            await daemon.SendAsync("""{"type":"close"}""");
            await Step("CloseReceived", closed.Task);
        }));

        suite.Add("ipc: reports a disconnect and connects again", async () =>
        {
            var pipeName = NewPipeName();
            using var client = new IpcClient(pipeName);
            var lost = new TaskCompletionSource(TaskCreationOptions.RunContinuationsAsynchronously);
            client.DaemonDisconnected += () => lost.TrySetResult();
            await using (var daemon = new Daemon(pipeName))
            {
                client.Start();
                await daemon.AcceptAsync();
                await daemon.ExpectGetStateAsync();
            }
            await Step("DaemonDisconnected", lost.Task);
            await using var restarted = new Daemon(pipeName);
            await restarted.AcceptAsync();
            await restarted.ExpectGetStateAsync();
        });

        suite.Add("ipc: disposing the client closes the connection", () => WithConnection(async (daemon, client) =>
        {
            await Step("YapUI sending check_updates", client.SendCheckUpdatesAsync());
            client.Dispose();
            Check.Equal("""{"type":"check_updates"}""", await daemon.ReadAsync("the last message"), "sent before closing");
            Check.Equal(null, await daemon.ReadAsync("the end of the stream"), "after closing");
        }));

        suite.Add("ipc: sending without a connection does nothing", async () =>
        {
            using var client = new IpcClient(NewPipeName());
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
            for (int i = 0; i < sends.Length; i++)
            {
                var previous = sent[^1].GetProperty("type").GetString();
                var what = $"message {i + 1} of {sends.Length}, after {previous}";
                // Like yap.exe, which always has a read waiting.
                var read = daemon.ReadAsync(what);
                await Step($"YapUI sending {what}", sends[i]());
                sent.Add(JsonSerializer.Deserialize<JsonElement>(await read ?? throw new EndOfStreamException(what)));
            }
            var actual = JsonSerializer.Serialize(sent, new JsonSerializerOptions { WriteIndented = true });
            if (Environment.GetEnvironmentVariable("YAP_UPDATE_GOLDEN") is { Length: > 0 } folder)
                File.WriteAllText(Path.Combine(folder, "client_messages.json"), actual + "\n");
            using var golden = JsonDocument.Parse(Check.File("Golden", "client_messages.json"));
            Check.Equal(JsonSerializer.Serialize(golden.RootElement), JsonSerializer.Serialize(sent), "messages");
        }));
    }
}
