using System.Collections.ObjectModel;
using System.Diagnostics;
using Microsoft.UI.Composition.SystemBackdrops;
using Microsoft.UI.Text;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Input;
using Microsoft.UI.Xaml.Media;

namespace YapUI;

public sealed partial class MainWindow : Window
{
    private enum ShortcutTarget { PushToTalk, HandsFree, PasteLast }

    private readonly IpcClient _ipc;
    private StateSnapshot _state = new();
    private bool _suppressEvents;
    private ShortcutTarget? _capturingTarget;
    private ShortcutCapture? _shortcutCapture;
    private string? _copiedId;
    private string? _lastPlayingId;
    private string _searchQuery = "";
    private ulong _lastHistoryHash;
    private bool _hasHistoryHash;
    private ulong _lastDevicesHash;
    private bool _hasDevicesHash;
    private readonly ObservableCollection<HistoryRowItem> _historyRows = [];
    private readonly Dictionary<string, HistoryRowItem> _entryRowsById = [];

    public MainWindow(IpcClient ipc, string initialTab)
    {
        _ipc = ipc;
        InitializeComponent();
        HistoryListView.ItemsSource = _historyRows;
        Activated += (_, e) =>
        {
            if (e.WindowActivationState == WindowActivationState.Deactivated)
                StopShortcutCapture();
        };

        SystemBackdrop = new MicaBackdrop { Kind = MicaKind.Base };
        ExtendsContentIntoTitleBar = true;
        SetTitleBar(AppTitleBar);
        WindowHelpers.ConfigureWindow(this, logicalWidth: 500, logicalHeight: 590, resizable: true, maximizable: false);

        var logo = WindowHelpers.LoadAppLogo();
        if (logo is not null)
        {
            TitleBarIcon.Source = logo;
            AboutLogoImage.Source = logo;
        }

        // Work around WinUI 3 SelectorBarItem getting stuck in its pressed/muted visual state
        // when the user presses down on a tab and drags the pointer outside before releasing.
        AttachSelectorBarPointerWorkaround(TabHistory);
        AttachSelectorBarPointerWorkaround(TabSettings);
        AttachSelectorBarPointerWorkaround(TabAbout);

        SelectTab(initialTab);
    }

    private static void AttachSelectorBarPointerWorkaround(SelectorBarItem item)
    {
        item.AddHandler(
            UIElement.PointerExitedEvent,
            new PointerEventHandler((s, _) =>
            {
                if (s is SelectorBarItem sbi) ResetSelectorBarItemVisualState(sbi);
            }),
            handledEventsToo: true);
        item.AddHandler(
            UIElement.PointerCaptureLostEvent,
            new PointerEventHandler((s, _) =>
            {
                if (s is SelectorBarItem sbi) ResetSelectorBarItemVisualState(sbi);
            }),
            handledEventsToo: true);
        item.AddHandler(
            UIElement.PointerCanceledEvent,
            new PointerEventHandler((s, _) =>
            {
                if (s is SelectorBarItem sbi) ResetSelectorBarItemVisualState(sbi);
            }),
            handledEventsToo: true);
    }

    private static void ResetSelectorBarItemVisualState(SelectorBarItem item)
    {
        var desiredCandidates = item.IsSelected
            ? new[] { "SelectedNormal", "Selected", "Normal" }
            : new[] { "UnselectedNormal", "Normal" };

        if (VisualTreeHelper.GetChildrenCount(item) > 0 &&
            VisualTreeHelper.GetChild(item, 0) is FrameworkElement root)
        {
            foreach (var group in VisualStateManager.GetVisualStateGroups(root))
            {
                foreach (var candidate in desiredCandidates)
                {
                    if (group.States.Any(st => st.Name == candidate))
                    {
                        VisualStateManager.GoToState(item, candidate, true);
                        return;
                    }
                }
            }
        }

        // Fallback if template root doesn't expose groups directly.
        foreach (var candidate in desiredCandidates)
        {
            if (VisualStateManager.GoToState(item, candidate, true))
            {
                return;
            }
        }
    }

    public void PrepareForClose()
    {
        StopShortcutCapture();
        // Stops the delayed "Copied" reset from touching rows of a closed window.
        _copiedId = null;
    }

