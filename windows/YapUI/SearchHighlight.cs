using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Documents;
using Microsoft.UI.Xaml.Media;

namespace YapUI;

/// Attached property that marks a `FuzzyMatch` in a `TextBlock` like a Find highlight.
///
/// Rows bind it instead of setting highlighters from a container event: the binding re-evaluates
/// both when the query changes a visible row and when virtualization gives the `TextBlock` to
/// another row, so a highlight can't be left behind on recycled text.
public static class SearchHighlight
{
    // Black on amber stays readable in the light, dark and high-contrast themes.
    private static readonly SolidColorBrush MatchBackground = new(Windows.UI.Color.FromArgb(255, 255, 208, 64));
    private static readonly SolidColorBrush MatchForeground = new(Microsoft.UI.Colors.Black);

    public static readonly DependencyProperty MatchProperty = DependencyProperty.RegisterAttached(
        "Match", typeof(object), typeof(SearchHighlight), new PropertyMetadata(null, OnMatchChanged));

    public static object? GetMatch(DependencyObject target) => target.GetValue(MatchProperty);

    public static void SetMatch(DependencyObject target, object? value) => target.SetValue(MatchProperty, value);

    private static void OnMatchChanged(DependencyObject target, DependencyPropertyChangedEventArgs e)
    {
        if (target is not TextBlock textBlock) return;
        textBlock.TextHighlighters.Clear();
        if (e.NewValue is not FuzzyMatch match) return;

        var highlighter = new TextHighlighter { Background = MatchBackground, Foreground = MatchForeground };
        foreach (var range in match.Ranges)
            highlighter.Ranges.Add(new TextRange { StartIndex = range.Start, Length = range.Length });
        textBlock.TextHighlighters.Add(highlighter);
    }
}
