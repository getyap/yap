using System.ComponentModel;
using System.Text.Json.Serialization;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Controls;

namespace YapUI;

public sealed class ShortcutBinding
{
    [JsonPropertyName("vk_code")]
    public ushort VkCode { get; set; }

    [JsonPropertyName("modifiers")]
    public uint Modifiers { get; set; }

    [JsonPropertyName("is_modifier_only")]
    public bool IsModifierOnly { get; set; }

    public const uint ModCtrl = 1 << 0;
    public const uint ModAlt = 1 << 1;
    public const uint ModShift = 1 << 2;
    public const uint ModWin = 1 << 3;

    public static ShortcutBinding DefaultPushToTalk() => new() { VkCode = 0xA3, Modifiers = 0, IsModifierOnly = true };
    public static ShortcutBinding DefaultHandsFree() => new() { VkCode = 0x20, Modifiers = ModCtrl, IsModifierOnly = false };
    public static ShortcutBinding DefaultPasteLast() => new() { VkCode = 0x56, Modifiers = ModCtrl | ModAlt, IsModifierOnly = false };

    public ShortcutBinding Clone() => new()
    {
        VkCode = VkCode,
        Modifiers = Modifiers,
        IsModifierOnly = IsModifierOnly
    };

    public bool IsModifierChord => IsModifierOnly && Modifiers != 0;

    public string DisplayString()
    {
        if (IsModifierOnly)
        {
            if (Modifiers != 0)
                return ModifierMaskDisplay(Modifiers);
            return ModifierOnlyName(VkCode) ?? $"Key 0x{VkCode:X2}";
        }

        var parts = new List<string>(5);
        if ((Modifiers & ModCtrl) != 0) parts.Add("Ctrl");
        if ((Modifiers & ModAlt) != 0) parts.Add("Alt");
        if ((Modifiers & ModShift) != 0) parts.Add("Shift");
        if ((Modifiers & ModWin) != 0) parts.Add("Win");
        parts.Add(KeyName(VkCode));
        return string.Join("+", parts);
    }

    public static string ModifierMaskDisplay(uint mask)
    {
        var parts = new List<string>(4);
        if ((mask & ModCtrl) != 0) parts.Add("Ctrl");
        if ((mask & ModAlt) != 0) parts.Add("Alt");
        if ((mask & ModShift) != 0) parts.Add("Shift");
        if ((mask & ModWin) != 0) parts.Add("Win");
        return string.Join("+", parts);
    }

    public static uint ModifierFlagForVk(ushort vk) => vk switch
    {
        0x11 or 0xA2 or 0xA3 => ModCtrl,
        0x12 or 0xA4 or 0xA5 => ModAlt,
        0x10 or 0xA0 or 0xA1 => ModShift,
        0x5B or 0x5C => ModWin,
        _ => 0
    };

    public static bool IsModifierVk(ushort vk) => ModifierFlagForVk(vk) != 0;

    public static string? ModifierOnlyName(ushort vk) => vk switch
    {
        0xA2 => "Left Ctrl",
        0xA3 => "Right Ctrl",
        0x11 => "Ctrl",
        0xA4 => "Left Alt",
        0xA5 => "Right Alt",
        0x12 => "Alt",
        0xA0 => "Left Shift",
        0xA1 => "Right Shift",
        0x10 => "Shift",
        0x5B => "Left Win",
        0x5C => "Right Win",
        _ => null
    };

    public static string KeyName(ushort vk)
    {
        if (vk is >= 0x41 and <= 0x5A) return ((char)vk).ToString();
        if (vk is >= 0x30 and <= 0x39) return ((char)vk).ToString();
        if (vk is >= 0x70 and <= 0x87) return $"F{vk - 0x70 + 1}";
        return vk switch
        {
            0x20 => "Space",
            0x0D => "Enter",
            0x1B => "Esc",
            0x09 => "Tab",
            0x08 => "Backspace",
            0x2E => "Delete",
            0x2D => "Insert",
            0x24 => "Home",
            0x23 => "End",
            0x21 => "PgUp",
            0x22 => "PgDn",
            0x25 => "Left",
            0x26 => "Up",
            0x27 => "Right",
            0x28 => "Down",
            0xC0 => "`",
            0xBD => "-",
            0xBB => "=",
            0xDB => "[",
            0xDD => "]",
            0xDC => "\\",
            0xBA => ";",
            0xDE => "'",
            0xBC => ",",
            0xBE => ".",
            0xBF => "/",
            0x14 => "CapsLock",
            _ => ModifierOnlyName(vk) ?? $"Key 0x{vk:X2}"
        };
    }
}

