using System.Diagnostics;
using System.Text.Json.Nodes;
using System.Windows.Automation;
using WinUiaHarness;

// Drives the real app through UI Automation. Each case starts from what the one before left open, as
// a person would go through the app: first run, tabs, search, settings, dictation, delete, close.

var options = args.Chunk(2).ToDictionary(pair => pair[0].TrimStart('-'), pair => pair[1]);
string yap = options["yap"], cloudUrl = options["cloud-url"], audio = options["audio"], output = options["output"];
string[] history =
[
    "Do not run --force without 3 backups at 10.30.",
    "Let's meet on Wednesday.",
    "And then deploy it.",
];
const string dictated = "And then deploy it.";

var report = new Report();
int exitCode = 1;
// The UI Automation client must not run on a thread that also owns windows.
var worker = new Thread(() =>
{
    try
    {
        Run();
        exitCode = 0;
    }
    catch (Exception e)
    {
        report.Run("harness", checks => checks.That(Kind.Daemon, "completed", false, e.ToString()));
    }
    report.Write(output);
});
worker.SetApartmentState(ApartmentState.MTA);
worker.Start();
worker.Join();
return exitCode;

void Run()
{
    using var target = new TargetWindow();
    // Without Yap: if these fail, the machine is the problem.
    if (!report.Run("desktop_is_interactive", checks =>
    {
        target.Clipboard = "warm-up";
        target.Focus();
        Native.Press(Keys.ControlKey, Keys.V);
        checks.That(Kind.Uia, "a plain Ctrl+V reaches the target window", Wait.Until(() => target.Text == "warm-up", 10), target.Text);
    })) return;
    report.Run("target_has_text_pattern", checks =>
        checks.Equal(Kind.Uia, "the target exposes its text through UI Automation", target.UiaText(), "warm-up"));

    new Cloud(options["control-url"]).Reset();
    var config = new JsonObject
    {
        ["has_completed_onboarding"] = false,
        ["mute_media_while_dictating"] = false,
        ["smart_context_formatting"] = true,
        ["confirm_delete"] = true,
        ["offline_fallback_enabled"] = false,
    };
    using var daemon = new Daemon(yap, cloudUrl, audio, config, history);
    AppWindow? main = null;

    string Diagnose() => string.Join('\n', new[]
    {
        daemon.Companion() is { } companion ? $"YapUI.exe is running (pid {companion.Id})" : "YapUI.exe is not running",
        daemon.LogTail(),
        main?.Describe() ?? "",
    });

    report.Run("winui_onboarding", checks => Onboarding(daemon, checks), Diagnose);
    report.Run("winui_main_window", checks => main = MainWindow(daemon, checks), Diagnose);
    if (main is null)
    {
        // The failed results above stay in the report. This only tells how much of the app still works.
        report.UiMode = "live_windows_uia_fallback_win32";
        report.Run("dictation_smart_context_paste", checks => Dictation(daemon, target, null, checks), Diagnose);
        report.Run("win32_fallback_window", checks => FallbackWindow(checks), Diagnose);
        return;
    }
    report.UiMode = "live_windows_uia_winui3";
    report.Run("winui_navigation", checks => Navigation(main, checks), Diagnose);
    report.Run("winui_history_search", checks => Search(main, checks), Diagnose);
    report.Run("winui_settings", checks => Settings(daemon, main, checks), Diagnose);
    report.Run("dictation_smart_context_paste", checks => Dictation(daemon, target, main, checks), Diagnose);
    report.Run("winui_delete_asks_first", checks => Delete(daemon, main, checks), Diagnose);
    report.Run("winui_close", checks => Close(daemon, main, checks), Diagnose);
}

void Onboarding(Daemon daemon, Checks checks)
{
    var companion = Wait.For(daemon.Companion, 20);
    checks.Require(Kind.Uia, "yap.exe starts YapUI.exe on the first run", companion is not null);
    var window = Wait.For(() => AppWindow.Find(companion!.Id, "OnboardingGetStarted"), 30);
    checks.Require(Kind.Uia, "the welcome window opens", window is not null,
        companion!.HasExited ? $"YapUI.exe exited with code 0x{companion.ExitCode:x}" : "YapUI.exe runs but shows no window");
    checks.That(Kind.Uia, "it has a box to try dictation in", window!.ById("OnboardingSandbox") is not null);
    checks.That(Kind.Uia, "it offers the settings", window.ById("OnboardingOpenSettings") is not null);
    var used = AppWindow.Activate(window.Need("OnboardingGetStarted"));
    checks.That(Kind.Uia, "Get Started completes onboarding",
        Wait.Until(() => daemon.ConfigFlag("has_completed_onboarding")), used);
    checks.That(Kind.Uia, "YapUI.exe exits with its last window", companion.WaitForExit(15_000));
}