    public void SelectTab(string tab)
    {
        var item = tab switch
        {
            "settings" => TabSettings,
            "about" => TabAbout,
            _ => TabHistory
        };
        NavSelectorBar.SelectedItem = item;
        // Avoid leaving a stray initial keyboard-focus rectangle on the first tab when opening Settings/About.
        RootGrid.Focus(FocusState.Programmatic);
    }

    public void ApplyState(StateSnapshot state)
    {
        _state = state;
        _suppressEvents = true;
        try
        {
            // History empty hint
            var primary = state.Config.PushToTalk?.DisplayString()
                ?? state.Config.HandsFree?.DisplayString()
                ?? "Right Ctrl";
            HistoryEmptyHint.Text = $"Hold {primary} and speak — your dictations will appear here.";

            // Shortcuts
            UpdateShortcutButtons();

            // Microphones — only repopulate when device list or selection actually changed
            // so an open ComboBox dropdown isn't collapsed by unrelated IPC snapshots.
            ulong devicesHash = ComputeDevicesSignature(state);
            if (!_hasDevicesHash || devicesHash != _lastDevicesHash)
            {
                _lastDevicesHash = devicesHash;
                _hasDevicesHash = true;
                MicComboBox.Items.Clear();
                MicComboBox.Items.Add(new ComboBoxItem { Content = "System Default (Auto)", Tag = "" });
                int selectedIndex = 0;
                for (int i = 0; i < state.Devices.Count; i++)
                {
                    var dev = state.Devices[i];
                    var label = dev.IsDefault ? $"{dev.Name} (Default)" : dev.Name;
                    MicComboBox.Items.Add(new ComboBoxItem { Content = label, Tag = dev.Id });
                    if (!string.IsNullOrEmpty(state.Config.SelectedMicId) && dev.Id == state.Config.SelectedMicId)
                    {
                        selectedIndex = i + 1;
                    }
                }
                MicComboBox.SelectedIndex = selectedIndex;
            }

            // Toggles
            MuteToggle.IsOn = state.Config.MuteMediaWhileDictating;
            SoundsToggle.IsOn = state.Config.SoundEffectsEnabled;
            CleanupToggle.IsOn = state.Config.CleanupEnabled;
            CleanupToggle.IsEnabled = state.CleanupStatus != "downloading";
            CleanupDescription.Text = state.CleanupStatus switch
            {
                "downloading" => "Downloading cleanup model…",
                "" => "Removes English fillers and keeps spoken corrections locally after transcription. One-time 27 MB download.",
                _ => state.CleanupStatus
            };
            SmartContextToggle.IsOn = state.Config.SmartContextFormatting;
            AutostartToggle.IsOn = state.LaunchAtLogin;
            ConfirmDeleteToggle.IsOn = state.Config.ConfirmDelete;

            // About & updates
            AboutVersionText.Text = $"Version {state.Version}";
            ApplyUpdateState(state.UpdateState);
        }
        finally
        {
            _suppressEvents = false;
        }

        // Only rebuild virtualized History list when entries or search query actually changed.
        // Playback state changes update only the 1-2 affected rows in O(1) without rebuilding.
        ulong historyHash = ComputeHistorySignature(state, _searchQuery);
        if (!_hasHistoryHash || historyHash != _lastHistoryHash)
        {
            RebuildHistoryList(historyHash);
        }
        else if (_lastPlayingId != state.PlayingId)
        {
            UpdatePlayingRowState(_lastPlayingId, state.PlayingId);
        }
        _lastPlayingId = state.PlayingId;
    }

    private void NavSelectorBar_SelectionChanged(SelectorBar sender, SelectorBarSelectionChangedEventArgs args)
    {
        StopShortcutCapture();
        var tag = (sender.SelectedItem?.Tag as string) ?? "history";

        HistoryPanel.Visibility = tag == "history" ? Visibility.Visible : Visibility.Collapsed;
        SettingsPanel.Visibility = tag == "settings" ? Visibility.Visible : Visibility.Collapsed;
        AboutPanel.Visibility = tag == "about" ? Visibility.Visible : Visibility.Collapsed;

        TitleBarText.Text = tag switch
        {
            "settings" => "Yap — Settings",
            "about" => "Yap — About",
            _ => "Yap — History"
        };
        Title = TitleBarText.Text;
    }

    // ── History Tab ──────────────────────────────────────────────────────────