public sealed class AppConfig
{
    [JsonPropertyName("push_to_talk")]
    public ShortcutBinding? PushToTalk { get; set; } = ShortcutBinding.DefaultPushToTalk();

    [JsonPropertyName("hands_free")]
    public ShortcutBinding? HandsFree { get; set; } = ShortcutBinding.DefaultHandsFree();

    [JsonPropertyName("paste_last")]
    public ShortcutBinding PasteLast { get; set; } = ShortcutBinding.DefaultPasteLast();

    [JsonPropertyName("confirm_delete")]
    public bool ConfirmDelete { get; set; } = true;

    [JsonPropertyName("selected_mic_id")]
    public string? SelectedMicId { get; set; }

    [JsonPropertyName("sound_effects_enabled")]
    public bool SoundEffectsEnabled { get; set; } = false;

    [JsonPropertyName("mute_media_while_dictating")]
    public bool MuteMediaWhileDictating { get; set; } = true;

    [JsonPropertyName("cleanup_enabled")]
    public bool CleanupEnabled { get; set; }

    [JsonPropertyName("smart_context_formatting")]
    public bool SmartContextFormatting { get; set; } = true;

    [JsonPropertyName("has_completed_onboarding")]
    public bool HasCompletedOnboarding { get; set; } = false;

    public AppConfig Clone() => new()
    {
        PushToTalk = PushToTalk?.Clone(),
        HandsFree = HandsFree?.Clone(),
        PasteLast = PasteLast.Clone(),
        ConfirmDelete = ConfirmDelete,
        SelectedMicId = SelectedMicId,
        SoundEffectsEnabled = SoundEffectsEnabled,
        MuteMediaWhileDictating = MuteMediaWhileDictating,
        CleanupEnabled = CleanupEnabled,
        SmartContextFormatting = SmartContextFormatting,
        HasCompletedOnboarding = HasCompletedOnboarding
    };
}

public sealed class IpcDevice
{
    [JsonPropertyName("id")]
    public string Id { get; set; } = "";

    [JsonPropertyName("name")]
    public string Name { get; set; } = "";

    [JsonPropertyName("is_default")]
    public bool IsDefault { get; set; }
}

public sealed class IpcHistoryEntry
{
    [JsonPropertyName("id")]
    public string Id { get; set; } = "";

    [JsonPropertyName("text")]
    public string Text { get; set; } = "";

    [JsonPropertyName("audio_path")]
    public string AudioPath { get; set; } = "";

    [JsonPropertyName("has_audio")]
    public bool HasAudio { get; set; }

    [JsonPropertyName("date_key")]
    public string DateKey { get; set; } = "";

    [JsonPropertyName("time_string")]
    public string TimeString { get; set; } = "";

    [JsonPropertyName("day_name")]
    public string DayName { get; set; } = "";
}

public sealed class IpcUpdateState
{
    [JsonPropertyName("kind")]
    public string Kind { get; set; } = "idle";

    [JsonPropertyName("version")]
    public string? Version { get; set; }

    [JsonPropertyName("html_url")]
    public string? HtmlUrl { get; set; }

    [JsonPropertyName("notes")]
    public string? Notes { get; set; }

    [JsonPropertyName("message")]
    public string? Message { get; set; }
}

public class StateSnapshot
{
    [JsonPropertyName("cleanup_status")]
    public string CleanupStatus { get; set; } = "";

    [JsonPropertyName("config")]
    public AppConfig Config { get; set; } = new();

    [JsonPropertyName("launch_at_login")]
    public bool LaunchAtLogin { get; set; }

    [JsonPropertyName("version")]
    public string Version { get; set; } = "0.4.0";

