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
    private ushort? _pendingModifierVk;
    private uint _peakModifierMask;
    private string? _copiedId;
    private string _searchQuery = "";
    private string? _lastHistorySignature;
    private string? _lastDevicesSignature;

    public MainWindow(IpcClient ipc, string initialTab)
    {
        _ipc = ipc;
        InitializeComponent();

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

    public void PrepareForHide()
    {
        StopShortcutCapture();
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
            var devSig = $"{state.Config.SelectedMicId ?? ""}|{string.Join("|", state.Devices.Select(d => $"{d.Id}:{d.Name}:{d.IsDefault}"))}";
            if (devSig != _lastDevicesSignature)
            {
                _lastDevicesSignature = devSig;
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

            // About & updates
            AboutVersionText.Text = $"Version {state.Version}";
            ApplyUpdateState(state.UpdateState);
        }
        finally
        {
            _suppressEvents = false;
        }

        // Only rebuild History rows when entries, playback state, or search actually changed;
        // unconditionally clearing HistoryListPanel would tear down an open "..." MenuFlyout.
        if (ComputeHistorySignature() != _lastHistorySignature)
        {
            RebuildHistoryList();
        }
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
        RebuildHistoryList();
    }

    private string ComputeHistorySignature() =>
        $"{_state.PlayingId ?? ""}|{_copiedId ?? ""}|{_searchQuery}|{string.Join("|", _state.History.Select(e => $"{e.Id}:{e.Text.Length}:{e.AudioPath}"))}";

    private void RebuildHistoryList()
    {
        _lastHistorySignature = ComputeHistorySignature();
        HistoryListPanel.Children.Clear();

        var filtered = string.IsNullOrEmpty(_searchQuery)
            ? _state.History
            : _state.History.Where(e =>
                e.Text.Contains(_searchQuery, StringComparison.OrdinalIgnoreCase) ||
                e.DayName.Contains(_searchQuery, StringComparison.OrdinalIgnoreCase) ||
                e.TimeString.Contains(_searchQuery, StringComparison.OrdinalIgnoreCase)).ToList();

        if (filtered.Count == 0)
        {
            HistoryEmptyState.Visibility = Visibility.Visible;
            return;
        }
        HistoryEmptyState.Visibility = Visibility.Collapsed;

        string? lastDay = null;
        foreach (var entry in filtered)
        {
            if (entry.DayName != lastDay)
            {
                lastDay = entry.DayName;
                var header = new TextBlock
                {
                    Text = string.IsNullOrEmpty(entry.DayName) ? entry.DateKey : entry.DayName,
                    Margin = new Thickness(4, HistoryListPanel.Children.Count == 0 ? 2 : 12, 0, 4),
                    FontSize = 12,
                    FontWeight = FontWeights.SemiBold,
                    Foreground = (Brush)Application.Current.Resources["TextFillColorSecondaryBrush"]
                };
                HistoryListPanel.Children.Add(header);
            }

            HistoryListPanel.Children.Add(BuildHistoryRow(entry));
        }
    }

    private UIElement BuildHistoryRow(IpcHistoryEntry entry)
    {
        var card = new Border
        {
            Background = (Brush)Application.Current.Resources["CardBackgroundFillColorDefaultBrush"],
            BorderBrush = (Brush)Application.Current.Resources["CardStrokeColorDefaultBrush"],
            BorderThickness = new Thickness(1),
            CornerRadius = new CornerRadius(8),
            Padding = new Thickness(12, 10, 8, 10)
        };

        var grid = new Grid { ColumnSpacing = 10 };
        grid.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(42) });
        grid.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(1, GridUnitType.Star) });
        grid.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });

        var timeText = new TextBlock
        {
            Text = entry.TimeString,
            FontSize = 12,
            VerticalAlignment = VerticalAlignment.Top,
            Margin = new Thickness(0, 2, 0, 0),
            Foreground = (Brush)Application.Current.Resources["TextFillColorTertiaryBrush"]
        };
        Grid.SetColumn(timeText, 0);

        var bodyText = new TextBlock
        {
            Text = entry.Text,
            TextWrapping = TextWrapping.Wrap,
            MaxLines = 3,
            TextTrimming = TextTrimming.CharacterEllipsis,
            VerticalAlignment = VerticalAlignment.Center,
            FontSize = 13.5
        };
        Grid.SetColumn(bodyText, 1);

        var actions = new StackPanel
        {
            Orientation = Orientation.Horizontal,
            Spacing = 2,
            VerticalAlignment = VerticalAlignment.Center
        };

        // Copy button
        bool isCopied = _copiedId == entry.Id;
        var copyBtn = MakeRowIconButton(
            isCopied ? "\uE73E" : "\uE8C8",
            isCopied ? "Copied" : "Copy");
        copyBtn.Click += async (_, _) =>
        {
            await _ipc.SendCopyTextAsync(entry.Text);
            _copiedId = entry.Id;
            RebuildHistoryList();
            await Task.Delay(1200);
            if (_copiedId == entry.Id)
            {
                _copiedId = null;
                RebuildHistoryList();
            }
        };
        actions.Children.Add(copyBtn);

        // Play / Stop audio button (only enabled if WAV exists)
        bool hasAudio = !string.IsNullOrEmpty(entry.AudioPath) && File.Exists(entry.AudioPath);
        bool isPlaying = _state.PlayingId == entry.Id;
        var playBtn = MakeRowIconButton(
            isPlaying ? "\uE71A" : "\uE768",
            isPlaying ? "Stop" : "Play clip");
        playBtn.IsEnabled = hasAudio;
        playBtn.Click += async (_, _) =>
        {
            if (isPlaying)
                await _ipc.SendStopAudioAsync();
            else if (hasAudio)
                await _ipc.SendPlayAudioAsync(entry.AudioPath);
        };
        actions.Children.Add(playBtn);

        // Overflow menu (Copy, Reveal in Explorer, Delete)
        var moreBtn = MakeRowIconButton("\uE712", "More");
        var flyout = new MenuFlyout();

        var copyItem = new MenuFlyoutItem { Text = "Copy text", Icon = new FontIcon { Glyph = "\uE8C8" } };
        copyItem.Click += async (_, _) => await _ipc.SendCopyTextAsync(entry.Text);
        flyout.Items.Add(copyItem);

        var revealItem = new MenuFlyoutItem
        {
            Text = "Reveal in Explorer",
            Icon = new FontIcon { Glyph = "\uE838" },
            IsEnabled = hasAudio
        };
        revealItem.Click += (_, _) =>
        {
            if (hasAudio)
            {
                try { Process.Start("explorer.exe", $"/select,\"{entry.AudioPath}\""); } catch { }
            }
        };
        flyout.Items.Add(revealItem);
        flyout.Items.Add(new MenuFlyoutSeparator());

        var deleteItem = new MenuFlyoutItem { Text = "Delete", Icon = new FontIcon { Glyph = "\uE74D" } };
        deleteItem.Click += async (_, _) => await ConfirmAndDeleteAsync(entry);
        flyout.Items.Add(deleteItem);

        moreBtn.Flyout = flyout;
        actions.Children.Add(moreBtn);

        Grid.SetColumn(actions, 2);

        grid.Children.Add(timeText);
        grid.Children.Add(bodyText);
        grid.Children.Add(actions);
        card.Child = grid;
        return card;
    }

    private static Button MakeRowIconButton(string glyph, string tooltip)
    {
        var btn = new Button
        {
            Background = new SolidColorBrush(Microsoft.UI.Colors.Transparent),
            BorderThickness = new Thickness(0),
            Padding = new Thickness(7, 6, 7, 6),
            Content = new FontIcon { Glyph = glyph, FontSize = 13 }
        };
        ToolTipService.SetToolTip(btn, tooltip);
        return btn;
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
        string capturingLabel = _peakModifierMask != 0
            ? $"{ShortcutBinding.ModifierMaskDisplay(_peakModifierMask)}…"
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
        _capturingTarget = target;
        _pendingModifierVk = null;
        _peakModifierMask = 0;
        UpdateShortcutButtons();
        _ = _ipc.SendShortcutCaptureAsync(true);
    }

    private void StopShortcutCapture()
    {
        if (_capturingTarget is null) return;
        _capturingTarget = null;
        _pendingModifierVk = null;
        _peakModifierMask = 0;
        UpdateShortcutButtons();
        _ = _ipc.SendShortcutCaptureAsync(false);
    }

    private void RootGrid_PreviewKeyDown(object sender, KeyRoutedEventArgs e)
    {
        if (_capturingTarget is null) return;
        e.Handled = true;

        ushort vk = (ushort)e.Key;
        if (vk == 0x1B) // Esc cancels capture
        {
            StopShortcutCapture();
            return;
        }

        if (ShortcutBinding.IsModifierVk(vk))
        {
            // Track both the specific Left/Right modifier (for solo bindings like Right Ctrl)
            // and the union of all modifiers held together (for modifier chords like Ctrl+Shift).
            if (_pendingModifierVk is null)
            {
                _pendingModifierVk = WindowHelpers.ResolveSpecificModifierVk(vk);
            }
            _peakModifierMask |= WindowHelpers.CurrentModifierMask() | ShortcutBinding.ModifierFlagForVk(vk);
            UpdateShortcutButtons();
            return;
        }

        uint mods = WindowHelpers.CurrentModifierMask();
        var binding = new ShortcutBinding
        {
            VkCode = vk,
            Modifiers = mods,
            IsModifierOnly = false
        };
        CommitCapturedShortcut(binding);
    }

    private void RootGrid_PreviewKeyUp(object sender, KeyRoutedEventArgs e)
    {
        if (_capturingTarget is null || (_pendingModifierVk is null && _peakModifierMask == 0)) return;
        ushort vk = (ushort)e.Key;
        if (!ShortcutBinding.IsModifierVk(vk)) return;

        e.Handled = true;
        // PasteLast requires a non-modifier combo; PushToTalk and HandsFree support solo modifiers & modifier chords.
        if (_capturingTarget == ShortcutTarget.PasteLast)
        {
            _pendingModifierVk = null;
            _peakModifierMask = 0;
            UpdateShortcutButtons();
            return;
        }

        uint peakMask = _peakModifierMask;
        int modCount = System.Numerics.BitOperations.PopCount(peakMask);
        if (modCount >= 2)
        {
            // Multi-modifier chord (e.g. Ctrl+Shift, Ctrl+Alt, Alt+Shift)
            CommitCapturedShortcut(new ShortcutBinding
            {
                VkCode = 0,
                Modifiers = peakMask,
                IsModifierOnly = true
            });
            return;
        }

        if (_pendingModifierVk is ushort modVk)
        {
            CommitCapturedShortcut(new ShortcutBinding
            {
                VkCode = modVk,
                Modifiers = 0,
                IsModifierOnly = true
            });
        }
    }

    private void CommitCapturedShortcut(ShortcutBinding binding)
    {
        var target = _capturingTarget;
        StopShortcutCapture();
        if (target is null) return;

        var cfg = _state.Config.Clone();
        switch (target.Value)
        {
            case ShortcutTarget.PushToTalk: cfg.PushToTalk = binding; break;
            case ShortcutTarget.HandsFree: cfg.HandsFree = binding; break;
            case ShortcutTarget.PasteLast: cfg.PasteLast = binding; break;
        }
        _state.Config = cfg;
        UpdateShortcutButtons();
        _ = _ipc.SendConfigAsync(cfg);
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
    private void GitHubBtn_Click(object sender, RoutedEventArgs e) => OpenUrl("https://github.com/mohiwalla/yap");
    private void ReleasesBtn_Click(object sender, RoutedEventArgs e) => OpenUrl("https://github.com/mohiwalla/yap/releases");
}