    private void SearchBox_TextChanged(AutoSuggestBox sender, AutoSuggestBoxTextChangedEventArgs args)
    {
        _searchQuery = sender.Text.Trim();
        RebuildHistoryList(ComputeHistorySignature(_state, _searchQuery));
    }

    // 64-bit FNV-1a, fed one UTF-16 code unit at a time.
    private const ulong FnvOffsetBasis = 14695981039346656037UL;
    private const ulong FnvPrime = 1099511628211UL;

    private static ulong HashValue(ulong hash, uint value) => unchecked((hash ^ value) * FnvPrime);

    private static ulong HashString(ulong hash, string? value)
    {
        // Length prefix keeps adjacent fields from running together ("ab"+"c" vs "a"+"bc").
        hash = HashValue(hash, (uint)(value?.Length ?? 0));
        foreach (char c in value.AsSpan())
            hash = HashValue(hash, c);
        return hash;
    }

    private static ulong ComputeHistorySignature(StateSnapshot state, string query)
    {
        ulong hash = HashString(FnvOffsetBasis, query);
        foreach (var entry in state.History)
        {
            hash = HashString(hash, entry.Id);
            hash = HashValue(hash, (uint)entry.Text.Length);
            hash = HashValue(hash, entry.HasAudio ? 1u : 0u);
        }
        return hash;
    }

    private static ulong ComputeDevicesSignature(StateSnapshot state)
    {
        ulong hash = HashString(FnvOffsetBasis, state.Config.SelectedMicId);
        foreach (var device in state.Devices)
        {
            hash = HashString(hash, device.Id);
            hash = HashString(hash, device.Name);
            hash = HashValue(hash, device.IsDefault ? 1u : 0u);
        }
        return hash;
    }

    private readonly record struct RowKey(bool IsHeader, string Value);

    private static RowKey KeyOf(HistoryRowItem item) =>
        new(item.IsHeader, item.IsHeader ? item.DayTitle : item.Entry?.Id ?? "");

    private void RebuildHistoryList(ulong historyHash)
    {
        _lastHistoryHash = historyHash;
        _hasHistoryHash = true;

        var filtered = string.IsNullOrEmpty(_searchQuery)
            ? _state.History
            : _state.History.Where(e =>
                e.Text.Contains(_searchQuery, StringComparison.OrdinalIgnoreCase) ||
                e.DayName.Contains(_searchQuery, StringComparison.OrdinalIgnoreCase) ||
                e.TimeString.Contains(_searchQuery, StringComparison.OrdinalIgnoreCase)).ToList();

        if (filtered.Count == 0)
        {
            _historyRows.Clear();
            _entryRowsById.Clear();
            HistoryEmptyState.Visibility = Visibility.Visible;
            return;
        }
        HistoryEmptyState.Visibility = Visibility.Collapsed;

        var desired = new List<HistoryRowItem>(filtered.Count + 16);
        string? lastDay = null;
        foreach (var entry in filtered)
        {
            if (entry.DayName != lastDay)
            {
                lastDay = entry.DayName;
                var title = string.IsNullOrEmpty(entry.DayName) ? entry.DateKey : entry.DayName;
                desired.Add(HistoryRowItem.Header(title, desired.Count == 0));
            }

            if (_entryRowsById.TryGetValue(entry.Id, out var existing)
                && existing.Entry is { } oldEntry
                && oldEntry.Text == entry.Text
                && oldEntry.HasAudio == entry.HasAudio)
            {
                existing.IsCopied = _copiedId == entry.Id;
                existing.IsPlaying = _state.PlayingId == entry.Id;
                desired.Add(existing);
            }
            else
            {
                desired.Add(HistoryRowItem.FromEntry(
                    entry,
                    isCopied: _copiedId == entry.Id,
                    isPlaying: _state.PlayingId == entry.Id));
            }
        }

        // Apply minimal in-place diff for small updates (e.g. single prepend or delete)
        // so WinUI's virtualized ListView preserves scroll anchor instead of resetting to top.
        var desiredKeys = new HashSet<RowKey>(desired.Count);
        foreach (var item in desired)
            desiredKeys.Add(KeyOf(item));
        for (int i = _historyRows.Count - 1; i >= 0; i--)
        {
            if (!desiredKeys.Contains(KeyOf(_historyRows[i])))
            {
                _historyRows.RemoveAt(i);
            }
        }

        if (_historyRows.Count == 0)
        {
            foreach (var item in desired)
                _historyRows.Add(item);
        }
        else
        {
            for (int i = 0; i < desired.Count; i++)
            {
                if (i < _historyRows.Count && KeyOf(_historyRows[i]) == KeyOf(desired[i]))
                {
                    if (!ReferenceEquals(_historyRows[i], desired[i]))
                        _historyRows[i] = desired[i];
                }
                else
                {
                    _historyRows.Insert(i, desired[i]);
                }
            }
            while (_historyRows.Count > desired.Count)
                _historyRows.RemoveAt(_historyRows.Count - 1);
        }

        _entryRowsById.Clear();
        foreach (var item in _historyRows)
        {
            if (!item.IsHeader && item.Entry is { } entry)
                _entryRowsById[entry.Id] = item;
        }
    }

