using Microsoft.UI.Composition.SystemBackdrops;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Media;

namespace YapUI;

public sealed partial class OnboardingWindow : Window
{
    private readonly App _app;
    private readonly IpcClient _ipc;

    public OnboardingWindow(App app, IpcClient ipc)
    {
        _app = app;
        _ipc = ipc;

        InitializeComponent();

        SystemBackdrop = new MicaBackdrop { Kind = MicaKind.Base };
        ExtendsContentIntoTitleBar = true;
        SetTitleBar(AppTitleBar);
        WindowHelpers.ConfigureWindow(this, logicalWidth: 460, logicalHeight: 640, resizable: false, maximizable: false);

        var logo = WindowHelpers.LoadAppLogo();
        if (logo is not null)
        {
            LogoImage.Source = logo;
        }
    }

    public void ApplyState(StateSnapshot state)
    {
        var ptt = state.Config.PushToTalk?.DisplayString() ?? "Disabled";
        var hf = state.Config.HandsFree?.DisplayString() ?? "Disabled";
        PttKeyLabel.Text = ptt;
        HfKeyLabel.Text = hf;
        var primary = state.Config.PushToTalk?.DisplayString() ?? hf;
        SubtitleText.Text = $"Hold {primary} anywhere to dictate, release to paste.";
        SandboxTextBox.PlaceholderText = $"Click here, hold {primary}, speak, and release to test Yap…";

        bool hasMic = state.Devices.Count > 0;
        MicIcon.Visibility = Visibility.Collapsed;
        MicOkIcon.Visibility = hasMic ? Visibility.Visible : Visibility.Collapsed;
        MicMissingIcon.Visibility = hasMic ? Visibility.Collapsed : Visibility.Visible;
        var mic = state.Devices.Find(d => d.Id == state.Config.SelectedMicId)
            ?? state.Devices.Find(d => d.IsDefault)
            ?? state.Devices.FirstOrDefault();
        MicStatusText.Text = mic?.Name ?? "No microphone found";
    }

    private void RefreshMics_Click(object sender, RoutedEventArgs e) => _ = _ipc.SendRefreshDevicesAsync();

    private void MicPrivacy_Click(object sender, RoutedEventArgs e) =>
        WindowHelpers.OpenUrl("ms-settings:privacy-microphone");

    private async void OpenSettings_Click(object sender, RoutedEventArgs e)
    {
        // yap.exe shows a "Ready" notice unless it knows Settings is opening instead.
        await _ipc.SendCompleteOnboardingAsync(openSettings: true);
        // Before Close(): the app exits once no window is on screen.
        _app.ShowMain("settings");
        Close();
    }

    private async void GetStarted_Click(object sender, RoutedEventArgs e)
    {
        await _ipc.SendCompleteOnboardingAsync(openSettings: false);
        Close();
    }
}
