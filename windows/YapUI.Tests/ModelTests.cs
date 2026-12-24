using System.Text.Json;
using Microsoft.UI.Xaml;

namespace YapUI.Tests;

public static class ModelTests
{
    private static ServerMessage GoldenState() =>
        JsonSerializer.Deserialize<ServerMessage>(Check.File("Golden", "state.json"))!;

    private static ModelRowItem Row(string status, string? error = null, double progress = 0, bool selected = false)
    {
        var row = new ModelRowItem("m");
        row.Update(new IpcModel { Id = "m", Name = "Model", Status = status, Error = error, Progress = progress }, selected);
        return row;
    }

    public static void Register(Suite suite)
    {
        suite.Add("state: settings from yap.exe", () =>
        {
            var config = GoldenState().Config;
            Check.Equal("parakeet-v3", config.TranscriptionModel);
            Check.Equal("parakeet-v2", config.FallbackModel);
            Check.That(config.HasCompletedOnboarding && config.OfflineFallbackEnabled && config.ConfirmDelete, "flags");
            Check.That(!config.UsesCloud, "on-device model");
            Check.Equal("Right Ctrl", config.PushToTalk!.DisplayString());
            Check.Equal("Ctrl+Space", config.HandsFree!.DisplayString());
            Check.Equal("Ctrl+Alt+V", config.PasteLast.DisplayString());
        });
        suite.Add("state: history from yap.exe", () =>
        {
            var state = GoldenState();
            var entry = state.History.Single();
            Check.Equal("naïve 日本語 😀", entry.Text);
            Check.Equal("2026-10-06_14-03-22 clip.wav 2026-10-06 14:03 Today",
                $"{entry.Id} {entry.AudioPath} {entry.DateKey} {entry.TimeString} {entry.DayName}");
            Check.That(entry.HasAudio, "has audio");
            Check.Equal(entry.Id, state.PlayingId);
        });
        suite.Add("state: models from yap.exe", () =>
        {
            var models = GoldenState().Models;
            Check.Equal("cohere-transcribe-2-nano parakeet-ultra parakeet-v3 parakeet-v2", string.Join(" ", models.Select(m => m.Id)));
            Check.Equal(ModelStatus.Downloading, models[2].Status);
            Check.Equal(0.5, models[2].Progress);
            Check.That(models.All(m => m.Name != "" && m.SizeLabel != "" && m.License != "" && m.FolderPath != ""), "labels");
        });
        suite.Add("state: the rest from yap.exe", () =>
        {
            var state = GoldenState();
            Check.Equal("state", state.Type);
            Check.Equal("available 9.9.9 notes", $"{state.UpdateState.Kind} {state.UpdateState.Version} {state.UpdateState.Notes}");
            Check.Equal("Desk mic", state.Devices.Single(d => d.IsDefault).Name);
            Check.Equal("downloading 0.25", FormattableString.Invariant($"{state.CleanupState} {state.CleanupProgress}"));
            Check.That(state.LaunchAtLogin, "launch at login");
            Check.Equal("1.2.3", state.Version);
        });
        suite.Add("state: every field that yap.exe sends is read", () =>
        {
            using var golden = JsonDocument.Parse(Check.File("Golden", "state.json"));
            using var again = JsonDocument.Parse(JsonSerializer.Serialize(GoldenState()));
            Compare("", golden.RootElement, again.RootElement);
        });
        suite.Add("config: survives a round trip", () =>
        {
            var config = GoldenState().Config;
            var json = JsonSerializer.Serialize(config);
            Check.Equal(json, JsonSerializer.Serialize(config.Clone()), "clone");
            Check.Equal(json, JsonSerializer.Serialize(JsonSerializer.Deserialize<AppConfig>(json)), "round trip");
            Check.That(!json.Contains("Chord") && !json.Contains("UsesCloud"), "computed fields stay out");
        });
        suite.Add("config: a clone is independent", () =>
        {
            var config = new AppConfig();
            var clone = config.Clone();
            clone.PushToTalk!.VkCode = 1;
            clone.ConfirmDelete = false;
            Check.Equal(0xA3, (int)config.PushToTalk!.VkCode);
            Check.That(config.ConfirmDelete, "confirm delete");
        });
        suite.Add("config: disabled shortcuts stay null", () =>
        {
            var config = JsonSerializer.Deserialize<AppConfig>("""{"push_to_talk":null,"hands_free":null}""")!;
            Check.That(config.PushToTalk is null && config.HandsFree is null && config.Clone().HandsFree is null, "null");
        });

        (ushort Vk, uint Modifiers, bool Only, string Expected)[] shortcuts =
        [
            (0xA3, 0, true, "Right Ctrl"),
            (0, ShortcutBinding.ModCtrl | ShortcutBinding.ModShift, true, "Ctrl+Shift"),
            (0x70, ShortcutBinding.ModWin, false, "Win+F1"),
            (0x41, ShortcutBinding.ModAlt | ShortcutBinding.ModShift, false, "Alt+Shift+A"),
            (0xE8, 0, false, "Key 0xE8"),
        ];
        foreach (var (vk, modifiers, only, expected) in shortcuts)
            suite.Add($"shortcut: {expected}", () => Check.Equal(expected,
                new ShortcutBinding { VkCode = vk, Modifiers = modifiers, IsModifierOnly = only }.DisplayString()));

        suite.Add("model row: not downloaded", () =>
        {
            var row = Row(ModelStatus.NotDownloaded);
            Check.Equal(Visibility.Visible, row.DownloadVisibility);
            Check.Equal(Visibility.Collapsed, row.ErrorVisibility);
            Check.Equal("Download and use Model", row.AccessibleName);
        });
        suite.Add("model row: downloading", () =>
        {
            var row = Row(ModelStatus.Downloading, progress: 0.259);
            Check.Equal("Downloading… 25%", row.ProgressText);
            Check.Equal(Visibility.Visible, row.ProgressVisibility);
            Check.Equal(Visibility.Collapsed, row.DownloadVisibility);
        });
        suite.Add("model row: failed", () =>
        {
            var row = Row(ModelStatus.Failed, error: "No connection");
            Check.Equal("No connection Retry", $"{row.ErrorText} {row.DownloadLabel}");
            Check.Equal(Visibility.Visible, row.ErrorVisibility);
        });
        suite.Add("model row: a failed delete shows its error", () =>
            Check.Equal(Visibility.Visible, Row(ModelStatus.Downloaded, error: "in use").ErrorVisibility));
        suite.Add("model row: in use", () =>
        {
            var row = Row(ModelStatus.Downloaded, selected: true);
            Check.Equal("Model, in use", row.AccessibleName);
            Check.Equal(Visibility.Visible, row.MenuVisibility);
        });
        suite.Add("model row: Yap Cloud needs no download", () =>
        {
            var row = new ModelRowItem(IpcModel.CloudId);
            Check.That(row.IsReady && row.Name == "Yap Cloud", row.Name);
        });
        suite.Add("model row: only changes notify", () =>
        {
            var model = new IpcModel { Name = "Model" };
            var row = new ModelRowItem("m");
            row.Update(model, false);
            int changes = 0;
            row.PropertyChanged += (_, _) => changes++;
            row.Update(model, false);
            Check.Equal(0, changes, "changes");
            row.Update(model, true);
            Check.That(changes > 0, "selection must notify");
        });
        suite.Add("history row: names that UI Automation finds", () =>
        {
            var entry = new IpcHistoryEntry { Text = "Deploy it.", TimeString = "14:03" };
            Check.Equal("14:03 Deploy it.", HistoryRowItem.FromEntry(entry, false, false, null).ToString());
            Check.Equal("Today", HistoryRowItem.Header("Today", true).ToString());
        });
        suite.Add("history row: copy and play states notify", () =>
        {
            var row = HistoryRowItem.FromEntry(new IpcHistoryEntry(), false, false, null);
            var changed = new List<string?>();
            row.PropertyChanged += (_, e) => changed.Add(e.PropertyName);
            row.IsCopied = true;
            row.IsPlaying = true;
            row.IsPlaying = true;
            Check.Equal("IsCopied CopyGlyph CopyTooltip IsPlaying PlayGlyph PlayTooltip", string.Join(" ", changed));
        });
    }

    /// Everything in `expected` must also be in `actual`, with the same value.
    private static void Compare(string path, JsonElement expected, JsonElement actual)
    {
        Check.Equal(expected.ValueKind, actual.ValueKind, path);
        switch (expected.ValueKind)
        {
            case JsonValueKind.Object:
                foreach (var property in expected.EnumerateObject())
                {
                    Check.That(actual.TryGetProperty(property.Name, out var value), $"{path}.{property.Name} is ignored");
                    Compare($"{path}.{property.Name}", property.Value, value);
                }
                break;
            case JsonValueKind.Array:
                Check.Equal(expected.GetArrayLength(), actual.GetArrayLength(), path);
                for (int i = 0; i < expected.GetArrayLength(); i++)
                    Compare($"{path}[{i}]", expected[i], actual[i]);
                break;
            case JsonValueKind.Number:
                Check.Equal(expected.GetDouble(), actual.GetDouble(), path);
                break;
            default:
                Check.Equal(expected.ToString(), actual.ToString(), path);
                break;
        }
    }
}