    private void UpdatePlayingRowState(string? oldId, string? newId)
    {
        if (oldId is not null && _entryRowsById.TryGetValue(oldId, out var oldRow))
            oldRow.IsPlaying = false;
        if (newId is not null && _entryRowsById.TryGetValue(newId, out var newRow))
            newRow.IsPlaying = true;
    }

    private void SetCopiedRowState(string? newId)
    {
        if (_copiedId is not null && _entryRowsById.TryGetValue(_copiedId, out var oldRow))
            oldRow.IsCopied = false;
        _copiedId = newId;
        if (newId is not null && _entryRowsById.TryGetValue(newId, out var newRow))
            newRow.IsCopied = true;
    }

    private async void HistoryCopyBtn_Click(object sender, RoutedEventArgs e)
    {
        if (sender is not FrameworkElement { Tag: HistoryRowItem { Entry: { } entry } }) return;
        await _ipc.SendCopyTextAsync(entry.Text);
        SetCopiedRowState(entry.Id);
        await Task.Delay(1200);
        if (_copiedId == entry.Id)
            SetCopiedRowState(null);
    }

    private async void HistoryPlayBtn_Click(object sender, RoutedEventArgs e)
    {
        if (sender is not FrameworkElement { Tag: HistoryRowItem { Entry: { } entry } }) return;
        if (_state.PlayingId == entry.Id)
            await _ipc.SendStopAudioAsync();
        else if (entry.HasAudio)
            await _ipc.SendPlayAudioAsync(entry.AudioPath);
    }

    private void HistoryMoreBtn_Click(object sender, RoutedEventArgs e)
    {
        if (sender is not FrameworkElement { Tag: HistoryRowItem { Entry: { } entry } } anchor) return;

        var flyout = new MenuFlyout();

        var copyItem = new MenuFlyoutItem { Text = "Copy text", Icon = new FontIcon { Glyph = "\uE8C8" } };
        copyItem.Click += async (_, _) => await _ipc.SendCopyTextAsync(entry.Text);
        flyout.Items.Add(copyItem);

        var revealItem = new MenuFlyoutItem
        {
            Text = "Reveal in Explorer",
            Icon = new FontIcon { Glyph = "\uE838" },
            IsEnabled = entry.HasAudio
        };
        revealItem.Click += (_, _) =>
        {
            if (entry.HasAudio)
            {
                try { Process.Start("explorer.exe", $"/select,\"{entry.AudioPath}\""); } catch { }
            }
        };
        flyout.Items.Add(revealItem);
        flyout.Items.Add(new MenuFlyoutSeparator());

        var deleteItem = new MenuFlyoutItem { Text = "Delete", Icon = new FontIcon { Glyph = "\uE74D" } };
        deleteItem.Click += async (_, _) => await ConfirmAndDeleteAsync(entry);
        flyout.Items.Add(deleteItem);

        flyout.ShowAt(anchor);
    }