    [JsonPropertyName("devices")]
    public List<IpcDevice> Devices { get; set; } = new();

    [JsonPropertyName("history")]
    public List<IpcHistoryEntry> History { get; set; } = new();

    [JsonPropertyName("playing_id")]
    public string? PlayingId { get; set; }

    [JsonPropertyName("update_state")]
    public IpcUpdateState UpdateState { get; set; } = new();
}

/// Any message sent by yap.exe, discriminated by `type`. State fields sit beside `type` on the
/// wire, so inheriting them lets one deserialization pass handle every message.
public sealed class ServerMessage : StateSnapshot
{
    [JsonPropertyName("type")]
    public string? Type { get; set; }

    [JsonPropertyName("target")]
    public string? Target { get; set; }
}

/// Virtualized History list item (either a day header or a single transcription entry).
/// Implements `INotifyPropertyChanged` so copy/playback icon updates touch only the affected row.
public sealed class HistoryRowItem : INotifyPropertyChanged
{
    private static readonly PropertyChangedEventArgs IsCopiedArgs = new(nameof(IsCopied));
    private static readonly PropertyChangedEventArgs CopyGlyphArgs = new(nameof(CopyGlyph));
    private static readonly PropertyChangedEventArgs CopyTooltipArgs = new(nameof(CopyTooltip));
    private static readonly PropertyChangedEventArgs IsPlayingArgs = new(nameof(IsPlaying));
    private static readonly PropertyChangedEventArgs PlayGlyphArgs = new(nameof(PlayGlyph));
    private static readonly PropertyChangedEventArgs PlayTooltipArgs = new(nameof(PlayTooltip));

    public bool IsHeader { get; init; }
    public string DayTitle { get; init; } = "";
    public Thickness HeaderMargin { get; init; }
    public IpcHistoryEntry? Entry { get; init; }

    public string TimeString => Entry?.TimeString ?? "";
    public string Text => Entry?.Text ?? "";
    public bool HasAudio => Entry?.HasAudio ?? false;

    private bool _isCopied;
    public bool IsCopied
    {
        get => _isCopied;
        set
        {
            if (_isCopied == value) return;
            _isCopied = value;
            PropertyChanged?.Invoke(this, IsCopiedArgs);
            PropertyChanged?.Invoke(this, CopyGlyphArgs);
            PropertyChanged?.Invoke(this, CopyTooltipArgs);
        }
    }

    public string CopyGlyph => _isCopied ? "\uE73E" : "\uE8C8";
    public string CopyTooltip => _isCopied ? "Copied" : "Copy";

    private bool _isPlaying;
    public bool IsPlaying
    {
        get => _isPlaying;
        set
        {
            if (_isPlaying == value) return;
            _isPlaying = value;
            PropertyChanged?.Invoke(this, IsPlayingArgs);
            PropertyChanged?.Invoke(this, PlayGlyphArgs);
            PropertyChanged?.Invoke(this, PlayTooltipArgs);
        }
    }

    public string PlayGlyph => _isPlaying ? "\uE71A" : "\uE768";
    public string PlayTooltip => _isPlaying ? "Stop" : "Play clip";

    public event PropertyChangedEventHandler? PropertyChanged;

    public static HistoryRowItem Header(string title, bool isFirst) => new()
    {
        IsHeader = true,
        DayTitle = title,
        HeaderMargin = new Thickness(4, isFirst ? 2 : 12, 0, 2)
    };

    public static HistoryRowItem FromEntry(IpcHistoryEntry entry, bool isCopied, bool isPlaying) => new()
    {
        IsHeader = false,
        Entry = entry,
        _isCopied = isCopied,
        _isPlaying = isPlaying
    };
}

public sealed class HistoryItemTemplateSelector : DataTemplateSelector
{
    public DataTemplate? HeaderTemplate { get; set; }
    public DataTemplate? EntryTemplate { get; set; }

    protected override DataTemplate? SelectTemplateCore(object item) =>
        item is HistoryRowItem { IsHeader: true } ? HeaderTemplate : EntryTemplate;

    protected override DataTemplate? SelectTemplateCore(object item, DependencyObject container) =>
        SelectTemplateCore(item);
}
