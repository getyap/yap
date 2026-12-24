using System.Collections.ObjectModel;
using System.Diagnostics;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Controls;

namespace YapUI;

/// Models tab: pick Yap Cloud or an on-device model, manage downloads, and choose the offline fallback.
public sealed partial class MainWindow
{
    private readonly ObservableCollection<ModelRowItem> _modelRows = [];
    private ulong _lastFallbackHash;
    private bool _hasFallbackHash;

    /// Runs inside `ApplyState` with `_suppressEvents` set. Download progress arrives here often, so
    /// existing rows are updated in place and the fallback list is only rebuilt when it changed.
    private void ApplyModels()
    {
        var models = _state.Models;
        bool sameRows = _modelRows.Count == models.Count + 1;
        for (int i = 0; sameRows && i < models.Count; i++)
            sameRows = _modelRows[i + 1].Id == models[i].Id;
        if (!sameRows)
        {
            _modelRows.Clear();
            _modelRows.Add(new ModelRowItem(IpcModel.CloudId));
            foreach (var model in models)
                _modelRows.Add(new ModelRowItem(model.Id));
        }

        var selected = _state.Config.TranscriptionModel;
        _modelRows[0].Update(null, _state.Config.UsesCloud);
        for (int i = 0; i < models.Count; i++)
            _modelRows[i + 1].Update(models[i], models[i].Id == selected);

        ApplyFallback();
    }

    // ── Transcription models ─────────────────────────────────────────────────

    private void ModelRow_Click(object sender, RoutedEventArgs e)
    {
        if (sender is not FrameworkElement { Tag: ModelRowItem row }) return;
        if (row.IsReady)
        {
            if (!row.IsSelected)
                UpdateConfig(cfg => cfg.TranscriptionModel = row.Id);
        }
        else if (!row.IsBusy)
        {
            _ = _ipc.SendDownloadModelAsync(row.Id, selectWhenReady: true);
        }
    }

    // As on macOS, the button only downloads; clicking the row also switches to the model.
    private void ModelDownload_Click(object sender, RoutedEventArgs e)
    {
        if (sender is FrameworkElement { Tag: ModelRowItem row })
            _ = _ipc.SendDownloadModelAsync(row.Id, selectWhenReady: false);
    }

    private void ModelCancel_Click(object sender, RoutedEventArgs e)
    {
        if (sender is FrameworkElement { Tag: ModelRowItem row })
            _ = _ipc.SendCancelModelDownloadAsync(row.Id);
    }

    private void ModelMore_Click(object sender, RoutedEventArgs e)
    {
        if (sender is not FrameworkElement { Tag: ModelRowItem { Model: { } model } } anchor) return;

        var flyout = new MenuFlyout();
        AddMenuItem(flyout, "Open Folder", "\uE838", () => OpenFolder(model.FolderPath),
            isEnabled: model.FolderPath.Length > 0);
        AddMenuItem(flyout, $"About {model.Name}", "\uE946", () => WindowHelpers.OpenUrl(model.RepoUrl),
            isEnabled: model.RepoUrl.Length > 0);
        flyout.Items.Add(new MenuFlyoutSeparator());
        AddMenuItem(flyout, "Delete…", "\uE74D", () => _ = ConfirmAndDeleteModelAsync(model));
        flyout.ShowAt(anchor);
    }

    private async Task ConfirmAndDeleteModelAsync(IpcModel model)
    {
        bool confirmed = await ConfirmDestructiveAsync(
            $"Delete {model.Name}?",
            $"This frees {model.InstalledSizeLabel}. You can download it again anytime.");
        if (confirmed)
            await _ipc.SendDeleteModelAsync(model.Id);
    }

    private static void OpenFolder(string path)
    {
        try { Process.Start("explorer.exe", $"\"{path}\""); } catch { }
    }

    // ── Offline fallback ─────────────────────────────────────────────────────