    private async Task ConfirmAndDeleteAsync(IpcHistoryEntry entry)
    {
        if (!_state.Config.ConfirmDelete)
        {
            await _ipc.SendDeleteHistoryAsync(entry.Id);
            return;
        }

        var dlg = new ContentDialog
        {
            XamlRoot = RootGrid.XamlRoot,
            Title = "Delete transcription?",
            Content = "This permanently removes the saved transcript and audio clip.",
            PrimaryButtonText = "Delete",
            CloseButtonText = "Cancel",
            DefaultButton = ContentDialogButton.None,
            PrimaryButtonStyle = (Style)Application.Current.Resources["AccentButtonStyle"],
            CloseButtonStyle = (Style)Application.Current.Resources["DefaultButtonStyle"]
        };

        // Style the Primary "Delete" button with Fluent 2 destructive red while keeping Cancel neutral.
        var destructiveNormal = new SolidColorBrush(Windows.UI.Color.FromArgb(255, 196, 43, 28));
        var destructiveHover = new SolidColorBrush(Windows.UI.Color.FromArgb(255, 178, 36, 23));
        var destructivePressed = new SolidColorBrush(Windows.UI.Color.FromArgb(255, 154, 29, 18));
        var whiteBrush = new SolidColorBrush(Microsoft.UI.Colors.White);
        var whitePressed = new SolidColorBrush(Windows.UI.Color.FromArgb(230, 255, 255, 255));
        var subtleRim = new SolidColorBrush(Windows.UI.Color.FromArgb(24, 255, 255, 255));

        dlg.Resources["AccentButtonBackground"] = destructiveNormal;
        dlg.Resources["AccentButtonBackgroundPointerOver"] = destructiveHover;
        dlg.Resources["AccentButtonBackgroundPressed"] = destructivePressed;
        dlg.Resources["AccentButtonForeground"] = whiteBrush;
        dlg.Resources["AccentButtonForegroundPointerOver"] = whiteBrush;
        dlg.Resources["AccentButtonForegroundPressed"] = whitePressed;
        dlg.Resources["AccentButtonBorderBrush"] = subtleRim;
        dlg.Resources["AccentButtonBorderBrushPointerOver"] = subtleRim;
        dlg.Resources["AccentButtonBorderBrushPressed"] = subtleRim;

        var result = await dlg.ShowAsync();
        if (result == ContentDialogResult.Primary)
        {
            await _ipc.SendDeleteHistoryAsync(entry.Id);
        }
    }

    // ── Settings Tab: Shortcuts ──────────────────────────────────────────────

    private void UpdateShortcutButtons()
    {
        uint modifiers = _shortcutCapture?.Modifiers ?? 0;
        string capturingLabel = modifiers != 0
            ? $"{ShortcutBinding.ModifierMaskDisplay(modifiers)}…"
            : "Press shortcut…";

        PttShortcutBtn.Content = _capturingTarget == ShortcutTarget.PushToTalk
            ? capturingLabel
            : (_state.Config.PushToTalk?.DisplayString() ?? "Disabled");
        HfShortcutBtn.Content = _capturingTarget == ShortcutTarget.HandsFree
            ? capturingLabel
            : (_state.Config.HandsFree?.DisplayString() ?? "Disabled");
        PasteShortcutBtn.Content = _capturingTarget == ShortcutTarget.PasteLast
            ? capturingLabel
            : _state.Config.PasteLast.DisplayString();

        var accent = (Style)Application.Current.Resources["AccentButtonStyle"];
        var normal = (Style)Application.Current.Resources["DefaultButtonStyle"];
        PttShortcutBtn.Style = _capturingTarget == ShortcutTarget.PushToTalk ? accent : normal;
        HfShortcutBtn.Style = _capturingTarget == ShortcutTarget.HandsFree ? accent : normal;
        PasteShortcutBtn.Style = _capturingTarget == ShortcutTarget.PasteLast ? accent : normal;

        ShortcutCaptureHint.Visibility = _capturingTarget is not null ? Visibility.Visible : Visibility.Collapsed;
    }

    private void BeginShortcutCapture(ShortcutTarget target)
    {
        if (_capturingTarget == target)
        {
            StopShortcutCapture();
            return;
        }
        StopShortcutCapture();

        var capture = new ShortcutCapture(
            WinRT.Interop.WindowNative.GetWindowHandle(this),
            allowModifierOnly: target != ShortcutTarget.PasteLast);
        if (!capture.Start(() => DispatcherQueue.TryEnqueue(() => OnShortcutCaptureChanged(capture))))
        {
            capture.Dispose();
            ShortcutCaptureHint.Text = "Couldn’t start shortcut capture.";
            ShortcutCaptureHint.Visibility = Visibility.Visible;
            return;
        }

        _shortcutCapture = capture;
        _capturingTarget = target;
        ShortcutCaptureHint.Text = target == ShortcutTarget.PasteLast
            ? "Press a key or key combination. Press Esc to cancel."
            : "Press a key or combination, or press and release modifiers. Press Esc to cancel.";
        UpdateShortcutButtons();
        _ = _ipc.SendShortcutCaptureAsync(true);
    }