AppWindow MainWindow(Daemon daemon, Checks checks)
{
    var reply = daemon.Send("open_window", new JsonObject { ["tab"] = "history" });
    checks.Equal(Kind.Daemon, "yap.exe opens the WinUI window", reply["ui"]!.GetValue<string>(), "winui3");
    var companion = Wait.For(daemon.Companion, 20);
    checks.Require(Kind.Uia, "YapUI.exe runs", companion is not null);
    var window = Wait.For(() => AppWindow.Find(companion!.Id, "NavHistory"), 30);
    checks.Require(Kind.Uia, "the main window opens", window is not null,
        companion!.HasExited ? $"YapUI.exe exited with code 0x{companion.ExitCode:x}" : "YapUI.exe runs but shows no window");
    foreach (var id in new[] { "NavHistory", "NavModels", "NavSettings", "NavAbout", "HistorySearchBox", "HistoryList" })
        checks.That(Kind.Uia, $"{id} is in the automation tree", window!.WaitById(id, 5) is not null);
    checks.That(Kind.Uia, "the saved transcripts are listed",
        Wait.Until(() => history.All(text => window!.Rows("HistoryList").Any(row => row.Contains(text)))),
        string.Join(" | ", window!.Rows("HistoryList")));
    return window;
}

void Navigation(AppWindow main, Checks checks)
{
    // Each tab, and a control that is only there while the tab is selected.
    (string Tab, string Content)[] tabs =
        [("NavModels", "OfflineFallbackCombo"), ("NavSettings", "ConfirmDeleteToggle"), ("NavAbout", "AboutVersion"), ("NavHistory", "HistorySearchBox")];
    foreach (var (tab, content) in tabs)
    {
        checks.That(Kind.Uia, $"{content} is hidden before {tab}", main.ById(content) is null);
        var used = AppWindow.Activate(main.Need(tab));
        checks.That(Kind.Uia, $"{tab} shows {content}", main.WaitById(content, 5) is not null, used);
        if (tab == "NavModels")
        {
            foreach (var model in new[] { "cloud", "parakeet-v3", "ModelsCleanupToggle" })
                checks.That(Kind.Uia, $"the Models tab has {model}", main.WaitById(model, 5) is not null);
        }
    }
}

void Search(AppWindow main, Checks checks)
{
    AppWindow.Activate(main.Need("NavHistory"));
    var box = main.Need("HistorySearchBox");
    var used = AppWindow.SetText(box, "dply");
    bool filtered = Wait.Until(() => Transcripts(main).SequenceEqual([dictated]), 5);
    checks.That(Kind.Uia, "a partial word finds one transcript", filtered, $"{used}: {string.Join(" | ", main.Rows("HistoryList"))}");
    AppWindow.SetText(box, "zzzz");
    checks.That(Kind.Uia, "no match says so",
        Wait.Until(() => main.ById("HistoryEmptyTitle")?.Current.Name == "No matching transcriptions", 5));
    AppWindow.SetText(box, "");
    checks.That(Kind.Uia, "clearing it lists everything again", Wait.Until(() => Transcripts(main).Count == history.Length, 5));
}

/// The rows that are transcripts, without the time or the headings between days.
List<string> Transcripts(AppWindow main) => main.Rows("HistoryList")
    .Where(row => row.Length > 6 && row[2] == ':' && row[5] == ' ')
    .Select(row => row[6..])
    .ToList();

void Settings(Daemon daemon, AppWindow main, Checks checks)
{
    AppWindow.Activate(main.Need("NavSettings"));
    var toggle = main.Need("ConfirmDeleteToggle");
    checks.Equal(Kind.Uia, "shows the saved setting", AppWindow.IsOn(toggle), true);
    AppWindow.Toggle(toggle);
    checks.That(Kind.Uia, "turning it off reaches yap.exe", Wait.Until(() => !daemon.ConfigFlag("confirm_delete"), 5));
    daemon.SetConfig("confirm_delete", true);
    checks.That(Kind.Uia, "a change in yap.exe reaches the window", Wait.Until(() => AppWindow.IsOn(toggle) == true, 5));
    foreach (var id in new[] { "CleanupToggle", "SmartContextToggle", "MuteToggle", "SoundsToggle", "AutostartToggle", "MicrophoneCombo" })
        checks.That(Kind.Uia, $"{id} has a name for screen readers", main.ById(id)?.Current.Name is { Length: > 0 });
}

