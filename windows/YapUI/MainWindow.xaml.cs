using System.Collections.ObjectModel;
using System.Diagnostics;
using System.Runtime.InteropServices;
using Microsoft.UI.Composition.SystemBackdrops;
using Microsoft.UI.Input;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Input;
using Microsoft.UI.Xaml.Media;
using Windows.Foundation;
using Windows.Storage.Pickers;
using Windows.System;
using Windows.UI.Core;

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
    /// Each entry's text prepared for fuzzy matching, so a keystroke only runs the alignment.
    private readonly Dictionary<string, FuzzyCandidate> _searchCandidates = [];
    private bool _modalOpen;

    public MainWindow(IpcClient ipc, string initialTab)
    {
        _ipc = ipc;
        InitializeComponent();
        HistoryListView.ItemsSource = _historyRows;
        ModelsList.ItemsSource = _modelRows;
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
        AttachSelectorBarPointerWorkaround(TabModels);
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
            "models" => TabModels,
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
            if (_historyRows.Count == 0)
                UpdateHistoryEmptyState();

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
            SmartContextToggle.IsOn = state.Config.SmartContextFormatting;
            AutostartToggle.IsOn = state.LaunchAtLogin;
            ConfirmDeleteToggle.IsOn = state.Config.ConfirmDelete;

            ApplyModels();
            ApplyCleanup();

            // About & updates
            AboutVersionText.Text = $"Version {state.Version}".TrimEnd();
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
        ModelsPanel.Visibility = tag == "models" ? Visibility.Visible : Visibility.Collapsed;
        SettingsPanel.Visibility = tag == "settings" ? Visibility.Visible : Visibility.Collapsed;
        AboutPanel.Visibility = tag == "about" ? Visibility.Visible : Visibility.Collapsed;

        TitleBarText.Text = tag switch
        {
            "models" => "Yap — Models",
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

    /// Entries matching the search, still newest first, and where each transcript matched.
    private List<IpcHistoryEntry> FilterHistory(out Dictionary<string, FuzzyMatch>? matches)
    {
        matches = null;
        if (_searchQuery.Length == 0) return _state.History;

        var query = new FuzzyQuery(_searchQuery);
        bool mayMatchTime = FuzzySearch.IsTimeQuery(_searchQuery);
        var filtered = new List<IpcHistoryEntry>();
        matches = [];
        foreach (var entry in _state.History)
        {
            if (!_searchCandidates.TryGetValue(entry.Id, out var candidate) || candidate.Text != entry.Text)
                _searchCandidates[entry.Id] = candidate = new FuzzyCandidate(entry.Text);

            if (FuzzySearch.Match(query, candidate) is { } match)
            {
                matches[entry.Id] = match;
                filtered.Add(entry);
            }
            else if (mayMatchTime && entry.TimeString.Contains(_searchQuery, StringComparison.Ordinal))
            {
                filtered.Add(entry);
            }
        }

        // Every live entry has a candidate by now, so any surplus belongs to deleted entries.
        if (_searchCandidates.Count > _state.History.Count)
        {
            var live = _state.History.Select(e => e.Id).ToHashSet();
            foreach (var id in _searchCandidates.Keys.Where(id => !live.Contains(id)).ToList())
                _searchCandidates.Remove(id);
        }
        return filtered;
    }

    private void UpdateHistoryEmptyState()
    {
        if (_searchQuery.Length > 0 && _state.History.Count > 0)
        {
            HistoryEmptyIcon.Glyph = "\uE721";
            HistoryEmptyTitle.Text = "No matching transcriptions";
            HistoryEmptyHint.Text = "Try a different search.";
            return;
        }
        var primary = _state.Config.PushToTalk?.DisplayString()
            ?? _state.Config.HandsFree?.DisplayString()
            ?? "Right Ctrl";
        HistoryEmptyIcon.Glyph = "\uE720";
        HistoryEmptyTitle.Text = "No transcriptions yet";
        HistoryEmptyHint.Text = $"Hold {primary} and speak — your dictations will appear here.";
    }

    private void RebuildHistoryList(ulong historyHash)
    {
        _lastHistoryHash = historyHash;
        _hasHistoryHash = true;

        var filtered = FilterHistory(out var matches);

        if (filtered.Count == 0)
        {
            _historyRows.Clear();
            _entryRowsById.Clear();
            UpdateHistoryEmptyState();
            HistoryEmptyState.Visibility = Visibility.Visible;
            return;
        }
        HistoryEmptyState.Visibility = Visibility.Collapsed;

        var desired = new List<HistoryRowItem>(filtered.Count + 16);
        string? lastDay = null;
        foreach (var entry in filtered)
        {
            var match = matches?.GetValueOrDefault(entry.Id);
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
                existing.Match = match;
                desired.Add(existing);
            }
            else
            {
                desired.Add(HistoryRowItem.FromEntry(
                    entry,
                    isCopied: _copiedId == entry.Id,
                    isPlaying: _state.PlayingId == entry.Id,
                    match));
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

    private async Task CopyEntryAsync(IpcHistoryEntry entry)
    {
        await _ipc.SendCopyTextAsync(entry.Text);
        SetCopiedRowState(entry.Id);
        await Task.Delay(1200);
        if (_copiedId == entry.Id)
            SetCopiedRowState(null);
    }

    private Task TogglePlaybackAsync(IpcHistoryEntry entry)
    {
        if (_state.PlayingId == entry.Id)
            return _ipc.SendStopAudioAsync();
        return entry.HasAudio ? _ipc.SendPlayAudioAsync(entry.AudioPath) : Task.CompletedTask;
    }

    private static void ShowInExplorer(IpcHistoryEntry entry)
    {
        if (!entry.HasAudio) return;
        try { Process.Start("explorer.exe", $"/select,\"{entry.AudioPath}\""); } catch { }
    }

    private async Task SaveRecordingAsync(IpcHistoryEntry entry)
    {
        if (!entry.HasAudio || _modalOpen) return;
        _modalOpen = true;
        try
        {
            var picker = new FileSavePicker
            {
                SuggestedStartLocation = PickerLocationId.DocumentsLibrary,
                // The picker appends the extension of the chosen file type.
                SuggestedFileName = entry.Id
            };
            picker.FileTypeChoices.Add("WAV audio", new List<string> { ".wav" });
            WinRT.Interop.InitializeWithWindow.Initialize(picker, WinRT.Interop.WindowNative.GetWindowHandle(this));
            var file = await picker.PickSaveFileAsync();
            if (!string.IsNullOrEmpty(file?.Path))
                await _ipc.SendExportAudioAsync(entry.Id, file.Path);
        }
        catch (COMException)
        {
            // The system file dialog couldn't open, for example when running as administrator.
        }
        finally
        {
            _modalOpen = false;
        }
    }

    private void HistoryCopyBtn_Click(object sender, RoutedEventArgs e)
    {
        if (sender is FrameworkElement { Tag: HistoryRowItem { Entry: { } entry } })
            _ = CopyEntryAsync(entry);
    }

    private void HistoryPlayBtn_Click(object sender, RoutedEventArgs e)
    {
        if (sender is FrameworkElement { Tag: HistoryRowItem { Entry: { } entry } })
            _ = TogglePlaybackAsync(entry);
    }

    private void HistoryMoreBtn_Click(object sender, RoutedEventArgs e)
    {
        if (sender is FrameworkElement { Tag: HistoryRowItem { Entry: { } entry } } anchor)
            CreateEntryMenu(entry).ShowAt(anchor);
    }

    /// Shared by a row's "…" button and its right-click menu.
    private MenuFlyout CreateEntryMenu(IpcHistoryEntry entry)
    {
        bool isPlaying = _state.PlayingId == entry.Id;
        var flyout = new MenuFlyout();
        AddMenuItem(flyout, "Copy", "\uE8C8", () => _ = CopyEntryAsync(entry), "Ctrl+C");
        AddMenuItem(flyout, isPlaying ? "Stop" : "Play", isPlaying ? "\uE71A" : "\uE768",
            () => _ = TogglePlaybackAsync(entry), "Space", isPlaying || entry.HasAudio);
        flyout.Items.Add(new MenuFlyoutSeparator());
        AddMenuItem(flyout, "Save Recording As…", "\uE792", () => _ = SaveRecordingAsync(entry), "Ctrl+S", entry.HasAudio);
        AddMenuItem(flyout, "Show in Explorer", "\uE838", () => ShowInExplorer(entry), "Enter", entry.HasAudio);
        flyout.Items.Add(new MenuFlyoutSeparator());
        AddMenuItem(flyout, "Delete", "\uE74D", () => _ = ConfirmAndDeleteAsync(entry), "Del");
        return flyout;
    }

    private static void AddMenuItem(
        MenuFlyout flyout, string text, string glyph, Action action, string shortcut = "", bool isEnabled = true)
    {
        var item = new MenuFlyoutItem
        {
            Text = text,
            Icon = new FontIcon { Glyph = glyph },
            IsEnabled = isEnabled,
            KeyboardAcceleratorTextOverride = shortcut
        };
        item.Click += (_, _) => action();
        flyout.Items.Add(item);
    }

    // ── History Tab: Selection, keyboard & context menu ──────────────────────

    private void HistoryListView_ContainerContentChanging(ListViewBase sender, ContainerContentChangingEventArgs args)
    {
        // Containers are recycled between headers and entries, so always set this both ways.
        args.ItemContainer.IsHitTestVisible = args.Item is not HistoryRowItem { IsHeader: true };
    }

    /// Day headers never take focus: hand it to the entry below, which every header has.
    private void HistoryListView_GettingFocus(UIElement sender, GettingFocusEventArgs args)
    {
        if (args.NewFocusedElement is ListViewItem { Content: HistoryRowItem { IsHeader: true } header }
            && HistoryListView.ContainerFromIndex(_historyRows.IndexOf(header) + 1) is ListViewItem entry)
        {
            args.TrySetNewFocusedElement(entry);
        }
    }

    /// Page Up and Page Down can land on a day header; move on to its first entry.
    private void HistoryListView_SelectionChanged(object sender, SelectionChangedEventArgs e)
    {
        if (HistoryListView.SelectedItem is not HistoryRowItem { IsHeader: true } header) return;
        DispatcherQueue.TryEnqueue(() =>
        {
            if (ReferenceEquals(HistoryListView.SelectedItem, header))
                SelectHistoryRow(_historyRows.IndexOf(header) + 1);
        });
    }

    private void HistoryListView_PreviewKeyDown(object sender, KeyRoutedEventArgs e)
    {
        // A focused Copy/Play/… button keeps Space and Enter, and its row is the one acted on.
        var focusedButton = FocusManager.GetFocusedElement(HistoryListView.XamlRoot) as Button;
        var row = focusedButton?.Tag as HistoryRowItem ?? HistoryListView.SelectedItem as HistoryRowItem;

        bool ctrl = IsKeyDown(VirtualKey.Control);
        if (IsKeyDown(VirtualKey.Menu) || IsKeyDown(VirtualKey.Shift)) return;
        if (!ctrl)
        {
            switch (e.Key)
            {
                case VirtualKey.Up:
                    MoveHistorySelection(row, -1);
                    e.Handled = true;
                    return;
                case VirtualKey.Down:
                    MoveHistorySelection(row, 1);
                    e.Handled = true;
                    return;
                case VirtualKey.Home:
                    SelectHistoryRow(FindEntryRow(0, 1));
                    e.Handled = true;
                    return;
                case VirtualKey.End:
                    SelectHistoryRow(FindEntryRow(_historyRows.Count - 1, -1));
                    e.Handled = true;
                    return;
            }
        }

        if (row?.Entry is not { } entry) return;
        Action? action = (ctrl, e.Key) switch
        {
            (true, VirtualKey.C) => () => _ = CopyEntryAsync(entry),
            (true, VirtualKey.S) => () => _ = SaveRecordingAsync(entry),
            (false, VirtualKey.Space) when focusedButton is null => () => _ = TogglePlaybackAsync(entry),
            (false, VirtualKey.Enter) when focusedButton is null => () => ShowInExplorer(entry),
            (false, VirtualKey.Delete) => () => _ = ConfirmAndDeleteAsync(entry),
            _ => null
        };
        if (action is null) return;
        e.Handled = true;
        // Holding a key down must not toggle playback or delete one entry after another.
        if (!e.KeyStatus.WasKeyDown)
            action();
    }

    private static bool IsKeyDown(VirtualKey key) =>
        InputKeyboardSource.GetKeyStateForCurrentThread(key).HasFlag(CoreVirtualKeyStates.Down);

    private void MoveHistorySelection(HistoryRowItem? from, int step)
    {
        int index = from is null ? -1 : _historyRows.IndexOf(from);
        // Nothing selected yet: start at the first entry on screen instead of jumping to the top.
        int target = index >= 0
            ? FindEntryRow(index + step, step)
            : FindEntryRow((HistoryListView.ItemsPanelRoot as ItemsStackPanel)?.FirstVisibleIndex ?? 0, 1);
        SelectHistoryRow(target);
    }

    /// The first entry at or after `index` in the direction of `step`, skipping day headers, or -1.
    private int FindEntryRow(int index, int step)
    {
        for (; index >= 0 && index < _historyRows.Count; index += step)
        {
            if (!_historyRows[index].IsHeader) return index;
        }
        return -1;
    }

    private void SelectHistoryRow(int index)
    {
        if (index < 0 || index >= _historyRows.Count) return;
        HistoryListView.SelectedIndex = index;
        // Bring the day header along with its first entry.
        if (index > 0 && _historyRows[index - 1].IsHeader)
            HistoryListView.ScrollIntoView(_historyRows[index - 1]);
        HistoryListView.ScrollIntoView(_historyRows[index]);
        // Focus follows, but the container may only exist after the scroll is laid out.
        HistoryListView.UpdateLayout();
        (HistoryListView.ContainerFromIndex(index) as ListViewItem)?.Focus(FocusState.Keyboard);
    }

    /// The list item an input event happened in, and whether it was on one of the row's buttons.
    private static (ListViewItem? Container, bool OnButton) FindRow(object source)
    {
        bool onButton = false;
        for (var element = source as DependencyObject; element is not null; element = VisualTreeHelper.GetParent(element))
        {
            if (element is ListViewItem container) return (container, onButton);
            onButton |= element is Button;
        }
        return (null, onButton);
    }

    private void HistoryListView_DoubleTapped(object sender, DoubleTappedRoutedEventArgs e)
    {
        if (FindRow(e.OriginalSource) is (ListViewItem { Content: HistoryRowItem { Entry: { } entry } }, false))
            _ = CopyEntryAsync(entry);
    }

    /// Right-click, long-press, Shift+F10 and the Menu key.
    private void HistoryListView_ContextRequested(UIElement sender, ContextRequestedEventArgs args)
    {
        var (container, _) = FindRow(args.OriginalSource);
        if (container?.Content is not HistoryRowItem { Entry: { } entry } row) return;
        args.Handled = true;
        HistoryListView.SelectedItem = row;

        var flyout = CreateEntryMenu(entry);
        if (args.TryGetPosition(container, out Point position))
            flyout.ShowAt(container, position);
        else
            flyout.ShowAt(container);
    }

    // ── Dialogs ──────────────────────────────────────────────────────────────

    private async Task ConfirmAndDeleteAsync(IpcHistoryEntry entry)
    {
        if (_state.Config.ConfirmDelete)
        {
            var dontAskAgain = new CheckBox { Content = "Don't ask again" };
            var content = new StackPanel { Spacing = 12 };
            content.Children.Add(new TextBlock
            {
                Text = "This permanently removes the saved transcript and audio clip.",
                TextWrapping = TextWrapping.Wrap
            });
            content.Children.Add(dontAskAgain);

            if (!await ConfirmDestructiveAsync("Delete transcription?", content)) return;
            if (dontAskAgain.IsChecked == true)
                await UpdateConfig(cfg => cfg.ConfirmDelete = false);
        }
        await _ipc.SendDeleteHistoryAsync(entry.Id);
    }

    /// Asks before deleting something. False if cancelled, or if another dialog is already open.
    private async Task<bool> ConfirmDestructiveAsync(string title, object content)
    {
        if (_modalOpen) return false;
        var dlg = new ContentDialog
        {
            XamlRoot = RootGrid.XamlRoot,
            Title = title,
            Content = content,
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

        _modalOpen = true;
        try
        {
            return await dlg.ShowAsync() == ContentDialogResult.Primary;
        }
        finally
        {
            _modalOpen = false;
        }
    }

    /// Changes a copy of the settings, keeps it as the current one and sends it to yap.exe.
    private Task UpdateConfig(Action<AppConfig> change)
    {
        var cfg = _state.Config.Clone();
        change(cfg);
        _state.Config = cfg;
        return _ipc.SendConfigAsync(cfg);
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

        _ = UpdateConfig(cfg =>
        {
            switch (target.Value)
            {
                case ShortcutTarget.PushToTalk: cfg.PushToTalk = binding; break;
                case ShortcutTarget.HandsFree: cfg.HandsFree = binding; break;
                case ShortcutTarget.PasteLast: cfg.PasteLast = binding; break;
            }
        });
        StopShortcutCapture();
    }

    private void PttShortcutBtn_Click(object sender, RoutedEventArgs e) => BeginShortcutCapture(ShortcutTarget.PushToTalk);
    private void HfShortcutBtn_Click(object sender, RoutedEventArgs e) => BeginShortcutCapture(ShortcutTarget.HandsFree);
    private void PasteShortcutBtn_Click(object sender, RoutedEventArgs e) => BeginShortcutCapture(ShortcutTarget.PasteLast);

    private void SetShortcut(Action<AppConfig> change)
    {
        StopShortcutCapture();
        _ = UpdateConfig(change);
        UpdateShortcutButtons();
    }

    private void PttResetBtn_Click(object sender, RoutedEventArgs e) =>
        SetShortcut(cfg => cfg.PushToTalk = ShortcutBinding.DefaultPushToTalk());
    private void PttClearBtn_Click(object sender, RoutedEventArgs e) =>
        SetShortcut(cfg => cfg.PushToTalk = null);
    private void HfResetBtn_Click(object sender, RoutedEventArgs e) =>
        SetShortcut(cfg => cfg.HandsFree = ShortcutBinding.DefaultHandsFree());
    private void HfClearBtn_Click(object sender, RoutedEventArgs e) =>
        SetShortcut(cfg => cfg.HandsFree = null);
    private void PasteResetBtn_Click(object sender, RoutedEventArgs e) =>
        SetShortcut(cfg => cfg.PasteLast = ShortcutBinding.DefaultPasteLast());

    // ── Settings Tab: Audio & Toggles ────────────────────────────────────────

    private void MicComboBox_SelectionChanged(object sender, SelectionChangedEventArgs e)
    {
        if (_suppressEvents) return;
        if (MicComboBox.SelectedItem is not ComboBoxItem item) return;
        var id = item.Tag as string;
        _ = UpdateConfig(cfg => cfg.SelectedMicId = string.IsNullOrEmpty(id) ? null : id);
    }

    private void RefreshMics_Click(object sender, RoutedEventArgs e) => _ = _ipc.SendRefreshDevicesAsync();

    private void MuteToggle_Toggled(object sender, RoutedEventArgs e)
    {
        if (_suppressEvents) return;
        _ = UpdateConfig(cfg => cfg.MuteMediaWhileDictating = MuteToggle.IsOn);
    }

    private void SoundsToggle_Toggled(object sender, RoutedEventArgs e)
    {
        if (_suppressEvents) return;
        _ = UpdateConfig(cfg => cfg.SoundEffectsEnabled = SoundsToggle.IsOn);
    }

    private void SmartContextToggle_Toggled(object sender, RoutedEventArgs e)
    {
        if (_suppressEvents) return;
        _ = UpdateConfig(cfg => cfg.SmartContextFormatting = SmartContextToggle.IsOn);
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
        _ = UpdateConfig(cfg => cfg.ConfirmDelete = ConfirmDeleteToggle.IsOn);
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

    private void WebsiteBtn_Click(object sender, RoutedEventArgs e) => WindowHelpers.OpenUrl("https://yap.mohiwalla.com");
    private void GitHubBtn_Click(object sender, RoutedEventArgs e) => WindowHelpers.OpenUrl("https://github.com/getyap/yap");
    private void ReleasesBtn_Click(object sender, RoutedEventArgs e) => WindowHelpers.OpenUrl("https://github.com/getyap/yap/releases");
    private void LicenseBtn_Click(object sender, RoutedEventArgs e) => WindowHelpers.OpenUrl("https://github.com/getyap/yap/blob/main/LICENSE");
}