    private void StopShortcutCapture()
    {
        if (_capturingTarget is null) return;
        _shortcutCapture?.Dispose();
        _shortcutCapture = null;
        _capturingTarget = null;
        UpdateShortcutButtons();
        _ = _ipc.SendShortcutCaptureAsync(false);
    }

    private void OnShortcutCaptureChanged(ShortcutCapture capture)
    {
        if (!ReferenceEquals(_shortcutCapture, capture)) return;
        if (!capture.Finished)
        {
            UpdateShortcutButtons();
            return;
        }

        if (capture.Binding is { } binding)
            CommitCapturedShortcut(binding);
        else
            StopShortcutCapture();
    }

    private void CommitCapturedShortcut(ShortcutBinding binding)
    {
        var target = _capturingTarget;
        if (target is null) return;

        var cfg = _state.Config.Clone();
        switch (target.Value)
        {
            case ShortcutTarget.PushToTalk: cfg.PushToTalk = binding; break;
            case ShortcutTarget.HandsFree: cfg.HandsFree = binding; break;
            case ShortcutTarget.PasteLast: cfg.PasteLast = binding; break;
        }
        _state.Config = cfg;
        _ = _ipc.SendConfigAsync(cfg);
        StopShortcutCapture();
    }

    private void PttShortcutBtn_Click(object sender, RoutedEventArgs e) => BeginShortcutCapture(ShortcutTarget.PushToTalk);
    private void HfShortcutBtn_Click(object sender, RoutedEventArgs e) => BeginShortcutCapture(ShortcutTarget.HandsFree);
    private void PasteShortcutBtn_Click(object sender, RoutedEventArgs e) => BeginShortcutCapture(ShortcutTarget.PasteLast);

    private void PttClearBtn_Click(object sender, RoutedEventArgs e)
    {
        StopShortcutCapture();
        var cfg = _state.Config.Clone();
        cfg.PushToTalk = null;
        _state.Config = cfg;
        UpdateShortcutButtons();
        _ = _ipc.SendConfigAsync(cfg);
    }

    private void HfClearBtn_Click(object sender, RoutedEventArgs e)
    {
        StopShortcutCapture();
        var cfg = _state.Config.Clone();
        cfg.HandsFree = null;
        _state.Config = cfg;
        UpdateShortcutButtons();
        _ = _ipc.SendConfigAsync(cfg);
    }

    private void PasteResetBtn_Click(object sender, RoutedEventArgs e)
    {
        StopShortcutCapture();
        var cfg = _state.Config.Clone();
        cfg.PasteLast = ShortcutBinding.DefaultPasteLast();
        _state.Config = cfg;
        UpdateShortcutButtons();
        _ = _ipc.SendConfigAsync(cfg);
    }

    // ── Settings Tab: Audio & Toggles ────────────────────────────────────────

    private void MicComboBox_SelectionChanged(object sender, SelectionChangedEventArgs e)
    {
        if (_suppressEvents) return;
        if (MicComboBox.SelectedItem is not ComboBoxItem item) return;
        var id = item.Tag as string;
        var cfg = _state.Config.Clone();
        cfg.SelectedMicId = string.IsNullOrEmpty(id) ? null : id;
        _state.Config = cfg;
        _ = _ipc.SendConfigAsync(cfg);
    }

    private void RefreshMics_Click(object sender, RoutedEventArgs e) => _ = _ipc.SendRefreshDevicesAsync();

    private void MuteToggle_Toggled(object sender, RoutedEventArgs e)
    {
        if (_suppressEvents) return;
        var cfg = _state.Config.Clone();
        cfg.MuteMediaWhileDictating = MuteToggle.IsOn;
        _state.Config = cfg;
        _ = _ipc.SendConfigAsync(cfg);
    }

    private void SoundsToggle_Toggled(object sender, RoutedEventArgs e)
    {
        if (_suppressEvents) return;
        var cfg = _state.Config.Clone();
        cfg.SoundEffectsEnabled = SoundsToggle.IsOn;
        _state.Config = cfg;
        _ = _ipc.SendConfigAsync(cfg);
    }