void Dictation(Daemon daemon, TargetWindow target, AppWindow? main, Checks checks)
{
    const string clipboard = "précieux 日本語";
    int saved = daemon.History().Count, pastes = daemon.Events("paste_done").Count;
    if (main is not null) AppWindow.Activate(main.Need("NavHistory"));
    target.Clipboard = clipboard;
    target.SetText("said that");
    target.Focus();
    int held;
    using (var contender = new ClipboardContender(() => target.Text != "said that"))
    {
        daemon.Send("start_recording");
        checks.Equal(Kind.InjectedAudio, "recording", daemon.State, "recording");
        Thread.Sleep(400);
        daemon.Send("stop_recording");
        checks.Require(Kind.InjectedAudio, "pasted", Wait.Until(() => daemon.Events("paste_done").Count > pastes, 20),
            string.Join('\n', daemon.Events("paste_failed", "transcribe_failed", "record_failed")));
        contender.Dispose();
        held = contender.TimesHeld;
    }
    var paste = daemon.Events("paste_done").Last()["data"]!;
    checks.Equal(Kind.Uia, "yap.exe read the text before the cursor", paste["context_before"]?.GetValue<string>(), "said that");
    checks.Equal(Kind.InjectedAudio, "the document", target.Text, "said that and then deploy it.");
    checks.That(Kind.InjectedAudio, "the history keeps the original",
        Wait.Until(() => daemon.History() is { } all && all.Count == saved + 1 && all[0] == dictated, 5), string.Join(" | ", daemon.History()));
    checks.Equal(Kind.InjectedAudio, "the clipboard is restored", target.Clipboard, clipboard);
    checks.That(Kind.InjectedAudio, "another program really fought for the clipboard", held >= 3, $"held {held} times");
    if (main is not null)
        checks.That(Kind.Uia, "the open window lists the new transcript", Wait.Until(() => Transcripts(main).Count == saved + 1, 5),
            string.Join(" | ", main.Rows("HistoryList")));
}

void Delete(Daemon daemon, AppWindow main, Checks checks)
{
    int before = daemon.History().Count;
    AppWindow.Activate(main.Need("NavHistory"));
    foreach (var (button, left) in new[] { ("CloseButton", before), ("PrimaryButton", before - 1) })
    {
        var row = main.Need("HistoryList")
            .FindAll(TreeScope.Descendants, new PropertyCondition(AutomationElement.ControlTypeProperty, ControlType.ListItem))
            .Cast<AutomationElement>().First(item => item.Current.Name.Contains(dictated));
        ((SelectionItemPattern)row.GetCurrentPattern(SelectionItemPattern.Pattern)).Select();
        Native.SetForegroundWindow(main.Element.Current.NativeWindowHandle);
        row.SetFocus();
        Native.Press(Keys.Delete);
        checks.Require(Kind.Uia, $"asks before deleting ({button})", main.WaitById(button, 5) is not null);
        checks.Equal(Kind.Daemon, "nothing is deleted yet", daemon.History().Count, before);
        AppWindow.Activate(main.Need(button));
        Wait.Until(() => main.ById(button) is null, 5);
        checks.That(Kind.Uia, button == "CloseButton" ? "Cancel keeps it" : "Delete removes it",
            Wait.Until(() => daemon.History().Count == left, 5), $"{daemon.History().Count} left");
    }
}

void Close(Daemon daemon, AppWindow main, Checks checks)
{
    var companion = daemon.Companion();
    checks.Require(Kind.Uia, "YapUI.exe still runs", companion is not null);
    main.Close();
    checks.That(Kind.Uia, "closing the window ends YapUI.exe", companion!.WaitForExit(15_000));
    checks.That(Kind.Daemon, "yap.exe keeps running", !daemon.Process.HasExited && daemon.State == "idle");
    checks.That(Kind.Daemon, "yap.exe noticed", Wait.Until(() => !daemon.Send("status")["window_open"]!.GetValue<bool>(), 5));
}

/// The built-in window that yap.exe shows when YapUI.exe is missing.
void FallbackWindow(Checks checks)
{
    var folder = Directory.CreateTempSubdirectory("yap-uia-win32-").FullName;
    foreach (var file in Directory.GetFiles(Path.GetDirectoryName(yap)!))
        File.Copy(file, Path.Combine(folder, Path.GetFileName(file)));
    try
    {
        var config = new JsonObject { ["has_completed_onboarding"] = true };
        using var daemon = new Daemon(Path.Combine(folder, "yap.exe"), cloudUrl, audio, config, history);
        var reply = daemon.Send("open_window", new JsonObject { ["tab"] = "history" });
        checks.Equal(Kind.Daemon, "yap.exe opens its built-in window", reply["ui"]!.GetValue<string>(), "win32");
        // Win32 controls have their dialog ID as AutomationId: IDC_HIST_LIST and IDC_HIST_SEARCH.
        var window = Wait.For(() => AppWindow.Find(daemon.Process.Id, "202"), 10);
        checks.Require(Kind.Uia, "the window is in the automation tree", window is not null);
        checks.Equal(Kind.Uia, "it lists the transcripts", window!.Rows("202").Count, history.Length);
        AppWindow.SetText(window.Need("201"), "Wednesday");
        checks.That(Kind.Uia, "its search filters", Wait.Until(() => window.Rows("202").Count == 1, 5), string.Join(" | ", window.Rows("202")));
    }
    finally
    {
        try { Directory.Delete(folder, recursive: true); } catch (IOException) { } catch (UnauthorizedAccessException) { }
    }
}