    private void ApplyFallback()
    {
        var config = _state.Config;
        // Only models that work right now, plus the current choice.
        var choices = _state.Models.FindAll(m => m.IsDownloaded || m.Id == config.FallbackModel);

        // Rebuilding would collapse an open dropdown, so skip it for unrelated snapshots.
        ulong hash = HashString(FnvOffsetBasis, config.FallbackModel);
        hash = HashValue(hash, config.OfflineFallbackEnabled ? 1u : 0u);
        foreach (var model in choices)
        {
            hash = HashString(hash, model.Id);
            hash = HashString(hash, model.Name);
            hash = HashValue(hash, model.IsDownloaded ? 1u : 0u);
        }
        if (!_hasFallbackHash || hash != _lastFallbackHash)
        {
            _lastFallbackHash = hash;
            _hasFallbackHash = true;
            FallbackComboBox.Items.Clear();
            FallbackComboBox.Items.Add(new ComboBoxItem { Content = "Nothing (show an error)", Tag = "" });
            int selectedIndex = 0;
            foreach (var model in choices)
            {
                var label = model.IsDownloaded ? model.Name : $"{model.Name} (not downloaded)";
                FallbackComboBox.Items.Add(new ComboBoxItem { Content = label, Tag = model.Id });
                if (config.OfflineFallbackEnabled && model.Id == config.FallbackModel)
                    selectedIndex = FallbackComboBox.Items.Count - 1;
            }
            FallbackComboBox.SelectedIndex = selectedIndex;
        }

        FallbackComboBox.IsEnabled = config.UsesCloud;
        FallbackDescription.Text = !config.UsesCloud
            ? "Only applies to Yap Cloud. On-device models already work offline and never send audio to the cloud."
            : choices.Count == 0
                ? "Download a model above to keep dictating when Yap Cloud can’t be reached."
                : "Used when Yap Cloud can’t be reached.";
    }

    private void FallbackComboBox_SelectionChanged(object sender, SelectionChangedEventArgs e)
    {
        if (_suppressEvents) return;
        if (FallbackComboBox.SelectedItem is not ComboBoxItem { Tag: string id }) return;
        var current = _state.Config.OfflineFallbackEnabled ? _state.Config.FallbackModel ?? "" : "";
        if (id == current) return;
        UpdateConfig(cfg =>
        {
            cfg.OfflineFallbackEnabled = id.Length > 0;
            // Turning it off keeps the last choice in the list.
            if (id.Length > 0)
                cfg.FallbackModel = id;
        });
    }

    // ── Transcript cleanup (toggle also lives in Settings) ───────────────────

    private void ApplyCleanup()
    {
        bool downloading = _state.CleanupState == ModelStatus.Downloading;
        bool downloaded = _state.CleanupState == ModelStatus.Downloaded;
        // An installed model can have an error too: its files couldn't be deleted.
        bool hasError = _state.CleanupState == ModelStatus.Failed
            || (!downloading && !string.IsNullOrEmpty(_state.CleanupError));
        double percent = Math.Clamp(_state.CleanupProgress, 0, 1) * 100;
        string progress = $"Downloading… {Math.Floor(percent):0}%";
        string error = string.IsNullOrEmpty(_state.CleanupError)
            ? "Download failed. Turn it on to try again."
            : _state.CleanupError;

        // yap.exe turns the setting on once the model is installed; show it as on until then.
        bool isOn = _state.Config.CleanupEnabled || downloading;
        CleanupToggle.IsOn = isOn;
        CleanupToggle.IsEnabled = !downloading;
        ModelsCleanupToggle.IsOn = isOn;
        ModelsCleanupToggle.IsEnabled = !downloading;

        CleanupDescription.Text = downloading ? progress
            : hasError ? error
            : downloaded ? "Removes English fillers and applies spoken corrections on this PC."
            : "Removes English fillers and applies spoken corrections on this PC. One-time 27 MB download.";

        CleanupDownloadHint.Visibility = VisibleIf(!downloading && !downloaded);
        CleanupProgressPanel.Visibility = VisibleIf(downloading);
        CleanupProgressText.Text = progress;
        CleanupProgressBar.Value = percent;
        CleanupErrorText.Text = hasError ? error : "";
        CleanupErrorText.Visibility = VisibleIf(hasError);
        CleanupDeleteBtn.Visibility = VisibleIf(downloaded);
    }

    private void CleanupToggle_Toggled(object sender, RoutedEventArgs e)
    {
        if (_suppressEvents) return;
        // yap.exe downloads the model the first time this is turned on.
        UpdateConfig(cfg => cfg.CleanupEnabled = ((ToggleSwitch)sender).IsOn);
    }

    private void CleanupAbout_Click(object sender, RoutedEventArgs e) =>
        WindowHelpers.OpenUrl("https://github.com/anomalyco/hex/releases/tag/model-cleanup-tagger-3");

    private void CleanupCancel_Click(object sender, RoutedEventArgs e) => _ = _ipc.SendCancelCleanupDownloadAsync();

    private async void CleanupDelete_Click(object sender, RoutedEventArgs e)
    {
        bool confirmed = await ConfirmDestructiveAsync(
            "Delete the cleanup model?",
            "This turns off Clean up dictation. You can download the model again anytime.");
        if (!confirmed) return;
        // Off first: yap.exe downloads a missing model whenever it receives a config with cleanup on.
        if (_state.Config.CleanupEnabled)
            await UpdateConfig(cfg => cfg.CleanupEnabled = false);
        await _ipc.SendDeleteCleanupModelAsync();
    }

    private static Visibility VisibleIf(bool condition) => condition ? Visibility.Visible : Visibility.Collapsed;
}