    private void CleanupToggle_Toggled(object sender, RoutedEventArgs e)
    {
        if (_suppressEvents) return;
        var cfg = _state.Config.Clone();
        cfg.CleanupEnabled = CleanupToggle.IsOn;
        _state.Config = cfg;
        _ = _ipc.SendConfigAsync(cfg);
    }

    private void SmartContextToggle_Toggled(object sender, RoutedEventArgs e)
    {
        if (_suppressEvents) return;
        var cfg = _state.Config.Clone();
        cfg.SmartContextFormatting = SmartContextToggle.IsOn;
        _state.Config = cfg;
        _ = _ipc.SendConfigAsync(cfg);
    }

    private void AutostartToggle_Toggled(object sender, RoutedEventArgs e)
    {
        if (_suppressEvents) return;
        _state.LaunchAtLogin = AutostartToggle.IsOn;
        _ = _ipc.SendLaunchAtLoginAsync(AutostartToggle.IsOn);
    }

    private void ConfirmDeleteToggle_Toggled(object sender, RoutedEventArgs e)
    {
        if (_suppressEvents) return;
        var cfg = _state.Config.Clone();
        cfg.ConfirmDelete = ConfirmDeleteToggle.IsOn;
        _state.Config = cfg;
        _ = _ipc.SendConfigAsync(cfg);
    }

    // ── About Tab: Updates & Links ───────────────────────────────────────────

    private void ApplyUpdateState(IpcUpdateState st)
    {
        bool busy = st.Kind == "checking" || st.Kind == "installing";
        bool upToDate = st.Kind == "up_to_date";
        bool available = st.Kind == "available";
        bool failed = st.Kind == "failed";

        UpdateSpinner.IsActive = busy;
        UpdateSpinner.Visibility = busy ? Visibility.Visible : Visibility.Collapsed;
        UpdateOkIcon.Visibility = upToDate ? Visibility.Visible : Visibility.Collapsed;

        CheckUpdatesBtn.Visibility = (st.Kind == "idle" || failed) ? Visibility.Visible : Visibility.Collapsed;
        CheckUpdatesBtn.Content = failed ? "Retry" : "Check for Updates";
        CheckUpdatesBtn.IsEnabled = !busy;

        RecheckUpdatesBtn.Visibility = upToDate ? Visibility.Visible : Visibility.Collapsed;

        InstallUpdateBtn.Visibility = available ? Visibility.Visible : Visibility.Collapsed;
        if (available && !string.IsNullOrEmpty(st.Version))
        {
            InstallUpdateBtn.Content = $"Update to v{st.Version}";
        }

        string status = st.Kind switch
        {
            "checking" => "Checking for updates…",
            "up_to_date" => "You're up to date",
            "installing" => st.Message ?? "Downloading update…",
            "failed" => st.Message ?? "Update check failed.",
            _ => ""
        };
        UpdateStatusText.Text = status;
        UpdateStatusText.Visibility = string.IsNullOrEmpty(status) ? Visibility.Collapsed : Visibility.Visible;
        UpdateStatusText.Foreground = upToDate
            ? (Brush)Application.Current.Resources["SystemFillColorSuccessBrush"]
            : (Brush)Application.Current.Resources["TextFillColorSecondaryBrush"];
    }

    private void CheckUpdatesBtn_Click(object sender, RoutedEventArgs e) => _ = _ipc.SendCheckUpdatesAsync();
    private void InstallUpdateBtn_Click(object sender, RoutedEventArgs e) => _ = _ipc.SendInstallUpdateAsync();

    private static void OpenUrl(string url)
    {
        try
        {
            Process.Start(new ProcessStartInfo { FileName = url, UseShellExecute = true });
        }
        catch { }
    }

    private void WebsiteBtn_Click(object sender, RoutedEventArgs e) => OpenUrl("https://yap.mohiwalla.com");
    private void GitHubBtn_Click(object sender, RoutedEventArgs e) => OpenUrl("https://github.com/getyap/yap");
    private void ReleasesBtn_Click(object sender, RoutedEventArgs e) => OpenUrl("https://github.com/getyap/yap/releases");
    private void LicenseBtn_Click(object sender, RoutedEventArgs e) => OpenUrl("https://github.com/getyap/yap/blob/main/LICENSE");
}
